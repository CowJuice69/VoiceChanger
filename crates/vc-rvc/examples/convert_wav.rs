//! Offline RVC conversion example: reads a mono 16-bit WAV, runs the full RVC
//! ONNX pipeline (ContentVec + RMVPE + generator) and writes the converted WAV.
//!
//! Usage:
//!   cargo run -p vc-rvc --example convert_wav --release -- ^
//!       --generator test-assets\rvc-test\woman_1.onnx ^
//!       --shared test-assets\rvc-test ^
//!       --input test-assets\speech.wav ^
//!       --output test-assets\out.wav ^
//!       [--transpose 0] [--backend auto|directml|ort-cpu] [--sample-rate 40000] [--hop 400]

use std::path::PathBuf;
use std::time::Instant;

use vc_ort::Backend;
use vc_rvc::{RvcManifest, RvcPipeline, dsp};

fn main() {
    let mut generator = None;
    let mut shared = None;
    let mut input = None;
    let mut output = None;
    let mut transpose = 0.0_f32;
    let mut index_rate: Option<f32> = None;
    let mut protect: Option<f32> = None;
    let mut rms_mix_rate: Option<f32> = None;
    let mut noise_filter = false;
    let mut backend = Backend::Auto;
    let mut manifest = RvcManifest {
        name: "Test voice".to_string(),
        description: "Offline test".to_string(),
        license: "MIT (source repository)".to_string(),
        consent: "Local test model".to_string(),
        ..Default::default()
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let key = args[i].as_str();
        let next = |i: &mut usize| -> String {
            *i += 1;
            args.get(*i).cloned().unwrap_or_default()
        };
        match key {
            "--generator" => generator = Some(PathBuf::from(next(&mut i))),
            "--shared" => shared = Some(PathBuf::from(next(&mut i))),
            "--input" => input = Some(PathBuf::from(next(&mut i))),
            "--output" => output = Some(PathBuf::from(next(&mut i))),
            "--transpose" => transpose = next(&mut i).parse().unwrap_or(0.0),
            "--index-rate" => index_rate = next(&mut i).parse().ok(),
            "--protect" => protect = next(&mut i).parse().ok(),
            "--rms-mix" => rms_mix_rate = next(&mut i).parse().ok(),
            "--noise-filter" => noise_filter = true,
            "--sample-rate" => {
                manifest.sample_rate = next(&mut i).parse().unwrap_or(40_000);
                manifest.hop_length = manifest.sample_rate as usize / 100;
            }
            "--hop" => manifest.hop_length = next(&mut i).parse().unwrap_or(400),
            "--backend" => {
                backend = match next(&mut i).as_str() {
                    "cpu" | "ort-cpu" => Backend::Cpu,
                    "directml" => Backend::DirectMl,
                    _ => Backend::Auto,
                }
            }
            other => eprintln!("ignored argument: {other}"),
        }
        i += 1;
    }

    let (Some(generator), Some(shared), Some(input), Some(output)) =
        (generator, shared, input, output)
    else {
        eprintln!(
            "usage: convert_wav --generator <model.onnx> --shared <base_dir> --input <in.wav> --output <out.wav> [--transpose 0] [--index-rate 0.75] [--protect 0.5] [--rms-mix 1.0] [--noise-filter] [--backend auto|directml|ort-cpu] [--sample-rate 40000] [--hop 400]"
        );
        std::process::exit(2);
    };

    // Read input WAV (mono; stereo is downmixed).
    let mut reader = hound::WavReader::open(&input).expect("failed to open input WAV");
    let spec = reader.spec();
    let input_rate = spec.sample_rate;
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
    let mono: Vec<f32> = if spec.channels > 1 {
        samples
            .chunks(spec.channels as usize)
            .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
            .collect()
    } else {
        samples
    };
    println!(
        "input: {} ({} Hz, {} channels, {:.2} s, {} mono samples)",
        input.display(),
        input_rate,
        spec.channels,
        mono.len() as f32 / input_rate as f32,
        mono.len()
    );

    // The engine runs at 48 kHz; resample the input if needed.
    let engine_rate = 48_000u32;
    let input_48k = if input_rate == engine_rate {
        mono.clone()
    } else {
        dsp::resample(&mono, input_rate, engine_rate)
    };

    let load_start = Instant::now();
    let mut pipeline = RvcPipeline::load(&generator, manifest.clone(), &shared, backend)
        .expect("failed to load the RVC pipeline");
    println!(
        "pipeline loaded in {:.2} s — generator backend: {}",
        load_start.elapsed().as_secs_f32(),
        pipeline.backend_name()
    );
    if let Some(rate) = index_rate {
        pipeline.set_index_rate(rate);
    }
    if let Some(protect) = protect {
        pipeline.set_protect(protect);
    }
    if let Some(rate) = rms_mix_rate {
        pipeline.set_rms_mix_rate(rate);
    }
    pipeline.set_noise_filter(noise_filter);
    match pipeline.index_vectors() {
        Some(vectors) => println!(
            "FAISS index: {vectors} vectors — index_rate {:.2}, protect {:.2} (0.50 = off)",
            pipeline.index_rate(),
            pipeline.protect()
        ),
        None => println!("FAISS index: none (the model folder has no .index)"),
    }
    println!(
        "noise control: rms_mix_rate {:.2}, high-pass/low-pass filter {}",
        pipeline.rms_mix_rate(),
        if pipeline.noise_filter() { "on" } else { "off" }
    );

    let start = Instant::now();
    let converted = pipeline
        .convert(&input_48k, engine_rate, transpose)
        .expect("RVC conversion failed");
    let elapsed = start.elapsed().as_secs_f32();

    let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
    let peak = |x: &[f32]| x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    println!(
        "converted in {:.2} s ({:.2}x real time) — {} samples at {} Hz",
        elapsed,
        elapsed / (mono.len() as f32 / input_rate as f32),
        converted.len(),
        engine_rate
    );
    println!(
        "input RMS {:.4} / output RMS {:.4} | output peak {:.3} | NaN/inf: {}",
        rms(&input_48k),
        rms(&converted),
        peak(&converted),
        converted.iter().filter(|v| !v.is_finite()).count()
    );

    let out_spec = hound::WavSpec {
        channels: 1,
        sample_rate: engine_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&output, out_spec).expect("failed to create WAV");
    for &sample in &converted {
        let clamped = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        writer.write_sample(clamped).unwrap();
    }
    writer.finalize().unwrap();
    println!("output saved to {}", output.display());
}
