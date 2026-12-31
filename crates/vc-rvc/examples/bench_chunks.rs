//! Benchmarks the RVC pipeline per converted window for a given backend.
//!
//! Usage:
//!   cargo run -q -p vc-rvc --example bench_chunks -- <pack_dir> <shared_dir> <cpu|directml> [window_ms] [iters] [wav]
//!
//! `window_ms` is the total converter window (context + lookahead + block).
//! The first call warms up the backend and is excluded from the statistics;
//! the steady calls report average, median, p95 and max. When `wav` is given,
//! the window is filled with that speech file (tiled if shorter) instead of
//! the synthetic two-tone signal.

use std::path::{Path, PathBuf};
use std::time::Instant;

use vc_ort::Backend;
use vc_rvc::{RvcManifest, RvcPipeline};

fn read_wav_mono(path: &Path) -> (Vec<f32>, u32) {
    let mut reader = hound::WavReader::open(path).expect("failed to open input WAV");
    let spec = reader.spec();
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
        other => panic!("unsupported WAV format: {other:?}"),
    };
    if spec.channels <= 1 {
        return (samples, spec.sample_rate);
    }
    let mono = samples
        .chunks(spec.channels as usize)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect();
    (mono, spec.sample_rate)
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("usage: bench_chunks <pack_dir> <shared_dir> <cpu|directml> [window_ms] [iters] [wav]");
        std::process::exit(2);
    }
    let pack = PathBuf::from(&args[0]);
    let shared = PathBuf::from(&args[1]);
    let backend = match args[2].as_str() {
        "directml" | "dml" => Backend::DirectMl,
        _ => Backend::Cpu,
    };
    let window_ms: u32 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(500);
    let iterations: usize = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(50);
    let wav = args.get(5).map(PathBuf::from);

    let manifest = RvcManifest::load(&pack).expect("invalid manifest");
    let load_start = Instant::now();
    let mut pipeline = RvcPipeline::load(
        &pack.join(&manifest.generator_file),
        manifest,
        &shared,
        backend,
    )
    .expect("failed to load pipeline");
    println!(
        "window {} ms | loaded in {:.2} s — backend {} | {} steady iterations",
        window_ms,
        load_start.elapsed().as_secs_f32(),
        pipeline.backend_name(),
        iterations
    );

    let n = (48_000usize * window_ms as usize) / 1000;
    let chunk: Vec<f32> = if let Some(path) = &wav {
        let (mono, rate) = read_wav_mono(path);
        let mono = vc_rvc::dsp::resample(&mono, rate, 48_000);
        (0..n).map(|i| mono[i % mono.len().max(1)]).collect()
    } else {
        (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                0.15 * (2.0 * std::f32::consts::PI * 120.0 * t).sin()
                    + 0.08 * (2.0 * std::f32::consts::PI * 240.0 * t).sin()
            })
            .collect()
    };

    // Warm-up (excluded from statistics).
    let (out, t) = pipeline
        .convert_profiled(&chunk, 48_000, 0.0)
        .expect("conversion failed");
    let rms = (out.iter().map(|v| v * v).sum::<f32>() / out.len().max(1) as f32).sqrt();
    println!(
        "  warm-up: total {:.0} ms (contentvec {:.0} | mel {:.0} | rmvpe {:.0} | prep {:.0} | generator {:.0} | resamples {:.1}) rms {:.4}",
        t.total_ms,
        t.contentvec_ms,
        t.mel_ms,
        t.rmvpe_ms,
        t.pitch_prep_ms,
        t.generator_ms,
        t.resample_in_ms + t.resample_out_ms,
        rms
    );

    let mut totals = Vec::with_capacity(iterations);
    let mut contentvec = 0.0_f32;
    let mut mel = 0.0_f32;
    let mut rmvpe = 0.0_f32;
    let mut generator = 0.0_f32;
    for _ in 0..iterations {
        let (_, t) = pipeline
            .convert_profiled(&chunk, 48_000, 0.0)
            .expect("conversion failed");
        totals.push(t.total_ms);
        contentvec += t.contentvec_ms;
        mel += t.mel_ms;
        rmvpe += t.rmvpe_ms;
        generator += t.generator_ms;
    }
    let count = iterations.max(1) as f32;
    let avg = totals.iter().sum::<f32>() / count;
    let mut sorted = totals.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let max = sorted.last().copied().unwrap_or(0.0);
    println!(
        "  steady ({iterations} iters): avg {:.1} ms | p50 {:.1} ms | p95 {:.1} ms | max {:.1} ms",
        avg,
        percentile(&sorted, 0.5),
        percentile(&sorted, 0.95),
        max
    );
    println!(
        "  avg stages: contentvec {:.1} | mel {:.1} | rmvpe {:.1} | generator {:.1} ms",
        contentvec / count,
        mel / count,
        rmvpe / count,
        generator / count
    );
    println!(
        "  window {window_ms} ms: avg {avg:.1} ms, p95 {:.1} ms ({:.0}% of window); block budget headroom = block - p95 (see docs)",
        percentile(&sorted, 0.95),
        percentile(&sorted, 0.95) * 100.0 / window_ms as f32
    );
}
