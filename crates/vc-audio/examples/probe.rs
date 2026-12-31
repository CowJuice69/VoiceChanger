//! Silent latency probe: opens the default mic and output, runs the full DSP
//! chain (optionally through the demo neural model or the real RVC pipeline)
//! with monitoring disabled and prints the measured latency breakdown, xrun
//! counters and neural worker stats.
//!
//! Run with:
//!   cargo run -p vc-audio --example probe --release
//!   cargo run -p vc-audio --example probe --release -- --neural
//!   cargo run -p vc-audio --example probe --release -- --rvc <pack_dir> <shared_dir> [transpose_st] [chunk_ms]
//!
//! For RVC the DSP parameters are kept neutral (no pitch/formant shift) so the
//! reported total reflects the RVC latency path itself.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use vc_audio::{AudioEngine, EngineOptions, RvcEngineOptions, SharedAudio};
use vc_dsp::{DspParams, estimate_dsp_latency_ms};

fn peak_dbfs(peak: f32) -> f32 {
    20.0 * peak.max(1e-6).log10()
}

fn median(values: &mut [f32]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(values[values.len() / 2])
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let use_neural = args.iter().any(|arg| arg == "--neural");
    // `--rvc <model_dir> <shared_dir> [transpose_semitones] [chunk_ms]
    // [index_rate] [rms_mix_rate] [noise_filter] [protect]` runs the real RVC
    // streaming pipeline through the audio engine.
    let rvc = args
        .iter()
        .position(|arg| arg == "--rvc")
        .map(|pos| RvcEngineOptions {
            model_dir: args.get(pos + 1).cloned().unwrap_or_default().into(),
            shared_dir: args.get(pos + 2).cloned().unwrap_or_default().into(),
            transpose_semitones: args
                .get(pos + 3)
                .and_then(|value| value.parse().ok())
                .unwrap_or(0.0),
            chunk_ms: args
                .get(pos + 4)
                .and_then(|value| value.parse().ok())
                .unwrap_or(vc_rvc::DEFAULT_CHUNK_MS),
            index_rate: args
                .get(pos + 5)
                .and_then(|value| value.parse().ok())
                .unwrap_or(vc_rvc::DEFAULT_INDEX_RATE),
            rms_mix_rate: args
                .get(pos + 6)
                .and_then(|value| value.parse().ok())
                .unwrap_or(1.0),
            noise_filter: args
                .get(pos + 7)
                .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "on")),
            protect: args
                .get(pos + 8)
                .and_then(|value| value.parse().ok())
                .unwrap_or(vc_rvc::DEFAULT_PROTECT),
            // The probe measures the explicit transpose only, without the
            // automatic pitch shift.
            auto_pitch: false,
        });

    let models_root = std::env::temp_dir().join(format!("vc-probe-models-{}", std::process::id()));
    let neural_model = if use_neural {
        match vc_neural::ensure_demo_model(&models_root) {
            Ok(dir) => Some(dir),
            Err(err) => {
                eprintln!("error preparing the demo neural model: {err}");
                std::process::exit(1);
            }
        }
    } else {
        None
    };

    let shared = Arc::new(SharedAudio::default());
    shared.monitor.store(false, Ordering::Relaxed);

    // For the fixed-frame demo we exercise several DSP stages at once
    // (varispeed pitch + formant warper + EQ + drive + reverb). For RVC the DSP
    // stays neutral so the total reflects the real-time voice path.
    let params = if rvc.is_some() {
        DspParams::default()
    } else {
        DspParams {
            pitch_semitones: 4.0,
            formant_semitones: 2.0,
            eq_low_db: -3.0,
            eq_mid_db: 3.0,
            eq_high_db: 2.0,
            drive_db: 6.0,
            reverb_mix: 0.15,
            ..Default::default()
        }
    };
    shared.params.store(&params);

    let engine = match AudioEngine::start_with(
        shared.clone(),
        EngineOptions {
            output_device: None,
            neural_model,
            rvc,
        },
    ) {
        Ok(engine) => engine,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    };

    let info = &engine.info;
    println!(
        "Input   : {} ({} Hz, {} ch, {})",
        info.input_name, info.input_rate, info.input_channels, info.input_format
    );
    println!(
        "Output  : {} ({} Hz, {} ch, {})",
        info.output_name, info.output_rate, info.output_channels, info.output_format
    );
    let dsp_ms = estimate_dsp_latency_ms(info.input_rate as f32, &params);
    println!("Estimated DSP (current parameters): {dsp_ms:.2} ms");

    let neural_ms = match (&info.neural_name, engine.neural_stats()) {
        (Some(name), Some(stats)) if !stats.is_fallback() => {
            let ms = stats
                .latency_ms()
                .unwrap_or_else(|| info.neural_latency_ms.unwrap_or(0.0));
            let backend = info.neural_backend.as_deref().unwrap_or("neural");
            println!("Neural  : {name} [{backend}] (block/cushion: {ms:.2} ms)");
            ms
        }
        _ => 0.0,
    };
    if let Some(warning) = &info.neural_warning {
        println!("Neural warning: {warning}");
    }

    println!(
        "Visible output devices: {}",
        vc_audio::output_device_names().join(" | ")
    );
    println!(
        "Visible input devices: {}",
        vc_audio::input_device_names().join(" | ")
    );
    println!("Measuring for 3 s (monitor OFF — no sound)...");

    let mut callbacks = Vec::new();
    let mut totals = Vec::new();
    for step in 1..=6 {
        std::thread::sleep(Duration::from_millis(500));
        let cb = shared.latency_ms();
        let in_dev = shared.input_device_latency_ms();
        let out_dev = shared.output_device_latency_ms();
        let stats = engine.neural_stats().filter(|stats| !stats.is_fallback());
        let live_neural_ms = stats
            .and_then(|stats| stats.latency_ms())
            .unwrap_or(neural_ms);
        let inference_ms = stats
            .and_then(|stats| stats.avg_inference_ms())
            .unwrap_or(0.0);
        if let Some(cb_ms) = cb {
            callbacks.push(cb_ms);
            let total = cb_ms
                + dsp_ms
                + live_neural_ms
                + inference_ms
                + in_dev.unwrap_or(0.0)
                + out_dev.unwrap_or(0.0);
            totals.push(total);
        }
        println!(
            "t={:.1}s  callbacks={}  in_dev={}  out_dev={}  inference={:.1} ms  total≈{}  xruns={}  blocks={}",
            step as f32 * 0.5,
            cb.map(|ms| format!("{ms:.2} ms"))
                .unwrap_or_else(|| "—".into()),
            in_dev
                .map(|ms| format!("{ms:.2} ms"))
                .unwrap_or_else(|| "—".into()),
            out_dev
                .map(|ms| format!("{ms:.2} ms"))
                .unwrap_or_else(|| "—".into()),
            inference_ms,
            totals
                .last()
                .map(|ms| format!("{ms:.0} ms"))
                .unwrap_or_else(|| "—".into()),
            shared.xruns(),
            shared.processed_blocks(),
        );
    }

    if let Some(stats) = engine.neural_stats() {
        println!(
            "Neural stats: frames={} avg_inference={} fallback={} underruns={} error={:?}",
            stats.frames_processed(),
            stats
                .avg_inference_ms()
                .map(|ms| format!("{ms:.3} ms"))
                .unwrap_or_else(|| "—".into()),
            stats.fallback_reason().unwrap_or("none"),
            stats.underrun_samples(),
            stats.error(),
        );
    }

    if let Some(median) = median(&mut callbacks) {
        println!("Median callback latency: {median:.2} ms");
    } else {
        println!("No latency measurement (the input stream produced no blocks).");
    }
    if let Some(median) = median(&mut totals) {
        println!(
            "Estimated total latency (callbacks + DSP + neural block/cushion + inference + device buffers): {median:.0} ms"
        );
    }
    println!("Input peak: {:.1} dBFS", peak_dbfs(shared.input_peak()));
    drop(engine);

    if use_neural {
        let _ = std::fs::remove_dir_all(&models_root);
    }
}
