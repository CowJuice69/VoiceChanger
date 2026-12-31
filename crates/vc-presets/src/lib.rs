//! Preset schema and on-disk persistence for VoiceChanger.
//!
//! Presets are plain JSON on purpose: easy to inspect, diff, share and evolve.
//! The schema is forward-compatible: unknown fields are ignored and missing
//! fields fall back to [`Preset::default`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vc_dsp::DspParams;

/// Directory name used under the user's configuration folder.
pub const APP_DIR_NAME: &str = "VoiceChanger";
const PRESETS_FILE: &str = "presets.json";
const SETTINGS_FILE: &str = "settings.json";
/// Version of the built-in preset list, stored as [`AppSettings::presets_schema`]
/// once the matching migration ran:
/// - `1` = Baby and Woman were offered (fixed semitones);
/// - `2` = Woman and Baby use a target speaking f0 instead of fixed
///   semitones (beta.10 values);
/// - `3` = redesigned presets (initial schema-3 builds);
/// - `4` = presets retuned for the formant-aware PSOLA engine.
///
/// Each migration replaces a built-in only while every value still exactly
/// matches an untouched copy of an earlier built-in; user edits are kept.
pub const PRESETS_SCHEMA: u32 = 4;

/// A named voice effect configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub pitch_semitones: f32,
    /// Final formant position in semitones (independent from pitch).
    pub formant_semitones: f32,
    pub gate_threshold_db: f32,
    pub gate_attack_ms: f32,
    pub gate_release_ms: f32,
    pub eq_low_db: f32,
    pub eq_mid_db: f32,
    pub eq_high_db: f32,
    pub drive_db: f32,
    pub robot_mix: f32,
    pub reverb_mix: f32,
    pub gain_db: f32,
    /// Optional target speaking f0 in Hz (60..=600): the pitch shift adapts
    /// to the speaker's tracked median f0 instead of using a fixed number of
    /// semitones (`pitch_semitones` then acts as a manual offset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_f0: Option<f32>,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: "Natural".to_string(),
            pitch_semitones: 0.0,
            formant_semitones: 0.0,
            gate_threshold_db: -50.0,
            gate_attack_ms: 5.0,
            gate_release_ms: 80.0,
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            drive_db: 0.0,
            robot_mix: 0.0,
            reverb_mix: 0.0,
            gain_db: 0.0,
            target_f0: None,
        }
    }
}

impl Preset {
    /// Builds a preset from raw [`DspParams`].
    pub fn from_dsp(name: impl Into<String>, p: &DspParams) -> Self {
        let p = p.clamped();
        Self {
            name: name.into(),
            pitch_semitones: p.pitch_semitones,
            formant_semitones: p.formant_semitones,
            gate_threshold_db: p.gate_threshold_db,
            gate_attack_ms: p.gate_attack_ms,
            gate_release_ms: p.gate_release_ms,
            eq_low_db: p.eq_low_db,
            eq_mid_db: p.eq_mid_db,
            eq_high_db: p.eq_high_db,
            drive_db: p.drive_db,
            robot_mix: p.robot_mix,
            reverb_mix: p.reverb_mix,
            gain_db: p.gain_db,
            target_f0: p.target_f0,
        }
    }

    /// Parameters for the DSP chain.
    pub fn to_dsp(&self) -> DspParams {
        DspParams {
            pitch_semitones: self.pitch_semitones,
            formant_semitones: self.formant_semitones,
            gate_threshold_db: self.gate_threshold_db,
            gate_attack_ms: self.gate_attack_ms,
            gate_release_ms: self.gate_release_ms,
            eq_low_db: self.eq_low_db,
            eq_mid_db: self.eq_mid_db,
            eq_high_db: self.eq_high_db,
            drive_db: self.drive_db,
            robot_mix: self.robot_mix,
            reverb_mix: self.reverb_mix,
            gain_db: self.gain_db,
            target_f0: self.target_f0,
        }
        .clamped()
    }

    /// Returns a copy with values clamped to safe ranges and a non-empty name.
    pub fn sanitized(&self) -> Self {
        let mut out = Self::from_dsp(self.name.trim(), &self.to_dsp());
        if out.name.is_empty() {
            out.name = "Unnamed".to_string();
        }
        out
    }

    /// Serializes the preset as pretty JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.sanitized())
    }

    /// Parses and sanitizes a preset from JSON.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let preset: Preset = serde_json::from_str(json.trim_start_matches('\u{feff}'))?;
        Ok(preset.sanitized())
    }

    /// Built-in presets used when no `presets.json` exists yet.
    pub fn builtin() -> Vec<Preset> {
        vec![
            Preset::default(),
            Preset {
                name: "High".to_string(),
                pitch_semitones: 4.0,
                formant_semitones: 3.0,
                gain_db: 0.5,
                ..Preset::default()
            },
            Preset {
                name: "Deep".to_string(),
                pitch_semitones: -4.0,
                formant_semitones: -3.0,
                gain_db: 1.0,
                ..Preset::default()
            },
            Preset {
                name: "Chipmunk".to_string(),
                pitch_semitones: 7.0,
                formant_semitones: 7.0,
                gate_threshold_db: -45.0,
                gain_db: 0.5,
                ..Preset::default()
            },
            Preset {
                name: "Monster".to_string(),
                pitch_semitones: -7.0,
                formant_semitones: -7.0,
                gate_threshold_db: -45.0,
                reverb_mix: 0.15,
                gain_db: 0.5,
                ..Preset::default()
            },
            Preset {
                name: "Radio".to_string(),
                gate_threshold_db: -45.0,
                gate_attack_ms: 2.0,
                gate_release_ms: 40.0,
                eq_low_db: -9.0,
                eq_mid_db: 2.5,
                eq_high_db: 3.0,
                drive_db: 6.0,
                gain_db: -4.0,
                ..Preset::default()
            },
            Preset {
                name: "Robot".to_string(),
                gate_threshold_db: -45.0,
                eq_mid_db: 2.0,
                drive_db: 4.0,
                robot_mix: 0.85,
                gain_db: -4.0,
                ..Preset::default()
            },
            Preset {
                name: "Cave".to_string(),
                pitch_semitones: -2.0,
                formant_semitones: -1.0,
                gate_threshold_db: -45.0,
                reverb_mix: 0.45,
                gain_db: 0.5,
                ..Preset::default()
            },
            Preset {
                name: "Megaphone".to_string(),
                gate_threshold_db: -45.0,
                gate_attack_ms: 1.0,
                gate_release_ms: 35.0,
                eq_low_db: -10.0,
                eq_mid_db: 5.0,
                eq_high_db: 2.0,
                drive_db: 10.0,
                gain_db: -7.0,
                ..Preset::default()
            },
            // Newer built-ins are appended after the original nine so the
            // Ctrl+Alt+1..8 hotkey slots keep pointing at the same presets.
            // Baby and Woman (schema 2) use a target speaking f0: a fixed
            // number of semitones cannot suit every speaker (from 110 Hz,
            // +9 st only reaches ~185 Hz, not a child-like pitch). The shift
            // adapts to the speaker's median f0; the formant position is set
            // independently. An adult voice never becomes a real child's or
            // woman's voice; these are starting points tuned by measurement.
            Preset {
                name: "Baby".to_string(),
                pitch_semitones: 0.0,
                formant_semitones: 5.0,
                gate_threshold_db: -45.0,
                gain_db: 1.0,
                target_f0: Some(310.0),
                ..Preset::default()
            },
            Preset {
                name: "Woman".to_string(),
                pitch_semitones: 0.0,
                formant_semitones: 2.8,
                gate_threshold_db: -50.0,
                gain_db: 1.0,
                target_f0: Some(200.0),
                ..Preset::default()
            },
        ]
    }

    /// Built-in presets as they were in schema 2 (beta.10), used only by the
    /// schema-4 migration to recognise untouched copies.
    fn builtin_v2() -> Vec<Preset> {
        vec![
            Preset::default(),
            Preset {
                name: "High".to_string(),
                pitch_semitones: 4.0,
                formant_semitones: 3.0,
                ..Preset::default()
            },
            Preset {
                name: "Deep".to_string(),
                pitch_semitones: -4.0,
                formant_semitones: -3.0,
                ..Preset::default()
            },
            Preset {
                name: "Chipmunk".to_string(),
                pitch_semitones: 7.0,
                formant_semitones: 7.0,
                gate_threshold_db: -45.0,
                ..Preset::default()
            },
            Preset {
                name: "Monster".to_string(),
                pitch_semitones: -7.0,
                formant_semitones: -7.0,
                gate_threshold_db: -45.0,
                reverb_mix: 0.15,
                ..Preset::default()
            },
            Preset {
                name: "Radio".to_string(),
                gate_threshold_db: -30.0,
                gate_attack_ms: 2.0,
                gate_release_ms: 40.0,
                eq_low_db: -12.0,
                eq_mid_db: 3.0,
                eq_high_db: 6.0,
                drive_db: 12.0,
                gain_db: 1.0,
                ..Preset::default()
            },
            Preset {
                name: "Robot".to_string(),
                gate_threshold_db: -40.0,
                eq_mid_db: 3.0,
                drive_db: 6.0,
                robot_mix: 0.85,
                ..Preset::default()
            },
            Preset {
                name: "Cave".to_string(),
                pitch_semitones: -2.0,
                formant_semitones: -1.0,
                gate_threshold_db: -45.0,
                reverb_mix: 0.45,
                ..Preset::default()
            },
            Preset {
                name: "Megaphone".to_string(),
                gate_threshold_db: -30.0,
                gate_attack_ms: 1.0,
                gate_release_ms: 35.0,
                eq_low_db: -12.0,
                eq_mid_db: 6.0,
                eq_high_db: 4.0,
                drive_db: 20.0,
                gain_db: -2.0,
                ..Preset::default()
            },
            Preset {
                name: "Baby".to_string(),
                formant_semitones: 7.0,
                gate_threshold_db: -45.0,
                target_f0: Some(400.0),
                ..Preset::default()
            },
            Preset {
                name: "Woman".to_string(),
                formant_semitones: 2.75,
                gate_threshold_db: -50.0,
                eq_low_db: -1.0,
                eq_mid_db: 0.5,
                eq_high_db: 0.5,
                target_f0: Some(205.0),
                ..Preset::default()
            },
        ]
    }

    /// Built-in presets of the initial schema-3 test builds (the first
    /// redesign, before the presets were retuned for the formant-aware
    /// PSOLA engine). Used only to recognise untouched copies during the
    /// schema-4 migration.
    fn builtin_v3() -> Vec<Preset> {
        vec![
            Preset::default(),
            Preset {
                name: "High".to_string(),
                pitch_semitones: 4.0,
                formant_semitones: 3.0,
                gain_db: -1.7,
                ..Preset::default()
            },
            Preset {
                name: "Deep".to_string(),
                pitch_semitones: -4.0,
                formant_semitones: -3.0,
                gain_db: 1.4,
                ..Preset::default()
            },
            Preset {
                name: "Chipmunk".to_string(),
                pitch_semitones: 7.0,
                formant_semitones: 7.0,
                gate_threshold_db: -45.0,
                gain_db: -3.4,
                ..Preset::default()
            },
            Preset {
                name: "Monster".to_string(),
                pitch_semitones: -7.0,
                formant_semitones: -7.0,
                gate_threshold_db: -45.0,
                reverb_mix: 0.15,
                gain_db: 2.3,
                ..Preset::default()
            },
            Preset {
                name: "Radio".to_string(),
                gate_threshold_db: -45.0,
                gate_attack_ms: 2.0,
                gate_release_ms: 40.0,
                eq_low_db: -9.0,
                eq_mid_db: 2.5,
                eq_high_db: 3.0,
                drive_db: 6.0,
                gain_db: -4.0,
                ..Preset::default()
            },
            Preset {
                name: "Robot".to_string(),
                gate_threshold_db: -45.0,
                eq_mid_db: 2.0,
                drive_db: 4.0,
                robot_mix: 0.85,
                gain_db: -4.0,
                ..Preset::default()
            },
            Preset {
                name: "Cave".to_string(),
                pitch_semitones: -2.0,
                formant_semitones: -1.0,
                gate_threshold_db: -45.0,
                reverb_mix: 0.45,
                gain_db: 0.5,
                ..Preset::default()
            },
            Preset {
                name: "Megaphone".to_string(),
                gate_threshold_db: -45.0,
                gate_attack_ms: 1.0,
                gate_release_ms: 35.0,
                eq_low_db: -10.0,
                eq_mid_db: 5.0,
                eq_high_db: 2.0,
                drive_db: 10.0,
                gain_db: -7.0,
                ..Preset::default()
            },
            Preset {
                name: "Baby".to_string(),
                pitch_semitones: 0.0,
                formant_semitones: 5.5,
                gate_threshold_db: -45.0,
                gain_db: -2.6,
                target_f0: Some(300.0),
                ..Preset::default()
            },
            Preset {
                name: "Woman".to_string(),
                pitch_semitones: 0.0,
                formant_semitones: 2.5,
                gate_threshold_db: -50.0,
                eq_low_db: -1.0,
                eq_mid_db: 0.5,
                eq_high_db: 0.5,
                gain_db: -1.5,
                target_f0: Some(200.0),
                ..Preset::default()
            },
        ]
    }
}

/// Baby as it was built before schema 2 (fixed +9 st pitch and formants).
/// Only used to recognise untouched copies during the migration.
fn legacy_baby() -> Preset {
    Preset {
        name: "Baby".to_string(),
        pitch_semitones: 9.0,
        formant_semitones: 9.0,
        gate_threshold_db: -45.0,
        eq_low_db: -2.0,
        eq_mid_db: 1.0,
        eq_high_db: 2.5,
        ..Preset::default()
    }
}

/// Woman as it was built before schema 2 (fixed +6 st pitch, +5 st formants).
fn legacy_woman() -> Preset {
    Preset {
        name: "Woman".to_string(),
        pitch_semitones: 6.0,
        formant_semitones: 5.0,
        gate_threshold_db: -50.0,
        eq_low_db: -2.0,
        eq_mid_db: 1.5,
        eq_high_db: 2.0,
        ..Preset::default()
    }
}

/// Schema-2 migration for `presets.json`: replaces Baby and Woman only when
/// they still hold the exact old built-in values (all parameters, including
/// the name in English or Portuguese), so any user edit is preserved. The
/// stored display name (e.g. `Bebê`, `Mulher`) is kept. Returns `true` when
/// the list changed.
pub fn migrate_target_f0_builtins(list: &mut [Preset]) -> bool {
    let builtins = Preset::builtin();
    let mut changed = false;
    for preset in list.iter_mut() {
        let canonical = builtin_canonical(&preset.name);
        let new_preset = match canonical {
            Some("Baby") => builtins.iter().find(|p| p.name == "Baby"),
            Some("Woman") => builtins.iter().find(|p| p.name == "Woman"),
            _ => None,
        };
        let Some(new_preset) = new_preset else {
            continue;
        };
        let legacy = match canonical {
            Some("Baby") => legacy_baby(),
            Some("Woman") => legacy_woman(),
            _ => continue,
        };
        let mut expected = legacy;
        expected.name = preset.name.clone();
        if preset.sanitized() == expected.sanitized() {
            let keep_name = preset.name.clone();
            *preset = new_preset.clone();
            preset.name = keep_name;
            changed = true;
        }
    }
    changed
}

/// Schema-4 migration: replaces every built-in preset that still holds the
/// exact values of an earlier built-in generation (the beta.10 schema-2 values
/// or the initial schema-3 values) with the current preset, preserving the
/// stored display name (English or Portuguese). Any user edit prevents the
/// replacement; deleted presets stay deleted. Returns `true` when changed.
pub fn migrate_retuned_builtins(list: &mut [Preset]) -> bool {
    let current = Preset::builtin();
    let previous = [Preset::builtin_v3(), Preset::builtin_v2()];
    let mut changed = false;
    for preset in list.iter_mut() {
        let Some(canonical) = builtin_canonical(&preset.name) else {
            continue;
        };
        let Some(new) = current.iter().find(|p| p.name == canonical) else {
            continue;
        };
        let untouched = previous.iter().any(|old_builtins| {
            old_builtins
                .iter()
                .find(|p| p.name == canonical)
                .is_some_and(|old| {
                    let mut expected = old.clone();
                    expected.name = preset.name.clone();
                    preset.sanitized() == expected.sanitized()
                })
        });
        if !untouched {
            continue;
        }
        let keep_name = preset.name.clone();
        let mut replacement = new.clone();
        replacement.name = keep_name;
        if *preset != replacement {
            *preset = replacement;
            changed = true;
        }
    }
    changed
}

/// Canonical English name of a built-in preset, accepting the localized
/// Portuguese spellings that older builds saved in `presets.json`.
fn builtin_canonical(name: &str) -> Option<&'static str> {
    match name.trim() {
        "Natural" => Some("Natural"),
        "High" | "Agudo" => Some("High"),
        "Deep" | "Grave" => Some("Deep"),
        "Chipmunk" => Some("Chipmunk"),
        "Monster" | "Monstro" => Some("Monster"),
        "Radio" | "Rádio" => Some("Radio"),
        "Robot" | "Robô" => Some("Robot"),
        "Cave" | "Caverna" => Some("Cave"),
        "Megaphone" | "Megafone" => Some("Megaphone"),
        "Baby" | "Bebê" | "Bebe" => Some("Baby"),
        "Woman" | "Mulher" => Some("Woman"),
        _ => None,
    }
}

/// Built-ins that existed before `Baby` and `Woman` were added.
const ORIGINAL_BUILTINS: [&str; 9] = [
    "Natural",
    "High",
    "Deep",
    "Chipmunk",
    "Monster",
    "Radio",
    "Robot",
    "Cave",
    "Megaphone",
];

/// Appends built-in presets introduced in newer versions to a `presets.json`
/// saved by an older build. Only files that still contain all nine original
/// built-ins are upgraded (so intentionally deleting a built-in is respected),
/// and a new preset is skipped when a preset with that name (English or
/// Portuguese) is already present. Returns `true` when the list changed.
pub fn merge_new_builtins(list: &mut Vec<Preset>) -> bool {
    let present = |list: &[Preset], canonical: &str| {
        list.iter()
            .any(|preset| builtin_canonical(&preset.name) == Some(canonical))
    };
    if !ORIGINAL_BUILTINS
        .iter()
        .all(|canonical| present(list, canonical))
    {
        return false;
    }
    let mut changed = false;
    for preset in Preset::builtin() {
        let Some(canonical) = builtin_canonical(&preset.name) else {
            continue;
        };
        if ORIGINAL_BUILTINS.contains(&canonical) || present(list, canonical) {
            continue;
        }
        list.push(preset);
        changed = true;
    }
    changed
}

/// Persistent app settings stored in `settings.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppSettings {
    /// Name of the currently selected preset, if the parameters match one.
    pub selected_preset: Option<String>,
    /// Whether audio output (monitor / virtual cable) is enabled.
    pub monitor: bool,
    /// Output device name chosen by the user (`None` = system default).
    pub output_device: Option<String>,
    /// Neural model folder id chosen by the user (`None` = DSP only).
    pub neural_model: Option<String>,
    /// RVC voice pack id chosen by the user (`None` = no RVC voice).
    pub rvc_model: Option<String>,
    /// Pitch transposition for the RVC voice (`f0_up_key`), in semitones.
    /// With automatic pitch on it acts as a manual offset.
    pub rvc_transpose: f32,
    /// Automatic pitch matching for the RVC voice: tracks the speaker's
    /// median f0 and shifts it towards the voice's target f0. `None` (older
    /// settings) means on when the Pitch slider was never moved
    /// (`rvc_transpose == 0`), off when the user already chose a transposition.
    pub rvc_auto_pitch: Option<bool>,
    /// RVC streaming chunk duration in milliseconds (`None` = default 300 ms).
    pub rvc_chunk_ms: Option<u32>,
    /// FAISS retrieval blend for RVC voices with a `.index` file, 0..=1
    /// (`None` = default 0.75).
    pub rvc_index_rate: Option<f32>,
    /// Unvoiced-frame protection for RVC index retrieval (official RVC
    /// `protect`, 0..=0.5; `0.5` or `None` = off).
    pub rvc_protect: Option<f32>,
    /// RVC level matching strength, 0..=1 (`0` = off, `None` = off). The output
    /// follows the input RMS envelope (`rms_mix_rate = 1 - strength`).
    pub rvc_level_match: Option<f32>,
    /// Whether the RVC input noise filter (100 Hz high-pass + 7.6 kHz
    /// low-pass) is enabled (`None` = off).
    pub rvc_noise_filter: Option<bool>,
    /// UI language code (`"en"` or `"pt"`); `None` = English.
    pub language: Option<String>,
    /// Whether RNNoise background noise suppression runs before the AI voice
    /// stage (`None` = enabled by default).
    pub noise_suppression: Option<bool>,
    /// Whether the window close button hides the app to the system tray and
    /// keeps the engine running (`None` = enabled by default when a tray icon
    /// is available).
    pub close_to_tray: Option<bool>,
    /// Last inner window size in logical points (`[width, height]`).
    pub window_size: Option<[f32; 2]>,
    /// Last window outer position in logical points (`[x, y]`).
    pub window_pos: Option<[f32; 2]>,
    /// Built-in preset migration already applied to `presets.json`
    /// ([`PRESETS_SCHEMA`]; 0 in files saved by older versions).
    pub presets_schema: u32,
    /// Last parameters in use (keeps manual tweaks across restarts).
    pub current: Preset,
}

/// Default data directory: `%APPDATA%\VoiceChanger` on Windows and
/// `$XDG_CONFIG_HOME/VoiceChanger` (or `~/.config/VoiceChanger`) elsewhere,
/// falling back to `./voicechanger-data`.
pub fn default_data_dir() -> PathBuf {
    // Explicit override (portable installs, tests, development).
    if let Some(custom) = std::env::var_os("VOICECHANGER_DATA_DIR")
        && !custom.is_empty()
    {
        return PathBuf::from(custom);
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA")
            && !appdata.is_empty()
        {
            return PathBuf::from(appdata).join(APP_DIR_NAME);
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join(APP_DIR_NAME);
        }
        if let Some(home) = std::env::var_os("HOME")
            && !home.is_empty()
        {
            return PathBuf::from(home).join(".config").join(APP_DIR_NAME);
        }
    }
    PathBuf::from("voicechanger-data")
}

/// Loads presets from `presets.json`. When the file is missing the built-in
/// presets are returned and written to disk so the user can edit them.
///
/// Damaged files are never overwritten: the original is first renamed to
/// `presets.invalid-<n>.json`, then the entries that still parse are kept (or
/// the built-ins when none do). A file that cannot be read is left alone.
///
/// `schema` is the saved [`AppSettings::presets_schema`]: built-ins added in
/// newer versions are appended only while it is older than [`PRESETS_SCHEMA`],
/// so deleting them later is respected.
pub fn load_presets(dir: &Path, schema: u32) -> Vec<Preset> {
    let path = dir.join(PRESETS_FILE);
    let (mut presets, damaged) = match fs::read(&path) {
        Ok(bytes) => parse_presets(&bytes),
        Err(err) if err.kind() == io::ErrorKind::NotFound => (Vec::new(), false),
        Err(_) => return Preset::builtin(),
    };
    let mut changed = damaged;
    if presets.is_empty() {
        presets = Preset::builtin();
        changed = true;
    } else if schema < PRESETS_SCHEMA {
        // Chained migrations: schema 0 gains missing built-ins; schema < 2
        // upgrades the old fixed-semitone Baby/Woman to target-f0 versions;
        // schema < 4 upgrades untouched beta.10 (v2) and initial schema-3
        // built-ins to the current set. Every step only touches untouched
        // copies.
        let merged = schema < 1 && merge_new_builtins(&mut presets);
        let migrated_v2 = schema < 2 && migrate_target_f0_builtins(&mut presets);
        let migrated_current = schema < 4 && migrate_retuned_builtins(&mut presets);
        changed |= merged || migrated_v2 || migrated_current;
    }
    if changed && (!damaged || set_aside(&path)) {
        let _ = save_presets(dir, &presets);
    }
    presets
}

/// Parses a `presets.json`, skipping invalid entries. The flag is `true` when
/// something in the file could not be used.
fn parse_presets(bytes: &[u8]) -> (Vec<Preset>, bool) {
    let Ok(entries) = serde_json::from_slice::<Vec<serde_json::Value>>(strip_bom(bytes)) else {
        return (Vec::new(), true);
    };
    let total = entries.len();
    let presets: Vec<Preset> = entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Preset>(entry).ok())
        .map(|preset| preset.sanitized())
        .collect();
    let damaged = presets.len() != total;
    (presets, damaged)
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// Renames a damaged `<name>.json` to the first free `<name>.invalid-<n>.json`
/// so its contents can be recovered by hand. Returns `false` when that failed.
fn set_aside(path: &Path) -> bool {
    (1..1000)
        .map(|n| path.with_extension(format!("invalid-{n}.json")))
        .find(|backup| !backup.exists())
        .is_some_and(|backup| fs::rename(path, backup).is_ok())
}

/// Saves presets to `presets.json` atomically (temp file + rename).
pub fn save_presets(dir: &Path, presets: &[Preset]) -> io::Result<()> {
    let sanitized: Vec<Preset> = presets.iter().map(Preset::sanitized).collect();
    write_json(&dir.join(PRESETS_FILE), &sanitized)
}

/// Loads `settings.json`, falling back to defaults when missing or invalid. An
/// invalid file is kept as `settings.invalid-<n>.json`, since the next save
/// would otherwise replace it with the defaults.
pub fn load_settings(dir: &Path) -> AppSettings {
    let path = dir.join(SETTINGS_FILE);
    let Ok(bytes) = fs::read(&path) else {
        return AppSettings::default();
    };
    match serde_json::from_slice::<AppSettings>(strip_bom(&bytes)) {
        Ok(mut settings) => {
            settings.current = settings.current.sanitized();
            settings
        }
        Err(_) => {
            set_aside(&path);
            AppSettings::default()
        }
    }
}

/// Saves `settings.json` atomically.
pub fn save_settings(dir: &Path, settings: &AppSettings) -> io::Result<()> {
    write_json(&dir.join(SETTINGS_FILE), settings)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("vc-presets-{tag}-{}", std::process::id()))
    }

    /// Loads like the first start after an update from an older version.
    fn load_presets(dir: &Path) -> Vec<Preset> {
        super::load_presets(dir, 0)
    }

    #[test]
    fn builtin_presets_are_valid() {
        let presets = Preset::builtin();
        assert!(presets.len() >= 8);
        assert_eq!(presets[0], Preset::default());
        assert!(presets.iter().any(|p| p.robot_mix > 0.5));
        assert!(presets.iter().any(|p| p.reverb_mix > 0.2));
        assert!(presets.iter().any(|p| p.eq_low_db < -6.0));
        assert!(presets.iter().any(|p| p.drive_db > 6.0));
        // Newer built-ins are appended after the original nine (hotkey slots
        // Ctrl+Alt+1..8 keep pointing at Natural..Cave).
        assert_eq!(
            presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            [
                "Natural",
                "High",
                "Deep",
                "Chipmunk",
                "Monster",
                "Radio",
                "Robot",
                "Cave",
                "Megaphone",
                "Baby",
                "Woman"
            ]
        );
        // Baby and Woman target a speaking f0 instead of fixed semitones;
        // formants are set independently and stay in a gentle range. The
        // exact target/formant/EQ values are checked against the built-ins
        // themselves here, so retuning one candidate stays a one-line change.
        let baby = presets.iter().find(|p| p.name == "Baby").unwrap();
        assert_eq!(baby.pitch_semitones, 0.0, "no fixed semitone shift");
        let baby_target = baby.target_f0.expect("Baby sets a target f0");
        assert!((60.0..=600.0).contains(&baby_target));
        assert!(
            (3.5..=7.0).contains(&baby.formant_semitones),
            "Baby formants {}",
            baby.formant_semitones
        );
        for eq in [baby.eq_low_db, baby.eq_mid_db, baby.eq_high_db] {
            assert!((-2.5..=2.5).contains(&eq), "Baby EQ {eq}");
        }
        let woman = presets.iter().find(|p| p.name == "Woman").unwrap();
        assert_eq!(woman.pitch_semitones, 0.0);
        let woman_target = woman.target_f0.expect("Woman sets a target f0");
        assert!((60.0..=600.0).contains(&woman_target));
        assert!(
            (1.5..=4.0).contains(&woman.formant_semitones),
            "Woman formants {}",
            woman.formant_semitones
        );
        for eq in [woman.eq_low_db, woman.eq_mid_db, woman.eq_high_db] {
            assert!((-2.5..=2.5).contains(&eq), "Woman EQ {eq}");
        }
        // Baby has the higher target pitch of the two, both are in the adult
        // female / higher range rather than the speaker's own low pitch.
        assert!(baby_target > woman_target);
        for preset in &presets {
            assert!(!preset.name.trim().is_empty());
            let roundtrip = preset.to_dsp();
            assert_eq!(roundtrip, preset.to_dsp().clamped());
            if let Some(target) = preset.target_f0 {
                assert!((60.0..=600.0).contains(&target), "{} target", preset.name);
            }
        }
    }

    #[test]
    fn schema2_migration_replaces_only_untouched_old_baby_and_woman() {
        let dir = temp_dir("schema2");
        let _ = fs::remove_dir_all(&dir);

        // A schema-1 presets.json: old built-in values (one localized) plus a
        // user-edited copy of Woman and a custom preset.
        let mut list = Preset::builtin();
        for preset in &mut list {
            if preset.name == "Baby" {
                *preset = legacy_baby();
                preset.name = "Bebê".to_string();
            } else if preset.name == "Woman" {
                *preset = legacy_woman();
                preset.name = "Mulher".to_string();
            }
        }
        let mut edited_woman = legacy_woman();
        edited_woman.name = "My edited woman".to_string();
        edited_woman.formant_semitones = 4.5; // user edit
        list.push(edited_woman.clone());
        let mut edited_baby = legacy_baby();
        edited_baby.name = "Baby".to_string();
        edited_baby.pitch_semitones = 8.0; // user edit
        list.retain(|p| p.name != "Baby");
        list.push(edited_baby.clone());
        list.push(Preset {
            name: "Custom".to_string(),
            target_f0: Some(180.0),
            ..Preset::default()
        });
        save_presets(&dir, &list).unwrap();

        let loaded = super::load_presets(&dir, 1);
        let get = |name: &str| loaded.iter().find(|p| p.name == name).unwrap();
        // Untouched old built-ins were upgraded in place to the current
        // built-ins; the localized display names survive.
        let current = Preset::builtin();
        let mut want_baby = current.iter().find(|p| p.name == "Baby").unwrap().clone();
        want_baby.name = "Bebê".to_string();
        let mut want_woman = current.iter().find(|p| p.name == "Woman").unwrap().clone();
        want_woman.name = "Mulher".to_string();
        assert_eq!(get("Bebê"), &want_baby);
        assert_eq!(get("Mulher"), &want_woman);
        assert_eq!(get("Bebê").target_f0, want_baby.target_f0);
        assert_eq!(get("Bebê").pitch_semitones, 0.0);
        // Edited presets and custom presets are never overwritten.
        assert_eq!(get("My edited woman"), &edited_woman);
        assert_eq!(get("Baby"), &edited_baby);
        assert_eq!(get("Custom").target_f0, Some(180.0));
        assert_eq!(loaded.len(), list.len());
        // The upgraded list was persisted; a schema-2 load changes nothing.
        let saved: Vec<Preset> =
            serde_json::from_str(&fs::read_to_string(dir.join(PRESETS_FILE)).unwrap()).unwrap();
        assert_eq!(saved, loaded);
        assert_eq!(super::load_presets(&dir, PRESETS_SCHEMA), loaded);

        // A user who already removed them keeps them removed.
        let mut removed = list.clone();
        removed.retain(|p| p.name != "Bebê" && p.name != "Mulher");
        save_presets(&dir, &removed).unwrap();
        let loaded = super::load_presets(&dir, 1);
        assert!(
            !loaded
                .iter()
                .any(|p| p.name == "Bebê" || p.name == "Mulher")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_presets_gain_baby_and_woman_without_duplicates() {
        let dir = temp_dir("merge-builtins");
        let _ = fs::remove_dir_all(&dir);
        let legacy: Vec<Preset> = Preset::builtin()
            .into_iter()
            .filter(|preset| preset.name != "Baby" && preset.name != "Woman")
            .collect();
        assert_eq!(legacy.len(), 9);

        // An older presets.json (nine built-ins + a custom preset) gets the
        // two new built-ins appended and saved back.
        let mut with_custom = legacy.clone();
        with_custom.push(Preset {
            name: "My effect".to_string(),
            reverb_mix: 0.5,
            ..Preset::default()
        });
        save_presets(&dir, &with_custom).unwrap();
        let loaded = load_presets(&dir);
        assert_eq!(loaded.len(), with_custom.len() + 2);
        assert_eq!(loaded[loaded.len() - 2].name, "Baby");
        assert_eq!(loaded[loaded.len() - 1].name, "Woman");
        assert_eq!(
            &loaded[..with_custom.len()],
            with_custom.as_slice(),
            "existing presets keep their order and values"
        );
        // The upgraded list was persisted: loading again changes nothing.
        assert_eq!(load_presets(&dir), loaded);
        let saved: Vec<Preset> =
            serde_json::from_str(&fs::read_to_string(dir.join(PRESETS_FILE)).unwrap()).unwrap();
        assert_eq!(saved, loaded);

        // Localized Portuguese names already in the file are not duplicated.
        let mut localized = legacy.clone();
        localized.push(Preset {
            name: "Bebê".to_string(),
            ..Preset::default()
        });
        localized.push(Preset {
            name: "Mulher".to_string(),
            ..Preset::default()
        });
        save_presets(&dir, &localized).unwrap();
        let loaded = load_presets(&dir);
        assert_eq!(loaded.len(), localized.len());
        assert_eq!(loaded[localized.len() - 2].name, "Bebê");
        assert_eq!(loaded[localized.len() - 1].name, "Mulher");

        // A file where the user deleted an original built-in is left alone.
        let mut removed = legacy.clone();
        removed.retain(|preset| preset.name != "Radio");
        save_presets(&dir, &removed).unwrap();
        let loaded = load_presets(&dir);
        assert_eq!(loaded.len(), removed.len());
        assert!(!loaded.iter().any(|preset| preset.name == "Baby"));

        // A brand-new file starts with all eleven built-ins.
        let fresh = temp_dir("merge-builtins-fresh");
        let _ = fs::remove_dir_all(&fresh);
        assert_eq!(load_presets(&fresh), Preset::builtin());
        let _ = fs::remove_dir_all(&fresh);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retuned_presets_fix_clipping_levels_and_soften_baby_woman() {
        let presets = Preset::builtin();
        let get = |name: &str| presets.iter().find(|p| p.name == name).unwrap();
        // Radio, Megaphone and Robot clipped / were +5..+11 dB louder than dry.
        assert!(get("Radio").gain_db <= -4.0);
        assert!(
            get("Radio").gate_threshold_db <= -45.0,
            "radio gate was cutting speech"
        );
        assert!(get("Megaphone").gain_db <= -7.0);
        assert!(get("Megaphone").gate_threshold_db <= -45.0);
        assert!(get("Robot").gain_db <= -4.0);
        // Pitch/formant changes no longer need the old strong gain trims.
        assert!(get("High").gain_db > -2.0);
        assert!(get("Chipmunk").gain_db > -2.0);
        assert!(get("Deep").gain_db > 0.0);
        assert!(get("Monster").gain_db > 0.0);
        assert!(get("Cave").gain_db > 0.0);
        // Woman and Baby keep a moderate target and gentle formants/EQ instead
        // of fixed semitones and extreme boosts. Exact values come from the
        // built-in list itself so candidate tuning does not break the test.
        let baby = get("Baby");
        let woman = get("Woman");
        assert!(woman.target_f0.is_some() && baby.target_f0.is_some());
        assert!(baby.target_f0 > woman.target_f0);
        assert!((1.5..=4.5).contains(&woman.formant_semitones));
        assert!((3.5..7.0).contains(&baby.formant_semitones));
        for p in [woman, baby] {
            assert_eq!(p.pitch_semitones, 0.0);
            for eq in [p.eq_low_db, p.eq_mid_db, p.eq_high_db] {
                assert!((-2.5..=2.5).contains(&eq), "{} EQ {eq}", p.name);
            }
            assert!(
                p.gain_db <= 2.5 && p.gain_db >= -6.0,
                "{} gain {}",
                p.name,
                p.gain_db
            );
        }
        // Human-friendly voice defaults never exceed the old hard-clip region.
        for p in &presets {
            assert!(p.gain_db <= 2.5, "{} gain {}", p.name, p.gain_db);
            assert!(p.gain_db >= -8.0, "{} gain {}", p.name, p.gain_db);
        }
    }

    #[test]
    fn schema3_migration_upgrades_only_untouched_v2_builtins() {
        let dir = temp_dir("schema3");
        let _ = fs::remove_dir_all(&dir);
        let mut list = Preset::builtin_v2();
        for p in &mut list {
            if p.name == "Baby" {
                p.name = "Bebê".to_string();
            }
        }
        let mut edited_radio = list.iter().find(|p| p.name == "Radio").unwrap().clone();
        edited_radio.gain_db = 2.0;
        for p in &mut list {
            if p.name == "Radio" {
                *p = edited_radio.clone();
            }
        }
        let custom = Preset {
            name: "Mine".to_string(),
            target_f0: Some(170.0),
            ..Preset::default()
        };
        list.push(custom.clone());
        list.retain(|p| p.name != "Cave");
        save_presets(&dir, &list).unwrap();
        let loaded = super::load_presets(&dir, 2);
        let get = |name: &str| loaded.iter().find(|p| p.name == name).unwrap();
        let current = Preset::builtin();
        let mut want_baby = current.iter().find(|p| p.name == "Baby").unwrap().clone();
        want_baby.name = "Bebê".to_string();
        assert_eq!(get("Bebê"), &want_baby);
        assert_eq!(
            get("Woman"),
            current.iter().find(|p| p.name == "Woman").unwrap()
        );
        assert_eq!(get("Radio"), &edited_radio, "user edit must be kept");
        assert_eq!(get("Mine"), &custom);
        assert!(!loaded.iter().any(|p| p.name == "Cave"));
        for name in [
            "Natural",
            "High",
            "Deep",
            "Chipmunk",
            "Monster",
            "Robot",
            "Megaphone",
        ] {
            let want = current.iter().find(|p| p.name == name).unwrap();
            assert_eq!(get(name), want, "{name} should be upgraded");
        }
        assert_eq!(super::load_presets(&dir, PRESETS_SCHEMA), loaded);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn schema4_migration_upgrades_untouched_earlier_builds_and_keeps_user_edits() {
        for (tag, source_schema, previous) in [
            ("v2", 2, Preset::builtin_v2()),
            ("v3", 3, Preset::builtin_v3()),
        ] {
            let dir = temp_dir(&format!("schema4-{tag}"));
            let _ = fs::remove_dir_all(&dir);
            let mut list = previous;
            for p in &mut list {
                if p.name == "Baby" {
                    p.name = "Bebê".to_string();
                } else if p.name == "Woman" {
                    p.name = "Mulher".to_string();
                }
            }
            let mut edited_high = list.iter().find(|p| p.name == "High").unwrap().clone();
            edited_high.gain_db = 2.0;
            for p in &mut list {
                if p.name == "High" {
                    *p = edited_high.clone();
                }
            }
            let custom = Preset {
                name: "Mine".to_string(),
                formant_semitones: 1.25,
                ..Preset::default()
            };
            list.push(custom.clone());
            list.retain(|p| p.name != "Cave");
            save_presets(&dir, &list).unwrap();

            let loaded = super::load_presets(&dir, source_schema);
            let get = |name: &str| loaded.iter().find(|p| p.name == name).unwrap();
            let current = Preset::builtin();
            let mut want_baby = current.iter().find(|p| p.name == "Baby").unwrap().clone();
            want_baby.name = "Bebê".to_string();
            let mut want_woman = current.iter().find(|p| p.name == "Woman").unwrap().clone();
            want_woman.name = "Mulher".to_string();
            assert_eq!(get("Bebê"), &want_baby, "{tag}: localized Baby upgraded");
            assert_eq!(
                get("Mulher"),
                &want_woman,
                "{tag}: localized Woman upgraded"
            );
            assert_eq!(get("High"), &edited_high, "{tag}: edit preserved");
            assert_eq!(get("Mine"), &custom, "{tag}: custom preserved");
            assert!(
                !loaded.iter().any(|p| p.name == "Cave"),
                "{tag}: deleted stays deleted"
            );
            for name in [
                "Natural",
                "Deep",
                "Chipmunk",
                "Monster",
                "Radio",
                "Robot",
                "Megaphone",
            ] {
                let want = current.iter().find(|p| p.name == name).unwrap();
                assert_eq!(get(name), want, "{tag}: {name} should be upgraded");
            }
            // Persisted once, and a schema-4 load changes nothing.
            assert_eq!(super::load_presets(&dir, PRESETS_SCHEMA), loaded);
            let _ = fs::remove_dir_all(&dir);
        }

        // A schema-3 file with beta.10 values (e.g. saved before the first
        // schema-3 migration ran) is upgraded too.
        let dir = temp_dir("schema4-v2-schema3");
        let _ = fs::remove_dir_all(&dir);
        save_presets(&dir, &Preset::builtin_v2()).unwrap();
        let loaded = super::load_presets(&dir, 3);
        assert_eq!(loaded, Preset::builtin());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_roundtrip() {
        let preset = Preset {
            name: "Custom".to_string(),
            pitch_semitones: 2.5,
            formant_semitones: 1.0,
            gate_threshold_db: -38.0,
            gate_attack_ms: 3.0,
            gate_release_ms: 90.0,
            eq_low_db: -2.0,
            eq_mid_db: 3.0,
            eq_high_db: 4.0,
            drive_db: 5.0,
            robot_mix: 0.3,
            reverb_mix: 0.2,
            gain_db: -2.0,
            target_f0: Some(205.0),
        };
        let json = preset.to_json().unwrap();
        let parsed = Preset::from_json(&json).unwrap();
        assert_eq!(parsed, preset);
        assert!(json.contains("\"pitch_semitones\": 2.5"));
        assert!(json.contains("\"reverb_mix\": 0.2"));
        assert!(json.contains("\"target_f0\": 205.0"));
        // Presets without a target f0 keep the old JSON shape (field omitted).
        let plain = Preset {
            target_f0: None,
            ..preset
        };
        let plain_json = plain.to_json().unwrap();
        assert!(!plain_json.contains("target_f0"), "{plain_json}");
        assert_eq!(Preset::from_json(&plain_json).unwrap(), plain);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let parsed = Preset::from_json(r#"{"name": "Pitch only", "pitch_semitones": 3}"#).unwrap();
        assert_eq!(parsed.name, "Pitch only");
        assert_eq!(parsed.pitch_semitones, 3.0);
        assert_eq!(
            parsed.gate_threshold_db,
            Preset::default().gate_threshold_db
        );
        assert_eq!(parsed.reverb_mix, 0.0);
        assert_eq!(parsed.gain_db, 0.0);
        assert_eq!(parsed.target_f0, None);
    }

    #[test]
    fn target_f0_is_sanitized_to_the_supported_hz_range() {
        let parsed = Preset::from_json(
            r#"{"name": "High target", "target_f0": 9999, "pitch_semitones": 0}"#,
        )
        .unwrap();
        assert_eq!(parsed.target_f0, None, "out-of-range target is dropped");
        let parsed = Preset::from_json(r#"{"name": "Baby", "target_f0": 400}"#).unwrap();
        assert_eq!(parsed.target_f0, Some(400.0));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let parsed = Preset::from_json(r#"{"name": "Future", "neural_model": "x"}"#).unwrap();
        assert_eq!(parsed.name, "Future");
    }

    #[test]
    fn out_of_range_values_are_sanitized() {
        let parsed =
            Preset::from_json(r#"{"pitch_semitones": 99, "gain_db": 99, "name": "  "}"#).unwrap();
        assert_eq!(parsed.pitch_semitones, 24.0);
        assert_eq!(parsed.gain_db, 12.0);
        assert_eq!(parsed.name, "Unnamed");
    }

    #[test]
    fn presets_persist_to_disk() {
        let dir = temp_dir("roundtrip");
        let _ = fs::remove_dir_all(&dir);

        let created = load_presets(&dir);
        assert_eq!(created, Preset::builtin());
        assert!(dir.join(PRESETS_FILE).exists());

        let mut edited = created.clone();
        edited.push(Preset {
            name: "My effect".to_string(),
            reverb_mix: 0.5,
            ..Preset::default()
        });
        save_presets(&dir, &edited).unwrap();

        let loaded = load_presets(&dir);
        assert_eq!(loaded.len(), edited.len());
        assert_eq!(loaded.last().unwrap().name, "My effect");
        assert_eq!(loaded.last().unwrap().reverb_mix, 0.5);

        // Corrupted file falls back to built-ins instead of crashing.
        fs::write(dir.join(PRESETS_FILE), "{ not json").unwrap();
        assert_eq!(load_presets(&dir), Preset::builtin());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_presets_are_kept_aside_and_valid_entries_survive() {
        let dir = temp_dir("damaged");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(PRESETS_FILE);

        // One wrong-typed value must not cost the user the other presets.
        let damaged = r#"[{"name": "Mine", "pitch_semitones": 3},
            {"name": "Broken", "pitch_semitones": "high"}]"#;
        fs::write(&path, damaged).unwrap();
        let loaded = load_presets(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Mine");
        assert_eq!(loaded[0].pitch_semitones, 3.0);
        let backup = |n: u32| dir.join(format!("presets.invalid-{n}.json"));
        assert_eq!(fs::read_to_string(backup(1)).unwrap(), damaged);
        // The salvaged list is now a valid file: no second backup is made.
        assert_eq!(load_presets(&dir), loaded);
        assert!(!backup(2).exists());

        // Invalid UTF-8 / JSON is kept too, without replacing the first backup.
        fs::write(&path, b"[{\"name\": \"\xFF\"}]").unwrap();
        assert_eq!(load_presets(&dir), Preset::builtin());
        assert_eq!(fs::read(backup(2)).unwrap(), b"[{\"name\": \"\xFF\"}]");
        assert_eq!(fs::read_to_string(backup(1)).unwrap(), damaged);

        // A presets.json that exists but cannot be read is not replaced.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(load_presets(&dir), Preset::builtin());
        assert!(path.is_dir());
        assert!(!backup(3).exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleted_new_builtins_stay_deleted_after_the_migration() {
        let dir = temp_dir("deleted-builtins");
        let _ = fs::remove_dir_all(&dir);
        let mut presets = load_presets(&dir);
        presets.retain(|preset| preset.name != "Baby" && preset.name != "Woman");
        save_presets(&dir, &presets).unwrap();
        assert_eq!(super::load_presets(&dir, PRESETS_SCHEMA), presets);
        // Settings from older versions still get the one-time migration.
        assert_eq!(AppSettings::default().presets_schema, 0);
        assert_eq!(super::load_presets(&dir, 0).len(), presets.len() + 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_settings_are_kept_aside() {
        let dir = temp_dir("damaged-settings");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let damaged = r#"{"monitor": "yes", "rvc_model": "mine"}"#;
        fs::write(dir.join(SETTINGS_FILE), damaged).unwrap();
        assert_eq!(load_settings(&dir), AppSettings::default());
        save_settings(&dir, &AppSettings::default()).unwrap();
        let backup = dir.join("settings.invalid-1.json");
        assert_eq!(fs::read_to_string(backup).unwrap(), damaged);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_persist_to_disk() {
        let dir = temp_dir("settings");
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(load_settings(&dir), AppSettings::default());

        let settings = AppSettings {
            selected_preset: Some("Radio".to_string()),
            monitor: true,
            output_device: Some("CABLE Input (VB-Audio Virtual Cable)".to_string()),
            neural_model: Some("demo".to_string()),
            rvc_model: Some("woman1".to_string()),
            rvc_transpose: 3.0,
            rvc_auto_pitch: Some(false),
            rvc_chunk_ms: Some(500),
            rvc_index_rate: Some(0.5),
            rvc_protect: Some(0.33),
            rvc_level_match: Some(0.75),
            rvc_noise_filter: Some(true),
            language: Some("pt".to_string()),
            noise_suppression: Some(false),
            close_to_tray: Some(false),
            window_size: Some([900.0, 1000.0]),
            window_pos: Some([120.0, 80.0]),
            presets_schema: PRESETS_SCHEMA,
            current: Preset {
                name: "Radio".to_string(),
                drive_db: 9.0,
                ..Preset::default()
            },
        };
        save_settings(&dir, &settings).unwrap();
        let loaded = load_settings(&dir);
        assert_eq!(loaded.selected_preset.as_deref(), Some("Radio"));
        assert!(loaded.monitor);
        assert_eq!(
            loaded.output_device.as_deref(),
            Some("CABLE Input (VB-Audio Virtual Cable)")
        );
        assert_eq!(loaded.neural_model.as_deref(), Some("demo"));
        assert_eq!(loaded.rvc_model.as_deref(), Some("woman1"));
        assert_eq!(loaded.noise_suppression, Some(false));
        assert_eq!(loaded.close_to_tray, Some(false));
        assert_eq!(loaded.window_size, Some([900.0, 1000.0]));
        assert_eq!(loaded.window_pos, Some([120.0, 80.0]));
        assert_eq!(loaded.rvc_transpose, 3.0);
        assert_eq!(loaded.rvc_auto_pitch, Some(false));
        assert_eq!(loaded.rvc_chunk_ms, Some(500));
        assert_eq!(loaded.rvc_index_rate, Some(0.5));
        assert_eq!(loaded.rvc_protect, Some(0.33));
        assert_eq!(loaded.rvc_level_match, Some(0.75));
        assert_eq!(loaded.rvc_noise_filter, Some(true));
        assert_eq!(loaded.language.as_deref(), Some("pt"));
        assert_eq!(loaded.current.drive_db, 9.0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_settings_without_window_fields_load_with_defaults() {
        let dir = temp_dir("legacy-settings");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(SETTINGS_FILE),
            r#"{"monitor": true, "language": "en", "noise_suppression": false}"#,
        )
        .unwrap();
        let loaded = load_settings(&dir);
        assert!(loaded.monitor);
        assert_eq!(loaded.language.as_deref(), Some("en"));
        assert_eq!(loaded.window_size, None);
        assert_eq!(loaded.window_pos, None);
        assert_eq!(loaded.close_to_tray, None);
        assert_eq!(loaded.rvc_index_rate, None);
        assert_eq!(loaded.rvc_auto_pitch, None);
        assert_eq!(loaded.rvc_protect, None);
        assert_eq!(loaded.rvc_level_match, None);
        assert_eq!(loaded.rvc_noise_filter, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_data_dir_is_not_empty() {
        assert!(default_data_dir().ends_with(APP_DIR_NAME));
    }
}
