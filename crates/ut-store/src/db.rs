use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use ut_core::{
    ContentHash, Glossary, JobId, Segment, SegmentIr, StyleProfile, TranslationReceipt, UtError,
    UtResult, Warning, reject_unsafe_raw_path, sha256_str,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentProvenance {
    Untranslated,
    FreshMt,
    FuzzyRepaired,
    ImportedExternal,
    PolishedDraft,
    HumanEdited,
    HumanApproved,
    LockedIce,
}

impl SegmentProvenance {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Untranslated => "Untranslated",
            Self::FreshMt => "FreshMt",
            Self::FuzzyRepaired => "FuzzyRepaired",
            Self::ImportedExternal => "ImportedExternal",
            Self::PolishedDraft => "PolishedDraft",
            Self::HumanEdited => "HumanEdited",
            Self::HumanApproved => "HumanApproved",
            Self::LockedIce => "LockedIce",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "FreshMt" => Self::FreshMt,
            "FuzzyRepaired" => Self::FuzzyRepaired,
            "ImportedExternal" => Self::ImportedExternal,
            "PolishedDraft" => Self::PolishedDraft,
            "HumanEdited" => Self::HumanEdited,
            "HumanApproved" => Self::HumanApproved,
            "LockedIce" => Self::LockedIce,
            _ => Self::Untranslated,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub job_id: JobId,
    pub project_id: String,
    pub kind: String,
    pub source_path: String,
    pub source_sha256: String,
    pub output_path: Option<String>,
    pub staged_path: Option<String>,
    pub source_lang: String,
    pub target_lang: String,
    pub model_id: String,
    pub state: String,
    pub receipt_json: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSegment {
    pub seg_id: String,
    pub doc_rev_id: String,
    pub seq_index: i64,
    pub segment: Segment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSegmentRevision {
    pub seg_rev_id: String,
    pub seg_id: String,
    pub target_ir: SegmentIr,
    pub target_plain: String,
    pub provenance: SegmentProvenance,
    pub base_rev_id: Option<String>,
    pub style_profile_hash: String,
    pub stale_reasons: Vec<String>,
    pub is_active: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub project_id: String,
    pub name: String,
    pub source_locale: String,
    pub target_locale: String,
    pub style_profile: StyleProfile,
    pub style_profile_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocRevisionRecord {
    pub doc_rev_id: String,
    pub project_id: String,
    pub source_path: String,
    pub source_sha256: String,
    pub parent_doc_rev_id: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TmEntry {
    pub tm_entry_id: String,
    pub tm_id: String,
    pub source_ir: SegmentIr,
    pub source_plain: String,
    pub target_ir: SegmentIr,
    pub target_plain: String,
    pub source_norm_hash: String,
    pub prev_seg_hash: Option<String>,
    pub next_seg_hash: Option<String>,
    pub container_role: String,
    pub style_profile_hash: String,
    pub approval_provenance: String, // strictly 'HumanApproved' | 'ImportedExternal'
    pub origin_project_id: Option<String>,
    pub approved_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPurgeCounts {
    pub projects: usize,
    pub jobs: usize,
    pub doc_revisions: usize,
    pub segments: usize,
    pub glossaries: usize,
    pub tm_stores: usize,
    pub tm_entries: usize,
    pub qa_suppressions: usize,
    pub tkg_entities: usize,
    pub tkg_edges: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRetainedCounts {
    pub other_projects: usize,
    pub other_jobs: usize,
    pub other_doc_revisions: usize,
    pub other_tm_entries: usize,
    pub original_source_files_retained: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPurgePreview {
    pub project_id: String,
    pub db_path: String,
    pub exists: bool,
    pub remove: ProjectPurgeCounts,
    pub retained: ProjectRetainedCounts,
    pub job_ids: Vec<String>,
    pub consequences: String,
    pub undo_and_retention: String,
    pub scope_fingerprint: String,
}

#[derive(Serialize)]
struct FingerprintJobRow {
    job_id: String,
    kind: String,
    source_sha256: String,
    output_path: Option<String>,
    staged_path: Option<String>,
    state: String,
    updated_at: i64,
}

#[derive(Serialize)]
struct FingerprintTkgEdgeRow {
    edge_id: String,
    subject_id: String,
    predicate: String,
    valid_from: i64,
    valid_to: Option<i64>,
    tx_from: i64,
    tx_to: Option<i64>,
    approval_state: String,
}

#[derive(Serialize)]
struct ScopeFingerprintInput<'a> {
    db_path: &'a str,
    project_id: &'a str,
    projects: &'a [(String, String, String, String, String, i64)],
    jobs: &'a [FingerprintJobRow],
    job_events: &'a [(String, i64, i64)],
    doc_revisions: &'a [(String, String, Option<String>, i64)],
    segments: &'a [(String, String, i64, String)],
    segment_revisions: &'a [(String, String, String, i64, i64)],
    glossaries: &'a [(String, String, i64)],
    tm_stores: &'a [(String, String, String, i64)],
    tm_entries: &'a [(String, String, String, String, i64)],
    qa_suppressions: &'a [(String, i64)],
    tkg_entities: &'a [(String, String, String, i64)],
    tkg_edges: &'a [FingerprintTkgEdgeRow],
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || (meta.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn is_os_root_symlink_dir(anc: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        matches!(anc.to_str(), Some("/var" | "/tmp" | "/etc"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = anc;
        false
    }
}

fn check_sqlite_sidecars_non_symlink(db_path: &Path) -> UtResult<()> {
    for suffix in ["-wal", "-shm"] {
        let mut raw = db_path.as_os_str().to_os_string();
        raw.push(suffix);
        let sidecar = PathBuf::from(raw);
        if let Ok(meta) = std::fs::symlink_metadata(&sidecar) {
            if is_symlink_or_reparse(&meta) {
                return Err(UtError::SecurityRefusal {
                    code: "PURGE_SYMLINK_REFUSED".into(),
                    message: format!("Refusing symlinked SQLite sidecar '{}'", sidecar.display()),
                });
            }
            if !meta.is_file() {
                return Err(UtError::SecurityRefusal {
                    code: "PURGE_DB_PATH_REFUSED".into(),
                    message: format!(
                        "SQLite sidecar '{}' is not a regular file.",
                        sidecar.display()
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Validate an existing, regular, non-symlink SQLite database path for purge preview/execution
/// without auto-creating missing files.
pub fn validate_purge_db_path(db_path: &Path) -> UtResult<PathBuf> {
    let raw = db_path.to_str().ok_or_else(|| UtError::SecurityRefusal {
        code: "PURGE_DB_PATH_REFUSED".into(),
        message: "Database path must be valid UTF-8.".into(),
    })?;
    reject_unsafe_raw_path(raw)?;

    if let Some(parent) = db_path.parent() {
        for anc in parent.ancestors() {
            if anc.as_os_str().is_empty() || anc.parent().is_none() || is_os_root_symlink_dir(anc) {
                continue;
            }
            if let Ok(meta) = std::fs::symlink_metadata(anc)
                && is_symlink_or_reparse(&meta)
            {
                return Err(UtError::SecurityRefusal {
                    code: "PURGE_SYMLINK_REFUSED".into(),
                    message: format!(
                        "Refusing database under symlinked parent directory: {}",
                        anc.display()
                    ),
                });
            }
        }
    }

    let meta = std::fs::symlink_metadata(db_path).map_err(|e| UtError::SecurityRefusal {
        code: "PURGE_DB_PATH_REFUSED".into(),
        message: format!(
            "Refusing missing or inaccessible database path '{}': {e}",
            db_path.display()
        ),
    })?;
    if is_symlink_or_reparse(&meta) {
        return Err(UtError::SecurityRefusal {
            code: "PURGE_SYMLINK_REFUSED".into(),
            message: format!("Refusing symlinked database path: {}", db_path.display()),
        });
    }
    if !meta.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "PURGE_DB_PATH_REFUSED".into(),
            message: format!(
                "Database path '{}' must be a regular file.",
                db_path.display()
            ),
        });
    }

    check_sqlite_sidecars_non_symlink(db_path)?;

    {
        use std::io::Read;
        let mut file = std::fs::File::open(db_path)?;
        let mut header = [0u8; 16];
        let n = file.read(&mut header)?;
        if n < 16 || &header != b"SQLite format 3\0" {
            return Err(UtError::SecurityRefusal {
                code: "PURGE_DB_PATH_REFUSED".into(),
                message: format!(
                    "Refusing '{}' because it is not an existing SQLite database file.",
                    db_path.display()
                ),
            });
        }
    }

    let canon = std::fs::canonicalize(db_path).map_err(|e| UtError::SecurityRefusal {
        code: "PURGE_DB_PATH_REFUSED".into(),
        message: format!(
            "Cannot canonicalize database path '{}': {e}",
            db_path.display()
        ),
    })?;
    check_sqlite_sidecars_non_symlink(&canon)?;
    if !canon.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "PURGE_DB_PATH_REFUSED".into(),
            message: format!(
                "Canonical database path '{}' is not a regular file.",
                canon.display()
            ),
        });
    }
    Ok(canon)
}

/// Shared SQLite WAL workspace store powering CLI + Desktop parity, resumable jobs,
/// provenance-gated Translation Memory, and O(affected) glossary invalidation.
pub struct UtStore {
    pub(crate) conn: Connection,
}

impl UtStore {
    pub fn open(path: &Path) -> UtResult<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path).map_err(|e| UtError::Storage(e.to_string()))?;
        Self::configure_and_migrate(conn)
    }

    pub fn open_in_memory() -> UtResult<Self> {
        let conn = Connection::open_in_memory().map_err(|e| UtError::Storage(e.to_string()))?;
        Self::configure_and_migrate(conn)
    }

    fn configure_and_migrate(conn: Connection) -> UtResult<Self> {
        conn.busy_timeout(Duration::from_millis(5000))
            .map_err(|e| UtError::Storage(e.to_string()))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS projects (
                project_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                source_locale TEXT NOT NULL,
                target_locale TEXT NOT NULL,
                style_profile_json TEXT NOT NULL,
                style_profile_hash TEXT NOT NULL,
                segmenter_rules_hash TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS jobs (
                job_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                source_path TEXT NOT NULL,
                source_sha256 TEXT NOT NULL,
                output_path TEXT,
                staged_path TEXT,
                source_lang TEXT NOT NULL,
                target_lang TEXT NOT NULL,
                model_id TEXT NOT NULL,
                state TEXT NOT NULL,
                receipt_json TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS job_events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id TEXT NOT NULL REFERENCES jobs(job_id) ON DELETE CASCADE,
                ts INTEGER NOT NULL,
                event_type TEXT NOT NULL,
                payload_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS doc_revisions (
                doc_rev_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                source_path TEXT NOT NULL,
                source_sha256 TEXT NOT NULL,
                parent_doc_rev_id TEXT,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS segments (
                seg_id TEXT PRIMARY KEY,
                doc_rev_id TEXT NOT NULL REFERENCES doc_revisions(doc_rev_id) ON DELETE CASCADE,
                seq_index INTEGER NOT NULL,
                segment_json TEXT NOT NULL,
                source_plain TEXT NOT NULL,
                source_norm_hash TEXT NOT NULL,
                native_anchor TEXT,
                ice_double_hash TEXT NOT NULL,
                layout_box_hash TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_segments_rev ON segments(doc_rev_id, seq_index);
            CREATE INDEX IF NOT EXISTS idx_segments_ice ON segments(doc_rev_id, ice_double_hash);
            CREATE INDEX IF NOT EXISTS idx_segments_norm ON segments(doc_rev_id, source_norm_hash);

            CREATE VIRTUAL TABLE IF NOT EXISTS segments_fts USING fts5(
                seg_id UNINDEXED,
                source_plain,
                tokenize='unicode61'
            );

            CREATE TABLE IF NOT EXISTS segment_revisions (
                seg_rev_id TEXT PRIMARY KEY,
                seg_id TEXT NOT NULL REFERENCES segments(seg_id) ON DELETE CASCADE,
                target_ir_json TEXT NOT NULL,
                target_plain TEXT NOT NULL,
                provenance_kind TEXT NOT NULL,
                base_rev_id TEXT,
                style_profile_hash TEXT NOT NULL,
                stale_reasons_json TEXT NOT NULL DEFAULT '[]',
                is_active INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_seg_rev_active ON segment_revisions(seg_id, is_active);

            CREATE TABLE IF NOT EXISTS segment_glossary_deps (
                seg_id TEXT NOT NULL REFERENCES segments(seg_id) ON DELETE CASCADE,
                concept_id TEXT NOT NULL,
                concept_rev_hash TEXT NOT NULL,
                PRIMARY KEY (seg_id, concept_id)
            );
            CREATE INDEX IF NOT EXISTS idx_seg_glossary_concept ON segment_glossary_deps(concept_id, concept_rev_hash);

            CREATE TABLE IF NOT EXISTS glossaries (
                glossary_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                name TEXT NOT NULL,
                glossary_json TEXT NOT NULL,
                glossary_hash TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS tm_stores (
                tm_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                owner_project_id TEXT,
                source_locale TEXT NOT NULL,
                target_locale TEXT NOT NULL,
                is_read_only INTEGER NOT NULL DEFAULT 0
            );

            -- Strictly write-gated durable TM: FreshMt / FuzzyRepaired / PolishedDraft CANNOT enter!
            CREATE TABLE IF NOT EXISTS tm_entries (
                tm_entry_id TEXT PRIMARY KEY,
                tm_id TEXT NOT NULL REFERENCES tm_stores(tm_id) ON DELETE CASCADE,
                source_ir_json TEXT NOT NULL,
                source_plain TEXT NOT NULL,
                target_ir_json TEXT NOT NULL,
                target_plain TEXT NOT NULL,
                source_norm_hash TEXT NOT NULL,
                prev_seg_hash TEXT,
                next_seg_hash TEXT,
                container_role TEXT NOT NULL,
                style_profile_hash TEXT NOT NULL,
                approval_provenance TEXT NOT NULL CHECK (approval_provenance IN ('HumanApproved', 'ImportedExternal')),
                origin_project_id TEXT,
                approved_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_tm_exact ON tm_entries(tm_id, source_norm_hash);

            CREATE VIRTUAL TABLE IF NOT EXISTS tm_fts USING fts5(
                tm_entry_id UNINDEXED,
                source_plain,
                tokenize='unicode61'
            );

            CREATE TABLE IF NOT EXISTS qa_suppressions (
                project_id TEXT NOT NULL,
                suppression_key TEXT NOT NULL,
                reason TEXT,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (project_id, suppression_key)
            );
            ",
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;

        crate::tkg::init_tkg_schema(&conn)?;

        Ok(Self { conn })
    }

    pub fn ensure_project(
        &mut self,
        project_id: &str,
        name: &str,
        source_locale: &str,
        target_locale: &str,
        style: &StyleProfile,
    ) -> UtResult<()> {
        let now = unix_now();
        let style_json = serde_json::to_string(style)?;
        let style_hash = style.hash().0;
        let seg_hash = sha256_str("ut-srx-rules-v2:en,de,fr,es,it,pl,ru,cjk").0;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO projects (project_id, name, source_locale, target_locale, style_profile_json, style_profile_hash, segmenter_rules_hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(project_id) DO UPDATE SET
               source_locale = excluded.source_locale,
               target_locale = excluded.target_locale,
               style_profile_json = excluded.style_profile_json,
               style_profile_hash = excluded.style_profile_hash,
               segmenter_rules_hash = excluded.segmenter_rules_hash",
            params![project_id, name, source_locale, target_locale, style_json, style_hash, seg_hash, now],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;

        // Ensure project-scoped working TM (never shared across projects silently!)
        let tm_id = format!("tm:{project_id}");
        tx.execute(
            "INSERT OR IGNORE INTO tm_stores (tm_id, name, owner_project_id, source_locale, target_locale, is_read_only)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            params![tm_id, format!("{name} Working TM"), project_id, source_locale, target_locale],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;

        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_job(
        &mut self,
        job_id: &JobId,
        project_id: &str,
        kind: &str,
        source_path: &str,
        source_sha256: &ContentHash,
        output_path: Option<&str>,
        source_lang: &str,
        target_lang: &str,
        model_id: &str,
    ) -> UtResult<()> {
        let now = unix_now();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO jobs (job_id, project_id, kind, source_path, source_sha256, output_path, staged_path, source_lang, target_lang, model_id, state, receipt_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, 'running', NULL, ?10, ?10)",
            params![job_id.as_str(), project_id, kind, source_path, source_sha256.as_str(), output_path, source_lang, target_lang, model_id, now],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn mark_resumed(&mut self, job_id: &JobId, backend: &str) -> UtResult<()> {
        let changed = self
            .conn
            .execute(
                "UPDATE jobs SET state='running', model_id=?1, updated_at=?2 WHERE job_id=?3
             AND staged_path IS NULL AND state IN ('running','failed','interrupted','cancelled')",
                params![backend, unix_now(), job_id.as_str()],
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        if changed != 1 {
            return Err(UtError::Usage(
                "This job changed. Refresh the jobs list before resuming.".into(),
            ));
        }
        Ok(())
    }

    pub fn update_job_state(
        &mut self,
        job_id: &JobId,
        state: &str,
        output_path: Option<&str>,
        staged_path: Option<&str>,
        receipt: Option<&TranslationReceipt>,
    ) -> UtResult<()> {
        let now = unix_now();
        let receipt_json = match receipt {
            Some(r) => Some(serde_json::to_string(r)?),
            None => None,
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "UPDATE jobs SET state = ?1, output_path = COALESCE(?2, output_path), staged_path = ?3, receipt_json = COALESCE(?4, receipt_json), updated_at = ?5 WHERE job_id = ?6",
            params![state, output_path, staged_path, receipt_json, now, job_id.as_str()],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn append_job_event(
        &mut self,
        job_id: &JobId,
        event_type: &str,
        payload: &serde_json::Value,
    ) -> UtResult<()> {
        let now = unix_now();
        let payload_json = serde_json::to_string(payload)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO job_events (job_id, ts, event_type, payload_json) VALUES (?1, ?2, ?3, ?4)",
            params![job_id.as_str(), now, event_type, payload_json],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn latest_job_event(&self, id: &str, kind: &str) -> UtResult<Option<String>> {
        self.conn.query_row(
            "SELECT payload_json FROM job_events WHERE job_id = ?1 AND event_type = ?2 ORDER BY seq DESC LIMIT 1",
            params![id, kind], |row| row.get(0)
        ).optional().map_err(|e| UtError::Storage(e.to_string()))
    }

    pub fn list_jobs(&self, limit: usize) -> UtResult<Vec<JobRecord>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT job_id, project_id, kind, source_path, source_sha256, output_path, staged_path, source_lang, target_lang, model_id, state, receipt_json, created_at, updated_at
                 FROM jobs ORDER BY created_at DESC, rowid DESC LIMIT ?1",
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(JobRecord {
                    job_id: JobId(r.get(0)?),
                    project_id: r.get(1)?,
                    kind: r.get(2)?,
                    source_path: r.get(3)?,
                    source_sha256: r.get(4)?,
                    output_path: r.get(5)?,
                    staged_path: r.get(6)?,
                    source_lang: r.get(7)?,
                    target_lang: r.get(8)?,
                    model_id: r.get(9)?,
                    state: r.get(10)?,
                    receipt_json: r.get(11)?,
                    created_at: r.get(12)?,
                    updated_at: r.get(13)?,
                })
            })
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| UtError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn get_job(&self, job_id: &str) -> UtResult<Option<JobRecord>> {
        self.conn
            .query_row(
                "SELECT job_id, project_id, kind, source_path, source_sha256, output_path, staged_path, source_lang, target_lang, model_id, state, receipt_json, created_at, updated_at
                 FROM jobs WHERE job_id = ?1",
                params![job_id],
                |r| {
                    Ok(JobRecord {
                        job_id: JobId(r.get(0)?),
                        project_id: r.get(1)?,
                        kind: r.get(2)?,
                        source_path: r.get(3)?,
                        source_sha256: r.get(4)?,
                        output_path: r.get(5)?,
                        staged_path: r.get(6)?,
                        source_lang: r.get(7)?,
                        target_lang: r.get(8)?,
                        model_id: r.get(9)?,
                        state: r.get(10)?,
                        receipt_json: r.get(11)?,
                        created_at: r.get(12)?,
                        updated_at: r.get(13)?,
                    })
                },
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))
    }

    pub fn save_doc_revision(
        &mut self,
        doc_rev_id: &str,
        project_id: &str,
        source_path: &str,
        source_sha256: &ContentHash,
        parent_doc_rev_id: Option<&str>,
        segments: &[Segment],
    ) -> UtResult<()> {
        let now = unix_now();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO doc_revisions (doc_rev_id, project_id, source_path, source_sha256, parent_doc_rev_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![doc_rev_id, project_id, source_path, source_sha256.as_str(), parent_doc_rev_id, now],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;

        for (idx, seg) in segments.iter().enumerate() {
            let db_seg_id = format!("{doc_rev_id}::{}", seg.id);
            let seg_json = serde_json::to_string(seg)?;
            let box_hash = seg.layout_box.as_ref().map(|b| b.digest().0);
            tx.execute(
                "INSERT INTO segments (seg_id, doc_rev_id, seq_index, segment_json, source_plain, source_norm_hash, native_anchor, ice_double_hash, layout_box_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    db_seg_id,
                    doc_rev_id,
                    idx as i64,
                    seg_json,
                    seg.source_plain,
                    seg.source_norm_hash.as_str(),
                    seg.locator.native_anchor,
                    seg.ice_double_hash.as_str(),
                    box_hash
                ],
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
            tx.execute(
                "INSERT INTO segments_fts (seg_id, source_plain) VALUES (?1, ?2)",
                params![db_seg_id, seg.source_plain],
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        }
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_doc_segments(&self, doc_rev_id: &str) -> UtResult<Vec<StoredSegment>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT seg_id, doc_rev_id, seq_index, segment_json FROM segments WHERE doc_rev_id = ?1 ORDER BY seq_index ASC",
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![doc_rev_id], |r| {
                let seg_json: String = r.get(3)?;
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    seg_json,
                ))
            })
            .map_err(|e| UtError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            let (seg_id, rev, seq_index, seg_json) =
                row.map_err(|e| UtError::Storage(e.to_string()))?;
            let segment: Segment = serde_json::from_str(&seg_json)?;
            out.push(StoredSegment {
                seg_id,
                doc_rev_id: rev,
                seq_index,
                segment,
            });
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_segment_revision(
        &mut self,
        seg_rev_id: &str,
        seg_id: &str,
        target_ir: &SegmentIr,
        provenance: SegmentProvenance,
        base_rev_id: Option<&str>,
        style_profile_hash: &str,
        stale_reasons: &[String],
        glossary_deps: &[(String, String)],
    ) -> UtResult<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        Self::write_revision(
            &tx,
            seg_rev_id,
            seg_id,
            target_ir,
            provenance,
            base_rev_id,
            style_profile_hash,
            stale_reasons,
            glossary_deps,
        )?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))
    }

    /// Store the optional project memory in the same transaction as the human decision.
    pub fn approve_revision(
        &mut self,
        stored: &StoredSegment,
        id: &str,
        target: &SegmentIr,
        expected: Option<&str>,
        style: &str,
        project: Option<&str>,
    ) -> UtResult<Option<String>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        Self::write_revision(
            &tx,
            id,
            &stored.seg_id,
            target,
            SegmentProvenance::HumanApproved,
            expected,
            style,
            &[],
            &[],
        )?;
        let entry = project
            .map(|p| {
                Self::write_memory(
                    &tx,
                    p,
                    &stored.segment,
                    target,
                    style,
                    SegmentProvenance::HumanApproved,
                )
            })
            .transpose()?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(entry)
    }

    #[allow(clippy::too_many_arguments)]
    fn write_revision(
        tx: &rusqlite::Transaction<'_>,
        seg_rev_id: &str,
        seg_id: &str,
        target_ir: &SegmentIr,
        provenance: SegmentProvenance,
        base_rev_id: Option<&str>,
        style_profile_hash: &str,
        stale_reasons: &[String],
        glossary_deps: &[(String, String)],
    ) -> UtResult<()> {
        let now = unix_now();
        let target_ir_json = serde_json::to_string(target_ir)?;
        let target_plain = target_ir.plain_text();
        let stale_json = serde_json::to_string(stale_reasons)?;

        Self::require_current(tx, seg_id, base_rev_id)?;
        tx.execute(
            "UPDATE segment_revisions SET is_active = 0 WHERE seg_id = ?1 AND is_active = 1",
            params![seg_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO segment_revisions (seg_rev_id, seg_id, target_ir_json, target_plain, provenance_kind, base_rev_id, style_profile_hash, stale_reasons_json, is_active, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9)",
            params![
                seg_rev_id,
                seg_id,
                target_ir_json,
                target_plain,
                provenance.as_str(),
                base_rev_id,
                style_profile_hash,
                stale_json,
                now
            ],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;

        tx.execute(
            "DELETE FROM segment_glossary_deps WHERE seg_id = ?1",
            params![seg_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        for (concept_id, rev_hash) in glossary_deps {
            tx.execute(
                "INSERT INTO segment_glossary_deps (seg_id, concept_id, concept_rev_hash) VALUES (?1, ?2, ?3)",
                params![seg_id, concept_id, rev_hash],
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        }

        Ok(())
    }

    fn require_current(
        tx: &rusqlite::Transaction<'_>,
        seg_id: &str,
        expected: Option<&str>,
    ) -> UtResult<()> {
        let actual: Option<String> = tx
            .query_row(
                "SELECT seg_rev_id FROM segment_revisions WHERE seg_id=?1 AND is_active=1",
                params![seg_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))?;
        if actual.as_deref() != expected {
            return Err(UtError::Usage(
                "This passage changed elsewhere. Reload the document before saving.".into(),
            ));
        }
        Ok(())
    }

    pub fn load_active_revision(&self, seg_id: &str) -> UtResult<Option<StoredSegmentRevision>> {
        let row = self
            .conn
            .query_row(
                "SELECT seg_rev_id, seg_id, target_ir_json, target_plain, provenance_kind, base_rev_id, style_profile_hash, stale_reasons_json, is_active, created_at
                 FROM segment_revisions WHERE seg_id = ?1 AND is_active = 1",
                params![seg_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, i64>(9)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))?;

        let Some((
            seg_rev_id,
            seg_id,
            target_ir_json,
            target_plain,
            prov,
            base_rev_id,
            style_hash,
            stale_json,
            is_active,
            created_at,
        )) = row
        else {
            return Ok(None);
        };
        Ok(Some(StoredSegmentRevision {
            seg_rev_id,
            seg_id,
            target_ir: serde_json::from_str(&target_ir_json)?,
            target_plain,
            provenance: SegmentProvenance::from_db(&prov),
            base_rev_id,
            style_profile_hash: style_hash,
            stale_reasons: serde_json::from_str(&stale_json)?,
            is_active: is_active != 0,
            created_at,
        }))
    }

    pub fn load_revision_by_id(&self, seg_rev_id: &str) -> UtResult<Option<StoredSegmentRevision>> {
        let row = self
            .conn
            .query_row(
                "SELECT seg_rev_id, seg_id, target_ir_json, target_plain, provenance_kind, base_rev_id, style_profile_hash, stale_reasons_json, is_active, created_at
                 FROM segment_revisions WHERE seg_rev_id = ?1",
                params![seg_rev_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, i64>(9)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))?;

        let Some((
            seg_rev_id,
            seg_id,
            target_ir_json,
            target_plain,
            prov,
            base_rev_id,
            style_hash,
            stale_json,
            is_active,
            created_at,
        )) = row
        else {
            return Ok(None);
        };
        Ok(Some(StoredSegmentRevision {
            seg_rev_id,
            seg_id,
            target_ir: serde_json::from_str(&target_ir_json)?,
            target_plain,
            provenance: SegmentProvenance::from_db(&prov),
            base_rev_id,
            style_profile_hash: style_hash,
            stale_reasons: serde_json::from_str(&stale_json)?,
            is_active: is_active != 0,
            created_at,
        }))
    }

    pub fn mark_active_revision_stale(
        &mut self,
        seg_id: &str,
        stale_reasons: &[String],
    ) -> UtResult<()> {
        let stale_json = serde_json::to_string(stale_reasons)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "UPDATE segment_revisions SET stale_reasons_json = ?1 WHERE seg_id = ?2 AND is_active = 1",
            params![stale_json, seg_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Strictly write-gated TM insertion: rejects unapproved MT/fuzzy/polish entries at Rust AND SQL layers!
    pub fn commit_tm_entry(
        &mut self,
        project_id: &str,
        segment: &Segment,
        target_ir: &SegmentIr,
        style_profile_hash: &str,
        provenance: SegmentProvenance,
    ) -> UtResult<String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let entry = Self::write_memory(
            &tx,
            project_id,
            segment,
            target_ir,
            style_profile_hash,
            provenance,
        )?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(entry)
    }

    fn write_memory(
        tx: &rusqlite::Transaction<'_>,
        project_id: &str,
        segment: &Segment,
        target_ir: &SegmentIr,
        style_profile_hash: &str,
        provenance: SegmentProvenance,
    ) -> UtResult<String> {
        let approval_str = match provenance {
            SegmentProvenance::HumanApproved => "HumanApproved",
            SegmentProvenance::ImportedExternal => "ImportedExternal",
            other => {
                return Err(UtError::Storage(format!(
                    "TM write-gate refused provenance '{:?}': only HumanApproved or ImportedExternal segments may enter durable TM",
                    other
                )));
            }
        };

        let tm_id = format!("tm:{project_id}");
        let entry_id = format!("tme:{}", JobId::new());
        let src_json = serde_json::to_string(&segment.ir)?;
        let tgt_json = serde_json::to_string(target_ir)?;
        let tgt_plain = target_ir.plain_text();
        let role = format!("{:?}", segment.container_role);
        let now = unix_now();

        tx.execute(
            "INSERT INTO tm_entries (tm_entry_id, tm_id, source_ir_json, source_plain, target_ir_json, target_plain, source_norm_hash, prev_seg_hash, next_seg_hash, container_role, style_profile_hash, approval_provenance, origin_project_id, approved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                entry_id,
                tm_id,
                src_json,
                segment.source_plain,
                tgt_json,
                tgt_plain,
                segment.source_norm_hash.as_str(),
                segment.prev_seg_hash.as_ref().map(|h| h.as_str()),
                segment.next_seg_hash.as_ref().map(|h| h.as_str()),
                role,
                style_profile_hash,
                approval_str,
                project_id,
                now
            ],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO tm_fts (tm_entry_id, source_plain) VALUES (?1, ?2)",
            params![entry_id, segment.source_plain],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(entry_id)
    }

    /// Query project-scoped TM only (zero cross-project silent reuse!).
    pub fn list_project_tm(&self, project_id: &str) -> UtResult<Vec<TmEntry>> {
        let tm_id = format!("tm:{project_id}");
        let mut stmt = self
            .conn
            .prepare(
                "SELECT tm_entry_id, tm_id, source_ir_json, source_plain, target_ir_json, target_plain, source_norm_hash, prev_seg_hash, next_seg_hash, container_role, style_profile_hash, approval_provenance, origin_project_id, approved_at
                 FROM tm_entries WHERE tm_id = ?1 ORDER BY approved_at DESC, rowid DESC",
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![tm_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, Option<String>>(12)?,
                    r.get::<_, i64>(13)?,
                ))
            })
            .map_err(|e| UtError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            let (
                tm_entry_id,
                tm_id,
                src_json,
                source_plain,
                tgt_json,
                target_plain,
                source_norm_hash,
                prev_seg_hash,
                next_seg_hash,
                container_role,
                style_profile_hash,
                approval_provenance,
                origin_project_id,
                approved_at,
            ) = row.map_err(|e| UtError::Storage(e.to_string()))?;
            out.push(TmEntry {
                tm_entry_id,
                tm_id,
                source_ir: serde_json::from_str(&src_json)?,
                source_plain,
                target_ir: serde_json::from_str(&tgt_json)?,
                target_plain,
                source_norm_hash,
                prev_seg_hash,
                next_seg_hash,
                container_role,
                style_profile_hash,
                approval_provenance,
                origin_project_id,
                approved_at,
            });
        }
        Ok(out)
    }

    pub fn save_glossary(&mut self, project_id: &str, glossary: &Glossary) -> UtResult<()> {
        let now = unix_now();
        let json = serde_json::to_string(glossary)?;
        let hash = glossary.digest().0;
        let gid = format!("gloss:{project_id}:{}", glossary.name);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO glossaries (glossary_id, project_id, name, glossary_json, glossary_hash, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(glossary_id) DO UPDATE SET glossary_json = excluded.glossary_json, glossary_hash = excluded.glossary_hash, updated_at = excluded.updated_at",
            params![gid, project_id, glossary.name, json, hash, now],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn load_project_glossary(&self, project_id: &str) -> UtResult<Option<Glossary>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT glossary_json FROM glossaries WHERE project_id = ?1 ORDER BY updated_at DESC, rowid DESC LIMIT 1",
                params![project_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))?;
        match json {
            Some(j) => Ok(Some(serde_json::from_str(&j)?)),
            None => Ok(None),
        }
    }

    /// Compute a read-only preview and target-bound scope fingerprint for purging `project_id`.
    pub fn preview_project_purge(
        &self,
        project_id: &str,
        db_path: &Path,
    ) -> UtResult<ProjectPurgePreview> {
        Self::build_project_purge_preview(&self.conn, project_id, db_path)
    }

    /// Atomically purge `project_id` iff the project exists and its live scope fingerprint inside
    /// `TransactionBehavior::Immediate` still equals `expected_fingerprint`.
    pub fn purge_project_if_fingerprint(
        &mut self,
        project_id: &str,
        db_path: &Path,
        expected_fingerprint: &str,
    ) -> UtResult<ProjectPurgePreview> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let preview = Self::build_project_purge_preview(&tx, project_id, db_path)?;
        if !preview.exists {
            return Err(UtError::SecurityRefusal {
                code: "PURGE_PROJECT_NOT_FOUND".into(),
                message: format!(
                    "Project '{}' was not found in '{}'.",
                    project_id, preview.db_path
                ),
            });
        }
        if preview.scope_fingerprint != expected_fingerprint {
            return Err(UtError::SecurityRefusal {
                code: "PURGE_CONFIRMATION_MISMATCH".into(),
                message: format!(
                    "Purge confirmation token mismatch for project '{}' in '{}'; target project or state changed since preview (zero rows deleted).",
                    project_id, preview.db_path
                ),
            });
        }
        Self::delete_project_rows(&tx, project_id)?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(preview)
    }

    /// Delete every trace of a project (jobs, revisions, segments, FTS rows, TM, glossaries, suppressions).
    pub fn purge_project(&mut self, project_id: &str) -> UtResult<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        Self::delete_project_rows(&tx, project_id)?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    fn delete_project_rows(tx: &rusqlite::Transaction<'_>, project_id: &str) -> UtResult<()> {
        let tm_id = format!("tm:{project_id}");
        let tkg_scope = format!("project:{project_id}");

        tx.execute(
            "DELETE FROM segments_fts WHERE seg_id IN (SELECT s.seg_id FROM segments s JOIN doc_revisions d ON s.doc_rev_id = d.doc_rev_id WHERE d.project_id = ?1)",
            params![project_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM tm_fts WHERE tm_entry_id IN (SELECT tm_entry_id FROM tm_entries WHERE tm_id = ?1)",
            params![tm_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM jobs WHERE project_id = ?1",
            params![project_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM doc_revisions WHERE project_id = ?1",
            params![project_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM glossaries WHERE project_id = ?1",
            params![project_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute("DELETE FROM tm_stores WHERE tm_id = ?1", params![tm_id])
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM qa_suppressions WHERE project_id = ?1",
            params![project_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM projects WHERE project_id = ?1",
            params![project_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute("DELETE FROM tkg_edges WHERE scope = ?1", params![tkg_scope])
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "DELETE FROM tkg_entities WHERE scope = ?1",
            params![tkg_scope],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    fn build_project_purge_preview(
        conn: &Connection,
        project_id: &str,
        db_path: &Path,
    ) -> UtResult<ProjectPurgePreview> {
        let canonical_db = std::fs::canonicalize(db_path)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| db_path.display().to_string());
        let tm_id = format!("tm:{project_id}");
        let tkg_scope = format!("project:{project_id}");

        let projects = query_vec(
            conn,
            "SELECT project_id, name, source_locale, target_locale, style_profile_hash, created_at
             FROM projects WHERE project_id = ?1 ORDER BY project_id ASC",
            params![project_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?;
        let jobs = query_vec(
            conn,
            "SELECT job_id, kind, source_sha256, output_path, staged_path, state, updated_at
             FROM jobs WHERE project_id = ?1 ORDER BY job_id ASC",
            params![project_id],
            |r| {
                Ok(FingerprintJobRow {
                    job_id: r.get(0)?,
                    kind: r.get(1)?,
                    source_sha256: r.get(2)?,
                    output_path: r.get(3)?,
                    staged_path: r.get(4)?,
                    state: r.get(5)?,
                    updated_at: r.get(6)?,
                })
            },
        )?;
        let job_events = query_vec(
            conn,
            "SELECT je.job_id, COUNT(*), COALESCE(MAX(je.seq), 0)
             FROM job_events je
             JOIN jobs j ON je.job_id = j.job_id
             WHERE j.project_id = ?1
             GROUP BY je.job_id
             ORDER BY je.job_id ASC",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let doc_revisions = query_vec(
            conn,
            "SELECT doc_rev_id, source_sha256, parent_doc_rev_id, created_at
             FROM doc_revisions WHERE project_id = ?1 ORDER BY doc_rev_id ASC",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let segments = query_vec(
            conn,
            "SELECT s.seg_id, s.doc_rev_id, s.seq_index, s.source_norm_hash
             FROM segments s
             JOIN doc_revisions d ON s.doc_rev_id = d.doc_rev_id
             WHERE d.project_id = ?1
             ORDER BY s.seg_id ASC",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let segment_revisions = query_vec(
            conn,
            "SELECT sr.seg_rev_id, sr.seg_id, sr.provenance_kind, sr.is_active, sr.created_at
             FROM segment_revisions sr
             JOIN segments s ON sr.seg_id = s.seg_id
             JOIN doc_revisions d ON s.doc_rev_id = d.doc_rev_id
             WHERE d.project_id = ?1
             ORDER BY sr.seg_rev_id ASC",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        let glossaries = query_vec(
            conn,
            "SELECT glossary_id, glossary_hash, updated_at
             FROM glossaries WHERE project_id = ?1 ORDER BY glossary_id ASC",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let tm_stores = query_vec(
            conn,
            "SELECT tm_id, source_locale, target_locale, is_read_only
             FROM tm_stores WHERE tm_id = ?1 ORDER BY tm_id ASC",
            params![tm_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let tm_entries = query_vec(
            conn,
            "SELECT tm_entry_id, approval_provenance, source_norm_hash, style_profile_hash, approved_at
             FROM tm_entries WHERE tm_id = ?1 ORDER BY tm_entry_id ASC",
            params![tm_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        let qa_suppressions = query_vec(
            conn,
            "SELECT suppression_key, created_at
             FROM qa_suppressions WHERE project_id = ?1 ORDER BY suppression_key ASC",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let tkg_entities = query_vec(
            conn,
            "SELECT entity_id, entity_type, canonical_name, created_at
             FROM tkg_entities WHERE scope = ?1 ORDER BY entity_id ASC",
            params![tkg_scope],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let tkg_edges = query_vec(
            conn,
            "SELECT edge_id, subject_id, predicate, valid_from, valid_to, tx_from, tx_to, approval_state
             FROM tkg_edges WHERE scope = ?1 ORDER BY edge_id ASC",
            params![tkg_scope],
            |r| {
                Ok(FingerprintTkgEdgeRow {
                    edge_id: r.get(0)?,
                    subject_id: r.get(1)?,
                    predicate: r.get(2)?,
                    valid_from: r.get(3)?,
                    valid_to: r.get(4)?,
                    tx_from: r.get(5)?,
                    tx_to: r.get(6)?,
                    approval_state: r.get(7)?,
                })
            },
        )?;

        let mut job_ids: Vec<String> = jobs.iter().map(|j| j.job_id.clone()).collect();
        job_ids.sort();

        let remove = ProjectPurgeCounts {
            projects: projects.len(),
            jobs: jobs.len(),
            doc_revisions: doc_revisions.len(),
            segments: segments.len(),
            glossaries: glossaries.len(),
            tm_stores: tm_stores.len(),
            tm_entries: tm_entries.len(),
            qa_suppressions: qa_suppressions.len(),
            tkg_entities: tkg_entities.len(),
            tkg_edges: tkg_edges.len(),
        };
        let exists = remove.projects > 0
            || remove.jobs > 0
            || remove.doc_revisions > 0
            || remove.segments > 0
            || remove.glossaries > 0
            || remove.tm_stores > 0
            || remove.tm_entries > 0
            || remove.qa_suppressions > 0
            || remove.tkg_entities > 0
            || remove.tkg_edges > 0;

        let retained = ProjectRetainedCounts {
            other_projects: count_where(
                conn,
                "SELECT COUNT(*) FROM projects WHERE project_id != ?1",
                params![project_id],
            )?,
            other_jobs: count_where(
                conn,
                "SELECT COUNT(*) FROM jobs WHERE project_id != ?1",
                params![project_id],
            )?,
            other_doc_revisions: count_where(
                conn,
                "SELECT COUNT(*) FROM doc_revisions WHERE project_id != ?1",
                params![project_id],
            )?,
            other_tm_entries: count_where(
                conn,
                "SELECT COUNT(*) FROM tm_entries WHERE tm_id != ?1",
                params![tm_id],
            )?,
            original_source_files_retained: true,
        };

        let fp_input = ScopeFingerprintInput {
            db_path: &canonical_db,
            project_id,
            projects: &projects,
            jobs: &jobs,
            job_events: &job_events,
            doc_revisions: &doc_revisions,
            segments: &segments,
            segment_revisions: &segment_revisions,
            glossaries: &glossaries,
            tm_stores: &tm_stores,
            tm_entries: &tm_entries,
            qa_suppressions: &qa_suppressions,
            tkg_entities: &tkg_entities,
            tkg_edges: &tkg_edges,
        };
        let fp_json = serde_json::to_string(&fp_input)?;
        let scope_fingerprint = sha256_str(&fp_json).0;

        let consequences = format!(
            "Permanently removes SQLite database records for project '{project_id}' from '{canonical_db}': {} project(s), {} job(s), {} doc revision(s), {} segment(s), {} glossary/glossaries, {} TM store(s), {} TM entry/entries, {} QA suppression(s), {} TKG entity/entities, and {} TKG edge(s).",
            remove.projects,
            remove.jobs,
            remove.doc_revisions,
            remove.segments,
            remove.glossaries,
            remove.tm_stores,
            remove.tm_entries,
            remove.qa_suppressions,
            remove.tkg_entities,
            remove.tkg_edges
        );
        let undo_and_retention = format!(
            "Irreversible inside the SQLite database once committed (no database undo; SQLite deletion does not guarantee SSD/FDE secure erasure). Retained untouched: {} other project(s), {} other job(s), {} other doc revision(s), {} other TM entry/entries, and all original input/output documents on disk outside the database.",
            retained.other_projects,
            retained.other_jobs,
            retained.other_doc_revisions,
            retained.other_tm_entries
        );

        Ok(ProjectPurgePreview {
            project_id: project_id.to_string(),
            db_path: canonical_db,
            exists,
            remove,
            retained,
            job_ids,
            consequences,
            undo_and_retention,
            scope_fingerprint,
        })
    }

    /// Export project TM as standard TMX 1.4b XML (preserving context & provenance properties).
    pub fn export_tmx_14b(
        &self,
        project_id: &str,
        src_lang: &str,
        tgt_lang: &str,
    ) -> UtResult<String> {
        let entries = self.list_project_tm(project_id)?;
        let src_esc = xml_esc(src_lang);
        let tgt_esc = xml_esc(tgt_lang);
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<tmx version=\"1.4\">\n");
        out.push_str(&format!(
            "  <header creationtool=\"UniversalTranslator\" creationtoolversion=\"{}\" datatype=\"PlainText\" segtype=\"sentence\" adminlang=\"en\" srclang=\"{src_esc}\" o-tmf=\"ut-ir\"/>\n",
            env!("CARGO_PKG_VERSION")
        ));
        out.push_str("  <body>\n");
        for e in entries {
            out.push_str("    <tu>\n");
            out.push_str(&format!(
                "      <prop type=\"x-ut-provenance\">{}</prop>\n",
                xml_esc(&e.approval_provenance)
            ));
            out.push_str(&format!(
                "      <prop type=\"x-ut-container-role\">{}</prop>\n",
                xml_esc(&e.container_role)
            ));
            if let Some(p) = &e.prev_seg_hash {
                out.push_str(&format!(
                    "      <prop type=\"x-ut-context-pre\">{}</prop>\n",
                    xml_esc(p)
                ));
            }
            if let Some(n) = &e.next_seg_hash {
                out.push_str(&format!(
                    "      <prop type=\"x-ut-context-post\">{}</prop>\n",
                    xml_esc(n)
                ));
            }
            out.push_str(&format!(
                "      <tuv xml:lang=\"{src_esc}\"><seg>{}</seg></tuv>\n",
                xml_esc(&e.source_plain)
            ));
            out.push_str(&format!(
                "      <tuv xml:lang=\"{tgt_esc}\"><seg>{}</seg></tuv>\n",
                xml_esc(&e.target_plain)
            ));
            out.push_str("    </tu>\n");
        }
        out.push_str("  </body>\n</tmx>\n");
        Ok(out)
    }

    /// Import standard TMX 1.4b XML into the project's isolated TM.
    /// Every imported unit is tagged strictly as `ImportedExternal` (never masquerading as `HumanApproved` ICE!).
    pub fn import_tmx_14b(
        &mut self,
        project_id: &str,
        tmx_xml: &str,
        src_lang: &str,
        tgt_lang: &str,
        style_profile_hash: &str,
    ) -> UtResult<usize> {
        let src_prefix = ut_core::glossary::primary_lang(src_lang).to_ascii_lowercase();
        let tgt_prefix = ut_core::glossary::primary_lang(tgt_lang).to_ascii_lowercase();
        let mut imported = 0usize;
        let mut cursor = 0usize;

        while let Some(rel) = tmx_xml[cursor..].find("<tu") {
            let start = cursor + rel;
            let next_b = tmx_xml.as_bytes().get(start + 3).copied();
            if !matches!(next_b, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
                cursor = start + 3;
                continue;
            }
            let Some(end_rel) = tmx_xml[start..].find("</tu>") else {
                break;
            };
            let tu_block = &tmx_xml[start..start + end_rel + 5];
            cursor = start + end_rel + 5;

            let mut src_text: Option<String> = None;
            let mut tgt_text: Option<String> = None;
            let mut tcur = 0usize;
            while let Some(trel) = tu_block[tcur..].find("<tuv") {
                let ts = tcur + trel;
                let Some(te_rel) = tu_block[ts..].find("</tuv>") else {
                    break;
                };
                let tuv = &tu_block[ts..ts + te_rel + 6];
                tcur = ts + te_rel + 6;

                let lang = extract_tmx_lang(tuv)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let seg_text = extract_tmx_seg_plain(tuv).unwrap_or_default();
                if seg_text.is_empty() {
                    continue;
                }
                if lang == src_prefix || lang.starts_with(&format!("{src_prefix}-")) {
                    src_text = Some(seg_text);
                } else if lang == tgt_prefix || lang.starts_with(&format!("{tgt_prefix}-")) {
                    tgt_text = Some(seg_text);
                }
            }

            if let (Some(s), Some(t)) = (src_text, tgt_text) {
                let src_ir = SegmentIr::plain(s.clone());
                let tgt_ir = SegmentIr::plain(t);
                let h = src_ir.normalized_hash();
                let seg = Segment {
                    id: format!("tmx:{imported}"),
                    locator: ut_core::Locator {
                        part_path: "imported.tmx".into(),
                        display: format!("tmx#{imported}"),
                        ..Default::default()
                    },
                    container_role: ut_core::ContainerRole::DocumentBody,
                    source_plain: s,
                    source_norm_hash: h.clone(),
                    prev_seg_hash: None,
                    next_seg_hash: None,
                    ice_double_hash: h,
                    ir: src_ir,
                    layout_box: None,
                };
                self.commit_tm_entry(
                    project_id,
                    &seg,
                    &tgt_ir,
                    style_profile_hash,
                    SegmentProvenance::ImportedExternal,
                )?;
                imported += 1;
            }
        }
        Ok(imported)
    }

    pub fn get_project(&self, project_id: &str) -> UtResult<Option<ProjectRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT project_id, name, source_locale, target_locale, style_profile_json, style_profile_hash
                 FROM projects WHERE project_id = ?1",
                params![project_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let Some((project_id, name, source_locale, target_locale, style_json, style_profile_hash)) =
            row
        else {
            return Ok(None);
        };
        Ok(Some(ProjectRecord {
            project_id,
            name,
            source_locale,
            target_locale,
            style_profile: serde_json::from_str(&style_json)?,
            style_profile_hash,
        }))
    }

    pub fn get_doc_revision(&self, doc_rev_id: &str) -> UtResult<Option<DocRevisionRecord>> {
        self.conn
            .query_row(
                "SELECT doc_rev_id, project_id, source_path, source_sha256, parent_doc_rev_id, created_at
                 FROM doc_revisions WHERE doc_rev_id = ?1",
                params![doc_rev_id],
                |r| {
                    Ok(DocRevisionRecord {
                        doc_rev_id: r.get(0)?,
                        project_id: r.get(1)?,
                        source_path: r.get(2)?,
                        source_sha256: r.get(3)?,
                        parent_doc_rev_id: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))
    }

    pub fn doc_rev_exists(&self, doc_rev_id: &str) -> UtResult<bool> {
        Ok(self.get_doc_revision(doc_rev_id)?.is_some())
    }

    pub fn revert_to_revision(&mut self, seg_id: &str, target_seg_rev_id: &str) -> UtResult<()> {
        let active = self
            .load_active_revision(seg_id)?
            .ok_or_else(|| UtError::Usage("No current revision to revert.".into()))?;
        self.revert_if_current(seg_id, target_seg_rev_id, &active.seg_rev_id)
    }

    pub fn revert_if_current(
        &mut self,
        seg_id: &str,
        target_seg_rev_id: &str,
        expected: &str,
    ) -> UtResult<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        Self::require_current(&tx, seg_id, Some(expected))?;
        tx.execute(
            "UPDATE segment_revisions SET is_active = 0 WHERE seg_id = ?1",
            params![seg_id],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        let changed = tx
            .execute(
                "UPDATE segment_revisions SET is_active = 1 WHERE seg_id = ?1 AND seg_rev_id = ?2",
                params![seg_id, target_seg_rev_id],
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        if changed == 0 {
            return Err(UtError::Storage(format!(
                "Segment revision '{target_seg_rev_id}' not found for '{seg_id}'"
            )));
        }
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn tm_stats(&self, project_id: &str) -> UtResult<(usize, usize, usize)> {
        let entries = self.list_project_tm(project_id)?;
        let human = entries
            .iter()
            .filter(|e| e.approval_provenance == "HumanApproved")
            .count();
        let imported = entries
            .iter()
            .filter(|e| e.approval_provenance == "ImportedExternal")
            .count();
        Ok((entries.len(), human, imported))
    }

    pub fn latest_doc_revision_for_source(
        &self,
        project_id: &str,
        source_path: &str,
    ) -> UtResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT doc_rev_id FROM doc_revisions WHERE project_id = ?1 AND source_path = ?2 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                params![project_id, source_path],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))
    }

    pub fn list_doc_revisions(&self, limit: usize) -> UtResult<Vec<(String, String, String, i64)>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT doc_rev_id, project_id, source_path, created_at FROM doc_revisions ORDER BY created_at DESC, rowid DESC LIMIT ?1",
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| UtError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn suppress_qa_warning(
        &mut self,
        project_id: &str,
        warning: &Warning,
        reason: &str,
    ) -> UtResult<()> {
        let key = sha256_str(&format!("{:?}|{}", warning.code, warning.message)).0;
        let now = unix_now();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT OR REPLACE INTO qa_suppressions (project_id, suppression_key, reason, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![project_id, key, reason, now],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }
}

fn query_vec<T, P, F>(conn: &Connection, sql: &str, params: P, map: F) -> UtResult<Vec<T>>
where
    P: rusqlite::Params,
    F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
{
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| UtError::Storage(e.to_string()))?;
    let rows = stmt
        .query_map(params, map)
        .map_err(|e| UtError::Storage(e.to_string()))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| UtError::Storage(e.to_string()))?);
    }
    Ok(out)
}

fn count_where<P: rusqlite::Params>(conn: &Connection, sql: &str, params: P) -> UtResult<usize> {
    let n: i64 = conn
        .query_row(sql, params, |r| r.get(0))
        .map_err(|e| UtError::Storage(e.to_string()))?;
    Ok(usize::try_from(n).unwrap_or(0))
}

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn extract_tmx_lang(tuv: &str) -> Option<String> {
    let open_end = tuv.find('>')?;
    let open = &tuv[..open_end];
    for attr in ["xml:lang=\"", "lang=\""] {
        if let Some(pos) = open.find(attr) {
            let start = pos + attr.len();
            if let Some(end) = open[start..].find('"') {
                return Some(open[start..start + end].to_string());
            }
        }
    }
    None
}

fn extract_tmx_seg_plain(tuv: &str) -> Option<String> {
    let mut scan = 0usize;
    let seg_open_start = loop {
        let rel = tuv[scan..].find("<seg")?;
        let abs = scan + rel;
        if matches!(
            tuv.as_bytes().get(abs + 4).copied(),
            Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')
        ) {
            break abs;
        }
        scan = abs + 4;
    };
    let s = tuv[seg_open_start..].find('>')? + seg_open_start + 1;
    let e = tuv[s..].find("</seg>")? + s;
    let raw = &tuv[s..e];
    // Strip vendor inline tag soup including `<bpt>...</bpt>`, `<ept>...</ept>`, `<ph>...</ph>`, `<it>...</it>`, `<ut>...</ut>` bodies!
    let mut plain = String::with_capacity(raw.len());
    let mut i = 0usize;
    let bytes = raw.as_bytes();
    let mut skip_inline_end: Option<&'static str> = None;
    while i < bytes.len() {
        if let Some(end_tag) = skip_inline_end {
            if let Some(rel) = raw[i..].find(end_tag) {
                i += rel + end_tag.len();
                skip_inline_end = None;
                continue;
            } else {
                break;
            }
        }
        if bytes[i] == b'<' {
            let rest = &raw[i..];
            let Some(gt) = rest.find('>') else {
                break;
            };
            let tag = &rest[..=gt];
            if !tag.ends_with("/>") {
                for (open, close) in [
                    ("<bpt", "</bpt>"),
                    ("<ept", "</ept>"),
                    ("<ph", "</ph>"),
                    ("<it", "</it>"),
                    ("<ut", "</ut>"),
                ] {
                    if tag.starts_with(open)
                        && matches!(
                            tag.as_bytes().get(open.len()).copied(),
                            Some(b'>' | b' ' | b'\t')
                        )
                    {
                        skip_inline_end = Some(close);
                        break;
                    }
                }
            }
            i += gt + 1;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap_or('\0');
        plain.push(ch);
        i += ch.len_utf8();
    }
    Some(
        plain
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
            .trim()
            .to_string(),
    )
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_core::{ContainerRole, Locator};

    fn sample_seg(text: &str) -> Segment {
        let ir = SegmentIr::plain(text);
        let h = ir.normalized_hash();
        Segment {
            id: "s1".into(),
            locator: Locator {
                part_path: "word/document.xml".into(),
                display: "p0".into(),
                ..Default::default()
            },
            container_role: ContainerRole::DocumentBody,
            source_plain: text.into(),
            source_norm_hash: h.clone(),
            prev_seg_hash: None,
            next_seg_hash: None,
            ice_double_hash: h,
            ir,
            layout_box: None,
        }
    }

    #[test]
    fn tm_write_gate_rejects_unapproved_mt_and_isolates_projects() {
        let mut store = UtStore::open_in_memory().expect("db");
        let style = StyleProfile::default_for("de");
        store
            .ensure_project("proj-a", "Alpha", "en", "de", &style)
            .expect("pA");
        store
            .ensure_project("proj-b", "Beta", "en", "de", &style)
            .expect("pB");

        let seg = sample_seg("Secret CANARY_9F3A clause.");
        let tgt = SegmentIr::plain("Geheime CANARY_9F3A Klausel.");

        // Unapproved MT MUST be refused by TM write gate
        let err = store.commit_tm_entry(
            "proj-a",
            &seg,
            &tgt,
            &style.hash().0,
            SegmentProvenance::FreshMt,
        );
        assert!(err.is_err());

        // HumanApproved succeeds in proj-a and NEVER leaks to proj-b
        store
            .commit_tm_entry(
                "proj-a",
                &seg,
                &tgt,
                &style.hash().0,
                SegmentProvenance::HumanApproved,
            )
            .expect("commit");
        assert_eq!(store.list_project_tm("proj-a").expect("listA").len(), 1);
        assert_eq!(store.list_project_tm("proj-b").expect("listB").len(), 0);

        // Purge completely removes proj-a data
        store.purge_project("proj-a").expect("purge");
        assert_eq!(
            store.list_project_tm("proj-a").expect("listA after").len(),
            0
        );
    }

    #[test]
    fn tmx_14b_export_and_import_tags_external_provenance() {
        let mut store = UtStore::open_in_memory().expect("db");
        let style = StyleProfile::default_for("de");
        store
            .ensure_project("src-proj", "Src", "en", "de", &style)
            .expect("p1");
        store
            .ensure_project("dst-proj", "Dst", "en", "de", &style)
            .expect("p2");

        let seg = sample_seg("Private offline workspace ready.");
        let tgt = SegmentIr::plain("Privater Offline-Arbeitsbereich bereit.");
        store
            .commit_tm_entry(
                "src-proj",
                &seg,
                &tgt,
                &style.hash().0,
                SegmentProvenance::HumanApproved,
            )
            .expect("commit");

        let tmx = store
            .export_tmx_14b("src-proj", "en", "de")
            .expect("export");
        assert!(tmx.contains("<tmx version=\"1.4\">"));
        let n = store
            .import_tmx_14b("dst-proj", &tmx, "en", "de", &style.hash().0)
            .expect("import");
        assert_eq!(n, 1);

        let dst_entries = store.list_project_tm("dst-proj").expect("list");
        assert_eq!(dst_entries.len(), 1);
        assert_eq!(dst_entries[0].approval_provenance, "ImportedExternal");
        assert_eq!(
            dst_entries[0].target_plain,
            "Privater Offline-Arbeitsbereich bereit."
        );
    }

    fn seed_rich_project(store: &mut UtStore, project_id: &str, job_id: &str, source_text: &str) {
        let style = StyleProfile::default_for("de");
        store
            .ensure_project(project_id, project_id, "en", "de", &style)
            .expect("ensure_project");
        let jid = JobId(job_id.into());
        let src_hash = sha256_str(source_text);
        store
            .create_job(
                &jid,
                project_id,
                "document",
                "input.txt",
                &src_hash,
                Some("output.txt"),
                "en",
                "de",
                "fake",
            )
            .expect("create_job");
        store
            .append_job_event(&jid, "started", &serde_json::json!({"ok": true}))
            .expect("event");
        let seg = sample_seg(source_text);
        let rev_id = format!("rev:{job_id}");
        store
            .save_doc_revision(
                &rev_id,
                project_id,
                "input.txt",
                &src_hash,
                None,
                std::slice::from_ref(&seg),
            )
            .expect("save_doc_revision");
        let stored = store.load_doc_segments(&rev_id).expect("load segs");
        let tgt = SegmentIr::plain(format!("DE: {source_text}"));
        store
            .approve_revision(
                &stored[0],
                &format!("srev:{job_id}"),
                &tgt,
                None,
                &style.hash().0,
                Some(project_id),
            )
            .expect("approve_revision");
        let gloss = Glossary {
            name: format!("gloss-{project_id}"),
            ..Default::default()
        };
        store.save_glossary(project_id, &gloss).expect("glossary");
        let warn = Warning {
            code: ut_core::WarningCode::OverflowRisk,
            severity: ut_core::Severity::Warning,
            locator: None,
            message: format!("warn-{project_id}"),
            detail: None,
        };
        store
            .suppress_qa_warning(project_id, &warn, "accepted")
            .expect("suppress");
        store
            .assert_tkg_edge(&crate::tkg::TkgAssertion {
                scope: format!("project:{project_id}"),
                entity_type: "term".into(),
                subject_name: format!("Term-{project_id}"),
                predicate: "preferred_de".into(),
                object_text: format!("Begriff-{project_id}"),
                valid_from: None,
                provenance: "user".into(),
                approval_state: "approved".into(),
                confidence: 1.0,
                supersede_existing: false,
            })
            .expect("tkg");
    }

    fn table_count(store: &UtStore, table: &str) -> i64 {
        store
            .conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .expect("table count")
    }

    #[test]
    fn preview_purge_fingerprint_guards_and_scopes_cleanly() {
        let dir = std::env::temp_dir().join(format!("ut-store-preview-{}", JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("jobs.utdb");
        let mut store = UtStore::open(&db_path).expect("open");

        seed_rich_project(&mut store, "alpha", "job-a2", "Alpha text");
        store
            .create_job(
                &JobId("job-a1".into()),
                "alpha",
                "document",
                "a1.txt",
                &sha256_str("a1"),
                None,
                "en",
                "de",
                "fake",
            )
            .expect("job-a1");
        seed_rich_project(&mut store, "beta", "job-b1", "Beta text");

        let preview = store
            .preview_project_purge("alpha", &db_path)
            .expect("preview alpha");
        assert!(preview.exists);
        assert_eq!(preview.project_id, "alpha");
        assert_eq!(
            preview.db_path,
            std::fs::canonicalize(&db_path)
                .expect("canon")
                .display()
                .to_string()
        );
        assert_eq!(preview.job_ids, vec!["job-a1", "job-a2"]);
        assert_eq!(
            preview.remove,
            ProjectPurgeCounts {
                projects: 1,
                jobs: 2,
                doc_revisions: 1,
                segments: 1,
                glossaries: 1,
                tm_stores: 1,
                tm_entries: 1,
                qa_suppressions: 1,
                tkg_entities: 1,
                tkg_edges: 1,
            }
        );
        assert_eq!(
            preview.retained,
            ProjectRetainedCounts {
                other_projects: 1,
                other_jobs: 1,
                other_doc_revisions: 1,
                other_tm_entries: 1,
                original_source_files_retained: true,
            }
        );
        assert!(preview.consequences.contains("alpha"));
        assert!(preview.undo_and_retention.contains("Irreversible"));
        assert!(ContentHash(preview.scope_fingerprint.clone()).is_valid_sha256_hex());

        // Missing project reports exists == false and refuses purge_project_if_fingerprint.
        let missing = store
            .preview_project_purge("does-not-exist", &db_path)
            .expect("missing preview");
        assert!(!missing.exists);
        let err_missing = store
            .purge_project_if_fingerprint("does-not-exist", &db_path, &missing.scope_fingerprint)
            .expect_err("missing project must be refused");
        assert!(
            matches!(err_missing, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_PROJECT_NOT_FOUND"),
            "{err_missing:?}"
        );

        // Wrong project token (beta preview token used against alpha, or wrong string) refuses with zero deletions.
        let beta_preview = store
            .preview_project_purge("beta", &db_path)
            .expect("beta preview");
        let mismatch = store
            .purge_project_if_fingerprint("alpha", &db_path, &beta_preview.scope_fingerprint)
            .expect_err("cross-project token must be refused");
        assert!(
            matches!(mismatch, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_CONFIRMATION_MISMATCH"),
            "{mismatch:?}"
        );
        assert_eq!(table_count(&store, "projects"), 2);
        assert_eq!(table_count(&store, "jobs"), 3);

        // Mutating alpha invalidates old fingerprint cleanly.
        store
            .update_job_state(&JobId("job-a1".into()), "failed", None, None, None)
            .expect("mutate job");
        let stale_err = store
            .purge_project_if_fingerprint("alpha", &db_path, &preview.scope_fingerprint)
            .expect_err("stale token must be refused");
        assert!(
            matches!(stale_err, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_CONFIRMATION_MISMATCH"),
            "{stale_err:?}"
        );

        // Fresh fingerprint atomically deletes alpha while retaining beta untouched.
        let fresh = store
            .preview_project_purge("alpha", &db_path)
            .expect("fresh preview");
        assert_ne!(fresh.scope_fingerprint, preview.scope_fingerprint);
        let purged = store
            .purge_project_if_fingerprint("alpha", &db_path, &fresh.scope_fingerprint)
            .expect("fresh purge");
        assert_eq!(purged, fresh);
        assert_eq!(table_count(&store, "projects"), 1);
        assert_eq!(table_count(&store, "jobs"), 1);
        assert_eq!(table_count(&store, "doc_revisions"), 1);
        assert_eq!(table_count(&store, "tm_entries"), 1);
        assert!(store.get_project("alpha").expect("q").is_none());
        assert!(store.get_project("beta").expect("q").is_some());

        // Replay of used fingerprint after purge is refused with PURGE_PROJECT_NOT_FOUND.
        let replay = store
            .purge_project_if_fingerprint("alpha", &db_path, &fresh.scope_fingerprint)
            .expect_err("replay must be refused");
        assert!(
            matches!(replay, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_PROJECT_NOT_FOUND"),
            "{replay:?}"
        );

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn purge_partial_failure_rolls_back_atomically_across_all_tables() {
        let dir = std::env::temp_dir().join(format!("ut-store-rollback-{}", JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("rollback.utdb");
        let mut store = UtStore::open(&db_path).expect("open");

        seed_rich_project(&mut store, "alpha", "job-a1", "Rollback alpha");
        seed_rich_project(&mut store, "beta", "job-b1", "Keep beta");
        let preview = store
            .preview_project_purge("alpha", &db_path)
            .expect("preview");

        // Trigger fails mid-transaction on `projects` AFTER segments_fts, tm_fts, jobs,
        // doc_revisions, glossaries, tm_stores, qa_suppressions have already executed DELETEs.
        store
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER abort_mid_purge BEFORE DELETE ON projects
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated mid-purge abort');
                 END;",
            )
            .expect("create temp trigger");

        let tables = [
            "projects",
            "jobs",
            "job_events",
            "doc_revisions",
            "segments",
            "segments_fts",
            "segment_revisions",
            "glossaries",
            "tm_stores",
            "tm_entries",
            "tm_fts",
            "qa_suppressions",
            "tkg_entities",
            "tkg_edges",
        ];
        let before: Vec<(&str, i64)> = tables
            .iter()
            .map(|&t| (t, table_count(&store, t)))
            .collect();

        let err = store
            .purge_project_if_fingerprint("alpha", &db_path, &preview.scope_fingerprint)
            .expect_err("mid-purge trigger must fail");
        assert!(
            matches!(err, UtError::Storage(ref msg) if msg.contains("simulated mid-purge abort")),
            "{err:?}"
        );

        let after: Vec<(&str, i64)> = tables
            .iter()
            .map(|&t| (t, table_count(&store, t)))
            .collect();
        assert_eq!(
            after, before,
            "rollback must leave ZERO rows deleted in ANY table"
        );

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_purge_db_path_refuses_missing_non_sqlite_and_symlinks() {
        let dir = std::env::temp_dir().join(format!("ut-store-pathguard-{}", JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");

        // Missing DB refused without auto-creating any file.
        let missing = dir.join("missing.utdb");
        let err = validate_purge_db_path(&missing).expect_err("missing db");
        assert!(
            matches!(err, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_DB_PATH_REFUSED"),
            "{err:?}"
        );
        assert!(!missing.exists());

        // Directory and non-SQLite files refused without modifying them.
        assert!(matches!(
            validate_purge_db_path(&dir),
            Err(UtError::SecurityRefusal { ref code, .. }) if code == "PURGE_DB_PATH_REFUSED"
        ));
        let empty_decoy = dir.join("decoy.utdb");
        std::fs::write(&empty_decoy, b"").expect("write decoy");
        assert!(matches!(
            validate_purge_db_path(&empty_decoy),
            Err(UtError::SecurityRefusal { ref code, .. }) if code == "PURGE_DB_PATH_REFUSED"
        ));
        assert_eq!(std::fs::read(&empty_decoy).expect("read"), b"");

        // Unsafe raw syntax refused.
        assert!(matches!(
            validate_purge_db_path(Path::new("../escape.utdb")),
            Err(UtError::SecurityRefusal { ref code, .. }) if code == "PATH_CONFINEMENT_DENIED"
        ));

        // Valid DB succeeds and returns canonical path.
        let real_db = dir.join("real.utdb");
        {
            let _store = UtStore::open(&real_db).expect("open real");
        }
        let canon = validate_purge_db_path(&real_db).expect("valid db");
        assert_eq!(canon, std::fs::canonicalize(&real_db).expect("canon"));

        // Symlink DB, symlink parent dir, and symlink -wal sidecar refused cleanly across OSes.
        let sym_db = dir.join("sym-db.utdb");
        #[cfg(unix)]
        let sym_file_res = std::os::unix::fs::symlink(&real_db, &sym_db);
        #[cfg(windows)]
        let sym_file_res = std::os::windows::fs::symlink_file(&real_db, &sym_db);
        if sym_file_res.is_ok() {
            let err = validate_purge_db_path(&sym_db).expect_err("symlink db");
            assert!(
                matches!(err, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_SYMLINK_REFUSED"),
                "{err:?}"
            );
        }

        let wal_target = dir.join("wal-target");
        std::fs::write(&wal_target, b"sidecar").expect("wal target");
        let wal_link = dir.join("real.utdb-wal");
        #[cfg(unix)]
        let sym_wal_res = std::os::unix::fs::symlink(&wal_target, &wal_link);
        #[cfg(windows)]
        let sym_wal_res = std::os::windows::fs::symlink_file(&wal_target, &wal_link);
        if sym_wal_res.is_ok() {
            let err = validate_purge_db_path(&real_db).expect_err("symlink wal sidecar");
            assert!(
                matches!(err, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_SYMLINK_REFUSED"),
                "{err:?}"
            );
            let _ = std::fs::remove_file(&wal_link);
        }

        let sym_parent = dir.join("sym-parent");
        let sub = dir.join("real-sub");
        std::fs::create_dir_all(&sub).expect("sub");
        let sub_db = sub.join("nested.utdb");
        {
            let _store = UtStore::open(&sub_db).expect("open sub");
        }
        #[cfg(unix)]
        let sym_dir_res = std::os::unix::fs::symlink(&sub, &sym_parent);
        #[cfg(windows)]
        let sym_dir_res = std::os::windows::fs::symlink_dir(&sub, &sym_parent);
        if sym_dir_res.is_ok() {
            let err = validate_purge_db_path(&sym_parent.join("nested.utdb"))
                .expect_err("symlink parent");
            assert!(
                matches!(err, UtError::SecurityRefusal { ref code, .. } if code == "PURGE_SYMLINK_REFUSED"),
                "{err:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
