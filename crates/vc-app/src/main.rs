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
            .with_inner_size([720.0, 960.0])
            .with_min_inner_size([600.0, 720.0]),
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
        let rvc_chunk_ms = settings.rvc_chunk_ms.map(|ms| ms.clamp(200, 1500));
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

        let params = settings.current.to_dsp();
        let selected_preset = settings
            .selected_preset
            .as_ref()
            .and_then(|name| presets.iter().position(|p| p.name == *name))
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
                self.shared.monitor.store(self.monitor, Ordering::Relaxed);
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

    fn ui_rvc(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Voz neural real (RVC ONNX + DirectML)")
            .default_open(true)
            .show(ui, |ui| {
                ui.small(
                    "Converte o timbre para uma voz RVC v2 (40/48 kHz) usando ContentVec + RMVPE + \
                     gerador ONNX. Processa em blocos curtos (padrão 100 ms) com overlap-add e \
                     fallback automático para o DSP se algo falhar. Para a menor latência possível, \
                     use o modo \"Latência mínima\" (bloco de 100 ms + preset Natural).",
                );

                let base_dir = self.models_root.join(vc_rvc::BASE_DIR);
                if self.base_ready {
                    ui.colored_label(
                        egui::Color32::from_rgb(80, 200, 120),
                        "Modelos base (ContentVec + RMVPE): prontos e verificados.",
                    );
                } else {
                    ui.colored_label(
                        egui::Color32::from_rgb(230, 180, 70),
                        format!(
                            "Modelos base ausentes ou incompletos em {} (~740 MB).",
                            base_dir.display()
                        ),
                    );
                    if self.base_downloading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Baixando modelos base...");
                        });
                        if let Ok(progress) = self.base_download_progress.lock() {
                            let (name, done, total) = (progress.0.clone(), progress.1, progress.2);
                            let frac = if total > 0 {
                                done as f32 / total as f32
                            } else {
                                0.0
                            };
                            ui.add(
                                egui::ProgressBar::new(frac.clamp(0.0, 1.0)).text(format!(
                                    "{name}: {:.1} / {:.1} MB",
                                    done as f64 / 1_000_000.0,
                                    total as f64 / 1_000_000.0
                                )),
                            );
                        }
                    } else if ui.button("Baixar modelos base (~740 MB)").clicked() {
                        self.start_base_download();
                    }
                    ui.small(
                        "Origem: huggingface.co/ohnoitsaninja/rvc-base-onnx e huggingface.co/ozada/onnx_rvc \
                         (repositórios com licença MIT; SHA-256 fixado no código).",
                    );
                }

                ui.horizontal(|ui| {
                    ui.label("Voz RVC:");
                    let mut new_selection = self.rvc_selected.clone();
                    let voices = self.rvc_models.clone();
                    let selected_text = self
                        .rvc_selected
                        .as_ref()
                        .and_then(|id| self.rvc_models.iter().find(|voice| voice.id == *id))
                        .map(|voice| format!("{} ({})", voice.manifest.name, voice.id))
                        .unwrap_or_else(|| "Desligado".to_string());
                    egui::ComboBox::from_id_salt("rvc_voice_combo")
                        .selected_text(selected_text)
                        .width(340.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut new_selection, None, "Desligado");
                            for voice in &voices {
                                ui.selectable_value(
                                    &mut new_selection,
                                    Some(voice.id.clone()),
                                    format!("{} ({})", voice.manifest.name, voice.id),
                                );
                            }
                        });
                    if ui.button("Reescanear vozes").clicked() {
                        self.rvc_models = vc_rvc::discover_rvc_models(&self.models_root);
                        self.rvc_notice = Some(format!(
                            "Vozes encontradas: {} (pasta {}).",
                            self.rvc_models.len(),
                            self.models_root.join(vc_rvc::RVC_DIR).display()
                        ));
                    }
                    if new_selection != self.rvc_selected {
                        self.rvc_selected = new_selection;
                        self.on_rvc_changed();
                    }
                });

                let transpose_changed = ui
                    .add(
                        egui::Slider::new(&mut self.rvc_transpose, -12.0..=12.0)
                            .text("Transpose (f0_up_key)")
                            .suffix(" st")
                            .step_by(1.0),
                    )
                    .changed();
                if transpose_changed {
                    self.mark_dirty();
                    if self.rvc_selected.is_some() && self.engine.is_some() {
                        self.restart_engine_if_running();
                    }
                }

                ui.horizontal(|ui| {
                    ui.label("Bloco de processamento:");
                    let current_ms = self.rvc_chunk_ms.unwrap_or(vc_rvc::DEFAULT_CHUNK_MS);
                    let mut new_ms = current_ms;
                    egui::ComboBox::from_id_salt("rvc_chunk_combo")
                        .selected_text(format!("{current_ms} ms"))
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for option in [100u32, 150, 200, 250, 300, 400, 500, 750, 1000] {
                                ui.selectable_value(&mut new_ms, option, format!("{option} ms"));
                            }
                        });
                    if new_ms != current_ms {
                        self.rvc_chunk_ms = Some(new_ms);
                        self.mark_dirty();
                        if self.rvc_selected.is_some() && self.engine.is_some() {
                            self.restart_engine_if_running();
                        }
                    }
                    ui.small(
                        "100 ms = menor latência (menos contexto); blocos maiores = mais estável e melhor qualidade.",
                    );
                });

                if ui
                    .button("Latência mínima (bloco 100 ms + DSP neutro / preset Natural)")
                    .clicked()
                {
                    self.rvc_chunk_ms = Some(100);
                    if let Some(index) = self
                        .presets
                        .iter()
                        .position(|preset| preset.name == "Natural")
                    {
                        self.params = self.presets[index].to_dsp();
                        self.selected_preset = Some(index);
                    } else {
                        self.params = DspParams::default();
                        self.selected_preset = None;
                    }
                    self.shared.params.store(&self.params);
                    self.mark_dirty();
                    self.rvc_notice = Some(
                        "Modo latência mínima: bloco de 100 ms e preset Natural (DSP sem pitch/formant). \
                         Se a voz ficar áspera/instável, aumente o bloco ou teste presets com pitch."
                            .to_string(),
                    );
                    if self.rvc_selected.is_some() && self.engine.is_some() {
                        self.restart_engine_if_running();
                    }
                }
                if self.rvc_selected.is_some() {
                    let dsp_rate = self
                        .engine
                        .as_ref()
                        .map(|engine| engine.info.input_rate as f32)
                        .unwrap_or(48_000.0);
                    let dsp_extra = estimate_dsp_latency_ms(dsp_rate, &self.params);
                    if dsp_extra > 0.5 {
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 180, 70),
                            format!(
                                "O DSP atual adiciona ~{dsp_extra:.0} ms (pitch/formant). Use o botão \
                                 \"Latência mínima\" ou o preset Natural para zerar isso."
                            ),
                        );
                    }
                }

                if let Some(voice) = self
                    .rvc_selected
                    .as_ref()
                    .and_then(|id| self.rvc_models.iter().find(|voice| voice.id == *id))
                {
                    let manifest = &voice.manifest;
                    ui.small(format!("{} — {}", manifest.name, manifest.description));
                    ui.small(format!(
                        "Saída {} Hz, hop {} (RVC 100 fps), speaker {} | Licença: {} | Consentimento: {}",
                        manifest.sample_rate,
                        manifest.hop_length,
                        manifest.speaker_id,
                        manifest.license,
                        manifest.consent
                    ));
                } else {
                    ui.small(
                        "Nenhuma voz selecionada. Coloque vozes em %APPDATA%\\VoiceChanger\\models\\rvc\\<id>\\ \
                         com rvc.json + o ONNX do gerador (vozes não são baixadas automaticamente).",
                    );
                }

                if self.rvc_selected.is_some() {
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
                                        "RVC ativo ({}): {}",
                                        engine.info.neural_backend.as_deref().unwrap_or("neural"),
                                        engine.info.neural_name.clone().unwrap_or_default()
                                    ),
                                );
                                let avg = stats
                                    .avg_inference_ms()
                                    .map(|ms| format!("{ms:.0} ms"))
                                    .unwrap_or_else(|| "—".to_string());
                                ui.small(format!(
                                    "Blocos convertidos: {} | Inferência média por bloco: {} | Underruns: {} amostras | Latência de bloco: ~{:.0} ms",
                                    stats.frames_processed(),
                                    avg,
                                    stats.underrun_samples(),
                                    engine.info.neural_latency_ms.unwrap_or(0.0)
                                ));
                            }
                            None => {
                                if let Some(warning) = &engine.info.neural_warning {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(230, 180, 70),
                                        format!("Fallback para o DSP: {warning}"),
                                    );
                                }
                            }
                        },
                        None => {
                            ui.small("Clique em Iniciar motor para usar a voz RVC selecionada.");
                        }
                    }
                }
                if let Some(notice) = &self.rvc_notice {
                    ui.small(notice);
                }
            });
    }

    fn ui_neural(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Motor neural (opcional, ONNX)")
            .default_open(true)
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

    fn detect_cable(&self) -> CableEndpoints {
        vc_cable::detect_endpoints(&self.output_devices, &self.input_devices)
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

    fn use_cable_output(&mut self) {
        let endpoints = self.detect_cable();
        let Some(playback) = endpoints.playback.clone() else {
            self.cable_notice = Some(
                "CABLE Input não encontrado. Instale o VB-Cable (ou reinicie o PC).".to_string(),
            );
            return;
        };
        let capture_name = endpoints
            .capture
            .clone()
            .unwrap_or_else(|| "CABLE Output (VB-Audio Virtual Cable)".to_string());
        self.output_selected = Some(playback.clone());
        self.monitor = true;
        self.shared.monitor.store(true, Ordering::Relaxed);
        self.mark_dirty();
        if self.engine.is_some() {
            self.engine = None;
        }
        self.start_engine();
        self.cable_notice = Some(format!(
            "Saída do app → \"{playback}\". Agora selecione \"{capture_name}\" como microfone no Discord/jogo."
        ));
    }

    fn ui_engine(&mut self, ui: &mut egui::Ui) {
        let running = self.engine.is_some();

        ui.horizontal(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new("Iniciar motor"))
                .clicked()
            {
                self.start_engine();
            }
            if ui
                .add_enabled(running, egui::Button::new("Parar"))
                .clicked()
            {
                self.stop_engine();
            }
            let (color, text) = if running {
                (egui::Color32::from_rgb(80, 200, 120), "Motor ativo")
            } else {
                (egui::Color32::GRAY, "Motor parado")
            };
            ui.colored_label(color, text);
        });

        ui.horizontal(|ui| {
            ui.label("Saída do app:");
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
                egui::Color32::from_rgb(230, 180, 70),
                format!(
                    "\"{selected}\" não está disponível agora; o motor usa a saída padrão enquanto isso."
                ),
            );
        }

        if let Some(engine) = &self.engine {
            let i = &engine.info;
            ui.small(format!(
                "Captura: {} ({} Hz, {} ch, {})",
                i.input_name, i.input_rate, i.input_channels, i.input_format
            ));
            ui.small(format!(
                "Saída em uso: {} ({} Hz, {} ch, {})",
                i.output_name, i.output_rate, i.output_channels, i.output_format
            ));
            if i.input_rate != i.output_rate {
                ui.small(format!(
                    "Taxas diferentes: reamostrando {} Hz -> {} Hz",
                    i.input_rate, i.output_rate
                ));
            }
        }

        if let Some(err) = &self.engine_error {
            ui.colored_label(egui::Color32::from_rgb(230, 90, 90), err);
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
                "Neural estimado: ~{neural_ms:.1} ms (bloco + folga) + ~{neural_inference_ms:.1} ms de inferência média (+ ~20 ms de lookahead no RVC)"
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

        ui.label(format!("XRuns: {}", self.shared.xruns()));

        let peak = self.shared.input_peak();
        let db = lin_to_db(peak).clamp(-80.0, 0.0);
        let fraction = ((db + 80.0) / 80.0).clamp(0.0, 1.0);
        ui.add(
            egui::ProgressBar::new(fraction)
                .text(format!("Entrada: {db:.1} dBFS"))
                .desired_width(ui.available_width()),
        );
    }

    fn ui_cable(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Microfone virtual (VB-Cable)")
            .default_open(true)
            .show(ui, |ui| {
                let endpoints = self.cable_endpoints.clone();

                ui.horizontal(|ui| {
                    ui.label("CABLE Input (reprodução):");
                    match &endpoints.playback {
                        Some(name) => {
                            ui.colored_label(
                                egui::Color32::from_rgb(80, 200, 120),
                                format!("encontrado — {name}"),
                            );
                        }
                        None => {
                            ui.label("não encontrado");
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("CABLE Output (gravação):");
                    match &endpoints.capture {
                        Some(name) => {
                            ui.colored_label(
                                egui::Color32::from_rgb(80, 200, 120),
                                format!("encontrado — {name}"),
                            );
                        }
                        None => {
                            ui.label("não encontrado");
                        }
                    }
                });

                ui.small(
                    "VB-CABLE é donationware da VB-Audio — origem www.vb-cable.com. \
                     Todas as contribuições são bem-vindas.",
                );
                ui.horizontal(|ui| {
                    ui.hyperlink_to("Site oficial", vc_cable::VB_CABLE_PAGE);
                    ui.hyperlink_to("Doar / apoiar a VB-Audio", vc_cable::VB_CABLE_DONATE_URL);
                });

                if !endpoints.is_installed() {
                    if endpoints.any() {
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 180, 70),
                            "VB-Cable parece instalado parcialmente. Reinicie o PC para os dois \
                             endpoints aparecerem.",
                        );
                    }

                    if self.cable_installing {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                "Aguardando o instalador oficial do VB-Cable... conclua a janela \
                                 dele (aceite o pedido de administrador).",
                            );
                        });
                    } else if ui.button("Instalar VB-Cable").clicked() {
                        self.start_cable_install();
                    }
                    ui.small(
                        "Abre o instalador oficial da VB-Audio com a janela dele (requer \
                         administrador). Depois de instalar, reinicie o PC se os dispositivos não \
                         aparecerem.",
                    );
                } else {
                    let playback = endpoints.playback.clone().unwrap_or_default();
                    let capture = endpoints.capture.clone().unwrap_or_default();
                    let routed = self.output_selected.as_deref() == Some(playback.as_str());
                    let running = self.engine.is_some();
                    let active = routed && running && self.monitor;

                    ui.add_space(2.0);
                    ui.label(egui::RichText::new("Usar como microfone virtual").strong());
                    self.cable_step(ui, 1, true, "VB-Cable instalado e detectado");
                    self.cable_step(
                        ui,
                        2,
                        active,
                        "VoiceChanger enviando o áudio processado para o CABLE Input",
                    );
                    ui.label(format!(
                        "3. No Discord, OBS ou jogo, selecione \"{capture}\" como microfone."
                    ));

                    ui.horizontal(|ui| {
                        let label = if routed {
                            "Usar VB-Cable como saída e (re)iniciar motor"
                        } else {
                            "Usar VB-Cable como saída"
                        };
                        if ui.button(label).clicked() {
                            self.use_cable_output();
                        }
                        if routed && running && !active && ui.button("Ativar saída").clicked() {
                            self.monitor = true;
                            self.shared.monitor.store(true, Ordering::Relaxed);
                            self.mark_dirty();
                        }
                    });
                    ui.small(
                        "O áudio vai para o CABLE Input e sai no CABLE Output como se fosse um \
                         microfone. Para ouvir a si mesmo, use o teste de microfone do app de \
                         destino ou selecione outra saída aqui.",
                    );
                }

                if let Some(message) = &self.cable_notice {
                    ui.small(message);
                }
            });
    }

    fn cable_step(&self, ui: &mut egui::Ui, number: usize, done: bool, text: &str) {
        ui.horizontal(|ui| {
            let (mark, color) = if done {
                ("✓", egui::Color32::from_rgb(80, 200, 120))
            } else {
                ("•", egui::Color32::from_rgb(230, 180, 70))
            };
            ui.colored_label(color, mark);
            ui.label(format!("{number}. {text}"));
        });
    }

    fn ui_presets(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Presets").strong());
        let mut clicked = None;
        ui.horizontal_wrapped(|ui| {
            for (index, preset) in self.presets.iter().enumerate() {
                let selected = self.selected_preset == Some(index);
                if ui.selectable_label(selected, &preset.name).clicked() {
                    clicked = Some(index);
                }
            }
        });
        if let Some(index) = clicked {
            self.apply_preset(index);
            self.notice = None;
        }
        if self.selected_preset.is_none() {
            ui.small("Ajuste manual (nenhum preset selecionado)");
        }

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

        if self.last_device_refresh.elapsed() >= DEVICE_REFRESH_INTERVAL {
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
            ui.heading("VoiceChanger");
            ui.label("Fase 4 — RVC ONNX em tempo real (DirectML), VB-Cable, DSP completo e presets persistentes");
            ui.add_space(4.0);

            egui::ScrollArea::vertical()
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    self.ui_engine(ui);
                    ui.add_space(2.0);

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

                    ui.separator();
                    self.ui_cable(ui);
                    ui.separator();
                    self.ui_neural(ui);
                    ui.separator();
                    self.ui_rvc(ui);
                    ui.separator();
                    self.ui_meters(ui);
                    ui.separator();
                    self.ui_presets(ui);
                    ui.separator();
                    self.ui_controls(ui);

                    ui.add_space(6.0);
                    ui.separator();
                    ui.small(format!(
                        "Atalhos globais: Ctrl+Alt+1…{HOTKEY_PRESET_SLOTS} = presets, Ctrl+Alt+M = ativar/desativar saída ({} registrados). Dados em {}",
                        self.hotkeys_registered,
                        self.data_dir.display()
                    ));
                    ui.small(
                        "Backend neural auto: DirectML (GPU) → ONNX Runtime (CPU) → tract (CPU), com fallback automático para o DSP se o modelo ou a voz RVC falharem ou não acompanharem o tempo real.",
                    );
                });
        });
    }

    fn on_exit(&mut self) {
        self.persist_settings();
    }
}
