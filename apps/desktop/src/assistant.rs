use super::*;
use ut_engine::assistant::{self, AssistantRequest, ComedyFormat, Purpose, TutorTools};

/// Structured desktop comedy brief fields (#13) stored alongside `.utset` snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopComedyBrief {
    pub venue: String,
    pub relationship: String,
    pub persona: String,
    pub language_level: String,
    pub protected_facts: Vec<String>,
    pub comic_target: String,
    pub boundaries: String,
}

fn parse_protected_facts(raw: &str) -> Vec<String> {
    raw.split([',', '、', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_string()
}

impl DesktopComedyBrief {
    /// Read structured brief properties from the desktop window.
    pub fn from_ui(ui: &MainWindow) -> Self {
        Self {
            venue: ui.get_comedy_venue().trim().to_string(),
            relationship: ui.get_comedy_relationship().trim().to_string(),
            persona: ui.get_comedy_persona().trim().to_string(),
            language_level: ui.get_comedy_language_level().trim().to_string(),
            protected_facts: parse_protected_facts(ui.get_comedy_protected_facts().as_str()),
            comic_target: ui.get_comedy_target().trim().to_string(),
            boundaries: ui.get_comedy_boundaries().trim().to_string(),
        }
    }

    /// Populate structured brief properties onto the desktop window.
    pub fn apply_to_ui(&self, ui: &MainWindow) {
        ui.set_comedy_venue(self.venue.as_str().into());
        ui.set_comedy_relationship(self.relationship.as_str().into());
        ui.set_comedy_persona(self.persona.as_str().into());
        ui.set_comedy_language_level(self.language_level.as_str().into());
        ui.set_comedy_protected_facts(self.protected_facts.join(", ").into());
        ui.set_comedy_target(self.comic_target.as_str().into());
        ui.set_comedy_boundaries(self.boundaries.as_str().into());
    }

    /// Clear structured brief properties on the desktop window.
    pub fn clear_ui(ui: &MainWindow) {
        Self::default().apply_to_ui(ui);
        ui.set_comedy_brief_open(false);
    }

    pub fn is_empty(&self) -> bool {
        self.venue.is_empty()
            && self.relationship.is_empty()
            && self.persona.is_empty()
            && self.language_level.is_empty()
            && self.protected_facts.is_empty()
            && self.comic_target.is_empty()
            && self.boundaries.is_empty()
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "venue": self.venue,
            "relationship": self.relationship,
            "persona": self.persona,
            "language_level": self.language_level,
            "protected_facts": self.protected_facts,
            "comic_target": self.comic_target,
            "boundaries": self.boundaries,
        })
    }

    pub fn from_json(val: &serde_json::Value) -> Self {
        let str_field = |k: &str| val[k].as_str().unwrap_or_default().trim().to_string();
        let protected_facts = val["protected_facts"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            venue: str_field("venue"),
            relationship: str_field("relationship"),
            persona: str_field("persona"),
            language_level: str_field("language_level"),
            protected_facts,
            comic_target: str_field("comic_target"),
            boundaries: str_field("boundaries"),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let invalid = "Invalid or oversized comedy brief field.";
        for value in [
            &self.venue,
            &self.relationship,
            &self.persona,
            &self.language_level,
            &self.comic_target,
            &self.boundaries,
        ] {
            if value.len() > 256 || value.chars().any(char::is_control) {
                return Err(invalid.into());
            }
        }
        if self.protected_facts.len() > 16
            || self
                .protected_facts
                .iter()
                .any(|f| f.len() > 128 || f.chars().any(char::is_control))
        {
            return Err(invalid.into());
        }
        Ok(())
    }

    /// Format a compact 512-byte-bounded audience string for `AssistantRequest`.
    pub fn compose_audience_summary(&self, fallback_audience: &str) -> String {
        let fallback = fallback_audience.trim();
        let mut parts = Vec::new();
        if !self.venue.is_empty() {
            parts.push(format!("venue: {}", self.venue));
        }
        if !self.relationship.is_empty() {
            parts.push(format!("relationship: {}", self.relationship));
        }
        if !self.persona.is_empty() {
            parts.push(format!("persona: {}", self.persona));
        }
        if !self.language_level.is_empty() {
            parts.push(format!("level: {}", self.language_level));
        }
        if !self.comic_target.is_empty() {
            parts.push(format!("target: {}", self.comic_target));
        }
        if !self.boundaries.is_empty() {
            parts.push(format!("boundaries: {}", self.boundaries));
        }
        if !fallback.is_empty() {
            parts.push(fallback.to_string());
        }
        truncate_utf8(&parts.join("; "), 512)
    }

    /// Return protected facts absent from both raw script and reading-stripped display text.
    pub fn missing_protected_facts(&self, script: &str) -> Vec<String> {
        let stripped = ut_engine::comedy::strip_reading_markup(script);
        self.protected_facts
            .iter()
            .filter(|fact| !script.contains(fact.as_str()) && !stripped.contains(fact.as_str()))
            .cloned()
            .collect()
    }

    /// Convert desktop brief + fallback audience + keep phrase into `ut_engine::comedy::ComedyBrief`.
    pub fn to_engine_brief(
        &self,
        format: i32,
        fallback_audience: &str,
        keep: &str,
    ) -> ut_engine::comedy::ComedyBrief {
        let non_empty = |val: &str, default: &str| {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                default.to_string()
            } else {
                truncate_utf8(trimmed, 256)
            }
        };
        let fallback = fallback_audience.trim();
        let mut protected_facts = self.protected_facts.clone();
        let k = keep.trim();
        if !k.is_empty() && !protected_facts.iter().any(|f| f == k) {
            protected_facts.push(truncate_utf8(k, 256));
        }
        protected_facts.truncate(32);
        let boundaries = self
            .boundaries
            .split([';', ',', '、'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_utf8(s, 256))
            .take(32)
            .collect();
        let rel_default = if fallback.is_empty() {
            "audience"
        } else {
            fallback
        };
        let lang_default = if fallback.is_empty() {
            "standard"
        } else {
            fallback
        };
        ut_engine::comedy::ComedyBrief {
            format: if format == 2 {
                ut_engine::comedy::ComedyFormatKind::TwoPersonExchange
            } else {
                ut_engine::comedy::ComedyFormatKind::SoloBit
            },
            venue: non_empty(&self.venue, "stage"),
            relationship: non_empty(&self.relationship, rel_default),
            persona: non_empty(&self.persona, "performer"),
            language_level: non_empty(&self.language_level, lang_default),
            protected_facts,
            comic_target: non_empty(&self.comic_target, "premise"),
            boundaries,
            invention_tag: "desktop_draft".into(),
        }
    }
}

pub fn submit(
    ui: &MainWindow,
    png: Vec<u8>,
    slot: Arc<Mutex<Option<CancelToken>>>,
    session: Arc<Mutex<QuickSession>>,
) {
    let mode = ui.get_task_mode().to_string();
    let backend = ui.get_backend_spec().to_string();
    if !backend.starts_with("ollama:") {
        ui.set_show_options(true);
        ui.set_quick_status("Choose an installed chat model with Find models.".into());
        return;
    }
    let joke = mode == "Make a joke";
    let comedy = mode == "Comedy";
    let format = ui.get_comedy_format();
    let previous = ui.get_quick_target();
    let brief = if comedy {
        DesktopComedyBrief::from_ui(ui)
    } else {
        DesktopComedyBrief::default()
    };
    let explicit_keep = ui.get_comedy_keep().trim().to_owned();
    let keep = if !comedy {
        String::new()
    } else if !explicit_keep.is_empty() {
        explicit_keep
    } else {
        brief.protected_facts.first().cloned().unwrap_or_default()
    };
    let audience = if comedy {
        brief.compose_audience_summary(ui.get_audience().as_str())
    } else {
        ui.get_audience().to_string()
    };
    let mut tools = TutorTools::default();
    if !joke && !comedy {
        tools.max_calls = match ui.get_tutor_effort() {
            0 => 0,
            2 => 6,
            _ => 4,
        };
        if tools.max_calls > 0 && ui.get_tutor_index() > 0 {
            tools.translator = ui
                .get_tutor_specs()
                .row_data(ui.get_tutor_index() as usize)
                .map(|s| s.to_string());
        }
    }
    let mut req = AssistantRequest {
        tools,
        keep,
        purpose: if comedy {
            Purpose::Comedy(match format {
                0 => ComedyFormat::Angles,
                1 => ComedyFormat::Adapt,
                2 => ComedyFormat::Dialogue,
                4 => ComedyFormat::Set,
                _ => ComedyFormat::Minute,
            })
        } else if joke {
            Purpose::Joke
        } else {
            Purpose::Tutor
        },
        input: if ui.get_attachment().is_empty() {
            ui.get_quick_source().to_string()
        } else {
            String::new()
        },
        image: None,
        source: ui.get_source_lang().to_string(),
        target: ui.get_target_lang().to_string(),
        audience,
        previous: previous.to_string(),
        feedback: ui.get_feedback().to_string(),
    };
    let path = ui.get_attached_path().to_string();
    let token = register_cancel_token(&slot);
    ui.set_is_busy(true);
    ui.set_quick_status(
        if comedy {
            "Writing for your audience…"
        } else if joke {
            "Writing and editing a joke…"
        } else {
            "Preparing a reply…"
        }
        .into(),
    );
    let previous = previous.to_string();
    let source = ui.get_quick_source().to_string();
    let target = req.target.clone();
    let from = req.source.clone();
    let weak = ui.as_weak();
    thread::spawn(move || {
        if let Ok(mut s) = session.lock() {
            s.clear();
        }
        let result = (|| {
            if !png.is_empty() {
                req.image = Some(assistant::picture(&png)?);
            } else if !path.is_empty() {
                req.input = assistant::file_text(Path::new(&path))?;
            }
            assistant::run(
                req,
                &backend,
                &TranslateJobOptions::default_worker_exe(),
                &token,
            )
        })();
        clear_cancel_token(&slot);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_is_busy(false);
            if token.is_cancelled()
                || ui.get_backend_spec().as_str() != backend
                || ui.get_task_mode().as_str() != mode
                || ui.get_quick_target().as_str() != previous
                || ui.get_quick_source().as_str() != source
                || ui.get_target_lang().as_str() != target
                || ui.get_source_lang().as_str() != from
                || (comedy && ui.get_comedy_format() != format)
            {
                ui.set_quick_status("Stopped.".into());
                return;
            }
            match result {
                Ok(reply) => {
                    if comedy {
                        ui.set_previous_script(previous.into());
                        ui.set_rehearsal_part(0);
                        ui.set_comedy_dirty(true);
                    }
                    ui.set_quick_target(reply.text.into());
                    ui.set_feedback("".into());
                    ui.set_quick_result_label(
                        if comedy {
                            "Comedy draft"
                        } else if joke {
                            "Original joke"
                        } else {
                            "Language tutor"
                        }
                        .into(),
                    );
                    ui.set_quick_details("".into());
                    ui.set_quick_warnings_summary("".into());
                    if comedy {
                        let _ = check_script(&ui);
                        if !ui.get_agent_privacy_ephemeral() {
                            let _ = save_autosave(&ui);
                        }
                    }
                    ui.set_quick_status(if reply.steps.is_empty() {
                        "".into()
                    } else {
                        format!("Used {}", reply.steps.join(" · ")).into()
                    });
                }
                Err(e) => ui.set_quick_status(e.to_string().into()),
            }
        });
    });
}

fn build_utset_bytes(ui: &MainWindow) -> Result<Vec<u8>, String> {
    let brief = DesktopComedyBrief::from_ui(ui);
    brief.validate()?;
    let mut payload = serde_json::json!({
        "version":1,"format":ui.get_comedy_format(),"source":ui.get_source_lang().as_str(),
        "target":ui.get_target_lang().as_str(),"brief":ui.get_quick_source().as_str(),
        "script":ui.get_quick_target().as_str(),"audience":ui.get_audience().as_str(),
        "keep":ui.get_comedy_keep().as_str(),"feedback":ui.get_feedback().as_str()
    });
    if !brief.is_empty() {
        payload["brief_details"] = brief.to_json();
    }
    let data = payload.to_string().into_bytes();
    validate_project(&data)?;
    Ok(data)
}

fn apply_utset_obj(ui: &MainWindow, obj: &serde_json::Value, dirty: bool) {
    let field = |key: &str| SharedString::from(obj[key].as_str().unwrap_or_default());
    ui.set_active_tab(3);
    ui.set_task_mode("Comedy".into());
    ui.set_rehearsal_part(0);
    ui.set_previous_script("".into());
    ui.set_comedy_format(obj["format"].as_i64().unwrap_or_default() as i32);
    ui.set_source_lang(field("source"));
    ui.set_target_lang(field("target"));
    ui.set_quick_source(field("brief"));
    ui.set_audience(field("audience"));
    ui.set_comedy_keep(field("keep"));
    ui.set_feedback(field("feedback"));
    if obj["brief_details"].is_object() {
        let details = DesktopComedyBrief::from_json(&obj["brief_details"]);
        details.apply_to_ui(ui);
        ui.set_comedy_brief_open(!details.is_empty());
    } else {
        DesktopComedyBrief::clear_ui(ui);
    }
    ui.set_quick_target(field("script"));
    ui.set_comedy_dirty(dirty);
    ui.set_quick_result_label("Comedy draft".into());
    let _ = check_script(ui);
}

pub(crate) fn autosave_path() -> PathBuf {
    ut_engine::default_db_path().with_extension("utset.autosave")
}

/// Atomically persist unsaved Comedy edits to `path` for crash recovery (skipped in ephemeral mode).
pub(crate) fn save_autosave_at(ui: &MainWindow, path: &Path) -> Result<bool, String> {
    if ui.get_agent_privacy_ephemeral()
        || ui.get_task_mode() != "Comedy"
        || ui.get_quick_target().trim().is_empty()
    {
        return Ok(false);
    }
    let data = build_utset_bytes(ui)?;
    let staged = ut_store::StagedOutput::write_bytes(path, &ut_core::JobId::new(), &data)
        .map_err(|e| e.to_string())?;
    ut_store::commit_staged_file(&staged.staged_path, path, CollisionPolicy::Overwrite)
        .map_err(|e| e.to_string())?;
    Ok(true)
}

/// Save unsaved Comedy edits to the default `.utset.autosave` location.
pub(crate) fn save_autosave(ui: &MainWindow) -> Result<bool, String> {
    save_autosave_at(ui, &autosave_path())
}

/// Recover unsaved Comedy edits from `path` if valid, regular non-symlink `.utset.autosave`.
pub(crate) fn restore_autosave_at(ui: &MainWindow, path: &Path) -> Result<bool, String> {
    use std::io::Read;
    if ui.get_agent_privacy_ephemeral() {
        return Ok(false);
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(false);
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Autosave file must be a regular non-symlink file.".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(128001).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    let obj = validate_project(&bytes)?;
    apply_utset_obj(ui, &obj, true);
    ui.set_quick_status("Recovered unsaved comedy edits from autosave.".into());
    Ok(true)
}

/// Recover unsaved Comedy edits from the default `.utset.autosave` location.
pub(crate) fn restore_autosave(ui: &MainWindow) -> Result<bool, String> {
    restore_autosave_at(ui, &autosave_path())
}

/// Remove the temporary `.utset.autosave` file after saving or discarding a comedy set.
pub(crate) fn clear_autosave_at(path: &Path) {
    let _ = std::fs::remove_file(path);
}

pub(crate) fn clear_autosave() {
    clear_autosave_at(&autosave_path());
}

/// A portable snapshot has no model credentials, paths or automatic actions.
pub fn project(ui: &MainWindow) -> Result<(), String> {
    let dialog = rfd::FileDialog::new().add_filter("Comedy set", &["utset"]);
    if !ui.get_quick_target().is_empty() {
        let Some(path) = dialog.set_file_name("show.utset").save_file() else {
            return Ok(());
        };
        let data = build_utset_bytes(ui)?;
        save_new_file(&path, &data).map_err(|e| e.to_string())?;
        ui.set_comedy_dirty(false);
        clear_autosave();
        ui.set_quick_status("Saved the text and brief. Attachments stay separate.".into());
        return Ok(());
    }
    let brief = DesktopComedyBrief::from_ui(ui);
    if !ui.get_attachment().is_empty()
        || !ui.get_quick_source().is_empty()
        || !ui.get_audience().is_empty()
        || !ui.get_comedy_keep().is_empty()
        || !brief.is_empty()
    {
        return Err("Start an empty draft before opening a saved set.".into());
    }
    let Some(path) = dialog.pick_file() else {
        return Ok(());
    };
    open_project(ui, &path)
}

pub fn open_project(ui: &MainWindow, path: &Path) -> Result<(), String> {
    use std::io::Read;
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("utset"))
        || !path.is_file()
    {
        return Err("Choose a saved .utset file.".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(128001).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    let obj = validate_project(&bytes)?;
    apply_utset_obj(ui, &obj, false);
    ui.set_quick_status("Set opened. Review readings and pauses before playback.".into());
    Ok(())
}

/// Offline validation, `guard_comedy_script` checks, and duration estimation for the current Comedy draft.
pub fn check_script(ui: &MainWindow) -> String {
    use ut_engine::comedy::{self, ComedyCheckOptions, ComedyWarning};
    let script = ui.get_quick_target().to_string();
    let keep = ui.get_comedy_keep().trim().to_string();
    let audience = ui.get_audience().trim().to_string();
    let format = ui.get_comedy_format();
    let brief = DesktopComedyBrief::from_ui(ui);
    let opts = ComedyCheckOptions {
        keep: (!keep.is_empty()).then_some(keep.clone()),
        expect_dialogue: format == 2,
        target_seconds: (format == 3).then_some(60),
        ..Default::default()
    };
    match comedy::check_script(&script, &opts) {
        Ok(report) => {
            let mut warnings = report.warnings;
            if !brief.is_empty() || !audience.is_empty() || !keep.is_empty() {
                let engine_brief = brief.to_engine_brief(format, &audience, &keep);
                match comedy::guard_comedy_script(&script, &engine_brief, &[], &opts) {
                    Ok(guarded) => {
                        for w in guarded.warnings {
                            if !warnings.iter().any(|existing| {
                                existing.code == w.code
                                    && existing.beat_index == w.beat_index
                                    && existing.message == w.message
                            }) {
                                warnings.push(w);
                            }
                        }
                    }
                    Err(e) => {
                        warnings.push(ComedyWarning {
                            code: "COMEDY_BRIEF_INVALID".into(),
                            beat_index: None,
                            message: e.to_string(),
                        });
                    }
                }
            }
            for missing in brief.missing_protected_facts(&script) {
                if missing != keep
                    && !warnings.iter().any(|w| {
                        w.code == "COMEDY_PROTECTED_FACT_MISSING" && w.message.contains(&missing)
                    })
                {
                    warnings.push(ComedyWarning {
                        code: "COMEDY_PROTECTED_FACT_MISSING".into(),
                        beat_index: None,
                        message: format!(
                            "Protected fact '{missing}' from brief was not found in the script."
                        ),
                    });
                }
            }
            let prev = ui.get_previous_script().to_string();
            if !prev.is_empty()
                && !keep.is_empty()
                && let Some(cb) = comedy::check_callback_break(&prev, &script, &keep)
            {
                warnings.push(cb);
            }
            let roles = if report.role_a_count > 0 || report.role_b_count > 0 {
                format!(" (A={}, B={})", report.role_a_count, report.role_b_count)
            } else {
                String::new()
            };
            let summary = format!(
                "{} beats{} · est. ~{:.1} s (text estimate) · {} warnings",
                report.beats_count,
                roles,
                report.estimated_seconds,
                warnings.len()
            );
            ui.set_quick_details(summary.as_str().into());
            if let Some(first) = warnings.first() {
                let extra = if warnings.len() > 1 {
                    format!(" (+{} more)", warnings.len() - 1)
                } else {
                    String::new()
                };
                ui.set_quick_warnings_summary(format!("{}{}", first.message, extra).into());
            } else {
                ui.set_quick_warnings_summary("".into());
            }
            summary
        }
        Err(e) => {
            let msg = e.to_string();
            ui.set_quick_details("".into());
            ui.set_quick_warnings_summary(msg.as_str().into());
            msg
        }
    }
}

fn validate_project(bytes: &[u8]) -> Result<serde_json::Value, String> {
    let error = "Invalid or oversized comedy set.";
    if bytes.len() > 128000 {
        return Err(error.into());
    }
    let obj: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| error)?;
    if obj["version"] != 1 || !matches!(obj["format"].as_u64(), Some(0..=4)) {
        return Err(error.into());
    }
    for (key, max) in [
        ("source", 64),
        ("target", 64),
        ("script", 32000),
        ("brief", 6000),
        ("audience", 512),
        ("keep", 128),
        ("feedback", 1024),
    ] {
        let s = obj[key].as_str().ok_or(error)?;
        if s.len() > max || s.contains('\0') || key == "script" && s.trim().is_empty() {
            return Err(error.into());
        }
        if matches!(key, "source" | "target") {
            ut_core::validate_lang_code(s, key == "source").map_err(|_| error)?;
        }
    }
    if !obj["brief_details"].is_null() {
        if !obj["brief_details"].is_object() {
            return Err(error.into());
        }
        DesktopComedyBrief::from_json(&obj["brief_details"])
            .validate()
            .map_err(|_| error)?;
    }
    Ok(obj)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_set_preserves_lines_without_loading_assets() {
        let mut obj = serde_json::json!({"version":1,"format":4,"source":"auto","target":"ja","script":"A: 彼です。\n[600] B: え？","brief":"hi","audience":"peers","keep":"","feedback":""});
        assert_eq!(
            validate_project(obj.to_string().as_bytes()).expect("valid"),
            obj
        );
        for (key, bad) in [
            ("version", serde_json::json!(2)),
            ("format", serde_json::json!(5)),
            ("target", serde_json::json!("auto")),
            ("script", serde_json::json!(" ")),
        ] {
            let old = obj[key].take();
            obj[key] = bad;
            assert!(validate_project(obj.to_string().as_bytes()).is_err());
            obj[key] = old;
        }
    }

    #[test]
    fn structured_comedy_brief_validates_composes_and_checks_protected_facts() {
        let brief = DesktopComedyBrief {
            venue: "Tokyo office party".into(),
            relationship: "Peers and new hire".into(),
            persona: "Overeager new employee".into(),
            language_level: "Conversational Japanese".into(),
            protected_facts: vec!["10分".into(), "センサー".into()],
            comic_target: "Automated sensor policy".into(),
            boundaries: "No real colleagues named".into(),
        };
        assert!(brief.validate().is_ok());
        let summary = brief.compose_audience_summary("Tokyo peers");
        for part in [
            "Tokyo office party",
            "Peers and new hire",
            "Overeager new employee",
            "Conversational Japanese",
            "Automated sensor policy",
            "No real colleagues named",
        ] {
            assert!(summary.contains(part), "missing {part} in {summary}");
        }
        assert!(summary.len() <= 512);

        let script = "A: {10分|じゅっぷん}ごとに手を振るんだよ。\n[600] B: スイッチ買えよ。";
        assert_eq!(
            brief.missing_protected_facts(script),
            vec!["センサー".to_string()]
        );

        let with_brief = serde_json::json!({
            "version": 1,
            "format": 2,
            "source": "en",
            "target": "ja",
            "brief": "Office lights",
            "script": script,
            "audience": summary,
            "keep": "10分",
            "feedback": "",
            "brief_details": brief.to_json()
        });
        let parsed = validate_project(with_brief.to_string().as_bytes()).expect("valid utset");
        assert_eq!(
            DesktopComedyBrief::from_json(&parsed["brief_details"]),
            brief
        );
    }

    #[test]
    fn guard_comedy_script_and_atomic_autosave_recovery_work_cleanly() {
        thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let ui = MainWindow::new().expect("window");
        ui.set_task_mode("Comedy".into());
        ui.set_comedy_format(2);
        ui.set_source_lang("en".into());
        ui.set_target_lang("ja".into());
        ui.set_quick_source("Office lights".into());
        ui.set_comedy_keep("10分".into());
        let brief = DesktopComedyBrief {
            venue: "Executive client summit".into(),
            relationship: "client formal".into(),
            persona: "volunteer".into(),
            language_level: "formal polite keigo".into(),
            protected_facts: vec!["10分".into(), "センサー".into()],
            comic_target: "lighting automation".into(),
            boundaries: "no casual slang".into(),
        };
        brief.apply_to_ui(&ui);

        // Check script runs guard_comedy_script (catches register mismatch + missing protected fact).
        ui.set_quick_target(
            "A: {10分|じゅっぷん}ごとに手を振るんだよ。\n[600] B: スイッチ買えよ。".into(),
        );
        let summary = check_script(&ui);
        assert!(summary.contains("2 beats"), "{summary}");
        let warn = ui.get_quick_warnings_summary();
        assert!(
            warn.contains("casual") || warn.contains("register") || warn.contains("センサー"),
            "expected guard_comedy_script warning, got: {warn}"
        );

        // Atomic .utset.autosave crash recovery roundtrip.
        let dir =
            std::env::temp_dir().join(format!("ut-comedy-autosave-{}", ut_core::JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let autosave = dir.join("draft.utset.autosave");
        assert!(save_autosave_at(&ui, &autosave).expect("save autosave"));
        assert!(autosave.is_file());
        // Zero leftover .ut-tmp.* files in autosave dir.
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 1);

        let recovered = MainWindow::new().expect("recovered window");
        assert!(restore_autosave_at(&recovered, &autosave).expect("restore"));
        assert_eq!(recovered.get_task_mode(), "Comedy");
        assert_eq!(recovered.get_comedy_format(), 2);
        assert_eq!(recovered.get_quick_source(), "Office lights");
        assert_eq!(recovered.get_comedy_keep(), "10分");
        assert!(recovered.get_comedy_dirty());
        assert_eq!(DesktopComedyBrief::from_ui(&recovered), brief);
        assert!(recovered.get_quick_status().contains("Recovered"));

        clear_autosave_at(&autosave);
        assert!(!autosave.exists());

        // Ephemeral mode writes zero bytes to autosave.
        ui.set_agent_privacy_ephemeral(true);
        assert!(!save_autosave_at(&ui, &autosave).expect("ephemeral skips"));
        assert!(!autosave.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
