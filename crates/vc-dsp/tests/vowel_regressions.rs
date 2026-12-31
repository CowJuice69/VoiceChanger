//! Regression tests for the formant-aware PSOLA shifter on synthetic vowels.
//!
//! Vowels are additive harmonic signals whose harmonic amplitudes follow a
//! cascade of three two-pole formant resonators (a -6 dB/oct source tilt).
//! Measurements are intentionally model-based and objective: cycle periods
//! from the low-passed fundamental, harmonic magnitudes by DFT, and a fit of
//! the known spectral envelope for the formant ratio.
//!
//! Levels are compared with the level the vowel model predicts: when the new
//! harmonics fall beside a narrow formant the vowel really is quieter, in a
//! human voice too, and that is not an engine error.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::TAU as TAU64;
use std::sync::OnceLock;

use vc_dsp::{DspChain, DspParams, F0Tracker, PitchShifter};

// ---------------------------------------------------------------------------
// Counting allocator (only used by the allocation test)
// ---------------------------------------------------------------------------

struct CountingAlloc;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > 0 {
            ALLOCATIONS.with(|c| c.set(c.get() + 1));
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAlloc = CountingAlloc;

fn allocations_during<R>(f: impl FnOnce() -> R) -> (R, usize) {
    // Make sure the thread-local counter is initialised before measuring.
    drop(std::hint::black_box(vec![0u8; 64]));
    ALLOCATIONS.with(|c| c.set(0));
    let result = f();
    let count = ALLOCATIONS.with(|c| c.get());
    (result, count)
}

// ---------------------------------------------------------------------------
// Synthetic vowels
// ---------------------------------------------------------------------------

const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];
const F0_VOICES: [f32; 3] = [88.0, 110.0, 175.0];
const TABLE: usize = 4096;

#[derive(Clone, Copy)]
struct Vowel {
    name: &'static str,
    formants: [f32; 3],
    bandwidths: [f32; 3],
}

const VOWELS: [Vowel; 3] = [
    Vowel {
        name: "a",
        formants: [730.0, 1090.0, 2440.0],
        bandwidths: [90.0, 110.0, 150.0],
    },
    Vowel {
        name: "i",
        formants: [270.0, 2290.0, 3010.0],
        bandwidths: [70.0, 110.0, 150.0],
    },
    Vowel {
        name: "u",
        formants: [300.0, 870.0, 2240.0],
        bandwidths: [70.0, 100.0, 150.0],
    },
];

fn sin_table() -> &'static [f64] {
    static TABLE_SIN: OnceLock<Vec<f64>> = OnceLock::new();
    TABLE_SIN.get_or_init(|| {
        (0..TABLE)
            .map(|i| (TAU64 * i as f64 / TABLE as f64).sin())
            .collect()
    })
}

/// Cascade resonator magnitude at one frequency.
fn reson_mag(freq: f64, vowel: &Vowel, sr: f64) -> f64 {
    let mut mag = 1.0;
    for k in 0..3 {
        let r = (-std::f64::consts::PI * f64::from(vowel.bandwidths[k]) / sr).exp();
        let theta = TAU64 * f64::from(vowel.formants[k]) / sr;
        let w = TAU64 * freq / sr;
        let c = 2.0 * r * theta.cos();
        let re = 1.0 - c * w.cos() + r * r * (2.0 * w).cos();
        let im = c * w.sin() - r * r * (2.0 * w).sin();
        mag /= (re * re + im * im).sqrt().max(1e-12);
    }
    mag
}

/// A vowel made of harmonic `1/h * |H(f)|` components (steady period).
fn synth_vowel(vowel: &Vowel, f0: f32, sr: f32, secs: f32, amp: f32) -> Vec<f32> {
    let table = sin_table();
    let mut cycle = vec![0.0f64; TABLE];
    let max_h = (6000.0 / f0).floor() as usize;
    for h in 1..=max_h {
        let freq = h as f64 * f64::from(f0);
        let mut mag = 1.0 / h as f64;
        for k in 0..3 {
            let r = (-std::f64::consts::PI * f64::from(vowel.bandwidths[k]) / f64::from(sr)).exp();
            let theta = TAU64 * f64::from(vowel.formants[k]) / f64::from(sr);
            let w = TAU64 * freq / f64::from(sr);
            let c = 2.0 * r * theta.cos();
            let re = 1.0 - c * w.cos() + r * r * (2.0 * w).cos();
            let im = c * w.sin() - r * r * (2.0 * w).sin();
            mag /= (re * re + im * im).sqrt().max(1e-12);
        }
        if mag < 1e-7 {
            continue;
        }
        for (i, slot) in cycle.iter_mut().enumerate() {
            *slot += mag * table[(h * i) % TABLE];
        }
    }
    let n = (sr * secs).round() as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f64;
    let step = f64::from(f0) / f64::from(sr) * TABLE as f64;
    for _ in 0..n {
        let i = phase.floor() as usize % TABLE;
        let frac = phase - phase.floor();
        let a = cycle[i];
        let b = cycle[(i + 1) % TABLE];
        out.push((a + (b - a) * frac) as f32);
        phase += step;
    }
    let r = rms(&out).max(1e-9);
    let gain = amp / r;
    for v in &mut out {
        *v *= gain;
    }
    out
}

// ---------------------------------------------------------------------------
// Measurements
// ---------------------------------------------------------------------------

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len().max(1) as f64).sqrt()
        as f32
}

fn level_db(out: &[f32], input: &[f32]) -> f32 {
    20.0 * (rms(out).max(1e-9) / rms(input).max(1e-9)).log10()
}

fn slice_secs(x: &[f32], sr: f32, from_s: f32, dur_s: f32) -> &[f32] {
    let a = ((sr * from_s).round() as usize).min(x.len());
    let b = ((sr * (from_s + dur_s)).round() as usize).min(x.len());
    &x[a..b]
}

/// Four cascaded RBJ low-pass biquads (Q = 0.707), enough to isolate f0.
fn lowpass(x: &[f32], sr: f32, cutoff: f32) -> Vec<f32> {
    let cutoff = cutoff.clamp(20.0, 0.45 * sr);
    let w0 = TAU64 * f64::from(cutoff) / f64::from(sr);
    let (cos, alpha) = (w0.cos(), w0.sin() * std::f64::consts::FRAC_1_SQRT_2);
    let b0 = (1.0 - cos) / 2.0;
    let b1 = 1.0 - cos;
    let b2 = b0;
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cos;
    let a2 = 1.0 - alpha;
    let mut y = vec![0.0f64; x.len()];
    for stage in 0..4 {
        let (mut z1, mut z2) = (0.0f64, 0.0f64);
        for i in 0..x.len() {
            let input = if stage == 0 { f64::from(x[i]) } else { y[i] };
            let out = (b0 / a0) * input + z1;
            z1 = (b1 / a0) * input - (a1 / a0) * out + z2;
            z2 = (b2 / a0) * input - (a2 / a0) * out;
            y[i] = out;
        }
    }
    y.into_iter().map(|v| v as f32).collect()
}

/// Cycle-period jitter (mean absolute period change / mean period) and the
/// mean f0, measured from parabolic-interpolated fundamental peaks.
fn cycle_jitter(x: &[f32], sr: f32, approx_f0: f32) -> (f32, f32) {
    let lp = lowpass(x, sr, approx_f0 * 1.2);
    let mut peaks = Vec::new();
    for i in 1..lp.len() - 1 {
        if lp[i] > 0.0 && lp[i] > lp[i - 1] && lp[i] >= lp[i + 1] {
            let denom = lp[i - 1] - 2.0 * lp[i] + lp[i + 1];
            let delta = if denom.abs() > 1e-12 {
                (0.5 * (lp[i - 1] - lp[i + 1]) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            peaks.push(i as f64 + f64::from(delta));
        }
    }
    let approx_period = f64::from(sr) / f64::from(approx_f0);
    peaks.retain(|p| *p > 2.0 * approx_period && *p < lp.len() as f64 - 2.0 * approx_period);
    let periods: Vec<f64> = peaks
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|p| (*p / approx_period - 1.0).abs() < 0.25)
        .collect();
    if periods.len() < 4 {
        return (f32::NAN, f32::NAN);
    }
    let mean = periods.iter().sum::<f64>() / periods.len() as f64;
    let jitter = periods.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>()
        / (periods.len() - 1) as f64
        / mean;
    (jitter as f32, (f64::from(sr) / mean) as f32)
}

/// Magnitude of the steady spectrum at multiples of `f0` (Hann-windowed DFT,
/// evaluated with a complex rotation recurrence so no FFT is needed).
fn harmonic_amps(
    x: &[f32],
    sr: f32,
    f0: f32,
    from_s: f32,
    dur_s: f32,
    max_freq: f32,
) -> Vec<(f32, f32)> {
    let start = ((sr * from_s).round() as usize).min(x.len());
    let n = ((sr * dur_s).round() as usize).min(x.len() - start);
    let window: Vec<f64> = (0..n)
        .map(|i| 0.5 - 0.5 * (TAU64 * i as f64 / (n - 1).max(1) as f64).cos())
        .collect();
    let sum_w = window.iter().sum::<f64>() / 2.0;
    let mut out = Vec::new();
    let mut m = 1usize;
    while (m as f32) * f0 <= max_freq {
        let omega = TAU64 * (m as f64) * f64::from(f0) / f64::from(sr);
        let (c, s) = (omega.cos(), omega.sin());
        let (mut zr, mut zi) = (1.0f64, 0.0f64);
        let (mut ar, mut ai) = (0.0f64, 0.0f64);
        for i in 0..n {
            let v = f64::from(x[start + i]) * window[i];
            ar += v * zr;
            ai += v * zi;
            let nr = zr * c + zi * s;
            let ni = zi * c - zr * s;
            zr = nr;
            zi = ni;
            if i & 255 == 255 {
                let norm = (zr * zr + zi * zi).sqrt();
                zr /= norm;
                zi /= norm;
            }
        }
        let amp = (ar * ar + ai * ai).sqrt() / sum_w;
        out.push(((m as f32) * f0, amp as f32));
        m += 1;
    }
    out
}

/// Log envelope of the synthetic vowel sampled at `freq` when formants are at
/// `freq / warp` (constant scale ignored: the fit demeans the residuals).
fn env_log(freq: f64, vowel: &Vowel, sr: f64, warp: f64) -> f64 {
    let f = (freq / warp).max(1.0);
    -f.ln() + reson_mag(f, vowel, sr).ln()
}

/// Fits the spectral-envelope warp to the measured harmonic magnitudes and
/// returns (warp, rms log residual).
fn fit_warp(amps: &[(f32, f32)], vowel: &Vowel, sr: f32) -> (f32, f32) {
    let max = amps.iter().map(|(_, a)| *a).fold(0.0f32, f32::max);
    let kept: Vec<(f64, f64)> = amps
        .iter()
        .filter(|(_, a)| *a > max * 0.01)
        .map(|(f, a)| (f64::from(*f), f64::from(*a).ln()))
        .collect();
    if kept.len() < 3 {
        return (f32::NAN, f32::NAN);
    }
    let score = |w: f64| -> (f64, f64) {
        let preds: Vec<f64> = kept
            .iter()
            .map(|(f, _)| env_log(*f, vowel, f64::from(sr), w))
            .collect();
        let mean_diff = kept
            .iter()
            .zip(&preds)
            .map(|((_, lm), p)| lm - p)
            .sum::<f64>()
            / kept.len() as f64;
        let sse = kept
            .iter()
            .zip(&preds)
            .map(|((_, lm), p)| {
                let d = lm - p - mean_diff;
                d * d
            })
            .sum::<f64>();
        (sse, w)
    };
    let lo = 0.35f64.ln();
    let hi = 2.3f64.ln();
    let mut best = (f64::INFINITY, 1.0);
    for i in 0..240 {
        let w = (lo + (hi - lo) * i as f64 / 239.0).exp();
        let (sse, _) = score(w);
        if sse < best.0 {
            best = (sse, w);
        }
    }
    let step = (hi - lo) / 239.0;
    let center = best.1.ln();
    for i in -120..=120 {
        let w = (center + step * i as f64 / 120.0).clamp(lo, hi).exp();
        let (sse, _) = score(w);
        if sse < best.0 {
            best = (sse, w);
        }
    }
    let rms = (best.0 / kept.len() as f64).sqrt();
    (best.1 as f32, rms as f32)
}

fn formant_ratio_error(y: &[f32], vowel: &Vowel, sr: f32, f0: f32, want: f32) -> (f32, f32) {
    let seg = slice_secs(y, sr, 0.45, 0.65);
    let amps = harmonic_amps(seg, sr, f0, 0.0, 0.5, 5000.0);
    let (fit, _) = fit_warp(&amps, vowel, sr);
    (fit, fit / want - 1.0)
}

fn process_shifter(input: &[f32], sr: f32, ratio: f32, formant_semitones: f32) -> Vec<f32> {
    let mut shifter = PitchShifter::new(sr, 20.0);
    let warp = 2.0f32.powf(formant_semitones / 12.0);
    input
        .iter()
        .map(|&x| shifter.process_shaped(x, ratio, warp))
        .collect()
}

fn run_chain(input: &[f32], sr: f32, params: &DspParams) -> Vec<f32> {
    let mut out = input.to_vec();
    let mut chain = DspChain::new(sr, 20.0);
    let block = (sr / 100.0).round() as usize;
    for chunk in out.chunks_mut(block) {
        chain.process_block(chunk, params);
    }
    out
}

/// Level change the model predicts when the harmonics move by `ratio` and the
/// envelope by `warp`. A two-period Hann grain only knows the envelope at the
/// input harmonics; in between it reads their window-weighted sum.
fn expected_level_db(vowel: &Vowel, f0: f32, ratio: f32, warp: f32, sr: f32) -> f32 {
    let f0 = f64::from(f0);
    let count = (6000.0 / f0) as usize;
    let input: Vec<f64> = (0..=count + 1)
        .map(|h| match h {
            0 => 0.0,
            h if h > count => 0.0,
            h => env_log(h as f64 * f0, vowel, f64::from(sr), 1.0).exp(),
        })
        .collect();
    let hann = |u: f64| -> f64 {
        if u < 1e-6 {
            1.0
        } else if (u - 0.5).abs() < 1e-6 {
            0.5
        } else {
            (TAU64 * u).sin() / (TAU64 * u * (1.0 - 4.0 * u * u))
        }
    };
    let scale = f64::from(ratio / warp);
    let output: f64 = (1..)
        .map(|h| f64::from(h) * scale)
        .take_while(|position| *position < count as f64 + 1.0)
        .map(|position| {
            let k = position.floor();
            let u = position - k;
            let k = k as usize;
            (input[k] * hann(u) + input[k + 1] * hann(1.0 - u)).powi(2)
        })
        .sum();
    let input: f64 = input.iter().map(|a| a * a).sum();
    (10.0 * (output * scale / input).log10()) as f32
}

/// Largest sample-to-sample step.
fn max_step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

fn check_level(failures: &mut Vec<String>, label: &str, level_db: f32) {
    if !level_db.is_finite() || level_db.abs() > 3.0 {
        failures.push(format!(
            "{label}: level off by {level_db:+.2} dB (want within 3 dB)"
        ));
    }
}

fn check_jitter(failures: &mut Vec<String>, label: &str, jitter: f32) {
    if !jitter.is_finite() || jitter > 0.01 {
        failures.push(format!(
            "{label}: jitter {:.2}% (want < 1%)",
            jitter * 100.0
        ));
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn tracker_covers_70_to_440_hz_on_synthetic_vowels() {
    let mut failures = Vec::new();
    for rate in RATES {
        for vowel in VOWELS {
            for f0 in [70.0f32, 88.0, 110.0, 175.0, 440.0] {
                let x = synth_vowel(&vowel, f0, rate, 0.6, 0.15);
                let mut tracker = F0Tracker::new(rate);
                for &v in &x {
                    tracker.process(v);
                }
                let tracked = tracker.median_f0_hz();
                let ok = tracked.is_some_and(|hz| ((hz / f0) - 1.0).abs() <= 0.03);
                if !ok {
                    failures.push(format!(
                        "{rate:.0} Hz /{}/ f0 {f0}: tracked {:?}",
                        vowel.name, tracked
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "F0Tracker range 70..440 Hz failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn formant_ratio_at_unity_pitch_is_within_5_percent() {
    let sr = 48_000.0;
    let mut failures = Vec::new();
    for vowel in VOWELS {
        for f0 in F0_VOICES {
            let x = synth_vowel(&vowel, f0, sr, 1.6, 0.15);
            for st in [2.8f32, 5.0, -2.8, -5.0] {
                let want = 2.0f32.powf(st / 12.0);
                let y = process_shifter(&x, sr, 1.0, st);
                let label = format!("/{}/ f0 {f0} formant {st:+}", vowel.name);
                let steady_x = slice_secs(&x, sr, 0.4, 0.9);
                let steady_y = slice_secs(&y, sr, 0.4, 0.9);
                let level =
                    level_db(steady_y, steady_x) - expected_level_db(&vowel, f0, 1.0, want, sr);
                check_level(&mut failures, &label, level);
                let (jitter, f0_out) = cycle_jitter(steady_y, sr, f0);
                check_jitter(&mut failures, &label, jitter);
                if !f0_out.is_finite() || ((f0_out / f0) - 1.0).abs() > 0.02 {
                    failures.push(format!("{label}: pitch changed to {f0_out:.1} Hz"));
                }
                if !y.iter().all(|v| v.is_finite()) {
                    failures.push(format!("{label}: non-finite sample"));
                }
                let (fit, err) = formant_ratio_error(&y, &vowel, sr, f0, want);
                if !err.is_finite() || err.abs() > 0.05 {
                    failures.push(format!(
                        "{label}: formant ratio {fit:.3} vs {want:.3} ({:+.1}%)",
                        err * 100.0
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "formant ratio / level / jitter failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn formant_plus_minus_12_at_unity_pitch_meets_targets() {
    let sr = 48_000.0;
    let mut failures = Vec::new();
    for vowel in VOWELS {
        for f0 in F0_VOICES {
            let x = synth_vowel(&vowel, f0, sr, 1.6, 0.15);
            for st in [12.0f32, -12.0] {
                let want = 2.0f32.powf(st / 12.0);
                let y = process_shifter(&x, sr, 1.0, st);
                let label = format!("/{}/ f0 {f0} formant {st:+}", vowel.name);
                let steady_x = slice_secs(&x, sr, 0.4, 0.9);
                let steady_y = slice_secs(&y, sr, 0.4, 0.9);
                let level =
                    level_db(steady_y, steady_x) - expected_level_db(&vowel, f0, 1.0, want, sr);
                check_level(&mut failures, &label, level);
                if !y.iter().all(|v| v.is_finite()) {
                    failures.push(format!("{label}: non-finite sample"));
                }
                let (jitter, f0_out) = cycle_jitter(steady_y, sr, f0);
                check_jitter(&mut failures, &label, jitter);
                if !f0_out.is_finite() || ((f0_out / f0) - 1.0).abs() > 0.02 {
                    failures.push(format!("{label}: pitch changed to {f0_out:.1} Hz"));
                }
                let amps = harmonic_amps(slice_secs(&y, sr, 0.45, 0.65), sr, f0, 0.0, 0.5, 5000.0);
                let (fit, _) = fit_warp(&amps, &vowel, sr);
                let err = fit / want - 1.0;
                if !err.is_finite() || err.abs() > 0.05 {
                    failures.push(format!(
                        "{label}: formant ratio {fit:.3} vs {want:.3} ({:+.1}%, measured f0 {f0_out:.2})",
                        err * 100.0
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "formant +/-12 at unity pitch failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn target_f0_200_and_310_reach_target_with_stable_pitch_level_and_formants() {
    let mut failures = Vec::new();
    for rate in RATES {
        for (target, formant_st) in [(200.0f32, 2.8f32), (310.0, 5.0)] {
            let want_warp = 2.0f32.powf(formant_st / 12.0);
            let params = DspParams {
                target_f0: Some(target),
                formant_semitones: formant_st,
                gate_threshold_db: -80.0,
                ..DspParams::default()
            };
            for vowel in VOWELS {
                for f0 in F0_VOICES {
                    let secs = 1.7;
                    let x = synth_vowel(&vowel, f0, rate, secs, 0.15);
                    let y = run_chain(&x, rate, &params);
                    let label = format!(
                        "{rate:.0} Hz /{}/ f0 {f0} -> {target:.0} Hz (+{formant_st} st)",
                        vowel.name
                    );
                    if !y.iter().all(|v| v.is_finite()) {
                        failures.push(format!("{label}: non-finite sample"));
                        continue;
                    }
                    let steady_x = slice_secs(&x, rate, 0.65, 0.9);
                    let steady_y = slice_secs(&y, rate, 0.65, 0.9);
                    let level = level_db(steady_y, steady_x)
                        - expected_level_db(&vowel, f0, target / f0, want_warp, rate);
                    check_level(&mut failures, &label, level);
                    let (jitter, f0_out) = cycle_jitter(steady_y, rate, target);
                    if !f0_out.is_finite() || ((f0_out / target) - 1.0).abs() > 0.03 {
                        failures.push(format!(
                            "{label}: pitch {f0_out:.1} Hz (want {target:.0} Hz)"
                        ));
                    }
                    check_jitter(&mut failures, &label, jitter);
                    let amps = harmonic_amps(
                        slice_secs(&y, rate, 0.7, 0.6),
                        rate,
                        target,
                        0.0,
                        0.45,
                        5000.0,
                    );
                    let (fit, _) = fit_warp(&amps, &vowel, rate);
                    let err = fit / want_warp - 1.0;
                    if !err.is_finite() || err.abs() > 0.05 {
                        failures.push(format!(
                            "{label}: formant ratio {fit:.3} vs {want_warp:.3} ({:+.1}%)",
                            err * 100.0
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "target-f0 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn extreme_ratios_and_formant_range_keep_level_without_cut_grains() {
    let sr = 48_000.0;
    let mut failures = Vec::new();
    let vowel = VOWELS[0]; // /a/
    for f0 in [70.0f32, 88.0, 110.0, 175.0, 440.0] {
        let x = synth_vowel(&vowel, f0, sr, 1.2, 0.15);
        for ratio in [4.0f32, 0.58] {
            for formant_st in [-12.0f32, 0.0, 12.0] {
                let label = format!("/a/ f0 {f0} ratio {ratio} formant {formant_st:+}");
                let y = process_shifter(&x, sr, ratio, formant_st);
                if !y.iter().all(|v| v.is_finite()) {
                    failures.push(format!("{label}: non-finite sample"));
                    continue;
                }
                let steady_x = slice_secs(&x, sr, 0.4, 0.7);
                let steady_y = slice_secs(&y, sr, 0.4, 0.7);
                let warp = 2.0f32.powf(formant_st / 12.0);
                let expected = expected_level_db(&vowel, f0, ratio, warp, sr);
                // Every harmonic above the formants: nothing left to measure.
                if expected > -15.0 {
                    check_level(
                        &mut failures,
                        &label,
                        level_db(steady_y, steady_x) - expected,
                    );
                }
                // Low pitch with short pulses may be silent between pulses,
                // but a grain must fade out, not be cut (that buzzes).
                let step = max_step(steady_y) / rms(steady_y).max(1e-9);
                let natural = max_step(steady_x) / rms(steady_x) * warp.max(1.0);
                if step > natural * 2.5 {
                    failures.push(format!(
                        "{label}: sample step {step:.2} x rms (input {natural:.2})"
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "extreme ratio/formant failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn all_rates_shift_pitch_and_formants_with_level() {
    let mut failures = Vec::new();
    let ratio = 1.5f32;
    for rate in RATES {
        for vowel in VOWELS {
            let f0 = 110.0f32;
            let st = 5.0f32;
            let want = 2.0f32.powf(st / 12.0);
            let x = synth_vowel(&vowel, f0, rate, 1.6, 0.15);
            let y = process_shifter(&x, rate, ratio, st);
            let label = format!(
                "{rate:.0} Hz /{}/ f0 {f0} ratio {ratio} formant +{st}",
                vowel.name
            );
            if !y.iter().all(|v| v.is_finite()) {
                failures.push(format!("{label}: non-finite sample"));
                continue;
            }
            let steady_x = slice_secs(&x, rate, 0.4, 0.9);
            let steady_y = slice_secs(&y, rate, 0.4, 0.9);
            let level =
                level_db(steady_y, steady_x) - expected_level_db(&vowel, f0, ratio, want, rate);
            check_level(&mut failures, &label, level);
            let want_f0 = f0 * ratio;
            let (jitter, f0_out) = cycle_jitter(steady_y, rate, want_f0);
            if !f0_out.is_finite() || ((f0_out / want_f0) - 1.0).abs() > 0.02 {
                failures.push(format!(
                    "{label}: pitch {f0_out:.1} Hz (want {want_f0:.1} Hz)"
                ));
            }
            check_jitter(&mut failures, &label, jitter);
            let amps = harmonic_amps(
                slice_secs(&y, rate, 0.45, 0.65),
                rate,
                want_f0,
                0.0,
                0.5,
                5000.0,
            );
            let (fit, _) = fit_warp(&amps, &vowel, rate);
            let err = fit / want - 1.0;
            if !err.is_finite() || err.abs() > 0.05 {
                failures.push(format!(
                    "{label}: formant ratio {fit:.3} vs {want:.3} ({:+.1}%)",
                    err * 100.0
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "sample-rate failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn sudden_ratio_formant_and_target_changes_are_finite_without_large_clicks() {
    let sr = 48_000.0;
    let x = synth_vowel(&VOWELS[0], 110.0, sr, 3.0, 0.15);
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));

    // Manual ratio/formant changes every 0.35 s.
    let settings = [
        (1.0f32, 1.0f32),
        (2.0, 1.0),
        (2.0, 1.5),
        (0.7, 1.0),
        (4.0, 2.0),
        (0.58, 2.0),
        (1.0, 1.0),
        (2.0, 1.0),
    ];
    let segment = (0.35 * sr) as usize;
    let mut shifter = PitchShifter::new(sr, 20.0);
    let mut y = Vec::with_capacity(x.len());
    for (i, &sample) in x.iter().enumerate() {
        let k = (i / segment).min(settings.len() - 1);
        let (ratio, warp) = settings[k];
        y.push(shifter.process_shaped(sample, ratio, warp));
    }
    assert!(
        y.iter().all(|v| v.is_finite()),
        "manual changes: non-finite"
    );
    for k in 1..settings.len() {
        let at = k * segment;
        let step = max_step(&y[at - 4..at + 1200]);
        assert!(
            step < 0.25,
            "manual change {k} ({:?} -> {:?}): sample jump {step:.3}",
            settings[k - 1],
            settings[k]
        );
    }

    // Target-preset changes through the full chain in 10 ms blocks.
    let woman = DspParams {
        target_f0: Some(200.0),
        formant_semitones: 2.8,
        gate_threshold_db: -80.0,
        ..DspParams::default()
    };
    let baby = DspParams {
        target_f0: Some(310.0),
        formant_semitones: 5.0,
        ..woman
    };
    let natural = DspParams {
        target_f0: None,
        formant_semitones: 0.0,
        ..woman
    };
    let presets = [&woman, &baby, &natural, &woman, &baby, &natural];
    let block = 480usize;
    let switch_blocks = (0.45 * sr / block as f32).round() as usize;
    let total_blocks = switch_blocks * presets.len();
    let mut out = x[..(total_blocks * block).min(x.len())].to_vec();
    let mut chain = DspChain::new(sr, 20.0);
    for (i, chunk) in out.chunks_mut(block).enumerate() {
        let p = presets[(i / switch_blocks).min(presets.len() - 1)];
        chain.process_block(chunk, p);
    }
    assert!(
        out.iter().all(|v| v.is_finite()),
        "target changes: non-finite"
    );
    for k in 1..presets.len() {
        let at = k * switch_blocks * block;
        let step = max_step(&out[at - 4..at + 1200]);
        assert!(
            step < 0.25,
            "target change {k} at sample {at}: sample jump {step:.3} (input peak {peak:.2})"
        );
    }
}

#[test]
fn process_shaped_does_not_allocate_in_the_audio_path() {
    let sr = 48_000.0;
    let input = synth_vowel(&VOWELS[0], 110.0, sr, 1.0, 0.15);
    let mut shifter = PitchShifter::new(sr, 20.0);
    // Warm up filters/tracker state before counting.
    for &x in input.iter().take(4800) {
        let _ = std::hint::black_box(shifter.process_shaped(x, 1.5, 1.2));
    }
    let (sum, count) = allocations_during(|| {
        let mut sum = 0.0f32;
        for &x in &input {
            sum += shifter.process_shaped(x, 2.0, 1.5);
        }
        std::hint::black_box(sum)
    });
    assert!(sum.is_finite());
    assert_eq!(count, 0, "process_shaped allocated {count} times");
}
