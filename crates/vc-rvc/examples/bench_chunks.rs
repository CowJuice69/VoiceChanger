//! Benchmarks the RVC pipeline per chunk for a given backend and chunk size.
//!
//! Usage:
//!   cargo run -q -p vc-rvc --example bench_chunks -- <pack_dir> <shared_dir> <cpu|directml> [chunk_ms] [iters]

use std::path::PathBuf;
use std::time::Instant;

use vc_ort::Backend;
use vc_rvc::{RvcManifest, RvcPipeline};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("uso: bench_chunks <pack_dir> <shared_dir> <cpu|directml> [chunk_ms] [iters]");
        std::process::exit(2);
    }
    let pack = PathBuf::from(&args[0]);
    let shared = PathBuf::from(&args[1]);
    let backend = match args[2].as_str() {
        "directml" | "dml" => Backend::DirectMl,
        _ => Backend::Cpu,
    };
    let chunk_ms: u32 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(500);
    let iterations: usize = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(4);

    let manifest = RvcManifest::load(&pack).expect("manifesto inválido");
    let load_start = Instant::now();
    let mut pipeline = RvcPipeline::load(
        &pack.join(&manifest.generator_file),
        manifest,
        &shared,
        backend,
    )
    .expect("falha ao carregar pipeline");
    println!(
        "chunk {} ms | carregado em {:.2} s — backend {}",
        chunk_ms,
        load_start.elapsed().as_secs_f32(),
        pipeline.backend_name()
    );

    let n = (48_000usize * chunk_ms as usize) / 1000;
    let chunk: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            0.15 * (2.0 * std::f32::consts::PI * 120.0 * t).sin()
                + 0.08 * (2.0 * std::f32::consts::PI * 240.0 * t).sin()
        })
        .collect();

    let mut steady = Vec::new();
    for i in 0..=iterations {
        let (out, t) = pipeline
            .convert_profiled(&chunk, 48_000, 0.0)
            .expect("falha na conversão");
        let rms = (out.iter().map(|v| v * v).sum::<f32>() / out.len().max(1) as f32).sqrt();
        if i == 0 {
            println!(
                "  aquecimento: total {:.0} ms (contentvec {:.0} | mel {:.0} | rmvpe {:.0} | prep {:.0} | gerador {:.0} | resamples {:.1})",
                t.total_ms,
                t.contentvec_ms,
                t.mel_ms,
                t.rmvpe_ms,
                t.pitch_prep_ms,
                t.generator_ms,
                t.resample_in_ms + t.resample_out_ms
            );
        } else {
            steady.push(t.total_ms);
            println!(
                "  bloco {i}: total {:.0} ms (contentvec {:.0} | mel {:.0} | rmvpe {:.0} | prep {:.0} | gerador {:.0} | resamples {:.1}) rms {:.4}",
                t.total_ms,
                t.contentvec_ms,
                t.mel_ms,
                t.rmvpe_ms,
                t.pitch_prep_ms,
                t.generator_ms,
                t.resample_in_ms + t.resample_out_ms,
                rms
            );
        }
    }
    let avg = steady.iter().sum::<f32>() / steady.len().max(1) as f32;
    println!(
        "média estável = {:.0} ms por bloco de {chunk_ms} ms (folga = {:.0} ms)",
        avg,
        chunk_ms as f32 - avg
    );
}
