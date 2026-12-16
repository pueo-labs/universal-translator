use serde::{Deserialize, Serialize};

use crate::{
    ContentHash, Glossary, SCHEMA_VERSION, StyleProfile, UtError, UtResult, sha256_str,
    validate_lang_code,
};

/// Named, portable project translation preset (`*.ut-preset.json`) capturing locale pair,
/// register/formality profile, backend preference, and optional glossary path or inline concepts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectPreset {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub project_id: String,
    #[serde(default = "default_auto_lang")]
    pub source_lang: String,
    pub target_lang: String,
    #[serde(default)]
    pub backend_spec: Option<String>,
    pub style: StyleProfile,
    #[serde(default)]
    pub glossary_path: Option<String>,
    #[serde(default)]
    pub inline_glossary: Option<Glossary>,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

fn default_auto_lang() -> String {
    "auto".into()
}

/// Validate a formality/register keyword supported across CLI, MCP, FFI, and Desktop.
pub fn validate_formality(formality: &str) -> UtResult<()> {
    if matches!(
        formality.trim().to_ascii_lowercase().as_str(),
        "default" | "formal" | "informal" | "polite"
    ) {
        Ok(())
    } else {
        Err(UtError::Usage(format!(
            "Invalid formality '{formality}' (expected default|formal|informal|polite)"
        )))
    }
}

impl ProjectPreset {
    pub fn new(
        name: impl Into<String>,
        project_id: impl Into<String>,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        formality: impl Into<String>,
    ) -> Self {
        let tgt = target_lang.into();
        let mut style = StyleProfile::default_for(&tgt);
        style.formality = formality.into();
        Self {
            schema_version: SCHEMA_VERSION,
            name: name.into(),
            description: "Local-first portable translation preset".into(),
            project_id: project_id.into(),
            source_lang: source_lang.into(),
            target_lang: tgt,
            backend_spec: None,
            style,
            glossary_path: None,
            inline_glossary: None,
        }
    }

    pub fn validate(&self) -> UtResult<()> {
        if self.name.trim().is_empty() {
            return Err(UtError::Usage("Preset 'name' must not be empty".into()));
        }
        if self.project_id.trim().is_empty() {
            return Err(UtError::Usage(
                "Preset 'project_id' must not be empty".into(),
            ));
        }
        validate_lang_code(&self.source_lang, true)?;
        validate_lang_code(&self.target_lang, false)?;
        validate_formality(&self.style.formality)?;
        Ok(())
    }

    pub fn digest(&self) -> ContentHash {
        let json = serde_json::to_string(self).unwrap_or_default();
        sha256_str(&json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_roundtrip_validates_and_differentiates_formality_hashes() {
        let p_formal = ProjectPreset::new("Legal DE", "client-a", "en", "de", "formal");
        p_formal.validate().expect("valid formal");
        let p_informal = ProjectPreset::new("Blog DE", "client-a", "en", "de", "informal");
        p_informal.validate().expect("valid informal");
        assert_ne!(p_formal.style.hash(), p_informal.style.hash());

        let json = serde_json::to_string_pretty(&p_formal).expect("ser");
        let back: ProjectPreset = serde_json::from_str(&json).expect("de");
        back.validate().expect("re-validated");
        assert_eq!(back.digest(), p_formal.digest());

        let bad = ProjectPreset::new("Bad", "p", "en", "de", "pirate-speak");
        assert!(bad.validate().is_err());

        let bad_lang = ProjectPreset::new("Bad", "p", "en", "../../evil", "formal");
        assert!(bad_lang.validate().is_err());
    }
}
