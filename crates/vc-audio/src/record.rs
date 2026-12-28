//! WAV recording of the processed voice output.
//!
//! The audio callback never touches the disk: it pushes mono `f32` samples
//! into a lock-free ring buffer (via [`crate::SharedAudio::push_record_block`])
//! and a background writer thread drains it into a 16-bit PCM mono WAV file.
//! Stopping the recording flushes the remaining samples and patches the RIFF
//! header so the file is complete and playable in any editor.

use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ringbuf::traits::{Consumer, Split};
use ringbuf::{HeapCons, HeapRb};

use crate::SharedAudio;

/// Bytes of the canonical PCM WAV header.
const WAV_HEADER_BYTES: u32 = 44;
const RECORD_CHANNELS: u16 = 1;
const RECORD_BITS_PER_SAMPLE: u16 = 16;
const RECORD_BLOCK_ALIGN: u16 = RECORD_CHANNELS * RECORD_BITS_PER_SAMPLE / 8;
/// How long the writer thread sleeps when the ring buffer is empty.
const WRITER_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Summary of a finished WAV recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedFile {
    /// Full path of the written `.wav` file.
    pub path: PathBuf,
    /// Number of mono samples written.
    pub samples: u64,
    /// Duration in milliseconds.
    pub duration_ms: u64,
    /// File size in bytes (header + PCM data).
    pub size_bytes: u64,
}

impl RecordedFile {
    /// Duration in seconds.
    pub fn duration_secs(&self) -> f32 {
        self.duration_ms as f32 / 1000.0
    }
}

/// An active recording session. Dropping it stops the recording and finalizes
/// the file (use [`Recording::stop`] to learn the result and any error).
pub struct Recording {
    shared: Arc<SharedAudio>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<RecordedFile, String>>>,
    path: PathBuf,
}

impl Recording {
    /// Starts recording the processed voice blocks pushed through `shared` at
    /// `sample_rate` (mono) into `path`.
    pub fn start(
        shared: &Arc<SharedAudio>,
        sample_rate: u32,
        path: PathBuf,
    ) -> Result<Self, String> {
        if sample_rate == 0 {
            return Err("invalid recording sample rate".to_string());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
        }
        let file = File::create(&path)
            .map_err(|err| format!("could not create {}: {err}", path.display()))?;
        // Two seconds of mono audio in the lock-free ring.
        let capacity = (sample_rate as usize)
            .saturating_mul(2)
            .max(4096);
        let ring = HeapRb::<f32>::new(capacity);
        let (producer, consumer) = ring.split();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut slot = shared
                .record_producer
                .lock()
                .map_err(|_| "recording state lock poisoned".to_string())?;
            *slot = Some(producer);
        }
        shared.record_overruns.store(0, Ordering::Relaxed);
        shared.recording.store(true, Ordering::Release);

        let stop_thread = stop.clone();
        let thread_path = path.clone();
        let handle = std::thread::Builder::new()
            .name("vc-record".to_string())
            .spawn(move || record_loop(file, consumer, stop_thread, sample_rate, thread_path));
        match handle {
            Ok(handle) => Ok(Self {
                shared: shared.clone(),
                stop,
                handle: Some(handle),
                path,
            }),
            Err(err) => {
                shared.recording.store(false, Ordering::Release);
                if let Ok(mut slot) = shared.record_producer.lock() {
                    slot.take();
                }
                let _ = fs::remove_file(&path);
                Err(format!("could not start the recording thread: {err}"))
            }
        }
    }

    /// Path of the WAV file being written.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stops the recording, flushes the remaining samples and finalizes the
    /// WAV header. Returns the final file summary.
    pub fn stop(mut self) -> Result<RecordedFile, String> {
        self.finish()
    }

    fn finish(&mut self) -> Result<RecordedFile, String> {
        self.shared.recording.store(false, Ordering::Release);
        // Dropping the producer closes the ring for the writer thread.
        if let Ok(mut slot) = self.shared.record_producer.lock() {
            slot.take();
        }
        self.stop.store(true, Ordering::Release);
        let Some(handle) = self.handle.take() else {
            return Err("recording already finished".to_string());
        };
        match handle.join() {
            Ok(result) => result,
            Err(_) => Err("the recording thread panicked".to_string()),
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if self.handle.is_some() {
            let _ = self.finish();
        }
    }
}

fn record_loop(
    file: File,
    mut consumer: HeapCons<f32>,
    stop: Arc<AtomicBool>,
    sample_rate: u32,
    path: PathBuf,
) -> Result<RecordedFile, String> {
    let mut writer = BufWriter::new(file);
    // Placeholder header; patched with the real sizes when the recording ends.
    writer
        .write_all(&wav_header(sample_rate, 0))
        .map_err(|err| format!("could not write {}: {err}", path.display()))?;
    let mut block = vec![0.0f32; 4096];
    let mut bytes: Vec<u8> = Vec::with_capacity(4096 * 2);
    let mut samples: u64 = 0;
    loop {
        let popped = consumer.pop_slice(&mut block);
        if popped > 0 {
            bytes.clear();
            for &sample in &block[..popped] {
                let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            writer
                .write_all(&bytes)
                .map_err(|err| format!("could not write {}: {err}", path.display()))?;
            samples += popped as u64;
            continue;
        }
        if stop.load(Ordering::Acquire) {
            // One last pop: the producer was dropped before `stop` was set, so
            // an empty ring means every queued sample has been written.
            if consumer.pop_slice(&mut block) == 0 {
                break;
            }
            continue;
        }
        std::thread::sleep(WRITER_POLL_INTERVAL);
    }
    writer
        .flush()
        .map_err(|err| format!("could not write {}: {err}", path.display()))?;
    let data_bytes = samples
        .checked_mul(2)
        .filter(|bytes| *bytes <= u32::MAX as u64)
        .ok_or_else(|| "recording is too long for a 16-bit WAV file".to_string())? as u32;
    let mut file = writer
        .into_inner()
        .map_err(|err| format!("could not write {}: {err}", path.display()))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|err| format!("could not finalize {}: {err}", path.display()))?;
    file.write_all(&wav_header(sample_rate, data_bytes))
        .map_err(|err| format!("could not finalize {}: {err}", path.display()))?;
    file.flush()
        .map_err(|err| format!("could not finalize {}: {err}", path.display()))?;
    let size_bytes = file
        .metadata()
        .map(|meta| meta.len())
        .unwrap_or(u64::from(WAV_HEADER_BYTES) + u64::from(data_bytes));
    let duration_ms = samples.saturating_mul(1000) / u64::from(sample_rate.max(1));
    Ok(RecordedFile {
        path,
        samples,
        duration_ms,
        size_bytes,
    })
}

/// Builds a canonical 44-byte mono 16-bit PCM WAV header.
fn wav_header(sample_rate: u32, data_bytes: u32) -> [u8; WAV_HEADER_BYTES as usize] {
    let byte_rate = sample_rate * u32::from(RECORD_BLOCK_ALIGN);
    let mut header = [0u8; WAV_HEADER_BYTES as usize];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    header[22..24].copy_from_slice(&RECORD_CHANNELS.to_le_bytes());
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..34].copy_from_slice(&RECORD_BLOCK_ALIGN.to_le_bytes());
    header[34..36].copy_from_slice(&RECORD_BITS_PER_SAMPLE.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    header
}

/// Returns a fresh recording path under `dir` named
/// `recording-YYYYMMDD-HHMMSS.wav` (UTC), adding `-2`, `-3`, ... when a file
/// with the same name already exists.
pub fn unique_recording_path(dir: &Path) -> PathBuf {
    let base = format!("recording-{}", utc_timestamp(SystemTime::now()));
    let mut candidate = dir.join(format!("{base}.wav"));
    let mut suffix = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{base}-{suffix}.wav"));
        suffix += 1;
    }
    candidate
}

/// UTC timestamp formatted as `YYYYMMDD-HHMMSS`.
fn utc_timestamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Converts days since 1970-01-01 into a proleptic Gregorian `(year, month, day)`
/// (Howard Hinnant's civil-from-days algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vc-audio-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn wav_header_has_canonical_fields() {
        let header = wav_header(48_000, 96_000);
        assert_eq!(&header[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(header[4..8].try_into().unwrap()), 36 + 96_000);
        assert_eq!(&header[8..12], b"WAVE");
        assert_eq!(&header[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(header[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(header[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(header[22..24].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(header[24..28].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_le_bytes(header[28..32].try_into().unwrap()), 96_000);
        assert_eq!(u16::from_le_bytes(header[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(header[34..36].try_into().unwrap()), 16);
        assert_eq!(&header[36..40], b"data");
        assert_eq!(u32::from_le_bytes(header[40..44].try_into().unwrap()), 96_000);
    }

    #[test]
    fn recording_captures_pushed_samples() {
        let dir = temp_dir("record");
        let path = dir.join("take.wav");
        let shared = Arc::new(SharedAudio::default());
        let recording = Recording::start(&shared, 8_000, path.clone()).unwrap();
        assert!(shared.recording.load(Ordering::Acquire));
        let input = [0.0f32, 0.5, -0.5, 1.0, -1.0, 0.25];
        shared.push_record_block(&input[..3]);
        shared.push_record_block(&input[3..]);
        let done = recording.stop().unwrap();
        assert_eq!(done.path, path);
        assert_eq!(done.samples, input.len() as u64);
        assert_eq!(done.duration_ms, 0);
        assert_eq!(done.size_bytes, 44 + (input.len() as u64) * 2);
        assert!(!shared.recording.load(Ordering::Acquire));

        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 44 + input.len() * 2);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 36 + input.len() as u32 * 2);
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 8_000);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), input.len() as u32 * 2);
        let pcm: Vec<i16> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect();
        assert_eq!(pcm, vec![0, 16_384, -16_384, 32_767, -32_767, 8_192]);
        // Pushing after the recording stopped is ignored.
        shared.push_record_block(&[0.9, 0.9]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recording_rejects_zero_sample_rate_and_supports_long_sessions() {
        let dir = temp_dir("record-long");
        let shared = Arc::new(SharedAudio::default());
        let err = Recording::start(&shared, 0, dir.join("bad.wav")).err().unwrap();
        assert!(err.contains("sample rate"), "{err}");

        // 1 second at 1 kHz is reported as 1000 ms.
        let path = dir.join("one-second.wav");
        let recording = Recording::start(&shared, 1_000, path.clone()).unwrap();
        let block = vec![0.1f32; 1_000];
        shared.push_record_block(&block);
        let done = recording.stop().unwrap();
        assert_eq!(done.samples, 1_000);
        assert_eq!(done.duration_ms, 1_000);
        assert_eq!(done.duration_secs(), 1.0);
        assert_eq!(fs::metadata(&path).unwrap().len(), 44 + 2_000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamps_and_unique_paths() {
        assert_eq!(utc_timestamp(UNIX_EPOCH), "19700101-000000");
        // 2026-01-01 00:00:00 UTC.
        assert_eq!(
            utc_timestamp(UNIX_EPOCH + Duration::from_secs(1_767_225_600)),
            "20260101-000000"
        );
        // 2024-02-29 23:59:59 UTC (leap day).
        assert_eq!(
            utc_timestamp(UNIX_EPOCH + Duration::from_secs(1_709_251_199)),
            "20240229-235959"
        );
        let dir = temp_dir("names");
        let first = unique_recording_path(&dir);
        assert_eq!(first.parent(), Some(dir.as_path()));
        let name = first.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("recording-") && name.ends_with(".wav"));
        // While the file does not exist yet, the name is stable.
        assert_eq!(unique_recording_path(&dir), first);
        fs::write(&first, b"x").unwrap();
        let second = unique_recording_path(&dir);
        assert_ne!(second, first);
        assert!(second.file_name().unwrap().to_string_lossy().ends_with("-2.wav"));
        let _ = fs::remove_dir_all(&dir);
    }
}
