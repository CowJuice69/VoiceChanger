//! System tray icon: quick menu (show window, turn the voice changer on/off,
//! mute the output, quit) and left-click to bring the window back.
//!
//! The tray is created on the main (winit/eframe) thread so its hidden window
//! shares the running message loop, and its events are polled on the UI
//! thread from `App::logic` (eframe keeps calling it, throttled, while the
//! window is hidden or minimized; `App::ui` is skipped when minimized).

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::WINDOW_ICON_RGBA;
use crate::WINDOW_ICON_SIZE;
use crate::i18n::Lang;

/// Commands produced by the tray icon and its context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    /// Bring the main window back (left click or "Show window").
    Show,
    /// Turn VoiceChanger on/off (or cancel a pending load).
    ToggleEngine,
    /// Mute/unmute the output (emergency mute).
    ToggleOutput,
    /// Exit the application.
    Quit,
}

/// Localized tray menu labels and tooltip for the current engine state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayTexts {
    pub show: String,
    pub toggle_engine: String,
    pub toggle_output: String,
    pub quit: String,
    pub tooltip: String,
}

/// Builds the tray labels and tooltip for the active language and state.
pub fn tray_texts(lang: Lang, running: bool, starting: bool, monitor: bool) -> TrayTexts {
    let toggle_engine = if starting {
        lang.t("Cancel loading", "Cancelar carregamento")
    } else if running {
        lang.t("Turn Off VoiceChanger", "Desligar VoiceChanger")
    } else {
        lang.t("Turn On VoiceChanger", "Ligar VoiceChanger")
    };
    let toggle_output = if monitor {
        lang.t("Mute output", "Silenciar saída")
    } else {
        lang.t("Unmute output", "Reativar saída")
    };
    let status = if starting {
        lang.t("loading", "carregando")
    } else if running && monitor {
        lang.t("on", "ligado")
    } else if running {
        lang.t("on (muted)", "ligado (mudo)")
    } else {
        lang.t("off", "desligado")
    };
    TrayTexts {
        show: lang.t("Show window", "Mostrar janela").to_string(),
        toggle_engine: toggle_engine.to_string(),
        toggle_output: toggle_output.to_string(),
        quit: lang.t("Quit", "Sair").to_string(),
        tooltip: format!("VoiceChanger — {status}"),
    }
}

/// Owns the tray icon and its menu items while the app runs. Dropping it
/// removes the icon from the notification area.
pub struct Tray {
    icon: TrayIcon,
    show: MenuItem,
    toggle_engine: MenuItem,
    toggle_output: MenuItem,
    quit: MenuItem,
    last: Option<TrayTexts>,
}

impl Tray {
    /// Creates the tray icon and its context menu (English labels initially).
    pub fn new(lang: Lang) -> Result<Self, String> {
        let texts = tray_texts(lang, false, false, true);
        let show = MenuItem::new(&texts.show, true, None);
        let toggle_engine = MenuItem::new(&texts.toggle_engine, true, None);
        let toggle_output = MenuItem::new(&texts.toggle_output, true, None);
        let quit = MenuItem::new(&texts.quit, true, None);
        let separator_a = PredefinedMenuItem::separator();
        let separator_b = PredefinedMenuItem::separator();
        let menu = Menu::new();
        menu.append_items(&[
            &show,
            &separator_a,
            &toggle_engine,
            &toggle_output,
            &separator_b,
            &quit,
        ])
        .map_err(|err| format!("could not build the tray menu: {err}"))?;
        let icon = Icon::from_rgba(
            WINDOW_ICON_RGBA.to_vec(),
            WINDOW_ICON_SIZE,
            WINDOW_ICON_SIZE,
        )
        .map_err(|err| format!("invalid tray icon: {err}"))?;
        let icon = TrayIconBuilder::new()
            .with_id("voicechanger-tray")
            // Same GUID as the installer AppId: stable tray identity across versions.
            .with_guid(0x7E3B_6E64_2E9A_4A2E_9E4C_6B1F_2E3A_9C57)
            .with_tooltip(&texts.tooltip)
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .build()
            .map_err(|err| format!("could not create the tray icon: {err}"))?;
        Ok(Self {
            icon,
            show,
            toggle_engine,
            toggle_output,
            quit,
            last: Some(texts),
        })
    }

    /// Updates the menu labels and tooltip when the language or state changed.
    pub fn update(&mut self, lang: Lang, running: bool, starting: bool, monitor: bool) {
        let texts = tray_texts(lang, running, starting, monitor);
        if self.last.as_ref() == Some(&texts) {
            return;
        }
        self.show.set_text(&texts.show);
        self.toggle_engine.set_text(&texts.toggle_engine);
        self.toggle_output.set_text(&texts.toggle_output);
        self.quit.set_text(&texts.quit);
        let _ = self.icon.set_tooltip(Some(texts.tooltip.as_str()));
        self.last = Some(texts);
    }

    /// Drains pending tray/menu events without blocking.
    pub fn poll(&self) -> Vec<TrayCommand> {
        let mut commands = Vec::new();
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => commands.push(TrayCommand::Show),
                _ => {}
            }
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let id = event.id();
            if id == self.show.id() {
                commands.push(TrayCommand::Show);
            } else if id == self.toggle_engine.id() {
                commands.push(TrayCommand::ToggleEngine);
            } else if id == self.toggle_output.id() {
                commands.push(TrayCommand::ToggleOutput);
            } else if id == self.quit.id() {
                commands.push(TrayCommand::Quit);
            }
        }
        commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_texts_follow_language_and_state() {
        let idle = tray_texts(Lang::En, false, false, true);
        assert_eq!(idle.show, "Show window");
        assert_eq!(idle.toggle_engine, "Turn On VoiceChanger");
        assert_eq!(idle.toggle_output, "Mute output");
        assert_eq!(idle.quit, "Quit");
        assert_eq!(idle.tooltip, "VoiceChanger — off");

        let running = tray_texts(Lang::En, true, false, true);
        assert_eq!(running.toggle_engine, "Turn Off VoiceChanger");
        assert_eq!(running.tooltip, "VoiceChanger — on");

        let muted = tray_texts(Lang::En, true, false, false);
        assert_eq!(muted.toggle_output, "Unmute output");
        assert_eq!(muted.tooltip, "VoiceChanger — on (muted)");

        let loading = tray_texts(Lang::En, false, true, true);
        assert_eq!(loading.toggle_engine, "Cancel loading");
        assert_eq!(loading.tooltip, "VoiceChanger — loading");

        let pt = tray_texts(Lang::Pt, true, false, true);
        assert_eq!(pt.show, "Mostrar janela");
        assert_eq!(pt.toggle_engine, "Desligar VoiceChanger");
        assert_eq!(pt.toggle_output, "Silenciar saída");
        assert_eq!(pt.quit, "Sair");
        assert_eq!(pt.tooltip, "VoiceChanger — ligado");
        assert_ne!(pt, running);
    }
}
