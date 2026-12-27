//! VoiceChanger — Fase 3: DSP completo, presets persistentes, hotkeys globais,
//! VB-Cable para microfone virtual em calls e jogos e motor neural opcional
//! (ONNX em streaming) com fallback automático para o DSP.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
            .with_inner_size([700.0, 780.0])
            .with_min_inner_size([560.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "VoiceChanger",
        options,
        Box::new(|_cc| Ok(Box::new(VoiceChangerApp::new()))),
    )
}

fn lin_to_db(linear: f32) -> f32 {
    20.0 * linear.max(1e-6).log10()
}

/// Where the processed audio should go (main screen choice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputGoal {
    /// Default speakers/headphones (monitor).
    Speakers,
    /// VB-Cable virtual microphone.
    VirtualMic,
    /// A specific device picked in the advanced panel.
    Custom,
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

        // Neural models: the built-in demo is (re)written on start; user models
        // live in subfolders of `<data_dir>/models`.
        let models_root = data_dir.join("models");
        let mut neural_notice = None;
        if let Err(err) = vc_neural::ensure_demo_model(&models_root) {
            neural_notice = Some(format!(
                "Não foi possível preparar o modelo neural demo: {err}"
            ));
        }
        let models = vc_neural::discover_models(&models_root);
        let mut neural_selected = settings.neural_model.clone();
        if let Some(selected) = neural_selected.clone()
            && !models.iter().any(|model| model.id == selected)
        {
            if neural_notice.is_none() {
                neural_notice = Some(format!(
                    "Modelo neural \"{selected}\" não encontrado em {}; usando só o DSP.",
                    models_root.display()
                ));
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
            rvc_notice = Some(format!(
                "Voz RVC \"{selected}\" não encontrada em {}.",
                models_root.join(vc_rvc::RVC_DIR).display()
            ));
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
            app.engine_error = Some("não foi possível inicializar os hotkeys globais".to_string());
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
            current: Preset::from_dsp("current", &self.params),
        };
        if let Err(err) = save_settings(&self.data_dir, &settings) {
            self.notice = Some(format!("Falha ao salvar configurações: {err}"));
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
        if name.is_empty() {
            self.notice = Some("Dê um nome ao preset antes de salvar.".to_string());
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
        self.mark_dirty();
        match save_presets(&self.data_dir, &self.presets) {
            Ok(()) => {
                self.notice = Some(format!(
                    "Preset \"{final_name}\" salvo em {}",
                    self.data_dir.join("presets.json").display()
                ));
            }
            Err(err) => self.notice = Some(format!("Falha ao salvar presets: {err}")),
        }
    }

    fn delete_selected_preset(&mut self) {
        let Some(index) = self.selected_preset else {
            self.notice = Some("Selecione um preset para excluir.".to_string());
            return;
        };
        if self.presets.len() <= 1 {
            self.notice = Some("Não dá para excluir o último preset.".to_string());
            return;
        }
        let removed = self.presets.remove(index);
        let next = index.min(self.presets.len() - 1);
        self.selected_preset = None;
        self.apply_preset(next);
        match save_presets(&self.data_dir, &self.presets) {
            Ok(()) => self.notice = Some(format!("Preset \"{}\" excluído.", removed.name)),
            Err(err) => self.notice = Some(format!("Falha ao salvar presets: {err}")),
        }
    }

    fn restore_default_presets(&mut self) {
        self.presets = Preset::builtin();
        self.selected_preset = None;
        self.apply_preset(0);
        match save_presets(&self.data_dir, &self.presets) {
            Ok(()) => self.notice = Some("Presets padrão restaurados.".to_string()),
            Err(err) => self.notice = Some(format!("Falha ao salvar presets: {err}")),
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
                    self.apply_preset(slot);
                    self.notice = Some(format!("Hotkey → preset \"{}\"", self.presets[slot].name));
                }
                HotkeyAction::Preset(_) => {}
                HotkeyAction::ToggleMonitor => {
                    self.monitor = !self.monitor;
                    self.shared.monitor.store(self.monitor, Ordering::Relaxed);
                    self.mark_dirty();
                    self.notice = Some(format!(
                        "Hotkey → saída {}",
                        if self.monitor {
                            "ativada"
                        } else {
                            "desativada"
                        }
                    ));
                }
            }
        }
    }

    fn start_engine(&mut self) {
        if self.rvc_tab && self.rvc_selected.is_none() {
            self.notice = Some(
                "Escolha uma voz instalada em \"Voz real (IA)\" ou volte para \"Efeitos de voz\" antes de ligar."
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
                    "O padrão do Windows está no CABLE Input (microfone virtual); troquei a saída do app para um alto-falante/fone de verdade."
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
                    self.notice = Some(format!(
                        "Dispositivo de saída \"{requested}\" não encontrado; usando \"{}\".",
                        engine.info.output_name
                    ));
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
        self.rvc_notice = Some(
            "Baixando modelos base do RVC (ContentVec + RMVPE, ~740 MB, com SHA-256)..."
                .to_string(),
        );
        if let Ok(mut progress) = self.base_download_progress.lock() {
            *progress = ("iniciando".to_string(), 0, 0);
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
                self.rvc_notice = Some(if self.base_ready {
                    "Modelos base baixados e verificados (SHA-256). Se o motor já estava rodando, pare e inicie de novo para usar o RVC.".to_string()
                } else {
                    "Download concluído, mas a verificação dos modelos base falhou.".to_string()
                });
            }
            Ok(Err(err)) => {
                self.base_downloading = false;
                self.rvc_notice = Some(format!("Falha ao baixar os modelos base: {err}"));
            }
            Err(TryRecvError::Empty) => {
                self.base_download_rx = Some(rx);
            }
            Err(TryRecvError::Disconnected) => {
                self.base_downloading = false;
                self.rvc_notice =
                    Some("Download dos modelos base foi interrompido inesperadamente.".to_string());
            }
        }
    }

    fn ui_step_voice(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("1. Escolha como sua voz vai soar")
                .size(17.0)
                .strong(),
        );
        let previous_tab = self.rvc_tab;
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.rvc_tab,
                false,
                egui::RichText::new("Efeitos de voz (rápido)").size(15.0),
            );
            ui.selectable_value(
                &mut self.rvc_tab,
                true,
                egui::RichText::new("Voz real (IA) (~0,6 s)").size(15.0),
            );
        });
        if self.rvc_tab != previous_tab && !self.rvc_tab && self.rvc_selected.is_some() {
            // Voltou para Efeitos: desliga a voz IA (e reinicia o motor se preciso).
            self.rvc_selected = None;
            self.on_rvc_changed();
        }
        ui.add_space(4.0);
        if self.rvc_tab {
            self.ui_ai_tab(ui);
        } else {
            self.ui_effects_tab(ui);
        }
    }

    fn ui_effects_tab(&mut self, ui: &mut egui::Ui) {
        ui.small(
            "Escolha um efeito pronto abaixo. Funciona offline e tem latência baixa (~30 ms).",
        );
        ui.add_space(2.0);
        let mut clicked = None;
        ui.horizontal_wrapped(|ui| {
            for (index, preset) in self.presets.iter().enumerate() {
                let selected = self.selected_preset == Some(index);
                if ui
                    .selectable_label(selected, egui::RichText::new(&preset.name).size(14.0))
                    .clicked()
                {
                    clicked = Some(index);
                }
            }
        });
        if let Some(index) = clicked {
            self.apply_preset(index);
            self.notice = None;
        }
        if self.selected_preset.is_none() {
            ui.small("Você está com ajustes manuais (fora dos presets).");
        }

        ui.collapsing(
            "Ajustes avançados de efeitos (pitch, timbre, gate, EQ, efeitos)",
            |ui| {
                self.ui_controls(ui);
            },
        );
        ui.collapsing("Meus presets (salvar, excluir, restaurar)", |ui| {
            self.ui_preset_manager(ui);
        });
    }

    fn ui_preset_manager(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_preset_name)
                    .hint_text("Nome do preset")
                    .desired_width(170.0),
            );
            if ui.button("Salvar preset atual").clicked() {
                self.save_current_as_preset();
            }
            if ui
                .add_enabled(
                    self.selected_preset.is_some() && self.presets.len() > 1,
                    egui::Button::new("Excluir selecionado"),
                )
                .clicked()
            {
                self.delete_selected_preset();
            }
            if ui.button("Restaurar padrões").clicked() {
                self.restore_default_presets();
            }
        });
        if let Some(notice) = &self.notice {
            ui.small(notice);
        }
    }

    fn ui_ai_tab(&mut self, ui: &mut egui::Ui) {
        ui.small(
            "Transforma sua voz em outra voz usando IA local (RVC). O modo padrão prioriza \
             qualidade (~0,6 s de atraso); para latência mínima use \"Efeitos de voz\" ou o \
             botão \"Latência mínima\".",
        );

        // Modelos básicos (ContentVec + RMVPE)
        if self.base_ready {
            ui.colored_label(
                egui::Color32::from_rgb(46, 160, 88),
                "✓ Modelos básicos de IA prontos",
            );
        } else {
            ui.colored_label(
                egui::Color32::from_rgb(200, 140, 30),
                "Para usar voz real, baixe primeiro os modelos básicos (~740 MB, só uma vez):",
            );
            if self.base_downloading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Baixando modelos básicos...");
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
            } else if ui.button("Baixar modelos básicos (~740 MB)").clicked() {
                self.start_base_download();
            }
            ui.small(
                "Grátis e de código aberto (ContentVec + RMVPE, licença MIT; SHA-256 verificado).",
            );
        }

        ui.add_space(4.0);

        // Vozes RVC instaladas
        let voices = self.rvc_models.clone();
        if voices.is_empty() {
            ui.label(egui::RichText::new("Nenhuma voz instalada ainda.").strong());
            ui.small(
                "Para adicionar uma voz, coloque uma pasta com dois arquivos (rvc.json e o modelo \
                 .onnx) na pasta de vozes. Use somente vozes suas ou com permissão.",
            );
            ui.horizontal(|ui| {
                if ui.button("Abrir pasta de vozes").clicked() {
                    open_folder(&self.models_root.join(vc_rvc::RVC_DIR));
                    self.rvc_notice = Some(format!(
                        "Pasta aberta: {}. Depois de colocar a voz, clique em \"Procurar vozes novamente\".",
                        self.models_root.join(vc_rvc::RVC_DIR).display()
                    ));
                }
                if ui.button("Procurar vozes novamente").clicked() {
                    self.rvc_models = vc_rvc::discover_rvc_models(&self.models_root);
                    self.rvc_notice = Some(format!("Vozes encontradas: {}.", self.rvc_models.len()));
                }
            });
        } else {
            ui.horizontal(|ui| {
                ui.label("Voz:");
                let mut new_selection = self.rvc_selected.clone();
                let selected_text = self
                    .rvc_selected
                    .as_ref()
                    .and_then(|id| voices.iter().find(|voice| voice.id == *id))
                    .map(|voice| voice.manifest.name.clone())
                    .unwrap_or_else(|| "Escolha uma voz...".to_string());
                egui::ComboBox::from_id_salt("rvc_voice_combo")
                    .selected_text(selected_text)
                    .width(320.0)
                    .show_ui(ui, |ui| {
                        for voice in &voices {
                            ui.selectable_value(
                                &mut new_selection,
                                Some(voice.id.clone()),
                                format!("{} ({})", voice.manifest.name, voice.id),
                            );
                        }
                    });
                if new_selection != self.rvc_selected {
                    self.rvc_selected = new_selection;
                    self.on_rvc_changed();
                }
                if ui.button("Abrir pasta").clicked() {
                    open_folder(&self.models_root.join(vc_rvc::RVC_DIR));
                }
                if ui.button("Atualizar").clicked() {
                    self.rvc_models = vc_rvc::discover_rvc_models(&self.models_root);
                    self.rvc_notice =
                        Some(format!("Vozes encontradas: {}.", self.rvc_models.len()));
                }
            });
        }

        // Voz selecionada: ajustes + status
        let selected_voice = self
            .rvc_selected
            .as_ref()
            .and_then(|id| self.rvc_models.iter().find(|voice| voice.id == *id))
            .cloned();
        if let Some(voice) = selected_voice {
            let manifest = voice.manifest.clone();
            ui.add_space(2.0);
            ui.small(format!("{} — {}", manifest.name, manifest.description));
            ui.collapsing("Ajustes da voz (IA)", |ui| {
                let transpose_changed = ui
                    .add(
                        egui::Slider::new(&mut self.rvc_transpose, -12.0..=12.0)
                            .text("Tom (transpose)")
                            .suffix(" st")
                            .step_by(1.0),
                    )
                    .changed();
                if transpose_changed {
                    self.mark_dirty();
                    if self.engine.is_some() {
                        self.restart_engine_if_running();
                    }
                }

                ui.horizontal(|ui| {
                    ui.label("Bloco de processamento:");
                    let current_ms = self.rvc_chunk_ms.unwrap_or(vc_rvc::DEFAULT_CHUNK_MS);
                    let mut new_ms = current_ms;
                    egui::ComboBox::from_id_salt("rvc_chunk_combo")
                        .selected_text(format!("{current_ms} ms"))
                        .width(130.0)
                        .show_ui(ui, |ui| {
                            for option in [100u32, 150, 200, 250, 300, 400, 500, 750, 1000] {
                                let label = match option {
                                    100 => "100 ms (mínima)".to_string(),
                                    300 => "300 ms (recomendado)".to_string(),
                                    other => format!("{other} ms"),
                                };
                                ui.selectable_value(&mut new_ms, option, label);
                            }
                        });
                    if new_ms != current_ms {
                        self.rvc_chunk_ms = Some(new_ms);
                        self.mark_dirty();
                        if self.engine.is_some() {
                            self.restart_engine_if_running();
                        }
                    }
                });
                ui.small(
                    "Menor = menos atraso (modo turbo, sem contexto extra); maior = mais \
                     contexto e qualidade. Blocos de 150 ms ou mais usam 300 ms de contexto à \
                     esquerda e alinhamento SOLA automático entre blocos.",
                );

                if ui
                    .button("Latência mínima (100 ms + efeitos neutros)")
                    .clicked()
                {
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
                        "Modo latência mínima ativado: bloco de 100 ms (turbo, sem contexto) e \
                         efeitos neutros."
                            .to_string(),
                    );
                    if self.engine.is_some() {
                        self.restart_engine_if_running();
                    }
                }
                if estimate_dsp_latency_ms(48_000.0, &self.params) > 0.5 {
                    ui.small(
                        "Dica: os efeitos de pitch/formants adicionam latência; use o botão acima \
                         ou o preset Natural para o mínimo.",
                    );
                }
            });

            if let Some(engine) = &self.engine {
                match engine.neural_stats() {
                    Some(stats) if stats.is_fallback() => {
                        ui.colored_label(
                            egui::Color32::from_rgb(200, 140, 30),
                            format!(
                                "A voz IA caiu para os efeitos: {}",
                                stats.fallback_reason().unwrap_or("indisponível")
                            ),
                        );
                        if let Some(error) = stats.error() {
                            ui.small(format!("Detalhe técnico: {error}"));
                        }
                    }
                    Some(stats) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(46, 160, 88),
                            format!(
                                "✓ Voz IA ativa ({})",
                                engine.info.neural_backend.as_deref().unwrap_or("GPU/CPU")
                            ),
                        );
                        ui.small(format!(
                            "Blocos convertidos: {} · inferência média: {:.0} ms/bloco · falhas de áudio: {} amostras",
                            stats.frames_processed(),
                            stats.avg_inference_ms().unwrap_or(0.0),
                            stats.underrun_samples()
                        ));
                    }
                    None => {
                        if let Some(warning) = &engine.info.neural_warning {
                            ui.colored_label(
                                egui::Color32::from_rgb(200, 140, 30),
                                format!("Voz IA indisponível — usando só efeitos. {warning}"),
                            );
                        }
                    }
                }
            }
            ui.collapsing("Detalhes técnicos do modelo", |ui| {
                ui.small(format!(
                    "Saída {} Hz · hop {} · locutor {} · Licença: {} · Consentimento: {}",
                    manifest.sample_rate,
                    manifest.hop_length,
                    manifest.speaker_id,
                    manifest.license,
                    manifest.consent
                ));
                ui.small(format!("Pasta: {}", voice.dir.display()));
            });
        }

        if let Some(notice) = &self.rvc_notice {
            ui.small(notice);
        }
    }

    fn ui_neural(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Modelo neural de teste (demo em quadros)")
            .default_open(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Modelo neural:");
                    let mut new_selection = self.neural_selected.clone();
                    let models = self.models.clone();
                    let selected_text = self
                        .neural_selected
                        .as_ref()
                        .and_then(|id| self.models.iter().find(|model| model.id == *id))
                        .map(|model| format!("{} ({})", model.manifest.name, model.id))
                        .unwrap_or_else(|| "Desligado (só DSP)".to_string());
                    egui::ComboBox::from_id_salt("neural_model_combo")
                        .selected_text(selected_text)
                        .width(340.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut new_selection, None, "Desligado (só DSP)");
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
                        "(sem descrição)"
                    } else {
                        manifest.description.as_str()
                    };
                    ui.small(format!("{} — {}", manifest.name, description));
                    let rate = if manifest.sample_rate == 0 {
                        "qualquer taxa".to_string()
                    } else {
                        format!("{} Hz", manifest.sample_rate)
                    };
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
                    ui.small("Nenhum modelo selecionado: o áudio passa apenas pelo DSP.");
                }

                if self.rvc_selected.is_some() {
                    ui.small(
                        "O motor está usando a voz RVC selecionada na seção \"Voz neural real (RVC)\".",
                    );
                } else {
                    match &self.engine {
                        Some(engine) => match engine.neural_stats() {
                            Some(stats) if stats.is_fallback() => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(230, 180, 70),
                                    format!(
                                        "Fallback automático ativo: {}",
                                        stats.fallback_reason().unwrap_or("usando só o DSP")
                                    ),
                                );
                                if let Some(error) = stats.error() {
                                    ui.small(format!("Detalhe: {error}"));
                                }
                            }
                            Some(stats) => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(80, 200, 120),
                                    format!(
                                        "Neural ativo ({}): {}",
                                        engine.info.neural_backend.as_deref().unwrap_or("neural"),
                                        engine.info.neural_name.clone().unwrap_or_default()
                                    ),
                                );
                                let avg = stats
                                    .avg_inference_ms()
                                    .map(|ms| format!("{ms:.2} ms"))
                                    .unwrap_or_else(|| "—".to_string());
                                ui.small(format!(
                                    "Frames processados: {} | Inferência média por quadro: {} | Underruns: {} amostras",
                                    stats.frames_processed(),
                                    avg,
                                    stats.underrun_samples()
                                ));
                            }
                            None => {
                                if self.neural_selected.is_some()
                                    && let Some(warning) = &engine.info.neural_warning
                                {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(230, 180, 70),
                                        format!("Fallback para o DSP: {warning}"),
                                    );
                                }
                            }
                        },
                        None => {
                            ui.small("Inicie o motor para executar o modelo selecionado.");
                        }
                    }
                }

                if let Some(notice) = &self.neural_notice {
                    ui.small(notice);
                }
                ui.small(format!(
                    "Modelos ficam em {} — uma pasta por modelo com model.json + arquivo ONNX de \
                     quadro fixo [1, N] → [1, N]. O modelo demo embutido é um filtro sintético \
                     para testar o caminho; modelos reais de conversão de voz precisam ser \
                     adaptados a esse formato.",
                    self.models_root.display()
                ));
            });
    }

    fn start_cable_install(&mut self) {
        if self.cable_installing {
            return;
        }
        self.cable_installing = true;
        self.cable_notice = Some("Abrindo o instalador oficial do VB-Cable...".to_string());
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
                self.cable_notice = Some(if endpoints.is_installed() {
                    "VB-Cable instalado e detectado! Clique em Iniciar motor para enviar áudio."
                        .to_string()
                } else {
                    "Instalador do VB-Cable concluído. Reinicie o PC se o CABLE Input/Output ainda não aparecerem."
                        .to_string()
                });
            }
            Ok(Err(err)) => {
                self.cable_installing = false;
                self.cable_notice = Some(format!("Instalação do VB-Cable não concluída: {err}"));
            }
            Err(TryRecvError::Empty) => {
                self.cable_install_rx = Some(rx);
            }
            Err(TryRecvError::Disconnected) => {
                self.cable_installing = false;
                self.cable_notice = Some(
                    "Falha inesperada na instalação do VB-Cable (thread encerrada).".to_string(),
                );
            }
        }
    }

    fn output_goal(&self) -> OutputGoal {
        match &self.output_selected {
            None => OutputGoal::Speakers,
            Some(name) if self.cable_endpoints.playback.as_deref() == Some(name.as_str()) => {
                OutputGoal::VirtualMic
            }
            Some(_) => OutputGoal::Custom,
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
                    self.notice = Some(match real {
                        Some(name) => format!(
                            "O padrão do Windows está no CABLE Input (microfone virtual). O VoiceChanger vai tocar em \"{name}\". Para o som voltar em todos os apps, defina os alto-falantes como padrão no Windows ou reinicie o PC."
                        ),
                        None => "O padrão do Windows está no CABLE Input (microfone virtual). Defina um alto-falante/fone como padrão no Windows ou reinicie o PC.".to_string(),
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
            OutputGoal::Custom => return,
        }
        self.monitor = true;
        self.shared.monitor.store(true, Ordering::Relaxed);
        self.mark_dirty();
        self.restart_engine_if_running();
    }

    fn ui_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(egui::RichText::new("VoiceChanger").size(26.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let running = self.engine.is_some();
                let (color, text) = if running {
                    (egui::Color32::from_rgb(46, 160, 88), "● Ligado")
                } else {
                    (egui::Color32::GRAY, "● Desligado")
                };
                ui.colored_label(color, egui::RichText::new(text).strong());
            });
        });
        ui.label(
            "Mude sua voz em chamadas, jogos e gravações — tudo local no seu PC, sem conta e sem nuvem.",
        );
        if let Some(err) = &self.engine_error {
            ui.colored_label(
                egui::Color32::from_rgb(210, 80, 80),
                format!("Não foi possível usar o áudio: {err}"),
            );
        }
    }

    fn ui_step_output(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("2. Escolha para onde o som vai")
                .size(17.0)
                .strong(),
        );
        let goal = self.output_goal();
        let mut new_goal = goal;
        let has_cable = self.cable_endpoints.is_installed();
        ui.radio_value(
            &mut new_goal,
            OutputGoal::Speakers,
            egui::RichText::new("Ouvir no meu fone ou alto-falante").size(15.0),
        );
        let speaker_target = match &self.output_selected {
            Some(name) => name.clone(),
            None => self
                .default_output_name
                .clone()
                .unwrap_or_else(|| "dispositivo de som padrão do Windows".to_string()),
        };
        ui.small(format!(
            "   Vai tocar em: {speaker_target}. Use fones para evitar microfonia."
        ));
        if has_cable {
            ui.radio_value(
                &mut new_goal,
                OutputGoal::VirtualMic,
                egui::RichText::new("Usar como microfone no Discord, OBS ou jogos").size(15.0),
            );
            ui.small(
                "   O VoiceChanger vira um microfone virtual: no app escolhido, selecione \"CABLE Output (VB-Audio Virtual Cable)\" como microfone.",
            );
        } else {
            ui.add_enabled(
                false,
                egui::RadioButton::new(
                    false,
                    egui::RichText::new("Usar como microfone no Discord, OBS ou jogos").size(15.0),
                ),
            );
            ui.small("   Para isso, instale o microfone virtual gratuito (VB-Cable) abaixo.");
        }
        if goal == OutputGoal::Custom {
            ui.small(format!(
                "Dispositivo personalizado em uso: {} (altere em \"Avançado\").",
                self.output_selected.clone().unwrap_or_default()
            ));
        }
        if new_goal != goal && new_goal != OutputGoal::Custom {
            self.set_output_goal(new_goal);
        }

        if has_cable && goal == OutputGoal::VirtualMic {
            ui.add_space(2.0);
            ui.group(|ui| {
                let capture = self
                    .cable_endpoints
                    .capture
                    .clone()
                    .unwrap_or_else(|| "CABLE Output (VB-Audio Virtual Cable)".to_string());
                ui.colored_label(
                    egui::Color32::from_rgb(46, 160, 88),
                    egui::RichText::new("✓ Microfone virtual pronto").strong(),
                );
                ui.small(format!(
                    "No Discord/OBS/jogo: Configurações de voz → Microfone → \"{capture}\"."
                ));
                ui.small("Desative \"Ajustes de voz\" do Discord para ouvir o efeito puro.");
            });
        }

        if !has_cable {
            ui.add_space(4.0);
            ui.group(|ui| {
                ui.label(
                    egui::RichText::new("Quer usar como microfone? Instale o VB-Cable (grátis)")
                        .strong(),
                );
                if self.cable_installing {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            "Abrindo o instalador do VB-Cable... conclua a janela que abrir (aceite o administrador).",
                        );
                    });
                } else if ui.button("Instalar microfone virtual (VB-Cable)").clicked() {
                    self.start_cable_install();
                }
                ui.small(
                    "O instalador oficial da VB-Audio abre em uma janela própria; pode ser preciso reiniciar o PC depois. Depois, escolha a opção de microfone virtual acima.",
                );
                ui.small(
                    "VB-CABLE é donationware da VB-Audio — www.vb-cable.com. Considere apoiar o autor:",
                );
                ui.horizontal(|ui| {
                    ui.hyperlink_to("Site oficial", vc_cable::VB_CABLE_PAGE);
                    ui.hyperlink_to("Doar para a VB-Audio", vc_cable::VB_CABLE_DONATE_URL);
                });
            });
        }
        if let Some(msg) = &self.cable_notice {
            ui.small(msg);
        }
    }

    fn ui_primary_action(&mut self, ui: &mut egui::Ui) {
        let running = self.engine.is_some();
        let (label, color) = if running {
            (
                "Desligar VoiceChanger",
                egui::Color32::from_rgb(185, 70, 70),
            )
        } else {
            ("Ligar VoiceChanger", egui::Color32::from_rgb(46, 150, 88))
        };
        let button = egui::Button::new(
            egui::RichText::new(label)
                .size(19.0)
                .strong()
                .color(egui::Color32::WHITE),
        )
        .fill(color)
        .min_size(egui::vec2(ui.available_width(), 46.0));
        if ui.add(button).clicked() {
            if running {
                self.stop_engine();
            } else {
                self.start_engine();
            }
        }

        if let Some(engine) = &self.engine {
            let input_name = engine.info.input_name.clone();
            if self.output_goal() == OutputGoal::VirtualMic {
                let capture = self
                    .cable_endpoints
                    .capture
                    .clone()
                    .unwrap_or_else(|| "CABLE Output (VB-Audio Virtual Cable)".to_string());
                ui.small(format!(
                    "Capturando \"{input_name}\" e enviando para o microfone virtual. Selecione \"{capture}\" como microfone nos apps."
                ));
            } else {
                let output_name = engine.info.output_name.clone();
                ui.small(format!(
                    "Capturando \"{input_name}\" e tocando em \"{output_name}\"."
                ));
            }
            if self.rvc_tab && self.rvc_selected.is_some() {
                match engine.neural_stats() {
                    Some(stats) if stats.is_fallback() => {
                        ui.colored_label(
                            egui::Color32::from_rgb(200, 140, 30),
                            format!(
                                "A voz IA caiu para os efeitos: {}",
                                stats.fallback_reason().unwrap_or("indisponível")
                            ),
                        );
                    }
                    Some(_) => {
                        ui.colored_label(egui::Color32::from_rgb(46, 160, 88), "Voz IA ativa.");
                    }
                    None => {
                        if let Some(warning) = &engine.info.neural_warning {
                            ui.colored_label(
                                egui::Color32::from_rgb(200, 140, 30),
                                format!("Voz IA indisponível — usando só efeitos. {warning}"),
                            );
                        }
                    }
                }
            }
        }
        if let Some(notice) = &self.notice {
            ui.small(notice);
        }
    }

    fn ui_meters(&mut self, ui: &mut egui::Ui) {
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
            ui.label("Latência (callback → callback):");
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

        let device_text = format!(
            "Dispositivo (timestamps): entrada {} + saída {}",
            input_dev
                .map(|ms| format!("{ms:.1} ms"))
                .unwrap_or_else(|| "—".into()),
            output_dev
                .map(|ms| format!("{ms:.1} ms"))
                .unwrap_or_else(|| "—".into()),
        );
        ui.small(format!(
            "DSP estimado: ~{dsp_ms:.1} ms (pitch shifter / formant warper)"
        ));
        if neural_ms > 0.0 {
            ui.small(format!(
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
                ui.label("Total estimado (sem hardware):");
                ui.colored_label(
                    color,
                    egui::RichText::new(format!("{total:.1} ms")).strong(),
                );
            });
        }

        ui.label(format!(
            "Falhas de buffer (ring): {} · engasgos do dispositivo: {}",
            self.shared.xruns(),
            self.shared.device_xruns()
        ));

        let peak = self.shared.input_peak();
        let db = lin_to_db(peak).clamp(-80.0, 0.0);
        let fraction = ((db + 80.0) / 80.0).clamp(0.0, 1.0);
        ui.add(
            egui::ProgressBar::new(fraction)
                .text(format!("Entrada: {db:.1} dBFS"))
                .desired_width(ui.available_width()),
        );
    }

    fn ui_advanced(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Avançado e diagnóstico", |ui| {
            ui.label(egui::RichText::new("Dispositivo de saída do app").strong());
            ui.horizontal(|ui| {
                ui.label("Saída:");
                let mut new_selection = self.output_selected.clone();
                let devices = self.output_devices.clone();
                let selected_text = new_selection
                    .clone()
                    .unwrap_or_else(|| "Padrão do sistema".to_string());
                egui::ComboBox::from_id_salt("output_device_combo")
                    .selected_text(selected_text)
                    .width(360.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut new_selection, None, "Padrão do sistema");
                        for name in &devices {
                            ui.selectable_value(&mut new_selection, Some(name.clone()), name);
                        }
                    });
                if ui.button("Atualizar lista").clicked() {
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
                    format!(
                        "\"{selected}\" não está disponível agora; o motor usa a saída padrão enquanto isso."
                    ),
                );
            }
            let monitor_changed = ui
                .checkbox(
                    &mut self.monitor,
                    "Ativar saída de áudio (enviar o som processado para o dispositivo de saída)",
                )
                .changed();
            if monitor_changed {
                self.shared.monitor.store(self.monitor, Ordering::Relaxed);
                self.mark_dirty();
            }
            if let Some(engine) = &self.engine {
                let i = &engine.info;
                ui.small(format!(
                    "Captura: {} ({} Hz, {} ch, {}) | Saída: {} ({} Hz, {} ch, {})",
                    i.input_name,
                    i.input_rate,
                    i.input_channels,
                    i.input_format,
                    i.output_name,
                    i.output_rate,
                    i.output_channels,
                    i.output_format
                ));
            }
            if let Some(err) = &self.engine_error {
                ui.colored_label(
                    egui::Color32::from_rgb(210, 80, 80),
                    format!("Motor: {err}"),
                );
            }
            ui.separator();
            ui.label(egui::RichText::new("Medições").strong());
            self.ui_meters(ui);
            ui.separator();
            self.ui_neural(ui);
            ui.separator();
            ui.small(format!(
                "Atalhos globais: Ctrl+Alt+1…8 = presets, Ctrl+Alt+M = ativar/desativar saída ({} registrados).",
                self.hotkeys_registered
            ));
            ui.small(format!("Seus dados ficam em {}.", self.data_dir.display()));
        });
    }

    fn ui_controls(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        egui::CollapsingHeader::new("Voz (pitch e formantes)")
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
                            .text("Formants (timbre)")
                            .suffix(" st")
                            .step_by(0.5),
                    )
                    .changed();
                ui.small(
                    "Pitch muda o tom. Formants mudam o 'tamanho' aparente da voz, \
                     de forma independente (ex.: pitch +4 e formants +2).",
                );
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

        egui::CollapsingHeader::new("EQ (timbre)").show(ui, |ui| {
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.eq_low_db, -12.0..=12.0)
                        .text("Graves (250 Hz)")
                        .suffix(" dB"),
                )
                .changed();
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.eq_mid_db, -12.0..=12.0)
                        .text("Presença (2,5 kHz)")
                        .suffix(" dB"),
                )
                .changed();
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.eq_high_db, -12.0..=12.0)
                        .text("Agudos (6 kHz)")
                        .suffix(" dB"),
                )
                .changed();
        });

        egui::CollapsingHeader::new("Efeitos")
            .default_open(true)
            .show(ui, |ui| {
                changed |= ui
                    .add(
                        egui::Slider::new(&mut self.params.drive_db, 0.0..=24.0)
                            .text("Drive (saturação)")
                            .suffix(" dB"),
                    )
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut self.params.robot_mix, 0.0..=1.0)
                            .text("Robô (ring-mod 55 Hz)")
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

        egui::CollapsingHeader::new("Saída").show(ui, |ui| {
            changed |= ui
                .add(
                    egui::Slider::new(&mut self.params.gain_db, -24.0..=12.0)
                        .text("Ganho de saída")
                        .suffix(" dB"),
                )
                .changed();
        });

        if changed {
            self.selected_preset = None;
            self.shared.params.store(&self.params);
            self.mark_dirty();
        }
        ui.small(
            "Alterações manuais viram um ajuste manual; use \"Salvar preset atual\" para guardar.",
        );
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

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    self.ui_header(ui);
                    ui.add_space(8.0);
                    ui.group(|ui| {
                        ui.set_width(ui.available_width());
                        self.ui_step_voice(ui);
                    });
                    ui.add_space(8.0);
                    ui.group(|ui| {
                        ui.set_width(ui.available_width());
                        self.ui_step_output(ui);
                    });
                    ui.add_space(12.0);
                    self.ui_primary_action(ui);
                    ui.add_space(10.0);
                    self.ui_advanced(ui);
                });
        });
    }

    fn on_exit(&mut self) {
        self.persist_settings();
    }
}
