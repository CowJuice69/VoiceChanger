//! Simulated real-time run of the RVC streaming stage without audio devices.
//!
//! Loads the real DirectML pipeline, spawns the real `NeuralStream` worker
//! (adaptive cushion included) and feeds/converts audio blocks at real pace
//! with a 10 ms "device callback" period, consuming output at the same pace.
//! Artificial conversion delays can be injected to exercise the adaptive
//! cushion (raise on underrun / inference rise, wait, lower again).
//!
//! Usage:
//!   cargo run -q -p vc-rvc --example sim_stream --release -- ^
//!       <pack_dir> <shared_dir> <input.wav> <chunk_ms> <seconds> ^
//!       [game] [at_seconds:delay_ms:frames ...]
//!
//! `game` expands to one +60 ms conversion every 12 s (the "game" scenario);
//! example: `... 100 180 game` or `... 100 65 20:80:1 35:60:2`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vc_neural::NeuralStream;
use vc_ort::Backend;
use vc_rvc::{RvcManifest, RvcPipeline, StreamProcessor, is_silent_window, stream_plan};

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

#[cfg(windows)]
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(uperiod: u32) -> u32;
    fn timeEndPeriod(uperiod: u32) -> u32;
}

/// Sleeps until `target` with a short spin at the end, so the 10 ms simulation
/// callbacks are not quantized to the 15.6 ms Windows timer tick.
fn wait_until(target: Instant) {
    loop {
        let now = Instant::now();
        if now >= target {
            break;
        }
        let remaining = target - now;
        if remaining > Duration::from_millis(2) {
            std::thread::sleep(remaining - Duration::from_millis(2));
        } else {
            std::hint::spin_loop();
        }
    }
}

struct DelaySpec {
    at_ms: u64,
    delay_ms: u64,
    frames: u32,
    applied: u32,
}

fn main() {
    // Audio engines normally run with a 1 ms system timer; request it here so
    // the device-less simulation does not suffer 15.6 ms sleep quantization.
    #[cfg(windows)]
    unsafe {
        timeBeginPeriod(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 5 {
        eprintln!(
            "usage: sim_stream <pack_dir> <shared_dir> <input.wav> <chunk_ms> <seconds> [at_s:delay_ms:frames ...]"
        );
        std::process::exit(2);
    }
    let pack = PathBuf::from(&args[0]);
    let shared = PathBuf::from(&args[1]);
    let input_path = PathBuf::from(&args[2]);
    let chunk_ms: u32 = args[3].parse().expect("chunk_ms");
    let seconds: f32 = args[4].parse().expect("seconds");
    let mut delays: Vec<DelaySpec> = Vec::new();
    for spec in &args[5..] {
        if spec == "game" {
            // Game scenario: one block every 12 s takes +60 ms longer.
            let mut at_s = 12u32;
            while (at_s as f32) < seconds {
                delays.push(DelaySpec {
                    at_ms: at_s as u64 * 1000,
                    delay_ms: 60,
                    frames: 1,
                    applied: 0,
                });
                at_s += 12;
            }
            continue;
        }
        let parts: Vec<&str> = spec.split(':').collect();
        if parts.len() < 2 {
            continue;
        }
        delays.push(DelaySpec {
            at_ms: (parts[0].parse::<f32>().unwrap_or(0.0) * 1000.0) as u64,
            delay_ms: parts[1].parse().unwrap_or(0),
            frames: parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1),
            applied: 0,
        });
    }

    let (mono, input_rate) = read_wav_mono(&input_path);
    let speech = vc_rvc::dsp::resample(&mono, input_rate, 48_000);
    let manifest = RvcManifest::load(&pack).expect("invalid manifest");
    let mut pipeline = RvcPipeline::load_from_pack(&pack, &shared, Backend::Auto)
        .expect("failed to load pipeline");
    let backend = pipeline.backend_name().to_string();
    let plan = stream_plan(chunk_ms, 48_000);
    let rate = 48_000u32;
    let options = vc_rvc::RvcStreamOptions::new(pack.clone(), shared.clone());
    pipeline.set_index_rate(options.index_rate);
    pipeline.set_protect(options.protect);
    pipeline.set_rms_mix_rate(options.rms_mix_rate);
    pipeline.set_noise_filter(options.noise_filter);

    // Same warm-up as spawn_rvc_stream.
    let warmup = vec![0.0_f32; plan.window_samples()];
    pipeline
        .convert(&warmup, rate, options.transpose_semitones)
        .expect("warm-up failed");
    println!(
        "chunk {chunk_ms} ms | window {:.0} ms (C {:.0} + L {:.0} + H {:.0}) | backend {backend} | simulating {seconds:.0} s",
        plan.window_samples() as f32 * 1000.0 / rate as f32,
        plan.chunk_samples as f32 * 1000.0 / rate as f32,
        plan.lookahead_samples as f32 * 1000.0 / rate as f32,
        plan.context_samples as f32 * 1000.0 / rate as f32,
    );

    let mut processor = StreamProcessor::new(plan);
    let epoch = Instant::now();
    let transposed = options.transpose_semitones;
    let mut recent_inference_ms: f32 = 0.0;
    let conv = move |frame: &mut [f32],
                     stats: &vc_neural::NeuralStats|
          -> Result<(), vc_neural::NeuralError> {
        let _ = stats;
        let call_start = Instant::now();
        processor
            .process(frame, |window| {
                let silent = is_silent_window(window);
                if silent && recent_inference_ms > 0.0 {
                    pipeline.reset_level_match();
                    let target = Duration::from_secs_f32(recent_inference_ms / 1000.0);
                    let spent = call_start.elapsed();
                    if target > spent {
                        std::thread::sleep(target - spent);
                    }
                    return Ok(vec![0.0_f32; window.len()]);
                }
                if silent {
                    let start = Instant::now();
                    let _ = pipeline.convert(window, rate, transposed)?;
                    recent_inference_ms = (start.elapsed().as_secs_f32() * 1000.0).max(0.25);
                    pipeline.reset_level_match();
                    return Ok(vec![0.0_f32; window.len()]);
                }
                // Artificial conversion delay for the adaptive-cushion test.
                for spec in delays.iter_mut() {
                    let now_ms = epoch.elapsed().as_millis() as u64;
                    if now_ms >= spec.at_ms && spec.applied < spec.frames {
                        std::thread::sleep(Duration::from_millis(spec.delay_ms));
                        spec.applied += 1;
                    }
                }
                let start = Instant::now();
                let out = pipeline.convert(window, rate, transposed)?;
                let ms = start.elapsed().as_secs_f32() * 1000.0;
                recent_inference_ms = if recent_inference_ms <= 0.0 {
                    ms
                } else {
                    recent_inference_ms * 0.85 + ms * 0.15
                };
                Ok(out)
            })
            .map_err(|err| vc_neural::NeuralError(err.to_string()))
    };

    let prefill = rate as usize * vc_rvc::PREFILL_CUSHION_MS as usize / 1000;
    let mut stream = NeuralStream::spawn_processor_with_prefill(
        manifest.name.clone(),
        backend.clone(),
        rate,
        plan.chunk_samples,
        prefill,
        conv,
    )
    .expect("failed to spawn stream");
    stream.set_extra_latency_ms(plan.lookahead_ms(rate));

    // Device callback period: 10 ms blocks at 48 kHz.
    let block_len = 480usize;
    let total_blocks = (seconds * 100.0) as usize;
    let mut speech_pos = 0usize;
    let mut last_report = 0usize;
    let mut last_cushion = f32::NAN;
    let mut min_cushion = f32::INFINITY;
    let mut max_cushion = 0.0_f32;
    let mut cushion_changes = 0usize;
    let mut prev_underrun = 0u64;
    let mut underrun_events = 0usize;
    let mut in_underrun = false;
    let start = Instant::now();
    for tick in 0..total_blocks {
        let target = start + Duration::from_millis(tick as u64 * 10);
        wait_until(target);
        let mut block: Vec<f32> = (0..block_len)
            .map(|_| {
                let s = speech[speech_pos % speech.len().max(1)];
                speech_pos += 1;
                s
            })
            .collect();
        stream.process_block(&mut block);

        // Count separate underrun events (consecutive callbacks with missing
        // samples belong to the same event).
        let total_underrun = stream.stats().underrun_samples();
        if total_underrun > prev_underrun {
            if !in_underrun {
                underrun_events += 1;
                in_underrun = true;
            }
        } else {
            in_underrun = false;
        }
        prev_underrun = total_underrun;

        let t = tick / 100;
        if tick % 50 == 0 {
            let cushion = stream.stats().cushion_ms();
            let latency = stream.latency_ms();
            if cushion != last_cushion {
                if !last_cushion.is_nan() {
                    println!(
                        "  [t={:>5.1} s] cushion -> {:.1} ms (latency {:.1} ms, inference avg {:.1} ms, underruns {})",
                        tick as f32 * 0.01,
                        cushion,
                        latency,
                        stream.stats().avg_inference_ms().unwrap_or(0.0),
                        stream.stats().underrun_samples()
                    );
                    cushion_changes += 1;
                }
                last_cushion = cushion;
            }
            min_cushion = min_cushion.min(cushion);
            max_cushion = max_cushion.max(cushion);
            // One line per simulated second.
            if tick % 100 == 0 && t > last_report {
                last_report = t;
                println!(
                    "t={:>3} s | cushion {:>5.1} ms | latency {:>6.1} ms | inference avg {:>5.1} ms | underruns {} | fallback {}",
                    t,
                    cushion,
                    latency,
                    stream.stats().avg_inference_ms().unwrap_or(0.0),
                    stream.stats().underrun_samples(),
                    stream.stats().is_fallback()
                );
            }
        }
    }
    let missing_ms = stream.stats().underrun_samples() as f32 * 1000.0 / rate as f32;
    println!(
        "summary: {:.0} s simulated | cushion {:.1}..{:.1} ms ({} changes) | latency {:.1} ms | underruns: {} events, {} samples ({:.1} ms) | fallback {} | frames {} | avg inference {:.1} ms",
        seconds,
        min_cushion,
        max_cushion,
        cushion_changes,
        stream.latency_ms(),
        underrun_events,
        stream.stats().underrun_samples(),
        missing_ms,
        stream.stats().is_fallback(),
        stream.stats().frames_processed(),
        stream.stats().avg_inference_ms().unwrap_or(0.0)
    );
    drop(stream);
    #[cfg(windows)]
    unsafe {
        timeEndPeriod(1);
    }
}
