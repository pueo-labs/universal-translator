//! Chooses a real model when the app starts, so the first translation is not
//! sample output. It looks only at this computer: installed packs and the
//! models a local Ollama already has. It downloads nothing.
use super::*;

/// The last model the person chose, kept beside the model packs.
fn saved_path() -> PathBuf {
    ModelRegistry::default_root().join("desktop-model.txt")
}

pub fn saved() -> Option<String> {
    let text = std::fs::read_to_string(saved_path()).ok()?;
    let spec = text.trim();
    (!spec.is_empty() && spec.len() <= 200 && spec != "fake").then(|| spec.to_string())
}

/// Best effort. A missing folder only means the choice is asked for again.
pub fn save(spec: &str) {
    if spec == "fake" || spec.starts_with("fake:") {
        return;
    }
    let path = saved_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, spec);
}

/// Billions of parameters from an Ollama tag such as `qwen2.5:14b`.
fn size(name: &str) -> Option<u32> {
    let tag = name.split_once(':')?.1.to_ascii_lowercase();
    tag.split(['-', '_']).find_map(|part| {
        let digits = part.trim_start_matches('e').strip_suffix('b')?;
        digits.split('.').next()?.parse().ok()
    })
}

/// Lower is better. `None` means the model is not meant for translation.
fn rank(name: &str) -> Option<(u8, u8)> {
    let n = name.to_ascii_lowercase();
    const SKIP: [&str; 9] = [
        "embed",
        "code",
        "devstral",
        "uncensored",
        "bge",
        "minilm",
        "whisper",
        "llava",
        "vision",
    ];
    if SKIP.iter().any(|s| n.contains(s)) {
        return None;
    }
    const FAMILIES: [&str; 9] = [
        "translategemma",
        "hy-mt",
        "aya",
        "qwen",
        "gemma",
        "mistral",
        "llama",
        "phi",
        "deepseek",
    ];
    let family = FAMILIES.iter().position(|f| n.contains(f))? as u8;
    // Made for translation: size matters less than the training.
    if family < 3 {
        return Some((0, family));
    }
    let bucket = match size(&n) {
        Some(4..=16) => 1,
        Some(17..=34) => 2,
        Some(0..=3) => 3,
        _ => 4,
    };
    Some((bucket, family))
}

/// The installed Ollama model best suited to translating on an ordinary computer.
pub fn best(installed: &[String]) -> Option<String> {
    installed
        .iter()
        .filter_map(|name| rank(name).map(|r| (r, name)))
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)))
        .map(|(_, name)| format!("ollama:{name}"))
}

/// What to start on. `ready` holds models that need no Ollama, best first.
pub fn choose(saved: Option<String>, ready: &[String], installed: &[String]) -> Option<String> {
    let known = |spec: &str| {
        ready.iter().any(|r| r == spec)
            || spec
                .strip_prefix("ollama:")
                .is_some_and(|m| installed.iter().any(|i| i == m))
    };
    saved
        .filter(|s| known(s))
        .or_else(|| ready.first().cloned())
        .or_else(|| best(installed))
}

/// Starts with no model chosen, then looks for one in the background. The
/// demo backend and demo recogniser are test fixtures and are not offered.
pub fn start(ui: &MainWindow, demo_recogniser: bool) {
    ui.set_backend_spec("".into());
    if !demo_recogniser {
        ui.set_recognizers(ModelRc::new(VecModel::from(vec![
            SharedString::from("Parakeet"),
            SharedString::from("Whisper.cpp"),
        ])));
        if ui.get_audio_recognizer() == "Demo" {
            ui.set_audio_recognizer("Whisper.cpp".into());
        }
    }
    ui.invoke_found_models(ModelRc::default());
    ui.set_quick_status("Looking for models on this computer…".into());
    let weak = ui.as_weak();
    let port = std::env::var("UT_OLLAMA_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(11434);
    thread::spawn(move || {
        let installed = ut_engine::doctor::probe_loopback_ollama_models(port);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            // The person got there first. Leave their choice alone.
            if !ui.get_backend_spec().is_empty() || ui.get_is_busy() {
                return;
            }
            ui.invoke_found_models(ModelRc::new(VecModel::from(
                installed
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            )));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_mid_sized_general_model_beats_coders_and_giants() {
        let installed = names(&[
            "qwen2.5-coder:32b",
            "llama3:70b",
            "gemma4:e2b",
            "ministral-3:8b",
            "qwen2.5:14b",
            "nomic-embed-text:latest",
        ]);
        assert_eq!(best(&installed).as_deref(), Some("ollama:qwen2.5:14b"));
    }

    #[test]
    fn a_translation_model_wins_whatever_its_size() {
        let installed = names(&["qwen2.5:14b", "translategemma:27b"]);
        assert_eq!(
            best(&installed).as_deref(),
            Some("ollama:translategemma:27b")
        );
    }

    #[test]
    fn nothing_suitable_means_no_choice() {
        assert_eq!(best(&names(&["qwen2.5-coder:32b", "bge-m3:latest"])), None);
        assert_eq!(choose(None, &[], &[]), None);
    }

    #[test]
    fn a_saved_choice_is_kept_only_while_it_is_still_installed() {
        let installed = names(&["qwen2.5:14b", "gemma4:26b"]);
        assert_eq!(
            choose(Some("ollama:gemma4:26b".into()), &[], &installed).as_deref(),
            Some("ollama:gemma4:26b")
        );
        assert_eq!(
            choose(Some("ollama:gone:7b".into()), &[], &installed).as_deref(),
            Some("ollama:qwen2.5:14b")
        );
    }

    #[test]
    fn an_installed_pack_comes_before_ollama() {
        let ready = names(&["pack:opus-en-de"]);
        assert_eq!(
            choose(None, &ready, &names(&["qwen2.5:14b"])).as_deref(),
            Some("pack:opus-en-de")
        );
    }
}
