//! Offline render of the effects chain, for measurements and listening tests.
//!
//! `cargo run --release -p vc-dsp --example render_wav -- in.wav out.wav \
//!    pitch=0 formant=2.5 target=200 low=0 mid=0 high=0 drive=0 robot=0 reverb=0 gain=0 gate=-50`
//!
//! Reads mono or stereo 16-bit PCM and writes mono 16-bit PCM at the same
//! rate, in 10 ms blocks. No audio device is used. Prints the time per block.

use std::time::Instant;
use vc_dsp::{DspChain, DspParams, soft_limit};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, settings @ ..] = args.as_slice() else {
        eprintln!("usage: render_wav in.wav out.wav [name=value ...]");
        std::process::exit(2);
    };
    let mut p = DspParams::default();
    for setting in settings {
        let (name, value) = setting.split_once('=').expect("name=value");
        let value: f32 = value.parse().expect("number");
        match name {
            "pitch" => p.pitch_semitones = value,
            "formant" => p.formant_semitones = value,
            "target" => p.target_f0 = (value > 0.0).then_some(value),
            "low" => p.eq_low_db = value,
            "mid" => p.eq_mid_db = value,
            "high" => p.eq_high_db = value,
            "drive" => p.drive_db = value,
            "robot" => p.robot_mix = value,
            "reverb" => p.reverb_mix = value,
            "gain" => p.gain_db = value,
            "gate" => p.gate_threshold_db = value,
            "attack" => p.gate_attack_ms = value,
            "release" => p.gate_release_ms = value,
            _ => panic!("unknown setting {name}"),
        }
    }
    let (rate, mut samples) = read_wav(&std::fs::read(input).expect("read input"));
    let block = (rate / 100) as usize;
    let mut chain = DspChain::new(rate as f32, vc_dsp::DEFAULT_PITCH_WINDOW_MS);
    let mut times = Vec::with_capacity(samples.len() / block + 1);
    for chunk in samples.chunks_mut(block) {
        let start = Instant::now();
        chain.process_block(chunk, &p);
        times.push(start.elapsed().as_secs_f64() * 1e6);
        for sample in chunk {
            *sample = soft_limit(*sample);
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "10 ms block: median {:.0} us, p99 {:.0} us, worst {:.0} us",
        times[times.len() / 2],
        times[times.len() * 99 / 100],
        times[times.len() - 1]
    );
    std::fs::write(output, write_wav(rate, &samples)).expect("write output");
}

fn read_wav(bytes: &[u8]) -> (u32, Vec<f32>) {
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    assert!(
        &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
        "not a WAV"
    );
    let (mut pos, mut channels, mut rate) = (12, 1_usize, 48_000);
    while pos + 8 <= bytes.len() {
        let size = u32_at(pos + 4) as usize;
        let body = pos + 8;
        match &bytes[pos..pos + 4] {
            b"fmt " => {
                channels = u16_at(body + 2) as usize;
                rate = u32_at(body + 4);
                assert_eq!(u16_at(body + 14), 16, "16-bit PCM only");
            }
            b"data" => {
                let end = (body + size).min(bytes.len());
                let samples = bytes[body..end]
                    .chunks_exact(2 * channels)
                    .map(|frame| {
                        frame
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| f32::from(i16::from_le_bytes(*b)) / 32_768.0)
                            .sum::<f32>()
                            / channels as f32
                    })
                    .collect();
                return (rate, samples);
            }
            _ => {}
        }
        pos = body + size + (size & 1);
    }
    panic!("no data chunk");
}

fn write_wav(rate: u32, samples: &[f32]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16_u32.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(2_u16.to_le_bytes());
    out.extend(16_u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for sample in samples {
        out.extend(((sample.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
    }
    out
}
