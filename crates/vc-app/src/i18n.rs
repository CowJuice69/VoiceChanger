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
    /// presets have canonical English names; older builds saved the localized
    /// names in `presets.json`, so both directions are mapped. User presets
    /// keep their own text.
    pub fn preset_name(self, name: &str) -> String {
        match self {
            Self::Pt => match name {
                "High" => "Agudo".to_string(),
                "Deep" => "Grave".to_string(),
                "Monster" => "Monstro".to_string(),
                "Radio" | "Rádio" => "Rádio".to_string(),
                "Robot" | "Robô" => "Robô".to_string(),
                "Cave" => "Caverna".to_string(),
                "Megaphone" => "Megafone".to_string(),
                "Baby" | "Bebe" => "Bebê".to_string(),
                "Woman" => "Mulher".to_string(),
                other => other.to_string(),
            },
            Self::En => match name {
                "Agudo" => "High".to_string(),
                "Grave" => "Deep".to_string(),
                "Monstro" => "Monster".to_string(),
                "Rádio" | "Radio" => "Radio".to_string(),
                "Robô" | "Robo" => "Robot".to_string(),
                "Caverna" => "Cave".to_string(),
                "Megafone" => "Megaphone".to_string(),
                "Bebê" | "Bebe" => "Baby".to_string(),
                "Mulher" => "Woman".to_string(),
                other => other.to_string(),
            },
        }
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
        // Portuguese built-in names saved by older builds are shown in English.
        assert_eq!(Lang::En.preset_name("Agudo"), "High");
        assert_eq!(Lang::En.preset_name("Grave"), "Deep");
        assert_eq!(Lang::En.preset_name("Monstro"), "Monster");
        assert_eq!(Lang::En.preset_name("Rádio"), "Radio");
        assert_eq!(Lang::En.preset_name("Robô"), "Robot");
        assert_eq!(Lang::En.preset_name("Caverna"), "Cave");
        assert_eq!(Lang::En.preset_name("Megafone"), "Megaphone");
        // Already localized names stay localized in Portuguese.
        assert_eq!(Lang::Pt.preset_name("Agudo"), "Agudo");
        assert_eq!(Lang::Pt.preset_name("Rádio"), "Rádio");
        assert_eq!(Lang::Pt.preset_name("Caverna"), "Caverna");
        // Newer built-ins: Baby / Woman in English, Bebê / Mulher in Portuguese.
        assert_eq!(Lang::En.preset_name("Baby"), "Baby");
        assert_eq!(Lang::En.preset_name("Woman"), "Woman");
        assert_eq!(Lang::Pt.preset_name("Baby"), "Bebê");
        assert_eq!(Lang::Pt.preset_name("Woman"), "Mulher");
        assert_eq!(Lang::En.preset_name("Bebê"), "Baby");
        assert_eq!(Lang::En.preset_name("Bebe"), "Baby");
        assert_eq!(Lang::En.preset_name("Mulher"), "Woman");
        assert_eq!(Lang::Pt.preset_name("Bebê"), "Bebê");
        assert_eq!(Lang::Pt.preset_name("Mulher"), "Mulher");
        // User presets keep their own text in both languages.
        assert_eq!(Lang::En.preset_name("My preset"), "My preset");
        assert_eq!(Lang::Pt.preset_name("My preset"), "My preset");
    }
}
