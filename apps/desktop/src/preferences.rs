use super::*;

// Keep human labels separate from the exact tags sent to backends and presets.
const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Detect language"),
    ("ar", "Arabic"),
    ("bn", "Bengali"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("zh", "Chinese"),
    ("zh-Hans", "Chinese (Simplified)"),
    ("zh-Hant", "Chinese (Traditional)"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("et", "Estonian"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("fr-CA", "French (Canada)"),
    ("de", "German"),
    ("el", "Greek"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("ms", "Malay"),
    ("no", "Norwegian"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("es", "Spanish"),
    ("sw", "Swahili"),
    ("sv", "Swedish"),
    ("ta", "Tamil"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("vi", "Vietnamese"),
];

pub fn language(code: &str) -> &str {
    LANGUAGES
        .iter()
        .find(|(tag, _)| tag.eq_ignore_ascii_case(code))
        .map_or(code, |(_, label)| label)
}

fn choices(source: bool) -> &'static [(&'static str, &'static str)] {
    if source { LANGUAGES } else { &LANGUAGES[1..] }
}

fn theme_file() -> Option<PathBuf> {
    if std::env::var_os("UT_DB_PATH").is_some() {
        return Some(default_db_path().with_extension("appearance.txt"));
    }
    let dir = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))?
    };
    Some(dir.join("UniversalTranslator/appearance.txt"))
}

fn normalize(value: &str) -> Option<&'static str> {
    ["Light", "Dark", "System"]
        .into_iter()
        .find(|s| s.eq_ignore_ascii_case(value.trim()))
}

fn read_theme(path: &Path) -> &'static str {
    use std::io::Read;
    let mut text = String::new();
    if File::open(path)
        .and_then(|f| f.take(32).read_to_string(&mut text))
        .is_ok()
    {
        normalize(&text).unwrap_or("System")
    } else {
        "System"
    }
}

fn write_theme(path: &Path, name: &str) -> ut_core::UtResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = normalize(name)
        .ok_or_else(|| ut_core::UtError::Usage("Choose System, Light or Dark.".into()))?;
    let staged =
        ut_store::StagedOutput::write_bytes(path, &ut_core::JobId::new(), name.as_bytes())?;
    ut_store::commit_staged_file(&staged.staged_path, path, CollisionPolicy::Overwrite)?;
    Ok(())
}

pub fn install(ui: &MainWindow, requested: Option<&str>) {
    let languages = ui.global::<Languages>();
    languages.on_lookup(|value, source| {
        choices(source)
            .iter()
            .position(|(code, _)| code.eq_ignore_ascii_case(value.as_str()))
            .map_or(-1, |i| i as i32)
    });
    for source in [true, false] {
        let list = choices(source);
        let codes = list
            .iter()
            .map(|(code, _)| SharedString::from(*code))
            .collect::<Vec<_>>();
        let mut names = list
            .iter()
            .map(|(_, name)| SharedString::from(*name))
            .collect::<Vec<_>>();
        names.push("Other code…".into());
        let names = ModelRc::new(VecModel::from(names));
        let codes = ModelRc::new(VecModel::from(codes));
        if source {
            languages.set_source_names(names);
            languages.set_source_codes(codes);
        } else {
            languages.set_target_names(names);
            languages.set_target_codes(codes);
        }
    }
    let path = theme_file();
    let initial = match requested {
        Some(value) => normalize(value)
            .unwrap_or_else(|| render_error("Choose --theme system, light or dark.")),
        None => path.as_deref().map_or("System", read_theme),
    };
    ui.invoke_apply_theme(initial.into());
    let weak = ui.as_weak();
    ui.on_save_theme(move |name| {
        if !path
            .as_ref()
            .is_some_and(|p| write_theme(p, name.as_str()).is_ok())
            && let Some(ui) = weak.upgrade()
        {
            ui.set_status_line(
                "The theme changed for this session. The preference could not be saved.".into(),
            );
        }
    });
    ui.on_friendly_model(|spec| match spec.as_str() {
        s if s == "fake" || s.starts_with("fake:") => "Demo".into(),
        "index:q4" => "Index 9B · Q4".into(),
        "index:q6" => "Index 9B · Q6".into(),
        "hy-mt3:7b" => "Hy-MT3 7B".into(),
        "ollama:gemma4:26b" => "Gemma 4 26B".into(),
        "ollama:gemma4:e2b" => "Gemma 4 E2B".into(),
        "ollama:ministral-3:8b" => "Ministral 3 8B".into(),
        s => s
            .strip_prefix("ollama:")
            .or_else(|| s.strip_prefix("pack:"))
            .unwrap_or(s)
            .into(),
    });
    ui.on_character_count(|s| match s.chars().count() {
        0 => "".into(),
        1 => "1 character".into(),
        n => format!("{n} characters").into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persists_only_valid_theme_choices() {
        let dir = std::env::temp_dir().join(ut_core::JobId::new().0);
        let path = dir.join("appearance.txt");
        assert_eq!(read_theme(&path), "System");
        for name in ["Dark", "Light", "System"] {
            write_theme(&path, name).expect("save theme");
            assert_eq!(read_theme(&path), name);
        }
        assert!(write_theme(&path, "invalid").is_err());
        std::fs::write(&path, "broken preference").expect("fixture");
        assert_eq!(read_theme(&path), "System");
        std::fs::remove_file(path).expect("remove test preference");
        std::fs::remove_dir(dir).expect("remove test directory");
    }

    #[test]
    fn every_picker_language_can_be_sent_to_index_in_either_direction() {
        for (code, _) in choices(false) {
            ut_core::index::validate_pair(code, "en").expect("source prompt");
            ut_core::index::validate_pair("auto", code).expect("target prompt");
        }
    }

    #[test]
    fn language_names_round_trip_without_losing_custom_tags() {
        for (code, label) in LANGUAGES {
            assert_eq!(language(code), *label);
        }
        assert_eq!(language("de"), "German");
        assert_eq!(language("en"), "English");
        assert_eq!(language("fr-CA"), "French (Canada)");
        assert_eq!(language("fr-BE"), "fr-BE");
        assert!(!choices(false).iter().any(|(code, _)| *code == "auto"));
    }
}
