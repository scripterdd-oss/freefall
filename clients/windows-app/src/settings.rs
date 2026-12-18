//! The app's settings: which model plans. Kept in
//! `%APPDATA%\Freefall\settings.json`. API keys are never here: they live in
//! Windows Credential Manager (`creds`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A model service the setup offers.
#[derive(Serialize)]
pub struct Provider {
    pub name: &'static str,
    /// The brain's vendor name: the part of the spec before the colon.
    pub vendor: &'static str,
    /// The environment variable the brain reads the key from. None: no key.
    pub key_env: Option<&'static str>,
    /// Used when the user names no model. Empty: the user must pick one.
    pub default_model: &'static str,
    pub hint: &'static str,
}

/// The same services and default models as the Mac app (`BrainLaunch.providers`),
/// plus LM Studio. Demo is last and is the default: no key, no network.
pub const PROVIDERS: &[Provider] = &[
    Provider {
        name: "OpenRouter",
        vendor: "openrouter",
        key_env: Some("OPENROUTER_API_KEY"),
        default_model: "anthropic/claude-haiku-5.5",
        hint: "One key for many models. Get one at openrouter.ai/keys",
    },
    Provider {
        name: "OpenAI",
        vendor: "openai",
        key_env: Some("OPENAI_API_KEY"),
        default_model: "gpt-6-luna",
        hint: "Get a key at platform.openai.com/api-keys",
    },
    Provider {
        name: "Anthropic",
        vendor: "anthropic",
        key_env: Some("ANTHROPIC_API_KEY"),
        default_model: "claude-haiku-5-5",
        hint: "Get a key at console.anthropic.com/settings/keys",
    },
    Provider {
        name: "Gemini",
        vendor: "gemini",
        key_env: Some("GEMINI_API_KEY"),
        default_model: "gemini-3.1-flash-lite",
        hint: "Get a key at aistudio.google.com/apikey",
    },
    Provider {
        name: "Ollama",
        vendor: "ollama",
        key_env: None,
        default_model: "qwen3-vl:4b-instruct",
        hint: "Runs on this PC with Ollama. No key.",
    },
    Provider {
        name: "LM Studio",
        vendor: "lmstudio",
        key_env: None,
        default_model: "",
        hint: "Runs on this PC with LM Studio's local server. No key.",
    },
    Provider {
        name: "Demo",
        vendor: "fake",
        key_env: None,
        default_model: "demo",
        hint: "A scripted model for a first look. No key, nothing leaves this PC.",
    },
];

pub fn provider(name: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.name == name)
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: String,
    /// Empty: the provider's default model.
    pub model: String,
    /// The setup ran to the end once.
    pub onboarded: bool,
    /// Speech to text for hold to talk: "local", "openai" or "off".
    pub voice: String,
    /// The hold to talk shortcut, like "Ctrl+Space".
    pub talk_keys: String,
}

/// Speech to text on this PC: the brain's default on-device model.
pub const LOCAL_SPEECH: &str = "parakeet:v3";
/// Hosted speech to text, with the user's OpenAI key.
pub const OPENAI_SPEECH: &str = "openai:gpt-4o-mini-transcribe";
pub const OPENAI_KEY: &str = "OPENAI_API_KEY";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            provider: "Demo".into(),
            model: String::new(),
            onboarded: false,
            voice: "local".into(),
            talk_keys: crate::hotkey::DEFAULT_KEYS.into(),
        }
    }
}

impl Settings {
    pub fn provider(&self) -> &'static Provider {
        provider(&self.provider).unwrap_or(&PROVIDERS[PROVIDERS.len() - 1])
    }

    /// The model, or the provider's default when none is set.
    pub fn model(&self) -> String {
        match self.model.trim() {
            "" => self.provider().default_model.to_string(),
            m => m.to_string(),
        }
    }

    /// `vendor:model`, as the brain's `--app-provider` takes it.
    pub fn spec(&self) -> String {
        format!("{}:{}", self.provider().vendor, self.model())
    }

    /// "local", "openai" or "off"; anything else is "local".
    pub fn voice(&self) -> &'static str {
        match self.voice.as_str() {
            "openai" => "openai",
            "off" => "off",
            _ => "local",
        }
    }

    /// The brain's `--stt`.
    pub fn stt(&self) -> &'static str {
        match self.voice() {
            "openai" => OPENAI_SPEECH,
            "off" => "off",
            _ => LOCAL_SPEECH,
        }
    }

    /// The key the speech to text needs besides the model's, if any.
    pub fn stt_key(&self) -> Option<&'static str> {
        (self.voice() == "openai").then_some(OPENAI_KEY)
    }

    /// What a brain is started with: when it changes, the brain restarts.
    pub fn launch(&self) -> String {
        format!("{} stt={}", self.spec(), self.stt())
    }
}

/// A model name the brain can take: one short line.
pub fn check(s: &Settings) -> Result<(), String> {
    let p = provider(&s.provider).ok_or("Pick a model service.")?;
    let model = s.model();
    if model.is_empty() {
        return Err(format!("Pick a model {} has loaded.", p.name));
    }
    if model.len() > 200 || model.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("A model name is one word, like gpt-6-luna.".into());
    }
    Ok(())
}

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Freefall").join("settings.json"))
}

pub fn load() -> Settings {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) -> Result<(), String> {
    let p = path().ok_or("no APPDATA folder to keep the settings in")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot keep the settings in {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&p, text).map_err(|e| format!("cannot keep the settings in {}: {e}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_uses_the_default_model_when_none_is_named() {
        let s = Settings {
            provider: "OpenRouter".into(),
            ..Settings::default()
        };
        assert_eq!(s.spec(), "openrouter:anthropic/claude-haiku-5.5");
        assert_eq!(Settings::default().spec(), "fake:demo");
    }

    #[test]
    fn voice_picks_the_speech_to_text_and_its_key() {
        let mut s = Settings::default();
        assert_eq!((s.stt(), s.stt_key()), (LOCAL_SPEECH, None));
        s.voice = "openai".into();
        assert_eq!((s.stt(), s.stt_key()), (OPENAI_SPEECH, Some(OPENAI_KEY)));
        s.voice = "off".into();
        assert_eq!(s.stt(), "off");
        s.voice = "--stt=evil".into();
        assert_eq!(s.stt(), LOCAL_SPEECH, "only known values reach the brain");
        // An older settings file has no voice: the default.
        let old: Settings = serde_json::from_str(r#"{"provider":"Demo","model":"","onboarded":true}"#).unwrap();
        assert_eq!((old.voice(), old.talk_keys.as_str()), ("local", "Ctrl+Space"));
    }

    #[test]
    fn lm_studio_needs_a_model_and_names_are_one_word() {
        let lm = Settings {
            provider: "LM Studio".into(),
            ..Settings::default()
        };
        assert!(check(&lm).is_err());
        let spaced = Settings {
            provider: "OpenAI".into(),
            model: "gpt 6".into(),
            ..Settings::default()
        };
        assert!(check(&spaced).is_err());
        assert!(check(&Settings::default()).is_ok());
    }
}
