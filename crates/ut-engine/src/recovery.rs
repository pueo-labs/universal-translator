use super::*;
use ut_store::{DocRevisionRecord, JobRecord, ProjectRecord, atomic::commit_recoverable};

fn default_concurrency() -> usize {
    1
}

/// Paths, executable and override choices stay in the caller. Only job inputs are persisted.
#[derive(Serialize, Deserialize)]
pub(super) struct SavedSettings {
    pub style: StyleProfile,
    pub glossary: Option<Glossary>,
    pub asr_spec: String,
    pub allow_ffmpeg: bool,
    pub bilingual_subtitles: bool,
    pub subtitle_mode: SubtitleMode,
    pub write_receipt_file: bool,
    pub ooxml_policy: OoxmlPolicy,
    pub revise_from_doc_rev_id: Option<String>,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub format_mode: Option<String>,
    #[serde(default)]
    pub catalog_context: Option<CatalogContextMap>,
}

impl From<&TranslateJobOptions> for SavedSettings {
    fn from(opts: &TranslateJobOptions) -> Self {
        Self {
            style: opts.style.clone(),
            glossary: opts.glossary.clone(),
            asr_spec: opts.asr_spec.clone(),
            allow_ffmpeg: opts.allow_ffmpeg,
            bilingual_subtitles: opts.bilingual_subtitles,
            subtitle_mode: opts.subtitle_mode,
            write_receipt_file: opts.write_receipt_file,
            ooxml_policy: opts.ooxml_policy.clone(),
            revise_from_doc_rev_id: opts.revise_from_doc_rev_id.clone(),
            concurrency: opts.concurrency.clamp(1, 8),
            format_mode: opts.format_mode.clone(),
            catalog_context: opts.catalog_context.clone(),
        }
    }
}

pub(super) fn load_settings(store: &UtStore, id: &str) -> UtResult<Option<SavedSettings>> {
    store
        .latest_job_event(id, "settings_v1")?
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(Into::into)
}

pub(super) fn saved_settings(store: &UtStore, job: &JobRecord) -> UtResult<SavedSettings> {
    if let Some(saved) = load_settings(store, job.job_id.as_str())? {
        return Ok(saved);
    }
    // Older Office jobs predate settings snapshots. Never silently substitute fake ASR for audio.
    if !matches!(
        ext_lower(Path::new(&job.source_path)).as_str(),
        "docx" | "pptx" | "xlsx"
    ) {
        return Err(UtError::Usage(
            "No saved settings for this legacy media or text job. Start a new job.".into(),
        ));
    }
    Ok(SavedSettings {
        style: store
            .get_project(&job.project_id)?
            .map(|p| p.style_profile)
            .unwrap_or_else(|| StyleProfile::default_for(&job.target_lang)),
        glossary: store.load_project_glossary(&job.project_id)?,
        asr_spec: String::new(),
        allow_ffmpeg: false,
        bilingual_subtitles: false,
        subtitle_mode: SubtitleMode::default(),
        write_receipt_file: false,
        ooxml_policy: OoxmlPolicy::default(),
        revise_from_doc_rev_id: None,
        concurrency: 1,
        format_mode: None,
        catalog_context: None,
    })
}

pub(super) fn revision_project(
    store: &UtStore,
    rev: &DocRevisionRecord,
) -> UtResult<ProjectRecord> {
    let mut project = store
        .get_project(&rev.project_id)?
        .ok_or_else(|| UtError::Usage(format!("Project '{}' not found", rev.project_id)))?;
    if let Some(id) = rev.doc_rev_id.strip_prefix("rev:")
        && let Some(job) = store.get_job(id)?
    {
        project.source_locale = job.source_lang;
        project.target_locale = job.target_lang;
        if let Some(settings) = load_settings(store, id)? {
            project.style_profile_hash = settings.style.hash().0;
            project.style_profile = settings.style;
        }
    }
    Ok(project)
}

pub(super) fn revision_glossary(
    store: &UtStore,
    rev: &DocRevisionRecord,
) -> UtResult<Option<Glossary>> {
    if let Some(id) = rev.doc_rev_id.strip_prefix("rev:")
        && let Some(settings) = load_settings(store, id)?
    {
        return Ok(settings.glossary);
    }
    store.load_project_glossary(&rev.project_id)
}

pub(super) fn changed_source() -> UtError {
    UtError::UnsupportedInput {code: "SOURCE_CHANGED".into(),
            message: "The original changed since this job started. Restore the original or start a new revision.".into()}
}
pub(super) fn check_source(path: &Path, expected: &str) -> UtResult<()> {
    if sha256_file(path)?.as_str() != expected {
        return Err(changed_source());
    }
    Ok(())
}

pub(super) fn protect_original(source: &Path, dest: &Path) -> UtResult<()> {
    if dest.try_exists()? && fs::canonicalize(dest)? == fs::canonicalize(source)? {
        return Err(UtError::Usage(
            "Choose a different output path to preserve the original.".into(),
        ));
    }
    Ok(())
}

pub(super) fn publish_job(
    store: &mut UtStore,
    staged: &Path,
    dest: &Path,
    mut receipt: TranslationReceipt,
    policy: CollisionPolicy,
    write_receipt: bool,
) -> UtResult<TranslationReceipt> {
    let id = &receipt.job_id;
    let final_path = match commit_recoverable(staged, dest, policy) {
        Ok(p) => p,
        Err(err) => {
            store.update_job_state(
                id,
                "awaiting_output_commit",
                Some(&dest.display().to_string()),
                Some(&staged.display().to_string()),
                Some(&receipt),
            )?;
            return Err(err);
        }
    };
    receipt.output_path = Some(final_path.display().to_string());
    store.update_job_state(
        id,
        &receipt.status,
        receipt.output_path.as_deref(),
        None,
        Some(&receipt),
    )?;
    store.append_job_event(id, "completed", &serde_json::to_value(&receipt)?)?;
    if write_receipt {
        let path = PathBuf::from(format!("{}.ut-receipt.json", final_path.display()));
        let staged = StagedOutput::write_bytes(&path, id, &serde_json::to_vec_pretty(&receipt)?)?;
        commit_staged_file(&staged.staged_path, &path, CollisionPolicy::NextAvailable)?;
    }
    Ok(receipt)
}
