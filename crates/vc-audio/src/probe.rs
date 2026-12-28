//! Quick microphone level test ("Test microphone" button).
//!
//! Captures the chosen capture device (same selection rules as the engine: the
//! system default microphone, never the VB-CABLE playback/capture loop) for a
//! short time and reports peak and RMS levels without playing anything back,
//! so the user can confirm the microphone is connected, unmuted and picking
//! up voice.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};

/// Result of a microphone level test.
#[derive(Clone, Debug, PartialEq)]
pub struct MicProbe {
    /// Capture device used.
    pub device_name: String,
    /// Sample rate of the capture stream.
    pub sample_rate: u32,
    /// Channel count of the capture stream.
    pub channels: u16,
    /// Highest absolute sample level observed, in dBFS (-120 when silent).
    pub peak_db: f32,
    /// RMS level of the captured mono signal, in dBFS (-120 when silent).
    pub rms_db: f32,
    /// Capture duration actually measured, in milliseconds.
    pub elapsed_ms: u64,
}

/// Running level statistics (pure, testable).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Levels {
    peak: f32,
    sum_sq: f64,
    count: u64,
}

impl Levels {
    pub(crate) fn push(&mut self, samples: impl IntoIterator<Item = f32>) {
        for sample in samples {
            let magnitude = sample.abs();
            if magnitude > self.peak {
                self.peak = magnitude;
            }
            self.sum_sq += f64::from(sample) * f64::from(sample);
            self.count += 1;
        }
    }

    pub(crate) fn peak_db(&self) -> f32 {
        linear_to_db(self.peak)
    }

    pub(crate) fn rms_db(&self) -> f32 {
        if self.count == 0 {
            return -120.0;
        }
        let rms = (self.sum_sq / self.count as f64).sqrt() as f32;
        linear_to_db(rms)
    }
}

/// Linear amplitude to dBFS, floored at -120 dB.
pub(crate) fn linear_to_db(linear: f32) -> f32 {
    if linear <= 1e-6 {
        -120.0
    } else {
        (20.0 * linear.log10()).max(-120.0)
    }
}

/// Captures the default microphone for `duration` and returns its levels.
///
/// Blocking: call it from a background thread. Never plays audio back.
pub fn test_microphone(duration: Duration) -> Result<MicProbe, String> {
    let host = cpal::default_host();
    let device = crate::pick_input_device(&host).map_err(|err| err.to_string())?;
    let device_name = device.to_string();
    let supported = device
        .default_input_config()
        .map_err(|err| format!("failed to query the input configuration: {err}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let levels = Arc::new(Mutex::new(Levels::default()));
    let error_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let stream = match format {
        SampleFormat::F32 => open_probe::<f32>(&device, &config, levels.clone(), error_slot.clone()),
        SampleFormat::I16 => open_probe::<i16>(&device, &config, levels.clone(), error_slot.clone()),
        SampleFormat::U16 => open_probe::<u16>(&device, &config, levels.clone(), error_slot.clone()),
        other => Err(format!("unsupported input sample format: {other:?}")),
    }?;
    stream
        .play()
        .map_err(|err| format!("failed to start capture: {err}"))?;
    let started = Instant::now();
    std::thread::sleep(duration);
    drop(stream);
    if let Some(err) = error_slot.lock().ok().and_then(|mut slot| slot.take()) {
        return Err(err);
    }
    let snapshot = *levels
        .lock()
        .map_err(|_| "microphone level lock poisoned".to_string())?;
    Ok(MicProbe {
        device_name,
        sample_rate: config.sample_rate,
        channels: config.channels,
        peak_db: snapshot.peak_db(),
        rms_db: snapshot.rms_db(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn open_probe<TIn>(
    device: &cpal::Device,
    config: &StreamConfig,
    levels: Arc<Mutex<Levels>>,
    error_slot: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream, String>
where
    TIn: SizedSample + Sample + Send + 'static,
    f32: FromSample<TIn>,
{
    let channels = config.channels as usize;
    device
        .build_input_stream::<TIn, _, _>(
            *config,
            move |data: &[TIn], _info: &cpal::InputCallbackInfo| {
                let Ok(mut stats) = levels.try_lock() else {
                    return;
                };
                stats.push(data.chunks_exact(channels).map(|frame| {
                    let mut sum = 0.0_f32;
                    for raw in frame {
                        sum += f32::from_sample(*raw);
                    }
                    sum / channels as f32
                }));
            },
            move |err: cpal::Error| {
                // Buffer glitches are transient; only report real failures.
                if err.kind() == cpal::ErrorKind::Xrun {
                    return;
                }
                if let Ok(mut slot) = error_slot.try_lock()
                    && slot.is_none()
                {
                    *slot = Some(format!("microphone capture error: {err}"));
                }
            },
            None,
        )
        .map_err(|err| format!("failed to open the input stream: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_report_peak_and_rms_in_dbfs() {
        let empty = Levels::default();
        assert_eq!(empty.peak_db(), -120.0);
        assert_eq!(empty.rms_db(), -120.0);

        let mut levels = Levels::default();
        levels.push([0.0, 0.0, 0.0, 0.0]);
        assert_eq!(levels.peak_db(), -120.0);
        assert_eq!(levels.rms_db(), -120.0);

        // Constant 0.5: peak and RMS are both 20*log10(0.5) ~= -6.02 dBFS.
        let mut flat = Levels::default();
        flat.push([0.5; 8]);
        assert!((flat.peak_db() - (-6.0206)).abs() < 0.01, "{}", flat.peak_db());
        assert!((flat.rms_db() - (-6.0206)).abs() < 0.01, "{}", flat.rms_db());

        // Half full-scale samples at 0.5 and half silence: peak -6 dB, RMS -9 dB.
        let mut pulsed = Levels::default();
        pulsed.push([0.5, 0.5, -0.5, -0.5, 0.0, 0.0, 0.0, 0.0]);
        assert!((pulsed.peak_db() - (-6.0206)).abs() < 0.01);
        assert!((pulsed.rms_db() - (-9.0309)).abs() < 0.01, "{}", pulsed.rms_db());
    }

    #[test]
    fn linear_to_db_clamps_silence_and_handles_full_scale() {
        assert_eq!(linear_to_db(0.0), -120.0);
        assert_eq!(linear_to_db(1e-7), -120.0);
        assert!((linear_to_db(1.0)).abs() < 0.001);
        assert!((linear_to_db(0.1) - (-20.0)).abs() < 0.001);
        assert_eq!(linear_to_db(2.0), 20.0 * 2.0_f32.log10());
    }
}
