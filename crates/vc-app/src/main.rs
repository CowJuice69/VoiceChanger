//! VoiceChanger — Fase 3: DSP completo, presets persistentes, hotkeys globais,
//! VB-Cable para microfone virtual em calls e jogos e motor neural opcional
//! (ONNX em streaming) com fallback automático para o DSP.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod i18n;
mod ui_kit;

use i18n::Lang;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use vc_audio::{AudioEngine, EngineOptions, RvcEngineOptions, SharedAudio};
use vc_cable::CableEndpoints;
use vc_dsp::{DspParams, estimate_dsp_latency_ms};
use vc_neural::ModelEntry;
use vc_presets::{
    AppSettings, Preset, default_data_dir, load_presets, load_settings, save_presets, save_settings,
};

/// Number of presets reachable through global hotkeys (Ctrl+Alt+1..8).
const HOTKEY_PRESET_SLOTS: usize = 8;

/// Project support page (shown in "Advanced & diagnostics").
const KO_FI_URL: &str = "https://ko-fi.com/cowjuice69";

/// Preset hotkey codes, in slot order.
const HOTKEY_CODES: [Code; HOTKEY_PRESET_SLOTS] = [
    Code::Digit1,
    Code::Digit2,
    Code::Digit3,
    Code::Digit4,
    Code::Digit5,
    Code::Digit6,
    Code::Digit7,
    Code::Digit8,
];

/// How often the device list is re-enumerated (detects newly installed cable
/// or plugged headsets).
const DEVICE_REFRESH_INTERVAL: Duration = Duration::from_secs(3);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([820.0, 944.0])
            .with_min_inner_size([660.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "VoiceChanger",
        options,
        Box::new(|cc| {
            ui_kit::install(&cc.egui_ctx);
            Ok(Box::new(VoiceChangerApp::new()))
        }),
    )
}

fn lin_to_db(linear: f32) -> f32 {
    20.0 * linear.max(1e-6).log10()
}

/// Label shown for a processing-block size (milliseconds).
fn block_label(lang: Lang, ms: u32) -> String {
    match ms {
        100 => lang
            .t("100 ms (minimum)", "100 ms (mínima)")
            .to_string(),
        300 => lang
            .t("300 ms (recommended)", "300 ms (recomendado)")
            .to_string(),
        other => format!("{other} ms"),
    }
}

/// Returns the English or Portuguese literal for the active UI language.
macro_rules! lt {
    ($l:expr, $en:literal, $pt:literal) => {
        $l.t($en, $pt)
    };
}

/// Bilingual `format!`: the English template when English is active, the
/// Portuguese template when Portuguese is active (inline `{name}` captures
/// work in both).
macro_rules! lf {
    ($l:expr, $en:literal, $pt:literal) => {
        if $l.is_pt() {
            format!($pt)
        } else {
            format!($en)
        }
    };
}

/// Where the processed audio should go (main screen choice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputGoal {
    /// Speakers/headphones (monitor): Windows default output or any real
    /// speaker/headphone picked automatically or in "Avançado".
    Speakers,
    /// VB-Cable virtual microphone (render to the cable input end).
    VirtualMic,
}

/// Opens a folder in the Windows Explorer, creating it if needed.
fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
}

#[derive(Clone, Copy, Debug)]
enum HotkeyAction {
    Preset(usize),
    ToggleMonitor,
}

struct VoiceChangerApp {
    shared: Arc<SharedAudio>,
    engine: Option<AudioEngine>,
    engine_error: Option<String>,
    presets: Vec<Preset>,
    selected_preset: Option<usize>,
    params: DspParams,
    monitor: bool,
    output_selected: Option<String>,
    output_devices: Vec<String>,
    input_devices: Vec<String>,
    default_output_name: Option<String>,
    cable_endpoints: CableEndpoints,
    last_device_refresh: Instant,
    cable_installing: bool,
    cable_install_rx: Option<Receiver<Result<vc_cable::InstallSummary, String>>>,
    cable_notice: Option<String>,
    models: Vec<ModelEntry>,
    models_root: std::path::PathBuf,
    neural_selected: Option<String>,
    neural_notice: Option<String>,
    rvc_models: Vec<vc_rvc::RvcModelEntry>,
    rvc_selected: Option<String>,
    rvc_transpose: f32,
    rvc_chunk_ms: Option<u32>,
    rvc_notice: Option<String>,
    /// Whether the main screen is showing the "Voz real (IA)" tab.
    rvc_tab: bool,
    /// Whether the voice dropdown is expanded (inline list under the field).
    voice_menu_open: bool,
    /// Whether the processing-block dropdown is expanded.
    block_menu_open: bool,
    /// Whether the "Advanced & diagnostics" footer section is expanded.
    advanced_open: bool,
    /// UI language (English by default; Brazilian Portuguese optional).
    lang: Lang,
    base_ready: bool,
    base_downloading: bool,
    base_download_rx: Option<Receiver<Result<(), String>>>,
    base_download_progress: Arc<Mutex<(String, u64, u64)>>,
    data_dir: std::path::PathBuf,
    new_preset_name: String,
    notice: Option<String>,
    settings_dirty_at: Option<Instant>,
    hotkey_manager: Option<GlobalHotKeyManager>,
    hotkey_actions: Vec<(u32, HotkeyAction)>,
    hotkeys_registered: usize,
}

impl VoiceChangerApp {
    fn new() -> Self {
        let data_dir = default_data_dir();
        let presets = load_presets(&data_dir);
        let settings = load_settings(&data_dir);
        let lang = Lang::from_code(settings.language.as_deref());

        // Neural models: the built-in demo is (re)written on start; user models
        // live in subfolders of `<data_dir>/models`.
        let models_root = data_dir.join("models");
        let mut neural_notice = None;
        if let Err(err) = vc_neural::ensure_demo_model(&models_root) {
            neural_notice = Some(if lang.is_pt() {
                format!("Não foi possível preparar o modelo neural demo: {err}")
            } else {
                format!("Could not prepare the demo neural model: {err}")
            });
        }
        let models = vc_neural::discover_models(&models_root);
        let mut neural_selected = settings.neural_model.clone();
        if let Some(selected) = neural_selected.clone()
            && !models.iter().any(|model| model.id == selected)
        {
            if neural_notice.is_none() {
                neural_notice = Some(if lang.is_pt() {
                    format!(
                        "Modelo neural \"{selected}\" não encontrado em {}; usando só o DSP.",
                        models_root.display()
                    )
                } else {
                    format!(
                        "Neural model \"{selected}\" not found in {}; using DSP only.",
                        models_root.display()
                    )
                });
            }
            neural_selected = None;
        }

        // RVC voice packs (`models/rvc/<id>/rvc.json`) and the shared base
        // models (`models/_base/`).
        let base_ready = vc_rvc::base_models_ready(&models_root.join(vc_rvc::BASE_DIR));
        let rvc_models = vc_rvc::discover_rvc_models(&models_root);
        let rvc_transpose = settings.rvc_transpose.clamp(-12.0, 12.0);
        let rvc_chunk_ms = settings
            .rvc_chunk_ms
            .map(|ms| ms.clamp(vc_rvc::MIN_CHUNK_MS, vc_rvc::MAX_CHUNK_MS));
        let mut rvc_notice = None;
        let mut rvc_selected = settings.rvc_model.clone();
        if let Some(selected) = rvc_selected.clone()
            && !rvc_models.iter().any(|voice| voice.id == selected)
        {
            rvc_selected = None;
            rvc_notice = Some(if lang.is_pt() {
                format!(
                    "Voz RVC \"{selected}\" não encontrada em {}.",
                    models_root.join(vc_rvc::RVC_DIR).display()
                )
            } else {
                format!(
                    "RVC voice \"{selected}\" not found in {}.",
                    models_root.join(vc_rvc::RVC_DIR).display()
                )
            });
        }

        let rvc_tab = rvc_selected.is_some();

        let params = settings.current.to_dsp();
        let selected_preset = settings
            .selected_preset
            .as_ref()
            .and_then(|name| presets.iter().position(|p| p.name == *name))
            .or_else(|| presets.iter().position(|p| p.to_dsp() == params))
            .filter(|&index| presets[index].to_dsp() == params);
        let monitor = settings.monitor;
        let output_selected = settings.output_device.clone();

        let shared = Arc::new(SharedAudio::default());
        shared.params.store(&params);
        shared.monitor.store(monitor, Ordering::Relaxed);

        // Register global hotkeys. Failures are non-fatal (another app may
        // already own the combination); the UI shows how many were registered.
        let mut hotkey_manager = None;
        let mut hotkey_actions: Vec<(u32, HotkeyAction)> = Vec::new();
        if let Ok(manager) = GlobalHotKeyManager::new() {
            let modifiers = Modifiers::CONTROL | Modifiers::ALT;
            for (slot, code) in HOTKEY_CODES.iter().enumerate() {
                let hotkey = HotKey::new(Some(modifiers), *code);
                if manager.register(hotkey).is_ok() {
                    hotkey_actions.push((hotkey.id(), HotkeyAction::Preset(slot)));
                }
            }
            let monitor_hotkey = HotKey::new(Some(modifiers), Code::KeyM);
            if manager.register(monitor_hotkey).is_ok() {
                hotkey_actions.push((monitor_hotkey.id(), HotkeyAction::ToggleMonitor));
            }
            hotkey_manager = Some(manager);
        }
        let hotkeys_registered = hotkey_actions.len();

        let mut app = Self {
            shared,
            engine: None,
            engine_error: None,
            presets,
            selected_preset,
            params,
            monitor,
            output_selected,
            output_devices: Vec::new(),
            input_devices: Vec::new(),
            default_output_name: None,
            cable_endpoints: CableEndpoints::default(),
            last_device_refresh: Instant::now(),
            cable_installing: false,
            cable_install_rx: None,
            cable_notice: None,
            models,
            models_root,
            neural_selected,
            neural_notice,
            rvc_models,
            rvc_selected,
            rvc_transpose,
            rvc_chunk_ms,
            rvc_notice,
            rvc_tab,
            voice_menu_open: false,
            block_menu_open: false,
            advanced_open: false,
            lang,
            base_ready,
            base_downloading: false,
            base_download_rx: None,
            base_download_progress: Arc::new(Mutex::new((String::new(), 0, 0))),
            data_dir,
            new_preset_name: String::new(),
            notice: None,
            settings_dirty_at: None,
            hotkey_manager,
            hotkey_actions,
            hotkeys_registered,
        };
        app.refresh_devices();
        if app.hotkey_manager.is_none() {
            app.engine_error = Some(
                app.lang
                    .t(
                        "could not initialize the global hotkeys",
                        "não foi possível inicializar os hotkeys globais",
                    )
                    .to_string(),
            );
        }
        app
    }

    fn mark_dirty(&mut self) {
        self.settings_dirty_at = Some(Instant::now());
    }

    fn persist_settings(&mut self) {
        self.settings_dirty_at = None;
        let settings = AppSettings {
            selected_preset: self
                .selected_preset
                .and_then(|index| self.presets.get(index))
                .map(|preset| preset.name.clone()),
            monitor: self.monitor,
            output_device: self.output_selected.clone(),
            neural_model: self.neural_selected.clone(),
            rvc_model: self.rvc_selected.clone(),
            rvc_transpose: self.rvc_transpose,
            rvc_chunk_ms: self.rvc_chunk_ms,
            language: Some(self.lang.code().to_string()),
            current: Preset::from_dsp("current", &self.params),
        };
        if let Err(err) = save_settings(&self.data_dir, &settings) {
            self.notice = Some(if self.lang.is_pt() {
                format!("Falha ao salvar configurações: {err}")
            } else {
                format!("Failed to save settings: {err}")
            });
        }
    }

    fn refresh_devices(&mut self) {
        self.output_devices = vc_audio::output_device_names();
        self.input_devices = vc_audio::input_device_names();
        self.default_output_name = vc_audio::default_output_device_name();
        self.cable_endpoints =
            vc_cable::detect_endpoints(&self.output_devices, &self.input_devices);
        self.last_device_refresh = Instant::now();
    }

    fn apply_preset(&mut self, index: usize) {
        if let Some(preset) = self.presets.get(index) {
            self.params = preset.to_dsp();
            self.selected_preset = Some(index);
            self.shared.params.store(&self.params);
            self.mark_dirty();
        }
    }

    fn save_current_as_preset(&mut self) {
        let name = self.new_preset_name.trim().to_string();
        let l = self.lang;
        if name.is_empty() {
            self.notice = Some(
                l.t(
                    "Give the preset a name before saving.",
                    "Dê um nome ao preset antes de salvar.",
                )
                .to_string(),
            );
            return;
        }
        let preset = Preset::from_dsp(name.clone(), &self.params).sanitized();
        let final_name = preset.name.clone();
        let index = if let Some(existing) = self
            .presets
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(&final_name))
        {
            self.presets[existing] = preset;
            existing
        } else {
            self.presets.push(preset);
            self.presets.len() - 1
        };
        self.selected_preset = Some(index);
        self.new_preset_name.clear();
        let path = self.data_dir.join("presets.json");
        self.mark_dirty();
        match save_presets(&self.data_dir, &self.presets) {
            Ok(()) => {
                self.notice = Some(if l.is_pt() {
                    format!("Preset \"{final_name}\" salvo em {}", path.display())
                } else {
                    format!("Preset \"{final_name}\" saved to {}", path.display())
                });
            }
            Err(err) => {
                self.notice = Some(if l.is_pt() {
                    format!("Falha ao salvar presets: {err}")
                } else {
                    format!("Failed to save presets: {err}")
                })
            }
        }
    }

    fn delete_selected_preset(&mut self) {
        let l = self.lang;
        let Some(index) = self.selected_preset else {
            self.notice = Some(
                l.t("Select a preset to delete.", "Selecione um preset para excluir.")
                    .to_string(),
            );
            return;
        };
        if self.presets.len() <= 1 {
            self.notice = Some(
                l.t(
                    "Cannot delete the last preset.",
                    "Não dá para excluir o último preset.",
                )
                .to_string(),
            );
            return;
        }
        let removed = self.presets.remove(index);
        let next = index.min(self.presets.len() - 1);
        self.selected_preset = None;
        self.apply_preset(next);
        match save_presets(&self.data_dir, &self.presets) {
            Ok(()) => {
                self.notice = Some(if l.is_pt() {
                    format!("Preset \"{}\" excluído.", removed.name)
                } else {
                    format!("Preset \"{}\" deleted.", removed.name)
                })
            }
            Err(err) => {
                self.notice = Some(if l.is_pt() {
                    format!("Falha ao salvar presets: {err}")
                } else {
                    format!("Failed to save presets: {err}")
                })
            }
        }
    }

    fn restore_default_presets(&mut self) {
        let l = self.lang;
        self.presets = Preset::builtin();
        self.selected_preset = None;
        self.apply_preset(0);
        match save_presets(&self.data_dir, &self.presets) {
            Ok(()) => {
                self.notice = Some(
                    l.t("Default presets restored.", "Presets padrão restaurados.")
                        .to_string(),
                )
            }
            Err(err) => {
                self.notice = Some(if l.is_pt() {
                    format!("Falha ao salvar presets: {err}")
                } else {
                    format!("Failed to save presets: {err}")
                })
            }
        }
    }

    fn process_hotkeys(&mut self) {
        let mut triggered: Vec<HotkeyAction> = Vec::new();
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state != HotKeyState::Pressed {
                continue;
            }
            if let Some(action) = self
                .hotkey_actions
                .iter()
                .find_map(|(id, action)| (*id == event.id).then_some(*action))
            {
                triggered.push(action);
            }
        }
        for action in triggered {
            match action {
                HotkeyAction::Preset(slot) if slot < self.presets.len() => {
                    let name = self.lang.preset_name(&self.presets[slot].name);
                    self.apply_preset(slot);
                    self.notice = Some(format!("Hotkey → preset \"{name}\""));
                }
                HotkeyAction::Preset(_) => {}
                HotkeyAction::ToggleMonitor => {
                    self.monitor = !self.monitor;
                    self.shared.monitor.store(self.monitor, Ordering::Relaxed);
                    self.mark_dirty();
                    let l = self.lang;
                    self.notice = Some(if l.is_pt() {
                        format!(
                            "Hotkey → saída {}",
                            if self.monitor { "ativada" } else { "desativada" }
                        )
                    } else {
                        format!(
                            "Hotkey → output {}",
                            if self.monitor { "on" } else { "off" }
                        )
                    });
                }
            }
        }
    }

    fn start_engine(&mut self) {
        let l = self.lang;
        if self.rvc_tab && self.rvc_selected.is_none() {
            self.notice = Some(
                l.t(
                    "Choose an installed voice in \"Real voice (AI)\" or go back to \"Voice effects\" before turning it on.",
                    "Escolha uma voz instalada em \"Voz real (IA)\" ou volte para \"Efeitos de voz\" antes de ligar.",
                )
                .to_string(),
            );
            return;
        }
        // Safety: if the user chose "Ouvir no meu fone" but the Windows default
        // output is the VB-Cable input (common right after installing VB-Cable),
        // route explicitly to a real speaker/headphone device instead of silence.
        if self.output_goal() == OutputGoal::Speakers {
            self.refresh_devices();
            let default_is_cable = self
                .default_output_name
                .as_deref()
                .map(vc_cable::is_vb_cable_playback)
                .unwrap_or(false);
            if default_is_cable
                && self.output_selected.is_none()
                && let Some(real) = self
                    .output_devices
                    .iter()
                    .find(|name| !vc_cable::is_vb_cable_playback(name))
                    .cloned()
            {
                self.output_selected = Some(real);
                self.notice = Some(
                    l.t(
                        "The Windows default output is CABLE Input (virtual microphone); switched the app output to a real speaker/headphone.",
                        "O padrão do Windows está no CABLE Input (microfone virtual); troquei a saída do app para um alto-falante/fone de verdade.",
                    )
                    .to_string(),
                );
                self.mark_dirty();
            }
        }
        let (neural_model, rvc) = if let Some(id) = self.rvc_selected.as_ref() {
            let rvc = self
                .rvc_models
                .iter()
                .find(|voice| voice.id == *id)
                .map(|voice| RvcEngineOptions {
                    model_dir: voice.dir.clone(),
                    shared_dir: self.models_root.join(vc_rvc::BASE_DIR),
                    transpose_semitones: self.rvc_transpose,
                    chunk_ms: self.rvc_chunk_ms.unwrap_or(vc_rvc::DEFAULT_CHUNK_MS),
                });
            (None, rvc)
        } else {
            let neural_model = self
                .neural_selected
                .as_ref()
                .and_then(|id| self.models.iter().find(|model| model.id == *id))
                .map(|model| model.dir.clone());
            (neural_model, None)
        };
        let options = EngineOptions {
            output_device: self.output_selected.clone(),
            neural_model,
            rvc,
        };
        match AudioEngine::start_with(self.shared.clone(), options) {
            Ok(engine) => {
                self.neural_notice = engine.info.neural_warning.clone();
                if let Some(requested) = &self.output_selected
                    && engine.info.output_name != *requested
                {
                    let output_name = engine.info.output_name.clone();
                    self.notice = Some(if l.is_pt() {
                        format!(
                            "Dispositivo de saída \"{requested}\" não encontrado; usando \"{output_name}\"."
                        )
                    } else {
                        format!(
                            "Output device \"{requested}\" not found; using \"{output_name}\"."
                        )
                    });
                }
                self.engine = Some(engine);
                self.engine_error = None;
                self.shared.params.store(&self.params);
                // Friendly flow: "Ligar" always enables audio output so the
                // user hears something (or feeds the virtual mic) right away.
                // The advanced panel can still mute it while running.
                self.monitor = true;
                self.shared.monitor.store(true, Ordering::Relaxed);
            }
            Err(err) => {
                self.engine = None;
                self.engine_error = Some(err.to_string());
            }
        }
    }

    fn stop_engine(&mut self) {
        self.engine = None;
        self.shared.reset_stats();
    }

    fn restart_engine_if_running(&mut self) {
        if self.engine.is_some() {
            self.engine = None;
            self.start_engine();
        }
    }

    fn on_output_changed(&mut self) {
        if self.output_selected.is_some() {
            self.monitor = true;
            self.shared.monitor.store(true, Ordering::Relaxed);
        }
        self.mark_dirty();
        self.restart_engine_if_running();
    }

    fn on_neural_changed(&mut self) {
        if self.neural_selected.is_some() {
            self.rvc_selected = None;
            self.rvc_tab = false;
        }
        self.mark_dirty();
        self.restart_engine_if_running();
    }

    fn on_rvc_changed(&mut self) {
        if self.rvc_selected.is_some() {
            self.neural_selected = None;
        }
        self.mark_dirty();
        self.restart_engine_if_running();
    }

    fn start_base_download(&mut self) {
        if self.base_downloading {
            return;
        }
        self.base_downloading = true;
        let l = self.lang;
        self.rvc_notice = Some(
            l.t(
                "Downloading RVC base models (ContentVec + RMVPE, ~740 MB, with SHA-256)...",
                "Baixando modelos base do RVC (ContentVec + RMVPE, ~740 MB, com SHA-256)...",
            )
            .to_string(),
        );
        if let Ok(mut progress) = self.base_download_progress.lock() {
            *progress = (
                l.t("starting", "iniciando").to_string(),
                0,
                0,
            );
        }
        let (tx, rx) = mpsc::channel();
        self.base_download_rx = Some(rx);
        let base_dir = self.models_root.join(vc_rvc::BASE_DIR);
        let progress = self.base_download_progress.clone();
        std::thread::spawn(move || {
            let result = vc_rvc::ensure_base_models(&base_dir, &mut |name, done, total| {
                if let Ok(mut slot) = progress.lock() {
                    *slot = (name.to_string(), done, total);
                }
            })
            .map_err(|err| err.to_string());
            let _ = tx.send(result);
        });
    }

    fn poll_base_download(&mut self) {
        let Some(rx) = self.base_download_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(())) => {
                self.base_downloading = false;
                self.base_ready =
                    vc_rvc::base_models_ready(&self.models_root.join(vc_rvc::BASE_DIR));
                let l = self.lang;
                self.rvc_notice = Some(if l.is_pt() {
                    if self.base_ready {
                        "Modelos base baixados e verificados (SHA-256). Se o motor já estava rodando, pare e inicie de novo para usar o RVC.".to_string()
                    } else {
                        "Download concluído, mas a verificação dos modelos base falhou.".to_string()
                    }
                } else if self.base_ready {
                    "Base models downloaded and verified (SHA-256). If the engine was already running, stop and start it again to use RVC.".to_string()
                } else {
                    "Download finished, but base model verification failed.".to_string()
                });
            }
            Ok(Err(err)) => {
                self.base_downloading = false;
                self.rvc_notice = Some(if self.lang.is_pt() {
                    format!("Falha ao baixar os modelos base: {err}")
                } else {
                    format!("Failed to download the base models: {err}")
                });
            }
            Err(TryRecvError::Empty) => {
                self.base_download_rx = Some(rx);
            }
            Err(TryRecvError::Disconnected) => {
                self.base_downloading = false;
                self.rvc_notice = Some(
                    self.lang
                        .t(
                            "Base model download was interrupted unexpectedly.",
                            "Download dos modelos base foi interrompido inesperadamente.",
                        )
                        .to_string(),
                );
            }
        }
    }

    fn ui_step_voice(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui_kit::step_header(
            ui,
            "1",
            lt!(
                l,
                "Choose how your voice will sound",
                "Escolha como sua voz vai soar"
            ),
        );
        ui.add_space(8.0);

        let previous_tab = self.rvc_tab;
        ui_kit::card_frame().show(ui, |ui| {
            // Segmented tab strip with speed badges.
            egui::Frame::new()
                .fill(ui_kit::TAB_BG)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .corner_radius(egui::CornerRadius {
                    nw: 17,
                    ne: 17,
                    sw: 0,
                    se: 0,
                })
                .show(ui, |ui| {
                    let gap = 6.0;
                    let tab_w = ((ui.available_width() - gap) / 2.0).floor();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        if ui_kit::tab_button(
                            ui,
                            tab_w,
                            lt!(l, "Voice effects", "Efeitos de voz"),
                            lt!(l, "fast", "rápido"),
                            !self.rvc_tab,
                        )
                        .clicked()
                        {
                            self.rvc_tab = false;
                        }
                        if ui_kit::tab_button(
                            ui,
                            tab_w,
                            lt!(l, "Real voice (AI)", "Voz real (IA)"),
                            lt!(l, "~0.6 s", "~0,6 s"),
                            self.rvc_tab,
                        )
                        .clicked()
                        {
                            self.rvc_tab = true;
                        }
                    });
                });
            if self.rvc_tab != previous_tab && !self.rvc_tab && self.rvc_selected.is_some() {
                // Went back to Effects: turn the AI voice off (and restart the engine if needed).
                self.rvc_selected = None;
                self.on_rvc_changed();
            }
            // Tab content with inner padding.
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 20,
                    right: 20,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    if self.rvc_tab {
                        self.ui_ai_tab(ui);
                    } else {
                        self.ui_effects_tab(ui);
                    }
                });
        });
    }

    fn ui_effects_tab(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui_kit::hint_text(
            ui,
            lt!(
                l,
                "Pick a ready-made effect below. Works offline and has low latency (~30 ms).",
                "Escolha um efeito pronto abaixo. Funciona offline e tem latência baixa (~30 ms)."
            ),
        );
        ui.add_space(6.0);
        let mut clicked = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            for (index, preset) in self.presets.iter().enumerate() {
                let selected = self.selected_preset == Some(index);
                let label = l.preset_name(&preset.name);
                if ui_kit::chip_button(ui, &label, selected).clicked() {
                    clicked = Some(index);
                }
            }
        });
        if let Some(index) = clicked {
            self.apply_preset(index);
            self.notice = None;
        }
        if self.selected_preset.is_none() {
            ui_kit::hint_text(
                ui,
                lt!(
                    l,
                    "You are using manual settings (outside the presets).",
                    "Você está com ajustes manuais (fora dos presets)."
                ),
            );
        }
        ui.add_space(6.0);
        egui::CollapsingHeader::new(
            egui::RichText::new(lt!(
                l,
                "Advanced effect settings (pitch, timbre, gate, EQ, effects)",
                "Ajustes avançados de efeitos (pitch, timbre, gate, EQ, efeitos)"
            ))
            .font(ui_kit::semibold(13.0)),
        )
        .show(ui, |ui| {
            self.ui_controls(ui);
        });
        egui::CollapsingHeader::new(
            egui::RichText::new(lt!(
                l,
                "My presets (save, delete, restore)",
                "Meus presets (salvar, excluir, restaurar)"
            ))
            .font(ui_kit::semibold(13.0)),
        )
        .show(ui, |ui| {
            self.ui_preset_manager(ui);
        });
    }

    fn ui_preset_manager(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_preset_name)
                    .hint_text(lt!(l, "Preset name", "Nome do preset"))
                    .desired_width(170.0),
            );
            if ui
                .button(lt!(l, "Save current preset", "Salvar preset atual"))
                .clicked()
            {
                self.save_current_as_preset();
            }
            if ui
                .add_enabled(
                    self.selected_preset.is_some() && self.presets.len() > 1,
                    egui::Button::new(lt!(l, "Delete selected", "Excluir selecionado")),
                )
                .clicked()
            {
                self.delete_selected_preset();
            }
            if ui
                .button(lt!(l, "Restore defaults", "Restaurar padrões"))
                .clicked()
            {
                self.restore_default_presets();
            }
        });
        if let Some(notice) = &self.notice {
            ui_kit::hint_text(ui, notice);
        }
    }

    fn ui_ai_tab(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        // ---- "VOICE" label + base model status ----
        ui.horizontal(|ui| {
            ui_kit::micro_label(ui, lt!(l, "VOICE", "VOZ"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.base_ready {
                    ui_kit::check_line(
                        ui,
                        lt!(l, "AI base models ready", "Modelos básicos de IA prontos"),
                        ui_kit::ACCENT_TEXT,
                    );
                }
            });
        });

        // Base models (ContentVec + RMVPE) still missing: download panel.
        if !self.base_ready {
            ui.add_space(6.0);
            ui_kit::warn_panel().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new(lt!(
                        l,
                        "To use a real voice, first download the base models (~740 MB, one time):",
                        "Para usar voz real, baixe primeiro os modelos básicos (~740 MB, só uma vez):"
                    ))
                    .font(ui_kit::semibold(12.5))
                    .color(egui::Color32::from_rgb(236, 192, 98)),
                );
                ui.add_space(4.0);
                if self.base_downloading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(lt!(
                            l,
                            "Downloading base models...",
                            "Baixando modelos básicos..."
                        ));
                    });
                    if let Ok(progress) = self.base_download_progress.lock() {
                        let (name, done, total) = (progress.0.clone(), progress.1, progress.2);
                        let frac = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        ui.add(egui::ProgressBar::new(frac.clamp(0.0, 1.0)).text(format!(
                            "{name}: {:.0} / {:.0} MB",
                            done as f64 / 1_000_000.0,
                            total as f64 / 1_000_000.0
                        )));
                    }
                } else if ui
                    .button(
                        egui::RichText::new(lt!(
                            l,
                            "Download base models (~740 MB)",
                            "Baixar modelos básicos (~740 MB)"
                        ))
                        .font(ui_kit::semibold(13.0)),
                    )
                    .clicked()
                {
                    self.start_base_download();
                }
                ui_kit::hint_text(
                    ui,
                    lt!(
                        l,
                        "Free and open source (ContentVec + RMVPE, MIT license; SHA-256 verified).",
                        "Grátis e de código aberto (ContentVec + RMVPE, licença MIT; SHA-256 verificado)."
                    ),
                );
            });
        }

        ui.add_space(2.0);

        // ---- Installed RVC voices ----
        let voices = self.rvc_models.clone();
        if voices.is_empty() {
            ui_kit::soft_panel().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new(lt!(
                        l,
                        "No voice installed yet.",
                        "Nenhuma voz instalada ainda."
                    ))
                    .font(ui_kit::semibold(13.5))
                    .color(ui_kit::TEXT),
                );
                ui.add_space(2.0);
                ui_kit::hint_text(
                    ui,
                    lt!(
                        l,
                        "To add a voice, put a folder with two files (rvc.json and the .onnx model) \
                         in the voices folder. Use only your own or permitted voices.",
                        "Para adicionar uma voz, coloque uma pasta com dois arquivos (rvc.json e o \
                         modelo .onnx) na pasta de vozes. Use somente vozes suas ou com permissão."
                    ),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(lt!(l, "Open voices folder", "Abrir pasta de vozes"))
                        .clicked()
                    {
                        let dir = self.models_root.join(vc_rvc::RVC_DIR);
                        open_folder(&dir);
                        let dir_text = dir.display().to_string();
                        self.rvc_notice = Some(lf!(
                            l,
                            "Folder opened: {dir_text}. After adding the voice, click \"Search for voices again\".",
                            "Pasta aberta: {dir_text}. Depois de colocar a voz, clique em \"Procurar vozes novamente\"."
                        ));
                    }
                    if ui
                        .button(lt!(
                            l,
                            "Search for voices again",
                            "Procurar vozes novamente"
                        ))
                        .clicked()
                    {
                        self.rvc_models = vc_rvc::discover_rvc_models(&self.models_root);
                        let found = self.rvc_models.len();
                        self.rvc_notice = Some(lf!(
                            l,
                            "Voices found: {found}.",
                            "Vozes encontradas: {found}."
                        ));
                    }
                });
            });
        } else {
            // The saved selection may point to a voice that was removed.
            if self
                .rvc_selected
                .as_ref()
                .is_some_and(|id| !voices.iter().any(|voice| &voice.id == id))
            {
                self.rvc_selected = None;
            }
            let selected = self
                .rvc_selected
                .as_ref()
                .and_then(|id| voices.iter().find(|voice| &voice.id == id))
                .cloned();
            let (name, meta, tag) = match &selected {
                Some(voice) => {
                    let m = &voice.manifest;
                    let khz = m.sample_rate as f32 / 1000.0;
                    let khz = if (khz - khz.round()).abs() < 0.05 {
                        format!("{khz:.0}")
                    } else {
                        format!("{khz:.1}").replace('.', ",")
                    };
                    let license = m
                        .license
                        .split(['(', ';', ','])
                        .next()
                        .unwrap_or(&m.license)
                        .trim();
                    let mut meta = if l.is_pt() {
                        format!("RVC v2 · {khz} kHz · licença {license}")
                    } else {
                        format!("RVC v2 · {khz} kHz · license {license}")
                    };
                    if !m.consent.trim().is_empty() {
                        meta.push_str(lt!(
                            l,
                            " · consent declared",
                            " · consentimento declarado"
                        ));
                    }
                    (m.name.clone(), meta, lt!(l, "AI", "IA"))
                }
                None => (
                    lt!(l, "Choose a voice...", "Escolha uma voz...").to_string(),
                    if l.is_pt() {
                        format!("{} voz(es) instalada(s) — clique para escolher", voices.len())
                    } else {
                        format!("{} voice(s) installed — click to choose", voices.len())
                    },
                    "",
                ),
            };
            let field_resp =
                ui_kit::voice_field(ui, ui.available_width(), &name, &meta, tag, self.voice_menu_open);
            if field_resp.clicked() {
                self.voice_menu_open = !self.voice_menu_open;
                self.block_menu_open = false;
            }
            if self.voice_menu_open {
                ui.add_space(6.0);
                ui_kit::soft_panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mut chosen: Option<String> = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        for voice in &voices {
                            let is_selected =
                                self.rvc_selected.as_deref() == Some(voice.id.as_str());
                            if ui_kit::chip_button(ui, &voice.manifest.name, is_selected).clicked()
                            {
                                chosen = Some(voice.id.clone());
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button(lt!(l, "Open folder", "Abrir pasta")).clicked() {
                            open_folder(&self.models_root.join(vc_rvc::RVC_DIR));
                        }
                        if ui.button(lt!(l, "Refresh", "Atualizar")).clicked() {
                            self.rvc_models = vc_rvc::discover_rvc_models(&self.models_root);
                            let found = self.rvc_models.len();
                            self.rvc_notice = Some(lf!(
                                l,
                                "Voices found: {found}.",
                                "Vozes encontradas: {found}."
                            ));
                        }
                    });
                    if let Some(id) = chosen {
                        self.rvc_selected = Some(id);
                        self.voice_menu_open = false;
                        self.on_rvc_changed();
                    }
                });
            }
        }

        // ---- Selected voice settings + status ----
        let Some(voice) = self
            .rvc_selected
            .as_ref()
            .and_then(|id| self.rvc_models.iter().find(|voice| &voice.id == id))
            .cloned()
        else {
            if let Some(notice) = &self.rvc_notice {
                ui.add_space(6.0);
                ui_kit::hint_text(ui, notice);
            }
            return;
        };
        let manifest = voice.manifest.clone();

        ui_kit::divider(ui);

        // Aligned headers: Pitch (with value) | Processing block.
        let total_w = ui.available_width();
        let gap = 24.0;
        let col1_w = ((total_w - gap) * 0.49).floor();
        let col2_w = total_w - gap - col1_w;
        let current_ms = self.rvc_chunk_ms.unwrap_or(vc_rvc::DEFAULT_CHUNK_MS);
        let mut transpose_changed = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                egui::vec2(col1_w, 0.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(col1_w);
                    ui_kit::micro_label(ui, lt!(l, "PITCH (TRANSPOSE)", "TOM (TRANSPOSE)"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let value = format!("{:.0} st", self.rvc_transpose);
                        ui_kit::value_pill(ui, &value);
                    });
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(col2_w, 0.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(col2_w);
                    ui_kit::micro_label(
                        ui,
                        lt!(l, "PROCESSING BLOCK", "BLOCO DE PROCESSAMENTO"),
                    );
                },
            );
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                egui::vec2(col1_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(col1_w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.spacing_mut().slider_width = col1_w - 8.0;
                    // Lighter rail and a green-ring handle (like the mockup).
                    ui.scope(|ui| {
                        let visuals = ui.visuals_mut();
                        let ring = egui::Stroke::new(3.0, egui::Color32::from_rgb(43, 199, 118));
                        visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(45, 54, 66);
                        visuals.widgets.inactive.fg_stroke = ring;
                        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(52, 63, 77);
                        visuals.widgets.hovered.fg_stroke =
                            egui::Stroke::new(3.0, ui_kit::ACCENT);
                        visuals.widgets.active.bg_fill = egui::Color32::from_rgb(52, 63, 77);
                        visuals.widgets.active.fg_stroke =
                            egui::Stroke::new(3.0, ui_kit::ACCENT);
                        let slider = egui::Slider::new(&mut self.rvc_transpose, -12.0..=12.0)
                            .show_value(false)
                            .step_by(1.0);
                        if ui.add(slider).changed() {
                            transpose_changed = true;
                        }
                    });
                    // Slider scale: -12 / 0 / +12.
                    let (row, _) =
                        ui.allocate_exact_size(egui::vec2(col1_w, 13.0), egui::Sense::hover());
                    let p = ui.painter();
                    let col = ui_kit::MUTED;
                    let font = ui_kit::regular(10.5);
                    p.text(
                        egui::pos2(row.left(), row.center().y),
                        egui::Align2::LEFT_CENTER,
                        "−12",
                        font.clone(),
                        col,
                    );
                    p.text(
                        egui::pos2(row.center().x, row.center().y),
                        egui::Align2::CENTER_CENTER,
                        "0",
                        font.clone(),
                        col,
                    );
                    p.text(
                        egui::pos2(row.right(), row.center().y),
                        egui::Align2::RIGHT_CENTER,
                        "+12",
                        font,
                        col,
                    );
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(col2_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(col2_w);
                    let label = block_label(l, current_ms);
                    if ui_kit::select_field(ui, col2_w, &label, self.block_menu_open).clicked() {
                        self.block_menu_open = !self.block_menu_open;
                        self.voice_menu_open = false;
                    }
                },
            );
        });
        if transpose_changed {
            self.mark_dirty();
            if self.engine.is_some() {
                self.restart_engine_if_running();
            }
        }
        if self.block_menu_open {
            ui.add_space(6.0);
            ui_kit::soft_panel().show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut chosen: Option<u32> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                    for option in [100u32, 150, 200, 250, 300, 400, 500, 750, 1000] {
                        if ui_kit::chip_button(ui, &block_label(l, option), option == current_ms)
                            .clicked()
                        {
                            chosen = Some(option);
                        }
                    }
                });
                if let Some(ms) = chosen {
                    self.rvc_chunk_ms = Some(ms);
                    self.block_menu_open = false;
                    self.mark_dirty();
                    if self.engine.is_some() {
                        self.restart_engine_if_running();
                    }
                }
            });
        }

        // Hint + "Minimum latency" button.
        ui.add_space(4.0);
        let mut minimal_clicked = false;
        ui.horizontal(|ui| {
            let total = ui.available_width();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ghost = ui_kit::ghost_button(ui, lt!(l, "Minimum latency", "Latência mínima"));
                let hint_w = (total - ghost.rect.width() - 18.0).max(160.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(hint_w, 0.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_width(hint_w);
                        let (ic, _) =
                            ui.allocate_exact_size(egui::vec2(15.0, 18.0), egui::Sense::hover());
                        let c = ic.center();
                        let p = ui.painter();
                        let info_col = egui::Color32::from_rgb(125, 139, 153);
                        p.circle_stroke(c, 6.5, egui::Stroke::new(1.5, info_col));
                        p.line_segment(
                            [egui::pos2(c.x, c.y - 1.2), egui::pos2(c.x, c.y + 3.4)],
                            egui::Stroke::new(1.6, info_col),
                        );
                        p.circle_filled(egui::pos2(c.x, c.y - 3.8), 1.1, info_col);
                        ui.add_space(1.0);
                        let mut job = egui::text::LayoutJob::default();
                        job.wrap.max_width = (hint_w - 24.0).max(80.0);
                        let strong = ui_kit::fmt(
                            ui_kit::semibold(12.0),
                            egui::Color32::from_rgb(207, 216, 225),
                        );
                        let plain = ui_kit::fmt(ui_kit::regular(12.0), ui_kit::TEXT_2);
                        if l.is_pt() {
                            job.append("Contexto + SOLA: ", 0.0, strong);
                            job.append(
                                "blocos de 150 ms ou mais enxergam até 300 ms do áudio anterior e alinham a fase antes do crossfade.",
                                0.0,
                                plain,
                            );
                        } else {
                            job.append("Context + SOLA: ", 0.0, strong);
                            job.append(
                                "blocks of 150 ms or more see up to 300 ms of previous audio and align the phase before the crossfade.",
                                0.0,
                                plain,
                            );
                        }
                        ui.add(
                            egui::Label::new(job)
                                .selectable(false)
                                .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                    },
                );
                if ghost.clicked() {
                    minimal_clicked = true;
                }
            });
        });
        if minimal_clicked {
            self.rvc_chunk_ms = Some(100);
            if let Some(index) = self.presets.iter().position(|p| p.name == "Natural") {
                self.params = self.presets[index].to_dsp();
                self.selected_preset = Some(index);
            } else {
                self.params = DspParams::default();
                self.selected_preset = None;
            }
            self.shared.params.store(&self.params);
            self.mark_dirty();
            self.rvc_notice = Some(
                lt!(
                    l,
                    "Minimum latency mode enabled: 100 ms block (turbo, no context) and neutral effects.",
                    "Modo latência mínima ativado: bloco de 100 ms (turbo, sem contexto) e efeitos neutros."
                )
                .to_string(),
            );
            if self.engine.is_some() {
                self.restart_engine_if_running();
            }
        }
        if estimate_dsp_latency_ms(48_000.0, &self.params) > 0.5 {
            ui_kit::hint_text(
                ui,
                lt!(
                    l,
                    "Tip: pitch/formant effects add latency; use the button above or the Natural preset for the minimum.",
                    "Dica: os efeitos de pitch/formants adicionam latência; use o botão acima ou o preset Natural para o mínimo."
                ),
            );
        }

        // Engine status (AI voice active / fallback / unavailable).
        if let Some(engine) = &self.engine {
            match engine.neural_stats() {
                Some(stats) if stats.is_fallback() => {
                    ui.add_space(10.0);
                    let reason = stats.fallback_reason().unwrap_or("unavailable").to_string();
                    let error = stats.error();
                    ui_kit::warn_panel().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(lf!(
                                l,
                                "The AI voice fell back to the effects: {reason}",
                                "A voz IA caiu para os efeitos: {reason}"
                            ))
                            .font(ui_kit::semibold(12.5))
                            .color(egui::Color32::from_rgb(240, 190, 96)),
                        );
                        if let Some(error) = error {
                            ui_kit::hint_text(
                                ui,
                                &lf!(l, "Technical detail: {error}", "Detalhe técnico: {error}"),
                            );
                        }
                    });
                }
                Some(stats) => {
                    ui.add_space(10.0);
                    let backend = engine
                        .info
                        .neural_backend
                        .clone()
                        .unwrap_or_else(|| "GPU/CPU".to_string());
                    let frames = stats.frames_processed();
                    let avg = stats.avg_inference_ms().unwrap_or(0.0);
                    let underruns = stats.underrun_samples();
                    ui_kit::accent_panel().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui_kit::check_line(
                            ui,
                            &lf!(
                                l,
                                "AI voice active ({backend})",
                                "Voz IA ativa ({backend})"
                            ),
                            ui_kit::ACCENT_TEXT,
                        );
                        ui.add_space(2.0);
                        ui_kit::hint_text(
                            ui,
                            &lf!(
                                l,
                                "Blocks converted: {frames} · average inference: {avg:.0} ms/block · audio failures: {underruns} samples",
                                "Blocos convertidos: {frames} · inferência média: {avg:.0} ms/bloco · falhas de áudio: {underruns} amostras"
                            ),
                        );
                    });
                }
                None => {
                    if let Some(warning) = &engine.info.neural_warning {
                        ui.add_space(10.0);
                        let warning = warning.clone();
                        ui_kit::warn_panel().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                egui::RichText::new(lf!(
                                    l,
                                    "AI voice unavailable — using effects only. {warning}",
                                    "Voz IA indisponível — usando só efeitos. {warning}"
                                ))
                                .font(ui_kit::semibold(12.5))
                                .color(egui::Color32::from_rgb(240, 190, 96)),
                            );
                        });
                    }
                }
            }
        }

        egui::CollapsingHeader::new(
            egui::RichText::new(lt!(
                l,
                "Model technical details",
                "Detalhes técnicos do modelo"
            ))
            .font(ui_kit::semibold(12.5)),
        )
        .show(ui, |ui| {
            ui_kit::hint_text(
                ui,
                &if l.is_pt() {
                    format!(
                        "Saída {} Hz · hop {} · locutor {} · Licença: {} · Consentimento: {}",
                        manifest.sample_rate,
                        manifest.hop_length,
                        manifest.speaker_id,
                        manifest.license,
                        manifest.consent
                    )
                } else {
                    format!(
                        "Output {} Hz · hop {} · speaker {} · License: {} · Consent: {}",
                        manifest.sample_rate,
                        manifest.hop_length,
                        manifest.speaker_id,
                        manifest.license,
                        manifest.consent
                    )
                },
            );
            let folder = voice.dir.display().to_string();
            ui_kit::hint_text(ui, &lf!(l, "Folder: {folder}", "Pasta: {folder}"));
        });
        if let Some(notice) = &self.rvc_notice {
            ui.add_space(4.0);
            ui_kit::hint_text(ui, notice);
        }
    }

    fn ui_neural(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        egui::CollapsingHeader::new(lt!(
            l,
            "Test neural model (frame-based demo)",
            "Modelo neural de teste (demo em quadros)"
        ))
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(lt!(l, "Neural model:", "Modelo neural:"));
                let mut new_selection = self.neural_selected.clone();
                let models = self.models.clone();
                let off = lt!(l, "Off (DSP only)", "Desligado (só DSP)");
                let selected_text = self
                    .neural_selected
                    .as_ref()
                    .and_then(|id| self.models.iter().find(|model| model.id == *id))
                    .map(|model| format!("{} ({})", model.manifest.name, model.id))
                    .unwrap_or_else(|| off.to_string());
                egui::ComboBox::from_id_salt("neural_model_combo")
                    .selected_text(selected_text)
                    .width(340.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut new_selection, None, off);
                        for model in &models {
                            ui.selectable_value(
                                &mut new_selection,
                                Some(model.id.clone()),
                                format!("{} ({})", model.manifest.name, model.id),
                            );
                        }
                    });
                if new_selection != self.neural_selected {
                    self.neural_selected = new_selection;
                    self.on_neural_changed();
                }
            });

            let engine_rate = self
                .engine
                .as_ref()
                .map(|engine| engine.info.input_rate)
                .unwrap_or(48_000);

            if let Some(model) = self
                .neural_selected
                .as_ref()
                .and_then(|id| self.models.iter().find(|model| model.id == *id))
            {
                let manifest = &model.manifest;
                let description = if manifest.description.trim().is_empty() {
                    lt!(l, "(no description)", "(sem descrição)")
                } else {
                    manifest.description.as_str()
                };
                ui.small(format!("{} — {}", manifest.name, description));
                let rate = if manifest.sample_rate == 0 {
                    lt!(l, "any rate", "qualquer taxa").to_string()
                } else {
                    format!("{} Hz", manifest.sample_rate)
                };
                if l.is_pt() {
                    ui.small(format!(
                        "Quadro: {} amostras (~{:.1} ms a {} Hz) | Taxa exigida: {} | Backend: {} | Licença: {} | Consentimento: {}",
                        manifest.frame_samples,
                        manifest.latency_ms_at(engine_rate),
                        engine_rate,
                        rate,
                        manifest.backend,
                        manifest.license,
                        manifest.consent
                    ));
                } else {
                    ui.small(format!(
                        "Frame: {} samples (~{:.1} ms at {} Hz) | Required rate: {} | Backend: {} | License: {} | Consent: {}",
                        manifest.frame_samples,
                        manifest.latency_ms_at(engine_rate),
                        engine_rate,
                        rate,
                        manifest.backend,
                        manifest.license,
                        manifest.consent
                    ));
                }
            } else {
                ui.small(lt!(
                    l,
                    "No model selected: audio goes through the DSP only.",
                    "Nenhum modelo selecionado: o áudio passa apenas pelo DSP."
                ));
            }

            if self.rvc_selected.is_some() {
                ui.small(lt!(
                    l,
                    "The engine is using the RVC voice selected in the \"Real voice (AI)\" section.",
                    "O motor está usando a voz RVC selecionada na seção \"Voz real (IA)\"."
                ));
            } else {
                match &self.engine {
                    Some(engine) => match engine.neural_stats() {
                        Some(stats) if stats.is_fallback() => {
                            let reason = stats
                                .fallback_reason()
                                .unwrap_or(lt!(l, "using DSP only", "usando só o DSP"));
                            ui.colored_label(
                                egui::Color32::from_rgb(230, 180, 70),
                                lf!(
                                    l,
                                    "Automatic fallback active: {reason}",
                                    "Fallback automático ativo: {reason}"
                                ),
                            );
                            if let Some(error) = stats.error() {
                                ui.small(lf!(l, "Detail: {error}", "Detalhe: {error}"));
                            }
                        }
                        Some(stats) => {
                            let backend = engine.info.neural_backend.as_deref().unwrap_or("neural");
                            let model_name = engine.info.neural_name.clone().unwrap_or_default();
                            ui.colored_label(
                                egui::Color32::from_rgb(80, 200, 120),
                                lf!(
                                    l,
                                    "Neural active ({backend}): {model_name}",
                                    "Neural ativo ({backend}): {model_name}"
                                ),
                            );
                            let avg = stats
                                .avg_inference_ms()
                                .map(|ms| format!("{ms:.2} ms"))
                                .unwrap_or_else(|| "—".to_string());
                            ui.small(if l.is_pt() {
                                format!(
                                    "Frames processados: {} | Inferência média por quadro: {} | Underruns: {} amostras",
                                    stats.frames_processed(),
                                    avg,
                                    stats.underrun_samples()
                                )
                            } else {
                                format!(
                                    "Frames processed: {} | Average inference per frame: {} | Underruns: {} samples",
                                    stats.frames_processed(),
                                    avg,
                                    stats.underrun_samples()
                                )
                            });
                        }
                        None => {
                            if self.neural_selected.is_some()
                                && let Some(warning) = &engine.info.neural_warning
                            {
                                ui.colored_label(
                                    egui::Color32::from_rgb(230, 180, 70),
                                    lf!(l, "Fallback to DSP: {warning}", "Fallback para o DSP: {warning}"),
                                );
                            }
                        }
                    },
                    None => {
                        ui.small(lt!(
                            l,
                            "Start the engine to run the selected model.",
                            "Inicie o motor para executar o modelo selecionado."
                        ));
                    }
                }
            }

            if let Some(notice) = &self.neural_notice {
                ui.small(notice);
            }
            if l.is_pt() {
                ui.small(format!(
                    "Modelos ficam em {} — uma pasta por modelo com model.json + arquivo ONNX de \
                     quadro fixo [1, N] → [1, N]. O modelo demo embutido é um filtro sintético \
                     para testar o caminho; modelos reais de conversão de voz precisam ser \
                     adaptados a esse formato.",
                    self.models_root.display()
                ));
            } else {
                ui.small(format!(
                    "Models live in {} — one folder per model with model.json + a fixed-frame \
                     ONNX file [1, N] → [1, N]. The built-in demo model is a synthetic filter \
                     to exercise the path; real voice-conversion models must be adapted to this \
                     format.",
                    self.models_root.display()
                ));
            }
        });
    }

    fn start_cable_install(&mut self) {
        if self.cable_installing {
            return;
        }
        self.cable_installing = true;
        self.cable_notice = Some(
            lt!(
                self.lang,
                "Opening the official VB-Cable installer...",
                "Abrindo o instalador oficial do VB-Cable..."
            )
            .to_string(),
        );
        let (tx, rx) = mpsc::channel();
        self.cable_install_rx = Some(rx);
        std::thread::spawn(move || {
            let result = vc_cable::install_interactive().map_err(|err| err.to_string());
            let _ = tx.send(result);
        });
    }

    fn poll_cable_install(&mut self) {
        let Some(rx) = self.cable_install_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(_summary)) => {
                self.cable_installing = false;
                self.refresh_devices();
                let endpoints = self.cable_endpoints.clone();
                if let Some(playback) = endpoints.playback.clone() {
                    self.output_selected = Some(playback);
                    self.monitor = true;
                    self.shared.monitor.store(true, Ordering::Relaxed);
                    self.mark_dirty();
                }
                // The driver was just (re)installed; do not keep an old stream
                // open. A reboot may still be needed for the endpoints.
                self.engine = None;
                let l = self.lang;
                self.cable_notice = Some(if endpoints.is_installed() {
                    lt!(
                        l,
                        "VB-Cable installed and detected! Click Turn On to send audio.",
                        "VB-Cable instalado e detectado! Clique em Iniciar motor para enviar áudio."
                    )
                    .to_string()
                } else {
                    lt!(
                        l,
                        "VB-Cable installer finished. Restart your PC if CABLE Input/Output do not show up yet.",
                        "Instalador do VB-Cable concluído. Reinicie o PC se o CABLE Input/Output ainda não aparecerem."
                    )
                    .to_string()
                });
            }
            Ok(Err(err)) => {
                self.cable_installing = false;
                self.cable_notice = Some(lf!(
                    self.lang,
                    "VB-Cable installation not completed: {err}",
                    "Instalação do VB-Cable não concluída: {err}"
                ));
            }
            Err(TryRecvError::Empty) => {
                self.cable_install_rx = Some(rx);
            }
            Err(TryRecvError::Disconnected) => {
                self.cable_installing = false;
                self.cable_notice = Some(
                    lt!(
                        self.lang,
                        "Unexpected failure in the VB-Cable installation (thread stopped).",
                        "Falha inesperada na instalação do VB-Cable (thread encerrada)."
                    )
                    .to_string(),
                );
            }
        }
    }

    fn output_goal(&self) -> OutputGoal {
        match &self.output_selected {
            Some(name) if vc_cable::is_vb_cable_playback(name) => OutputGoal::VirtualMic,
            _ => OutputGoal::Speakers,
        }
    }

    fn set_output_goal(&mut self, goal: OutputGoal) {
        match goal {
            OutputGoal::Speakers => {
                // If the Windows default output is the VB-Cable input, using
                // "system default" would be silent. In that case pick a real
                // speaker/headphone device explicitly.
                self.refresh_devices();
                let default_is_cable = self
                    .default_output_name
                    .as_deref()
                    .map(vc_cable::is_vb_cable_playback)
                    .unwrap_or(false);
                if default_is_cable {
                    let real = self
                        .output_devices
                        .iter()
                        .find(|name| !vc_cable::is_vb_cable_playback(name))
                        .cloned();
                    self.output_selected = real.clone();
                    let l = self.lang;
                    self.notice = Some(match real {
                        Some(name) => lf!(
                            l,
                            "The Windows default is CABLE Input (virtual microphone). VoiceChanger will play on \"{name}\". To get sound back in all apps, set your speakers as the Windows default or restart your PC.",
                            "O padrão do Windows está no CABLE Input (microfone virtual). O VoiceChanger vai tocar em \"{name}\". Para o som voltar em todos os apps, defina os alto-falantes como padrão no Windows ou reinicie o PC."
                        ),
                        None => lt!(
                            l,
                            "The Windows default is CABLE Input (virtual microphone). Set a speaker/headphone as the Windows default or restart your PC.",
                            "O padrão do Windows está no CABLE Input (microfone virtual). Defina um alto-falante/fone como padrão no Windows ou reinicie o PC."
                        ).to_string(),
                    });
                } else {
                    self.output_selected = None;
                }
            }
            OutputGoal::VirtualMic => {
                let Some(playback) = self.cable_endpoints.playback.clone() else {
                    return;
                };
                self.output_selected = Some(playback);
            }
        }
        self.monitor = true;
        self.shared.monitor.store(true, Ordering::Relaxed);
        self.mark_dirty();
        self.restart_engine_if_running();
    }

    fn speaker_target(&self) -> String {
        if let Some(name) = &self.output_selected
            && !vc_cable::is_vb_cable_playback(name)
        {
            return name.clone();
        }
        match self.default_output_name.as_deref() {
            Some(name) if !vc_cable::is_vb_cable_playback(name) => name.to_string(),
            other => self
                .output_devices
                .iter()
                .find(|name| !vc_cable::is_vb_cable_playback(name))
                .cloned()
                .or_else(|| other.map(str::to_string))
                .unwrap_or_else(|| "dispositivo de som padrão do Windows".to_string()),
        }
    }

    fn ui_header(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 26,
                right: 26,
                top: 12,
                bottom: 8,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Logo tile with audio bars.
                    let (logo, _) =
                        ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(
                        logo,
                        egui::CornerRadius::same(13),
                        egui::Color32::from_rgb(30, 150, 92),
                    );
                    p.rect_filled(
                        egui::Rect::from_min_size(
                            logo.min,
                            egui::vec2(logo.width(), logo.height() * 0.6),
                        ),
                        egui::CornerRadius {
                            nw: 13,
                            ne: 13,
                            sw: 5,
                            se: 5,
                        },
                        egui::Color32::from_rgb(54, 196, 120),
                    );
                    for (dx, height, alpha) in [
                        (11.5_f32, 11.0_f32, 235u8),
                        (18.5, 24.0, 255),
                        (25.5, 32.0, 255),
                        (32.5, 18.0, 235),
                    ] {
                        let bar = egui::Rect::from_center_size(
                            egui::pos2(logo.left() + dx, logo.center().y),
                            egui::vec2(4.6, height),
                        );
                        p.rect_filled(
                            bar,
                            2.3,
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                        );
                    }
                    ui.add_space(5.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            egui::RichText::new("VoiceChanger")
                                .font(ui_kit::semibold(20.0))
                                .color(ui_kit::TEXT),
                        );
                        ui.label(
                            egui::RichText::new(lt!(
                                l,
                                "Your voice, your way — real time on your PC",
                                "Sua voz, do seu jeito — em tempo real no seu PC"
                            ))
                            .font(ui_kit::regular(12.5))
                            .color(ui_kit::TEXT_2),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.cable_endpoints.is_installed() {
                            ui_kit::pill(
                                ui,
                                lt!(l, "✓ VB-Cable installed", "✓ VB-Cable instalado"),
                                ui_kit::ACCENT_TEXT,
                                ui_kit::accent_alpha(26),
                                ui_kit::accent_alpha(80),
                            );
                        } else {
                            // Without VB-Cable the app only plays on speakers: warn right in the header.
                            ui_kit::pill(
                                ui,
                                lt!(
                                    l,
                                    "⚠ VB-Cable not installed",
                                    "⚠ VB-Cable não instalado"
                                ),
                                egui::Color32::from_rgb(240, 196, 110),
                                egui::Color32::from_rgba_unmultiplied(240, 182, 74, 26),
                                egui::Color32::from_rgba_unmultiplied(240, 182, 74, 90),
                            );
                        }
                        ui.add_space(3.0);
                        let running = self.engine.is_some();
                        ui_kit::status_pill(
                            ui,
                            if running {
                                lt!(l, "● On", "● Ligado")
                            } else {
                                lt!(l, "● Off", "● Desligado")
                            },
                            running,
                        );
                    });
                });
                if let Some(err) = &self.engine_error {
                    ui.add_space(6.0);
                    ui.colored_label(
                        ui_kit::DANGER,
                        egui::RichText::new(lf!(
                            l,
                            "Could not use the audio: {err}",
                            "Não foi possível usar o áudio: {err}"
                        ))
                        .font(ui_kit::regular(12.5)),
                    );
                }
            });
    }

    fn ui_step_output(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui_kit::step_header(
            ui,
            "2",
            lt!(l, "Choose where the sound goes", "Escolha para onde o som vai"),
        );
        ui.add_space(8.0);

        let goal = self.output_goal();
        let mut new_goal = goal;
        let has_cable = self.cable_endpoints.is_installed();
        let gap = 14.0;
        let card_w = ((ui.available_width() - gap) / 2.0).floor();
        // In narrow windows titles wrap to two lines: leave more height.
        let card_h = if card_w < 340.0 { 172.0 } else { 142.0 };
        let card_size = egui::vec2(card_w, card_h);

        let speaker_target = self.speaker_target();
        let text_plain = ui_kit::fmt(ui_kit::regular(12.0), ui_kit::TEXT_2);
        let text_strong = ui_kit::fmt(ui_kit::semibold(12.0), ui_kit::TEXT_SOFT);
        let mut left_desc = ui_kit::desc_job(card_w - 32.0);
        left_desc.append(lt!(l, "Plays on: ", "Vai tocar em: "), 0.0, text_plain.clone());
        left_desc.append(&speaker_target, 0.0, text_strong.clone());
        left_desc.append(
            lt!(
                l,
                "\nUse headphones to avoid feedback.",
                "\nUse fones para evitar microfonia."
            ),
            0.0,
            text_plain.clone(),
        );

        let mut mic_desc = ui_kit::desc_job(card_w - 32.0);
        if has_cable {
            mic_desc.append(
                lt!(l, "✓ VB-Cable installed", "✓ VB-Cable instalado"),
                0.0,
                ui_kit::fmt(ui_kit::semibold(12.0), ui_kit::ACCENT_TEXT),
            );
            mic_desc.append(
                lt!(
                    l,
                    " · in your call app, pick ",
                    " · no app de call, escolha "
                ),
                0.0,
                text_plain.clone(),
            );
            mic_desc.append("CABLE Output", 0.0, text_strong.clone());
            mic_desc.append(".", 0.0, text_plain.clone());
        } else {
            // The card is disabled, but the user must know exactly what is missing.
            mic_desc.append(
                lt!(
                    l,
                    "⚠ Requires VB-Cable (free)",
                    "⚠ Requer o VB-Cable (grátis)"
                ),
                0.0,
                ui_kit::fmt(ui_kit::semibold(12.0), egui::Color32::from_rgb(240, 190, 96)),
            );
            mic_desc.append(
                lt!(
                    l,
                    " — install with the button below to use as a microphone.",
                    " — instale no botão abaixo para usar como microfone."
                ),
                0.0,
                text_plain.clone(),
            );
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let speaker = ui_kit::output_card(
                ui,
                card_size,
                ui_kit::OutputCard {
                    icon: ui_kit::CardIcon::Headphones,
                    title: lt!(
                        l,
                        "Listen on my headphones or speakers",
                        "Ouvir no meu fone ou alto-falante"
                    ),
                    desc: left_desc,
                    selected: goal == OutputGoal::Speakers,
                    enabled: true,
                },
            );
            if speaker.clicked() {
                new_goal = OutputGoal::Speakers;
            }
            let mic = ui_kit::output_card(
                ui,
                card_size,
                ui_kit::OutputCard {
                    icon: ui_kit::CardIcon::Mic,
                    title: lt!(
                        l,
                        "Use as a microphone in Discord, OBS or games",
                        "Usar como microfone no Discord, OBS ou jogos"
                    ),
                    desc: mic_desc,
                    selected: goal == OutputGoal::VirtualMic,
                    enabled: has_cable,
                },
            );
            if mic.clicked() && has_cable {
                new_goal = OutputGoal::VirtualMic;
            }
        });

        if new_goal != goal {
            self.set_output_goal(new_goal);
        }

        if has_cable && goal == OutputGoal::VirtualMic {
            ui.add_space(12.0);
            let capture = self
                .cable_endpoints
                .capture
                .clone()
                .unwrap_or_else(|| "CABLE Output (VB-Audio Virtual Cable)".to_string());
            ui_kit::accent_panel().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui_kit::check_line(
                    ui,
                    lt!(l, "Virtual microphone ready", "Microfone virtual pronto"),
                    ui_kit::ACCENT_TEXT,
                );
                ui.add_space(2.0);
                ui_kit::hint_text(
                    ui,
                    &lf!(
                        l,
                        "In Discord/OBS/game: Voice Settings → Microphone → \"{capture}\".",
                        "No Discord/OBS/jogo: Configurações de voz → Microfone → \"{capture}\"."
                    ),
                );
                ui_kit::hint_text(
                    ui,
                    lt!(
                        l,
                        "Turn off Discord's \"Voice sensitivity / noise suppression\" to hear the raw effect.",
                        "Desative \"Ajustes de voz\" do Discord para ouvir o efeito puro."
                    ),
                );
            });
        }

        if !has_cable {
            ui.add_space(12.0);
            ui_kit::warn_panel().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new(lt!(
                        l,
                        "To use it as a microphone, install VB-Cable (free) — it is required",
                        "Para usar como microfone, instale o VB-Cable (grátis) — é obrigatório"
                    ))
                    .font(ui_kit::semibold(13.0))
                    .color(egui::Color32::from_rgb(236, 192, 98)),
                );
                ui.add_space(4.0);
                if self.cable_installing {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(lt!(
                            l,
                            "Opening the VB-Cable installer... finish the window that opens (accept the administrator prompt).",
                            "Abrindo o instalador do VB-Cable... conclua a janela que abrir (aceite o administrador)."
                        ));
                    });
                } else if ui
                    .button(
                        egui::RichText::new(lt!(
                            l,
                            "Install virtual microphone (VB-Cable)",
                            "Instalar microfone virtual (VB-Cable)"
                        ))
                        .font(ui_kit::semibold(13.0)),
                    )
                    .clicked()
                {
                    self.start_cable_install();
                }
                ui_kit::hint_text(
                    ui,
                    lt!(
                        l,
                        "The official VB-Audio installer opens in its own window; you may need to restart your PC afterwards. Then select the virtual microphone option above.",
                        "O instalador oficial da VB-Audio abre em uma janela própria; pode ser preciso reiniciar o PC depois. Depois, escolha a opção de microfone virtual acima."
                    ),
                );
                ui_kit::hint_text(
                    ui,
                    lt!(
                        l,
                        "VB-CABLE is donationware from VB-Audio — www.vb-cable.com. Consider supporting the author:",
                        "VB-CABLE é donationware da VB-Audio — www.vb-cable.com. Considere apoiar o autor:"
                    ),
                );
                ui.horizontal(|ui| {
                    ui.hyperlink_to(lt!(l, "Official site", "Site oficial"), vc_cable::VB_CABLE_PAGE);
                    ui.hyperlink_to(
                        lt!(l, "Donate to VB-Audio", "Doar para a VB-Audio"),
                        vc_cable::VB_CABLE_DONATE_URL,
                    );
                });
            });
        }
        if let Some(msg) = &self.cable_notice {
            ui.add_space(4.0);
            ui_kit::hint_text(ui, msg);
        }
    }

    fn ui_primary_action(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let running = self.engine.is_some();
        let label = if running {
            lt!(l, "Turn Off VoiceChanger", "Desligar VoiceChanger")
        } else {
            lt!(l, "Turn On VoiceChanger", "Ligar VoiceChanger")
        };
        if ui_kit::primary_button(ui, label, running, true).clicked() {
            if running {
                self.stop_engine();
            } else {
                self.start_engine();
            }
        }
        ui.add_space(4.0);

        // Friendly status line below the primary button.
        let plain = ui_kit::fmt(ui_kit::regular(12.0), ui_kit::TEXT_2);
        let sep = ui_kit::fmt(ui_kit::regular(12.0), egui::Color32::from_rgb(79, 91, 103));
        let strong = ui_kit::fmt(ui_kit::semibold(12.0), ui_kit::ACCENT_TEXT);
        let mut items: Vec<(String, egui::text::TextFormat)> = Vec::new();
        if running {
            if let Some(engine) = &self.engine {
                let input_name = engine.info.input_name.clone();
                items.push((
                    lf!(
                        l,
                        "Capturing \"{input_name}\"",
                        "Capturando \"{input_name}\""
                    ),
                    plain.clone(),
                ));
                if self.output_goal() == OutputGoal::VirtualMic {
                    items.push((
                        lt!(
                            l,
                            "sending to the virtual microphone",
                            "enviando para o microfone virtual"
                        )
                        .to_string(),
                        plain.clone(),
                    ));
                } else {
                    let output_name = engine.info.output_name.clone();
                    items.push((
                        lf!(
                            l,
                            "playing on \"{output_name}\"",
                            "tocando em \"{output_name}\""
                        ),
                        plain.clone(),
                    ));
                }
            }
        } else if self.rvc_tab && self.rvc_selected.is_some() {
            // Estimate consistent with the chosen block (block + cushion + lookahead
            // + typical inference + device buffers/callbacks).
            let chunk_ms = self.rvc_chunk_ms.unwrap_or(vc_rvc::DEFAULT_CHUNK_MS);
            let plan = vc_rvc::stream_plan(chunk_ms, 48_000);
            let inference = if plan.context_samples > 0 { 95.0 } else { 50.0 };
            let secs = (chunk_ms as f32
                + vc_rvc::PREFILL_CUSHION_MS as f32
                + plan.lookahead_ms(48_000)
                + inference
                + 47.0)
                / 1000.0;
            let latency = if l.is_pt() {
                format!("latência estimada ~{secs:.2} s").replace('.', ",")
            } else {
                format!("estimated latency ~{secs:.2} s")
            };
            items.push((lt!(l, "All set", "Tudo pronto").to_string(), plain.clone()));
            items.push(("DirectML (GPU)".to_string(), plain.clone()));
            items.push((latency, strong.clone()));
            items.push((
                lt!(l, "AI takes ~5 s to load", "a IA leva ~5 s para carregar").to_string(),
                plain.clone(),
            ));
        } else {
            let dsp_ms = estimate_dsp_latency_ms(48_000.0, &self.params);
            let latency = if l.is_pt() {
                format!("latência ~{dsp_ms:.0} ms")
            } else {
                format!("latency ~{dsp_ms:.0} ms")
            };
            items.push((lt!(l, "All set", "Tudo pronto").to_string(), plain.clone()));
            items.push((
                lt!(l, "voice effects (DSP)", "efeitos de voz (DSP)").to_string(),
                plain.clone(),
            ));
            items.push((latency, plain.clone()));
        }
        let mut job = ui_kit::desc_job(ui.available_width());
        job.halign = egui::Align::Center;
        for (index, (text, format)) in items.into_iter().enumerate() {
            if index > 0 {
                job.append("  ·  ", 0.0, sep.clone());
            }
            job.append(&text, 0.0, format);
        }
        ui.add(egui::Label::new(job).selectable(false));

        if let Some(notice) = &self.notice {
            ui.add_space(8.0);
            let notice = notice.clone();
            ui_kit::warn_panel().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui_kit::hint_text(ui, &notice);
            });
        }
    }

    fn ui_meters(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let callback_ms = self.shared.latency_ms();
        let input_dev = self.shared.input_device_latency_ms();
        let output_dev = self.shared.output_device_latency_ms();
        let sample_rate = self
            .engine
            .as_ref()
            .map(|e| e.info.input_rate as f32)
            .unwrap_or(48_000.0);
        let dsp_ms = estimate_dsp_latency_ms(sample_rate, &self.params);
        let (neural_ms, neural_inference_ms) = self
            .engine
            .as_ref()
            .and_then(|engine| match engine.neural_stats() {
                Some(stats) if !stats.is_fallback() => Some((
                    engine.info.neural_latency_ms.unwrap_or(0.0),
                    stats.avg_inference_ms().unwrap_or(0.0),
                )),
                _ => None,
            })
            .unwrap_or((0.0, 0.0));

        ui.horizontal(|ui| {
            ui.label(lt!(
                l,
                "Latency (callback → callback):",
                "Latência (callback → callback):"
            ));
            match callback_ms {
                Some(ms) => {
                    let color = if ms <= 30.0 {
                        egui::Color32::from_rgb(80, 200, 120)
                    } else if ms <= 60.0 {
                        egui::Color32::from_rgb(230, 180, 70)
                    } else {
                        egui::Color32::from_rgb(230, 90, 90)
                    };
                    ui.colored_label(color, egui::RichText::new(format!("{ms:.1} ms")).strong());
                }
                None => {
                    ui.label("—");
                }
            }
        });

        let device_text = if l.is_pt() {
            format!(
                "Dispositivo (timestamps): entrada {} + saída {}",
                input_dev
                    .map(|ms| format!("{ms:.1} ms"))
                    .unwrap_or_else(|| "—".into()),
                output_dev
                    .map(|ms| format!("{ms:.1} ms"))
                    .unwrap_or_else(|| "—".into()),
            )
        } else {
            format!(
                "Device (timestamps): input {} + output {}",
                input_dev
                    .map(|ms| format!("{ms:.1} ms"))
                    .unwrap_or_else(|| "—".into()),
                output_dev
                    .map(|ms| format!("{ms:.1} ms"))
                    .unwrap_or_else(|| "—".into()),
            )
        };
        ui.small(lf!(
            l,
            "Estimated DSP: ~{dsp_ms:.1} ms (pitch shifter / formant warper)",
            "DSP estimado: ~{dsp_ms:.1} ms (pitch shifter / formant warper)"
        ));
        if neural_ms > 0.0 {
            ui.small(lf!(
                l,
                "Estimated neural: ~{neural_ms:.1} ms (block + cushion + lookahead) + ~{neural_inference_ms:.1} ms average inference (+ up to 10 ms SOLA on RVC)",
                "Neural estimado: ~{neural_ms:.1} ms (bloco + folga + lookahead) + ~{neural_inference_ms:.1} ms de inferência média (+ até 10 ms de SOLA no RVC)"
            ));
        }
        ui.small(device_text);

        if let Some(cb) = callback_ms {
            let total = cb
                + dsp_ms
                + neural_ms
                + neural_inference_ms
                + input_dev.unwrap_or(0.0)
                + output_dev.unwrap_or(0.0);
            let color = if total <= 30.0 {
                egui::Color32::from_rgb(80, 200, 120)
            } else if total <= 60.0 {
                egui::Color32::from_rgb(230, 180, 70)
            } else {
                egui::Color32::from_rgb(230, 90, 90)
            };
            ui.horizontal(|ui| {
                ui.label(lt!(
                    l,
                    "Estimated total (without hardware):",
                    "Total estimado (sem hardware):"
                ));
                ui.colored_label(
                    color,
                    egui::RichText::new(format!("{total:.1} ms")).strong(),
                );
            });
        }

        let xruns = self.shared.xruns();
        let glitches = self.shared.device_xruns();
        ui.label(lf!(
            l,
            "Buffer failures (ring): {xruns} · device glitches: {glitches}",
            "Falhas de buffer (ring): {xruns} · engasgos do dispositivo: {glitches}"
        ));

        let peak = self.shared.input_peak();
        let db = lin_to_db(peak).clamp(-80.0, 0.0);
        let fraction = ((db + 80.0) / 80.0).clamp(0.0, 1.0);
        ui.add(
            egui::ProgressBar::new(fraction)
                .text(lf!(l, "Input: {db:.1} dBFS", "Entrada: {db:.1} dBFS"))
                .desired_width(ui.available_width()),
        );
    }

    fn ui_footer(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 26,
                right: 26,
                top: 10,
                bottom: 12,
            })
            .show(ui, |ui| {
                let (line, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().rect_filled(line, 0.0, ui_kit::LINE);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui_kit::advanced_toggle(ui, l, self.advanced_open).clicked() {
                        self.advanced_open = !self.advanced_open;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Language switch stays visible on the right of the footer.
                        if let Some(code) = ui_kit::lang_toggle(ui, l.code()) {
                            let new_lang = Lang::from_code(Some(code));
                            if new_lang != self.lang {
                                self.lang = new_lang;
                                // Notices are stored as text in the language they were created in.
                                self.notice = None;
                                self.rvc_notice = None;
                                self.cable_notice = None;
                                self.neural_notice = None;
                                self.mark_dirty();
                            }
                        }
                        let shortcuts = ui_kit::shortcuts_job(l);
                        let sc_w = ui.painter().layout_job(shortcuts.clone()).size().x;
                        if ui.available_width() >= sc_w + 8.0 {
                            ui.add(egui::Label::new(shortcuts).selectable(false));
                        }
                    });
                });
                if self.advanced_open {
                    ui.add_space(12.0);
                    ui_kit::card_frame()
                        .inner_margin(egui::Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            self.ui_advanced_contents(ui);
                        });
                }
            });
    }

    fn ui_advanced_contents(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        ui.label(
            egui::RichText::new(lt!(
                l,
                "Output device for the app",
                "Dispositivo de saída do app"
            ))
            .font(ui_kit::semibold(13.0))
            .color(ui_kit::TEXT),
        );
        ui.horizontal(|ui| {
            ui.label(lt!(l, "Output:", "Saída:"));
            let mut new_selection = self.output_selected.clone();
            let devices = self.output_devices.clone();
            let selected_text = new_selection
                .clone()
                .unwrap_or_else(|| lt!(l, "System default", "Padrão do sistema").to_string());
            egui::ComboBox::from_id_salt("output_device_combo")
                .selected_text(selected_text)
                .width(360.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut new_selection,
                        None,
                        lt!(l, "System default", "Padrão do sistema"),
                    );
                    for name in &devices {
                        ui.selectable_value(&mut new_selection, Some(name.clone()), name);
                    }
                });
            if ui.button(lt!(l, "Refresh list", "Atualizar lista")).clicked() {
                self.refresh_devices();
            }
            if new_selection != self.output_selected {
                self.output_selected = new_selection;
                self.on_output_changed();
            }
        });
        if let Some(selected) = &self.output_selected
            && !self.output_devices.contains(selected)
        {
            ui.colored_label(
                egui::Color32::from_rgb(200, 140, 30),
                lf!(
                    l,
                    "\"{selected}\" is not available right now; the engine uses the default output meanwhile.",
                    "\"{selected}\" não está disponível agora; o motor usa a saída padrão enquanto isso."
                ),
            );
        }
        let monitor_changed = ui
            .checkbox(
                &mut self.monitor,
                lt!(
                    l,
                    "Enable audio output (send the processed sound to the output device)",
                    "Ativar saída de áudio (enviar o som processado para o dispositivo de saída)"
                ),
            )
            .changed();
        if monitor_changed {
            self.shared.monitor.store(self.monitor, Ordering::Relaxed);
            self.mark_dirty();
        }
        if let Some(engine) = &self.engine {
            let i = &engine.info;
            ui_kit::hint_text(
                ui,
                &if l.is_pt() {
                    format!(
                        "Captura: {} ({} Hz, {} ch, {}) | Saída: {} ({} Hz, {} ch, {})",
                        i.input_name,
                        i.input_rate,
                        i.input_channels,
                        i.input_format,
                        i.output_name,
                        i.output_rate,
                        i.output_channels,
                        i.output_format
                    )
                } else {
                    format!(
                        "Capture: {} ({} Hz, {} ch, {}) | Output: {} ({} Hz, {} ch, {})",
                        i.input_name,
                        i.input_rate,
                        i.input_channels,
                        i.input_format,
                        i.output_name,
                        i.output_rate,
                        i.output_channels,
                        i.output_format
                    )
                },
            );
        }
        if let Some(err) = &self.engine_error {
            ui.colored_label(
                egui::Color32::from_rgb(210, 80, 80),
                lf!(l, "Engine: {err}", "Motor: {err}"),
            );
        }
        ui_kit::divider(ui);
        ui.label(
            egui::RichText::new(lt!(l, "Measurements", "Medições"))
                .font(ui_kit::semibold(13.0))
                .color(ui_kit::TEXT),
        );
        self.ui_meters(ui);
        ui_kit::divider(ui);
        self.ui_neural(ui);
        ui_kit::divider(ui);
        let registered = self.hotkeys_registered;
        ui_kit::hint_text(
            ui,
            &lf!(
                l,
                "Global hotkeys: Ctrl+Alt+1…8 = presets, Ctrl+Alt+M = toggle output ({registered} registered).",
                "Atalhos globais: Ctrl+Alt+1…8 = presets, Ctrl+Alt+M = ativar/desativar saída ({registered} registrados)."
            ),
        );
        let data_dir = self.data_dir.display().to_string();
        ui_kit::hint_text(
            ui,
            &lf!(
                l,
                "Your data is stored in {data_dir}.",
                "Seus dados ficam em {data_dir}."
            ),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("♥").color(egui::Color32::from_rgb(240, 110, 110)));
            ui.hyperlink_to(
                lt!(
                    l,
                    "Support the project on Ko-fi",
                    "Apoie o projeto no Ko-fi"
                ),
                KO_FI_URL,
            );
            ui_kit::hint_text(ui, "ko-fi.com/cowjuice69");
        });
    }

    fn ui_controls(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let mut changed = false;

        egui::CollapsingHeader::new(lt!(l, "Voice (pitch and formants)", "Voz (pitch e formantes)"))
            .default_open(true)
            .show(ui, |ui| {
                changed |= ui
                    .add(
                        egui::Slider::new(&mut self.params.pitch_semitones, -12.0..=12.0)
                            .text("Pitch")
                            .suffix(" st")
                            .step_by(0.5),
                    )
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut self.params.formant_semitones, -12.0..=12.0)
                            .text(lt!(l, "Formants (timbre)", "Formants (timbre)"))
                            .suffix(" st")
                            .step_by(0.5),
                    )
                    .changed();
                ui.small(lt!(
                    l,
                    "Pitch changes the tone. Formants change the apparent 'size' of the voice, \
                     independently (e.g. pitch +4 and formants +2).",
                    "Pitch muda o tom. Formants mudam o 'tamanho' aparente da voz, \
                     de forma independente (ex.: pitch +4 e formants +2)."
                ));
            });

        egui::CollapsingHeader::new("Gate").show(ui, |ui| {
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.gate_threshold_db, -80.0..=0.0)
                        .text("Threshold")
                        .suffix(" dB"),
                )
                .changed();
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.gate_attack_ms, 0.2..=200.0)
                        .text("Attack")
                        .suffix(" ms")
                        .logarithmic(true),
                )
                .changed();
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.gate_release_ms, 5.0..=2000.0)
                        .text("Release")
                        .suffix(" ms")
                        .logarithmic(true),
                )
                .changed();
        });

        egui::CollapsingHeader::new(lt!(l, "EQ (tone)", "EQ (timbre)")).show(ui, |ui| {
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.eq_low_db, -12.0..=12.0)
                        .text(lt!(l, "Lows (250 Hz)", "Graves (250 Hz)"))
                        .suffix(" dB"),
                )
                .changed();
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.eq_mid_db, -12.0..=12.0)
                        .text(lt!(l, "Presence (2.5 kHz)", "Presença (2,5 kHz)"))
                        .suffix(" dB"),
                )
                .changed();
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.eq_high_db, -12.0..=12.0)
                        .text(lt!(l, "Highs (6 kHz)", "Agudos (6 kHz)"))
                        .suffix(" dB"),
                )
                .changed();
        });

        egui::CollapsingHeader::new(lt!(l, "Effects", "Efeitos"))
            .default_open(true)
            .show(ui, |ui| {
                changed |= ui
                    .add(
                        egui::Slider::new(&mut self.params.drive_db, 0.0..=24.0)
                            .text(lt!(l, "Drive (saturation)", "Drive (saturação)"))
                            .suffix(" dB"),
                    )
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut self.params.robot_mix, 0.0..=1.0)
                            .text(lt!(l, "Robot (ring-mod 55 Hz)", "Robô (ring-mod 55 Hz)"))
                            .fixed_decimals(2),
                    )
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut self.params.reverb_mix, 0.0..=1.0)
                            .text("Reverb")
                            .fixed_decimals(2),
                    )
                    .changed();
            });

        egui::CollapsingHeader::new(lt!(l, "Output", "Saída")).show(ui, |ui| {
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.gain_db, -24.0..=12.0)
                        .text(lt!(l, "Output gain", "Ganho de saída"))
                        .suffix(" dB"),
                )
                .changed();
        });

        if changed {
            self.selected_preset = None;
            self.shared.params.store(&self.params);
            self.mark_dirty();
        }
        ui.small(lt!(
            l,
            "Manual changes become a manual setting; use \"Save current preset\" to keep them.",
            "Alterações manuais viram um ajuste manual; use \"Salvar preset atual\" para guardar."
        ));
    }
}

impl eframe::App for VoiceChangerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint_after(Duration::from_millis(50));

        self.process_hotkeys();
        self.poll_cable_install();
        self.poll_base_download();

        // Avoid enumerating audio devices while streams are open: device
        // enumeration can briefly disturb some Windows audio drivers.
        if self.engine.is_none() && self.last_device_refresh.elapsed() >= DEVICE_REFRESH_INTERVAL {
            self.refresh_devices();
        }
        if let Some(err) = self.shared.take_error() {
            self.engine_error = Some(err);
        }
        if let Some(dirty_at) = self.settings_dirty_at
            && dirty_at.elapsed() >= Duration::from_millis(500)
        {
            self.persist_settings();
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(ui_kit::BG))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.ui_header(ui);
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                left: 26,
                                right: 26,
                                top: 2,
                                bottom: 0,
                            })
                            .show(ui, |ui| {
                                self.ui_step_voice(ui);
                                ui.add_space(12.0);
                                self.ui_step_output(ui);
                                ui.add_space(12.0);
                                self.ui_primary_action(ui);
                            });
                        self.ui_footer(ui);
                    });
            });
    }

    fn on_exit(&mut self) {
        self.persist_settings();
    }
}
