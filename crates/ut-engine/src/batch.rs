//! File-batch checkpoints are hints. Trust only a matching local job and
//! re-hash both input and output before skipping any model work.
use super::*;
use discovery::study::{plain, prepare, publish};

pub(super) struct Run {
    root: PathBuf,
    _lease: File,
}
impl Run {
    pub(super) fn open(output: &Path) -> UtResult<Self> {
        let root = output.join(".ut-resume");
        let lease = prepare(&root, ".ut-batch-v1", true)?;
        Ok(Self {
            root,
            _lease: lease,
        })
    }
    pub(super) fn finish(&self, report: &BatchReport) -> UtResult<()> {
        publish(
            &self.root.join("summary.json"),
            &serde_json::to_vec_pretty(report)?,
        )
    }

    fn entry(&self, opts: &TranslateJobOptions) -> UtResult<PathBuf> {
        let identity = serde_json::to_vec(&(
            env!("CARGO_PKG_VERSION"),
            fs::canonicalize(&opts.input_path)?,
            &opts.output_path,
            &opts.project_id,
            &opts.source_lang,
            &opts.target_lang,
            &opts.backend_spec,
            &opts.asr_spec,
            &opts.glossary,
            &opts.style,
            opts.allow_ffmpeg,
            opts.write_receipt_file,
            &opts.format_mode,
            &opts.catalog_context,
        ))?;
        Ok(self
            .root
            .join(format!("{}.json", sha256_bytes(&identity).as_str())))
    }

    pub(super) fn cached(&self, opts: &TranslateJobOptions) -> Option<TranslationReceipt> {
        let entry = self.entry(opts).ok()?;
        let meta = plain(&entry).ok()?;
        if !meta.is_file() || meta.len() > 1024 {
            return None;
        }
        let (id, key): (JobId, String) =
            serde_json::from_reader(File::open(&entry).ok()?.take(1025)).ok()?;
        if key != entry.file_stem()?.to_str()? {
            return None;
        }
        let db = opts.db_path.clone().unwrap_or_else(default_db_path);
        let job = UtStore::open(&db).ok()?.get_job(id.as_str()).ok()??;
        let rec: TranslationReceipt = serde_json::from_str(job.receipt_json.as_deref()?).ok()?;
        let path = Path::new(rec.output_path.as_deref()?);
        let expected = opts.output_path.as_deref()?;
        if rec.job_id != id
            || rec.status != job.state
            || !matches!(
                rec.status.as_str(),
                "completed" | "completed_with_warnings" | "partial"
            )
            || job.project_id != opts.project_id
            || rec.target_lang != opts.target_lang
            || rec.output_path != job.output_path
            || fs::canonicalize(Path::new(&rec.source_path)).ok()?
                != fs::canonicalize(&opts.input_path).ok()?
            || fs::canonicalize(path.parent()?).ok()?
                != fs::canonicalize(expected.parent()?).ok()?
            || !plain(path).ok()?.is_file()
            || rec.source_sha256 != sha256_file(&opts.input_path).ok()?
            || rec.output_sha256.as_ref()? != &sha256_file(path).ok()?
        {
            return None;
        }
        Some(rec)
    }

    pub(super) fn record(
        &self,
        opts: &TranslateJobOptions,
        rec: &TranslationReceipt,
    ) -> UtResult<()> {
        let entry = self.entry(opts)?;
        let key = entry
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| UtError::Internal("Missing checkpoint key".into()))?;
        publish(&entry, &serde_json::to_vec(&(&rec.job_id, key))?)
    }
}
