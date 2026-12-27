//! Prints which inference backend is actually used for the demo model and
//! measures per-frame latency for each backend preference.
//!
//! Run with: `cargo run -q -p vc-neural --example probe_backend --release`

use std::time::Instant;

fn main() {
    let dir = std::env::temp_dir().join(format!("vc-neural-backend-probe-{}", std::process::id()));
    let demo = vc_neural::ensure_demo_model(&dir).expect("falha ao preparar o modelo demo");

    let mut input = vec![0.0_f32; 480];
    for (i, sample) in input.iter_mut().enumerate() {
        *sample = (i as f32 * 0.05).sin() * 0.3;
    }

    for preference in ["tract", "ort-cpu", "directml", "auto"] {
        match vc_neural::LoadedModel::load_with_backend(&demo, Some(preference)) {
            Ok(mut model) => {
                let mut frame = input.clone();
                model.infer(&mut frame).expect("primeira inferência falhou");
                let iterations = 200_u32;
                let start = Instant::now();
                for _ in 0..iterations {
                    frame.copy_from_slice(&input);
                    model.infer(&mut frame).expect("inferência falhou");
                }
                let ms_per_frame = start.elapsed().as_secs_f32() * 1000.0 / iterations as f32;
                println!(
                    "preferência {preference:<9} -> backend {:<20} {ms_per_frame:.3} ms/quadro ({iterations} iterações)",
                    model.backend_name()
                );
            }
            Err(err) => println!("preferência {preference:<9} -> ERRO: {err}"),
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}
