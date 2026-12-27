//! Tiny localization helper for the home screen.
//!
//! English is the default and Brazilian Portuguese can be selected in the
//! footer; the choice is persisted in `settings.json` (`"language": "en"` or
//! `"pt"`). Strings live next to the widget that shows them: `lang.t(en, pt)`
//! returns the English literal or the Portuguese translation.

/// UI language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    Pt,
}

impl Lang {
    /// Parses a saved language code (`None` or anything unknown = English).
    pub fn from_code(code: Option<&str>) -> Self {
        match code.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("pt" | "pt-br" | "portugues" | "português") => Self::Pt,
            _ => Self::En,
        }
    }

    /// Code persisted in `settings.json`.
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Pt => "pt",
        }
    }

    pub fn is_pt(self) -> bool {
        matches!(self, Self::Pt)
    }

    /// Returns the English string, or the Portuguese one when `Pt` is active.
    pub fn t(self, en: &'static str, pt: &'static str) -> &'static str {
        match self {
            Self::En => en,
            Self::Pt => pt,
        }
    }

    /// Display name for a preset chip in the current language. Built-in
    /// presets have canonical English names; user presets keep their own text.
    pub fn preset_name(self, name: &str) -> String {
        if self == Self::Pt {
            match name {
                "High" => return "Agudo".to_string(),
                "Deep" => return "Grave".to_string(),
                "Monster" => return "Monstro".to_string(),
                "Radio" => return "Rádio".to_string(),
                "Robot" => return "Robô".to_string(),
                "Cave" => return "Caverna".to_string(),
                "Megaphone" => return "Megafone".to_string(),
                _ => {}
            }
        }
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_unknown_falls_back_to_english() {
        assert_eq!(Lang::from_code(None), Lang::En);
        assert_eq!(Lang::from_code(Some("xx")), Lang::En);
        assert_eq!(Lang::from_code(Some("EN")), Lang::En);
        assert_eq!(Lang::from_code(Some("pt")), Lang::Pt);
        assert_eq!(Lang::from_code(Some(" pt-BR ")), Lang::Pt);
        assert_eq!(Lang::En.code(), "en");
        assert_eq!(Lang::Pt.code(), "pt");
    }

    #[test]
    fn picks_strings_and_localizes_builtin_presets_only() {
        assert_eq!(Lang::En.t("Off", "Desligado"), "Off");
        assert_eq!(Lang::Pt.t("Off", "Desligado"), "Desligado");
        assert_eq!(Lang::En.preset_name("Monster"), "Monster");
        assert_eq!(Lang::Pt.preset_name("Monster"), "Monstro");
        assert_eq!(Lang::Pt.preset_name("My preset"), "My preset");
    }
}
