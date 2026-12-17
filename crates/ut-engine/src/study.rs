//! Directory comparisons use frozen evidence. A result file is the checkpoint.
//! Discovery, comparison and ranking never modify the training packet.
use super::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use ut_core::{CancelToken, JobId, sha256_bytes, sha256_str};

const SCHEMA: &str = "ut-study-1";
const MAX_FILES: usize = 4096;
const MAX_INPUT: usize = 64 * 1024 * 1024;

fn usage(text: &str) -> UtError {
    UtError::Usage(text.into())
}

pub(crate) fn plain(path: &Path) -> UtResult<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = meta.is_symlink();
    if linked || (!meta.is_file() && !meta.is_dir()) {
        return Err(usage(
            "Choose ordinary files and directories without links.",
        ));
    }
    Ok(meta)
}

fn collect(
    dir: &Path,
    recursive: bool,
    depth: usize,
    files: &mut Vec<PathBuf>,
    count: &mut usize,
) -> UtResult<()> {
    if depth > 24 {
        return Err(usage("Directory depth exceeds 24."));
    }
    for entry in fs::read_dir(dir)? {
        *count += 1;
        if *count > 32768 {
            return Err(usage("Choose a smaller search tree."));
        }
        let path = entry?.path();
        let meta = match plain(&path) {
            Ok(m) => m,
            Err(UtError::Usage(_)) => continue,
            Err(e) => return Err(e),
        };
        if meta.is_dir() && recursive {
            collect(&path, true, depth + 1, files, count)?;
        }
        if meta.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
        {
            if files.len() >= MAX_FILES {
                return Err(usage("Compare up to 4,096 text files at a time."));
            }
            files.push(path);
        }
    }
    Ok(())
}

/// Never merge a study with someone's existing directory or follow output links.
/// The lock lives only for this process, including after a forced stop.
pub(crate) fn prepare(root: &Path, marker: &str, resume: bool) -> UtResult<fs::File> {
    fs::create_dir_all(root)?;
    if !plain(root)?.is_dir() {
        return Err(usage("Choose an output directory."));
    }
    let path = root.join(marker);
    let lock = if path.try_exists()? {
        if !resume || !plain(&path)?.is_file() {
            return Err(usage(
                "Use --resume for this run or choose a new output directory.",
            ));
        }
        fs::OpenOptions::new().read(true).write(true).open(path)?
    } else {
        if fs::read_dir(root)?.next().is_some() {
            return Err(usage("Choose an empty output directory."));
        }
        fs::File::create_new(path)?
    };
    lock.try_lock()
        .map_err(|_| usage("Another process is writing to this run."))?;
    Ok(lock)
}

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> UtResult<()> {
    if path.try_exists()? && !plain(path)?.is_file() {
        return Err(usage("Expected a regular output file."));
    }
    let staged = StagedOutput::write_bytes(path, &JobId::new(), bytes)?;
    commit_staged_file(&staged.staged_path, path, CollisionPolicy::Overwrite)?;
    Ok(())
}

#[derive(Default)]
struct Need {
    files: usize,
    occurrences: usize,
    example: Option<(String, usize, usize)>,
}

#[derive(Default)]
struct Queue {
    items: BTreeMap<(String, String), Need>,
    tokens: usize,
    proposed: usize,
    withheld: usize,
    damaged: usize,
}

impl Queue {
    fn include(&mut self, file: &str, comparison: &Comparison) {
        self.tokens += comparison.tokens;
        self.proposed += comparison.provisional;
        self.withheld += comparison.withheld;
        for r in &comparison.readings {
            match r.status.as_str() {
                "provisional" => continue,
                "unreadable" => {
                    self.damaged += r.occurrences.len();
                    continue;
                }
                _ => (),
            }
            let key = (r.status.clone(), r.signal.clone());
            // Bound memory even on documents with many singletons.
            if self.items.len() >= 65536 && !self.items.contains_key(&key) {
                continue;
            }
            let entry = self.items.entry(key).or_default();
            entry.files += 1;
            entry.occurrences += r.occurrences.len();
            if let Some(&[line, token]) = r.occurrences.first() {
                entry
                    .example
                    .get_or_insert_with(|| (file.to_owned(), line, token));
            }
        }
    }
    fn priorities(&self) -> Vec<Value> {
        let mut rows = self.items.iter().collect::<Vec<_>>();
        // Breadth before frequency. Repetition in one copy is not corroboration.
        rows.sort_by_key(|((status, _), v)| {
            std::cmp::Reverse((status == "conflict", v.files, v.occurrences))
        });
        rows.into_iter()
            .take(25)
            .map(|((status, signal), v)| {
                json!({
                    "signal":signal,"status":status,"documents":v.files,"occurrences":v.occurrences,
                    "example":v.example,"action":match status.as_str(){
                        "conflict"=>"check competing citations",
                        "unanchored"=>"look for a cited example in the evidence",
                        _=>"seek an independent parallel"
                    }
                })
            })
            .collect()
    }
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    key: String,
    digest: String,
    comparison: Comparison,
}

fn recover(path: &Path, key: &str, hash: &ut_core::ContentHash) -> Option<Comparison> {
    let meta = plain(path).ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    let bytes = read(path, 16 * 1024 * 1024).ok()?;
    let c: Checkpoint = serde_json::from_str(&bytes).ok()?;
    if c.key != key
        || c.comparison.query_sha256 != *hash
        || c.comparison.tokens > 16384
        || c.comparison.provisional > c.comparison.tokens
        || c.comparison.withheld != c.comparison.tokens - c.comparison.provisional
        || c.digest != sha256_bytes(&serde_json::to_vec(&c.comparison).ok()?).0
    {
        return None;
    }
    Some(c.comparison)
}

impl Packet {
    /// A bounded work quantum makes the same command useful in a scheduler.
    #[allow(clippy::too_many_arguments)]
    pub fn batch(
        &self,
        input: &Path,
        out: &Path,
        recursive: bool,
        resume: bool,
        limit: usize,
        cancel: &CancelToken,
    ) -> UtResult<Value> {
        self.validate()?;
        if !self.allow_export {
            return Err(UtError::SecurityRefusal {
                code: "EXPORT_DENIED".into(),
                message: "This packet does not allow findings export.".into(),
            });
        }
        if !plain(input)?.is_dir() || limit == 0 {
            return Err(usage("Use a directory and a positive work limit."));
        }
        let source = fs::canonicalize(input)?;
        fs::create_dir_all(out)?;
        let dest = fs::canonicalize(out)?;
        if dest.starts_with(&source) || source.starts_with(&dest) {
            return Err(usage("Keep the output and input directories separate."));
        }
        let mut files = vec![];
        collect(input, recursive, 0, &mut files, &mut 0)?;
        files.sort();
        if files.is_empty() {
            return Err(usage("No .txt transcriptions found."));
        }
        let _lock = prepare(out, ".ut-study-v1", resume)?;
        let evidence = sha256_bytes(&serde_json::to_vec(&self)?);
        let mut rows = vec![];
        let mut seen = BTreeSet::new();
        let mut queue = Queue::default();
        let (mut processed, mut reused, mut failed, mut pending, mut duplicates, mut bytes) =
            (0, 0, 0, 0, 0, 0);
        for path in &files {
            if cancel.is_cancelled() {
                return Err(UtError::Cancelled);
            }
            let rel = path
                .strip_prefix(input)
                .map_err(|_| usage("Invalid input path."))?;
            let name = rel.to_str().ok_or_else(|| usage("Use UTF-8 filenames."))?;
            let mut run = || -> UtResult<Value> {
                if !plain(path)?.is_file() {
                    return Err(usage("The file changed during discovery."));
                }
                let content = read(path, 128 * 1024)?;
                bytes += content.len();
                if bytes > MAX_INPUT {
                    return Err(usage("Input exceeds 64 MiB. Split this folder."));
                }
                let hash = sha256_str(content.trim_start_matches('\u{feff}'));
                let key = sha256_str(&format!(
                    "{SCHEMA}:{}:{}:{}",
                    env!("CARGO_PKG_VERSION"),
                    evidence.as_str(),
                    hash.as_str()
                ))
                .0;
                let filename = format!("{key}.json");
                let saved = out.join(&filename);
                let existing = if resume || saved.try_exists()? {
                    recover(&saved, &key, &hash)
                } else {
                    None
                };
                let cached = existing.is_some();
                let comparison = if let Some(existing) = existing {
                    reused += 1;
                    existing
                } else {
                    if processed >= limit {
                        pending += 1;
                        return Ok(json!({"source":name,"status":"pending","sha256":hash}));
                    }
                    let c = self.compare(&content)?;
                    let digest = sha256_bytes(&serde_json::to_vec(&c)?).0;
                    let checkpoint = Checkpoint {
                        key,
                        digest,
                        comparison: c,
                    };
                    let encoded = serde_json::to_vec(&checkpoint)?;
                    if encoded.len() > 16 * 1024 * 1024 {
                        return Err(usage("Result exceeds 16 MiB."));
                    }
                    publish(&saved, &encoded)?;
                    processed += 1;
                    checkpoint.comparison
                };
                let canonical = content
                    .trim_start_matches('\u{feff}')
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let duplicate = !seen.insert(sha256_str(&canonical));
                if duplicate {
                    duplicates += 1;
                } else {
                    queue.include(name, &comparison);
                }
                Ok(
                    json!({"source":name,"status":if cached {"reused"}else{"computed"},"sha256":hash,
                    "duplicate":duplicate,"result":filename,"tokens":comparison.tokens,"provisional":comparison.provisional,
                    "withheld":comparison.withheld}),
                )
            };
            match run() {
                Ok(v) => rows.push(v),
                Err(e) => {
                    failed += 1;
                    rows.push(json!({"source":name,"status":"failed","error":e.to_string()}));
                }
            }
        }
        let report = json!({"schema_version":1,"analyzer":SCHEMA,"version":env!("CARGO_PKG_VERSION"),"evidence_sha256":evidence,
            "status":if failed!=0{"partial"}else if pending>0{"paused"}else{"complete"},
            "total":rows.len(),"computed":processed,"reused":reused,"failed":failed,"pending":pending,"duplicates":duplicates,
            "unique_documents":seen.len(),"tokens":queue.tokens,"provisional":queue.proposed,"withheld":queue.withheld,"damaged":queue.damaged,
            "priority_capacity_reached":queue.items.len()>=65536,"next_evidence":queue.priorities(),"files":rows});
        publish(
            &out.join("summary.json"),
            &serde_json::to_vec_pretty(&report)?,
        )?;
        Ok(report)
    }
}
