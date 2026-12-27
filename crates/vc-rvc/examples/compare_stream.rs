//! Offline streaming comparison: converts the same WAV in four ways so the
//! chunk seams can be compared by ear (and checked with a simple metric).
//!
//! 1. `inteiro`   — whole file in one RVC pass (reference, no seams);
//! 2. `antigo`    — blocks of `chunk_ms` with 20 ms lookahead, no left context,
//!    no SOLA (the previous streaming behavior);
//! 3. `contexto`  — the new plan (left context + 20–40 ms lookahead) without
//!    the SOLA alignment search;
//! 4. `novo`      — the full new plan (left context + SOLA + correlation-aware
//!    crossfade).
//!
//! Usage:
//!   cargo run -p vc-rvc --example compare_stream --release -- ^
//!       <pack_dir> <shared_dir> <input.wav> [--chunk-ms 300] ^
//!       [--backend directml|auto|cpu] [--out-dir test-assets\stream-compare]

use std::path::{Path, PathBuf};
use std::time::Instant;

use vc_ort::Backend;
use vc_rvc::{RvcManifest, RvcPipeline, StreamPlan, StreamProcessor, dsp, stream_plan};

fn read_wav_mono(path: &Path) -> (Vec<f32>, u32) {
    let mut reader = hound::WavReader::open(path).expect("falha ao abrir WAV de entrada");
    let spec = reader.spec();
    let rate = spec.sample_rate;
    let samples: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Int, 16) => reader
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect(),
        (hound::SampleFormat::Int, 24) => reader
            .samples::<i32>()
            .map(|s| s.unwrap() as f32 / 8_388_608.0)
            .collect(),
        (hound::SampleFormat::Float, 32) => reader.samples::<f32>().map(|s| s.unwrap()).collect(),
        other => panic!("formato WAV não suportado: {other:?}"),
    };
    if spec.channels <= 1 {
        return (samples, rate);
    }
    let mono = samples
        .chunks(spec.channels as usize)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect();
    (mono, rate)
}

fn write_wav(path: &Path, samples: &[f32]) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).expect("falha ao criar WAV");
    for &sample in samples {
        let clamped = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        writer.write_sample(clamped).unwrap();
    }
    writer.finalize().unwrap();
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// Runs the streaming processor over `input` with explicit `plan` overrides.
/// Returns `(output, sola shifts per chunk, total ms inside the converter)`.
fn run_chunked(
    pipeline: &mut RvcPipeline,
    input: &[f32],
    plan: StreamPlan,
    rate: u32,
) -> (Vec<f32>, Vec<usize>, f32) {
    let c = plan.chunk_samples;
    let mut padded = input.to_vec();
    let rest = padded.len() % c;
    if rest != 0 {
        padded.resize(padded.len() + (c - rest), 0.0);
    }
    let mut processor = StreamProcessor::new(plan);
    let mut output = Vec::with_capacity(padded.len());
    let mut shifts = Vec::new();
    let mut convert_secs = 0.0_f32;
    for chunk in padded.chunks_exact(c) {
        let mut frame = chunk.to_vec();
        processor
            .process(&mut frame, |window| {
                if vc_rvc::is_silent_window(window) {
                    return Ok(vec![0.0_f32; window.len()]);
                }
                let start = Instant::now();
                let result = pipeline.convert(window, rate, 0.0);
                convert_secs += start.elapsed().as_secs_f32();
                result
            })
            .expect("falha na conversão em blocos");
        output.extend_from_slice(&frame);
        shifts.push(processor.last_shift_samples());
    }
    (output, shifts, convert_secs)
}

/// Summary of the log-spectral distance (dB) between a chunked output and the
/// whole-file reference, split into body and seam frames.
struct LsdReport {
    body_median: f32,
    body_p95: f32,
    seam_median: f32,
    seam_p95: f32,
    seam_worst: f32,
    seam_frames: usize,
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Compares `candidate` (chunked output) with the whole-file `reference` in
/// the short-time log-magnitude spectrum (phase-insensitive), after undoing
/// the lookahead delay (`lookahead` samples) and each chunk's SOLA shift.
/// Frames whose window touches a blend region (`[kC, kC + L)` in candidate
/// time) count as "seam"; the rest as "body". A good result has the seam
/// distance close to the body distance.
fn spectral_distance(
    candidate: &[f32],
    reference: &[f32],
    plan: StreamPlan,
    shifts: &[usize],
) -> LsdReport {
    use rustfft::FftPlanner;
    use rustfft::num_complex::Complex32;

    const N: usize = 512;
    const HOP: usize = 240;
    let l = plan.lookahead_samples;
    let c = plan.chunk_samples;
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N);
    let window: Vec<f32> = (0..N)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos())
        .collect();
    let scale = 20.0 / 10.0_f32.ln(); // ln-magnitude difference → dB

    // Mark the blend regions in candidate time: [kC, kC + L) for k >= 1.
    let mut seam = vec![false; candidate.len()];
    for k in 1..shifts.len() {
        let start = k * c;
        for flag in seam.iter_mut().skip(start).take(l.min(candidate.len() - start)) {
            *flag = true;
        }
    }
    let seam_prefix: Vec<usize> = std::iter::once(0)
        .chain(seam.iter().scan(0, |acc, &s| {
            *acc += s as usize;
            Some(*acc)
        }))
        .collect();

    let spectrum = |fft: &dyn rustfft::Fft<f32>, input: &[f32], start: usize, buf: &mut [Complex32]| {
        for i in 0..N {
            buf[i] = Complex32::new(input[start + i] * window[i], 0.0);
        }
        fft.process(buf);
        buf[..N / 2]
            .iter()
            .map(|value| (value.norm() + 1e-6).ln())
            .collect::<Vec<f32>>()
    };

    let mut buf = vec![Complex32::new(0.0, 0.0); N];
    let mut body = Vec::new();
    let mut seams = Vec::new();
    let mut u = 0usize; // reference (input timeline) window start
    while u + N <= reference.len() {
        let j = u + l; // nominal candidate index after undoing the lookahead
        let Some(&shift) = shifts.get(j / c.max(1)) else {
            break;
        };
        let start = j + shift;
        if start + N > candidate.len() {
            break;
        }
        let ref_rms = (reference[u..u + N].iter().map(|v| v * v).sum::<f32>() / N as f32).sqrt();
        if ref_rms > 1e-3 {
            let a = spectrum(fft.as_ref(), candidate, start, &mut buf);
            let b = spectrum(fft.as_ref(), reference, u, &mut buf);
            let lsd = (a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x - y) * (x - y))
                .sum::<f32>()
                / a.len() as f32)
                .sqrt()
                * scale;
            if seam_prefix[start + N] > seam_prefix[start] {
                seams.push(lsd);
            } else {
                body.push(lsd);
            }
        }
        u += HOP;
    }
    body.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    seams.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    LsdReport {
        body_median: percentile(&body, 0.5),
        body_p95: percentile(&body, 0.95),
        seam_median: percentile(&seams, 0.5),
        seam_p95: percentile(&seams, 0.95),
        seam_worst: seams.last().copied().unwrap_or(0.0),
        seam_frames: seams.len(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut positional = Vec::new();
    let mut chunk_ms = 300u32;
    let mut backend = Backend::Auto;
    let mut out_dir = PathBuf::from("test-assets").join("stream-compare");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--chunk-ms" => {
                i += 1;
                chunk_ms = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(300);
            }
            "--backend" => {
                i += 1;
                backend = match args.get(i).map(String::as_str) {
                    Some("directml" | "dml") => Backend::DirectMl,
                    Some("cpu" | "ort-cpu") => Backend::Cpu,
                    _ => Backend::Auto,
                };
            }
            "--out-dir" => {
                i += 1;
                out_dir = PathBuf::from(args.get(i).cloned().unwrap_or_default());
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }
    if positional.len() < 3 {
        eprintln!(
            "uso: compare_stream <pack_dir> <shared_dir> <input.wav> [--chunk-ms 300] \
             [--backend directml|auto|cpu] [--out-dir DIR]"
        );
        std::process::exit(2);
    }
    let pack = PathBuf::from(&positional[0]);
    let shared = PathBuf::from(&positional[1]);
    let input_path = PathBuf::from(&positional[2]);

    let (mono, input_rate) = read_wav_mono(&input_path);
    let rate = 48_000u32;
    let input = dsp::resample(&mono, input_rate, rate);
    let seconds = input.len() as f32 / rate as f32;
    println!(
        "entrada: {} ({:.2} s, {} amostras @ {rate} Hz) — bloco {chunk_ms} ms",
        input_path.display(),
        seconds,
        input.len()
    );

    let manifest = RvcManifest::load(&pack).expect("manifesto inválido");
    let load_start = Instant::now();
    let mut pipeline = RvcPipeline::load(
        &pack.join(&manifest.generator_file),
        manifest,
        &shared,
        backend,
    )
    .expect("falha ao carregar o pipeline RVC");
    println!(
        "pipeline carregado em {:.2} s — backend {}\n",
        load_start.elapsed().as_secs_f32(),
        pipeline.backend_name()
    );

    std::fs::create_dir_all(&out_dir).expect("falha ao criar pasta de saída");
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("entrada")
        .to_string();

    // Reference: whole file in one pass.
    let start = Instant::now();
    let reference = pipeline
        .convert(&input, rate, 0.0)
        .expect("falha na conversão inteira");
    let reference_secs = start.elapsed().as_secs_f32();
    write_wav(&out_dir.join(format!("{stem}_inteiro.wav")), &reference);
    println!(
        "inteiro  : {:.2} s de processamento ({:.2}x tempo real) | RMS {:.4} | pico {:.3}",
        reference_secs,
        reference_secs / seconds,
        rms(&reference),
        reference.iter().fold(0.0_f32, |m, v| m.max(v.abs()))
    );

    let new_plan = stream_plan(chunk_ms, rate);
    let old_plan = StreamPlan {
        chunk_samples: (rate as usize * chunk_ms as usize) / 1000,
        lookahead_samples: (rate as usize * 20) / 1000,
        context_samples: 0,
        sola_samples: 0,
    };
    let context_plan = StreamPlan {
        sola_samples: 0,
        ..new_plan
    };
    let variants: [(&str, StreamPlan); 3] = [
        ("antigo", old_plan),
        ("contexto", context_plan),
        ("novo", new_plan),
    ];

    for (name, plan) in variants {
        let start = Instant::now();
        let (out, shifts, convert_secs) = run_chunked(&mut pipeline, &input, plan, rate);
        let elapsed = start.elapsed().as_secs_f32();
        let out = &out[..out.len().min(input.len())];
        let path = out_dir.join(format!("{stem}_{name}.wav"));
        write_wav(&path, out);
        let lsd = spectral_distance(out, &reference, plan, &shifts);
        let max_shift = shifts.iter().copied().max().unwrap_or(0);
        let mean_shift = shifts.iter().sum::<usize>() as f32 / shifts.len().max(1) as f32;
        println!(
            "{name:<9}: janela {:.0} ms (C {:.0} + L {:.0} + H {:.0}) | {:.2} s totais ({:.0} ms/bloco; conversão {:.0} ms/bloco) | \
             RMS {:.4} | SOLA shift médio {:.1} ms / máx {:.1} ms",
            plan.window_samples() as f32 * 1000.0 / rate as f32,
            plan.chunk_samples as f32 * 1000.0 / rate as f32,
            plan.lookahead_samples as f32 * 1000.0 / rate as f32,
            plan.context_samples as f32 * 1000.0 / rate as f32,
            elapsed,
            elapsed * 1000.0 / shifts.len().max(1) as f32,
            convert_secs * 1000.0 / shifts.len().max(1) as f32,
            rms(out),
            mean_shift * 1000.0 / rate as f32,
            max_shift as f32 * 1000.0 / rate as f32,
        );
        println!(
            "           distância espectral vs inteiro (dB): corpo mediana {:.2} / p95 {:.2} | \
             emendas ({} quadros) mediana {:.2} / p95 {:.2} / pior {:.2}",
            lsd.body_median, lsd.body_p95, lsd.seam_frames, lsd.seam_median, lsd.seam_p95, lsd.seam_worst
        );
    }
    println!("\nWAVs salvos em {}", out_dir.display());
}
