use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ut_core::{ContentHash, UtError, UtResult, sha256_file};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPackFile {
    pub role: String, // "weights" | "license" | "asr_weights"
    pub filename: String,
    pub sha256: ContentHash,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPackManifest {
    pub schema_version: u32,
    pub pack_id: String,
    pub version: String,
    pub backend: String, // "llama_gguf" | "whisper_ggml" | "onnx_asr"
    pub supported_modes: Vec<String>,
    pub qualified_pairs: Vec<String>,
    pub min_ram_bytes: u64,
    pub license_spdx: String,
    pub files: Vec<ModelPackFile>,
}

impl ModelPackManifest {
    pub fn supports_translation(&self, from: &str, to: &str) -> bool {
        self.schema_version == ut_core::SCHEMA_VERSION
            && self.backend == "llama_gguf"
            && self.supported_modes.iter().any(|m| m == "text")
            && self.qualified_pairs.iter().any(|p| {
                parse_pair(p).is_some_and(|(a, b)| {
                    a.eq_ignore_ascii_case(from) && b.eq_ignore_ascii_case(to)
                })
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReport {
    pub pack_id: String,
    pub version: String,
    pub verified: bool,
    pub missing_files: Vec<String>,
    pub mismatched_files: Vec<String>,
}

// Regional tags can contain hyphens. Only accept the legacy separator when unambiguous.
fn parse_pair(value: &str) -> Option<(&str, &str)> {
    let valid = |(a, b): &(&str, &str)| {
        ut_core::validate_lang_code(a, false).is_ok()
            && ut_core::validate_lang_code(b, false).is_ok()
    };
    if let Some(pair) = value.split_once(':') {
        return Some(pair).filter(valid);
    }
    let mut pairs = value
        .match_indices('-')
        .map(|(i, _)| (&value[..i], &value[i + 1..]))
        .filter(valid);
    let pair = pairs.next()?;
    pairs.next().is_none().then_some(pair)
}

fn validate_registry_ident(field: &str, value: &str) -> UtResult<()> {
    if value.is_empty()
        || value.len() > 128
        || matches!(value, "." | "..")
        || value.contains("..")
        || !value
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(UtError::SecurityRefusal {
            code: "INVALID_REGISTRY_IDENTIFIER".into(),
            message: format!(
                "Invalid model registry {field} '{value}': only ASCII [A-Za-z0-9._-] without traversal allowed"
            ),
        });
    }
    Ok(())
}

/// Content-addressed offline model pack store (`blobs/sha256/<hex>` + `manifests/<pack>/<ver>.json`).
/// Zero network code: importing/verifying/removing packs works completely air-gapped.
pub struct ModelRegistry {
    root: PathBuf,
}

impl ModelRegistry {
    pub fn open(root: impl Into<PathBuf>) -> UtResult<Self> {
        let root = root.into();
        fs::create_dir_all(root.join("blobs").join("sha256"))?;
        fs::create_dir_all(root.join("manifests"))?;
        fs::create_dir_all(root.join("staging"))?;
        Ok(Self { root })
    }

    pub fn default_root() -> PathBuf {
        if let Ok(custom) = std::env::var("UT_MODEL_DIR") {
            return PathBuf::from(custom);
        }
        if let Some(base) = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_DATA_HOME"))
            .map(PathBuf::from)
        {
            return base.join("UniversalTranslator").join("models");
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("universal-translator")
                .join("models");
        }
        PathBuf::from(".ut-models")
    }

    pub fn blob_path(&self, sha256: &ContentHash) -> PathBuf {
        self.root.join("blobs").join("sha256").join(sha256.as_str())
    }

    pub fn blob_path_checked(&self, sha256: &ContentHash) -> UtResult<PathBuf> {
        if !sha256.is_valid_sha256_hex() {
            return Err(UtError::SecurityRefusal {
                code: "INVALID_BLOB_DIGEST".into(),
                message: format!(
                    "Invalid SHA-256 blob digest '{}': expected 64 lowercase hex characters",
                    sha256.short()
                ),
            });
        }
        Ok(self.blob_path(sha256))
    }

    /// Air-gapped local model import: hashes file with SHA-256, stores immutable blob, writes manifest atomically.
    #[allow(clippy::too_many_arguments)]
    pub fn import_local_file(
        &self,
        pack_id: &str,
        version: &str,
        backend: &str,
        license_spdx: &str,
        qualified_pairs: Vec<String>,
        min_ram_bytes: u64,
        source_file: &Path,
    ) -> UtResult<ModelPackManifest> {
        validate_registry_ident("pack_id", pack_id)?;
        validate_registry_ident("version", version)?;
        if !matches!(backend, "llama_gguf" | "whisper_ggml" | "onnx_asr") {
            return Err(UtError::Usage(
                "Choose llama_gguf, whisper_ggml or onnx_asr.".into(),
            ));
        }
        if qualified_pairs
            .iter()
            .any(|p| p.len() > 71 || parse_pair(p).is_none())
        {
            return Err(UtError::Usage(
                "Use language pairs such as en-de or en-US:fr-CA for regional tags.".into(),
            ));
        }
        if !source_file.is_file() {
            return Err(UtError::ModelNotInstalled(format!(
                "Source weight file does not exist: {}",
                source_file.display()
            )));
        }
        let digest = sha256_file(source_file)?;
        let bytes = fs::metadata(source_file)?.len();
        let blob_dest = self.blob_path(&digest);

        if !blob_dest.exists() {
            let staging = self.root.join("staging").join(format!(
                ".{}.{}.part",
                digest.as_str(),
                ut_core::csprng_hex(8)
            ));
            let copy_res = (|| -> UtResult<()> {
                let mut src = fs::File::open(source_file)?;
                let mut dst = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&staging)?;
                std::io::copy(&mut src, &mut dst)?;
                dst.sync_all()?;
                drop(dst);
                let verify_stage = sha256_file(&staging)?;
                if verify_stage != digest {
                    return Err(UtError::Internal("staged blob digest mismatch".into()));
                }
                fs::rename(&staging, &blob_dest)?;
                Ok(())
            })();
            if let Err(err) = copy_res {
                let _ = fs::remove_file(&staging);
                return Err(err);
            }
        }

        let filename = source_file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.bin")
            .to_string();

        let manifest = ModelPackManifest {
            schema_version: ut_core::SCHEMA_VERSION,
            pack_id: pack_id.to_string(),
            version: version.to_string(),
            backend: backend.to_string(),
            supported_modes: match backend {
                "whisper_ggml" | "onnx_asr" => vec!["transcribe".into()],
                "llama_gguf" => vec!["text".into()],
                _ => vec![],
            },
            qualified_pairs,
            min_ram_bytes,
            license_spdx: license_spdx.to_string(),
            files: vec![ModelPackFile {
                role: "weights".into(),
                filename,
                sha256: digest,
                bytes,
            }],
        };

        let pack_dir = self.root.join("manifests").join(pack_id);
        fs::create_dir_all(&pack_dir)?;
        let manifest_path = pack_dir.join(format!("{version}.manifest.json"));
        let tmp_manifest = pack_dir.join(format!(
            ".{version}.{}.manifest.json.tmp",
            ut_core::csprng_hex(8)
        ));
        let manifest_bytes = serde_json::to_string_pretty(&manifest)?;
        let write_res = (|| -> UtResult<()> {
            use std::io::Write;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_manifest)?;
            f.write_all(manifest_bytes.as_bytes())?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp_manifest, &manifest_path)?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp_manifest);
            return Err(err);
        }

        Ok(manifest)
    }

    pub fn list_packs(&self) -> UtResult<Vec<ModelPackManifest>> {
        use std::io::Read;
        const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
        let mut packs = Vec::new();
        let manifests_dir = self.root.join("manifests");
        if !manifests_dir.exists() {
            return Ok(packs);
        }
        for pack_entry in fs::read_dir(&manifests_dir)? {
            let pack_entry = pack_entry?;
            let pack_ft = fs::symlink_metadata(pack_entry.path())?.file_type();
            if pack_ft.is_symlink() || !pack_ft.is_dir() {
                continue;
            }
            for file_entry in fs::read_dir(pack_entry.path())? {
                let file_entry = file_entry?;
                let path = file_entry.path();
                if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".manifest.json"))
                {
                    let Ok(meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                        continue;
                    }
                    let Ok(f) = fs::File::open(&path) else {
                        continue;
                    };
                    let mut raw = Vec::new();
                    if f.take(MAX_MANIFEST_BYTES + 1)
                        .read_to_end(&mut raw)
                        .is_err()
                        || raw.len() as u64 > MAX_MANIFEST_BYTES
                    {
                        continue;
                    }
                    if let Ok(m) = serde_json::from_slice::<ModelPackManifest>(&raw) {
                        packs.push(m);
                    }
                }
            }
        }
        packs.sort_by(|a, b| a.pack_id.cmp(&b.pack_id).then(a.version.cmp(&b.version)));
        Ok(packs)
    }

    /// Re-hash every installed blob on demand to prove integrity.
    pub fn verify_all(&self) -> UtResult<Vec<VerifyReport>> {
        let mut reports = Vec::new();
        for pack in self.list_packs()? {
            let mut missing = Vec::new();
            let mut mismatched = Vec::new();
            for f in &pack.files {
                let p = match self.blob_path_checked(&f.sha256) {
                    Ok(p) => p,
                    Err(_) => {
                        mismatched.push(format!("{} (invalid sha256 format)", f.filename));
                        continue;
                    }
                };
                if !p.exists() {
                    missing.push(f.filename.clone());
                } else {
                    let actual = sha256_file(&p)?;
                    if actual != f.sha256 {
                        mismatched.push(format!(
                            "{} (expected {}, got {})",
                            f.filename,
                            f.sha256.short(),
                            actual.short()
                        ));
                    }
                }
            }
            reports.push(VerifyReport {
                pack_id: pack.pack_id,
                version: pack.version,
                verified: missing.is_empty() && mismatched.is_empty(),
                missing_files: missing,
                mismatched_files: mismatched,
            });
        }
        Ok(reports)
    }

    /// Resolve a pack's primary weights blob path ONLY after verifying its SHA-256 digest!
    pub fn resolve_verified_weights(&self, pack_id: &str) -> UtResult<(PathBuf, ContentHash)> {
        self.verified_weights(&self.manifest(pack_id)?)
    }

    pub fn manifest(&self, pack_id: &str) -> UtResult<ModelPackManifest> {
        let (id, version) = match pack_id.split_once('@') {
            Some((id, v)) => {
                validate_registry_ident("version", v)?;
                (id, Some(v))
            }
            None => (pack_id, None),
        };
        validate_registry_ident("pack_id", id)?;
        let mut candidates = self
            .list_packs()?
            .into_iter()
            .filter(|p| p.pack_id == id && version.is_none_or(|v| v == p.version));
        let selected = candidates.next().ok_or_else(|| {
            UtError::ModelNotInstalled(format!(
                "Model pack '{pack_id}' is not installed. Run 'translator models import' explicitly."
            ))
        })?;
        if candidates.next().is_some() {
            return Err(UtError::Usage(format!(
                "Multiple versions installed. Choose pack:{id}@<version> from 'translator models list'."
            )));
        }
        Ok(selected)
    }

    pub fn verified_weights(&self, pack: &ModelPackManifest) -> UtResult<(PathBuf, ContentHash)> {
        let pack_id = &pack.pack_id;
        let wf = pack
            .files
            .iter()
            .find(|f| f.role == "weights")
            .ok_or_else(|| {
                UtError::Internal(format!("Pack '{pack_id}' manifest has no weights file"))
            })?;
        let path = self.blob_path_checked(&wf.sha256)?;
        if !path.exists() {
            return Err(UtError::ModelNotInstalled(format!(
                "Blob missing for pack '{pack_id}' ({})",
                wf.sha256.short()
            )));
        }
        let actual = sha256_file(&path)?;
        if actual != wf.sha256 {
            return Err(UtError::SecurityRefusal {
                code: "MODEL_DIGEST_MISMATCH".into(),
                message: format!(
                    "Installed pack '{pack_id}' failed SHA-256 verification (expected {}, got {})",
                    wf.sha256.short(),
                    actual.short()
                ),
            });
        }
        Ok((path, wf.sha256.clone()))
    }

    /// Remove a model pack manifest and garbage-collect unreferenced blobs.
    pub fn remove_pack(&self, pack_id: &str) -> UtResult<usize> {
        validate_registry_ident("pack_id", pack_id)?;
        let manifests_root = fs::canonicalize(self.root.join("manifests"))?;
        let pack_dir = manifests_root.join(pack_id);
        if pack_dir.exists() {
            let meta = fs::symlink_metadata(&pack_dir)?;
            if meta.file_type().is_symlink() {
                return Err(UtError::SecurityRefusal {
                    code: "SYMLINK_REFUSED".into(),
                    message: format!("Refusing to remove symlinked pack directory '{pack_id}'"),
                });
            }
            let pack_canon = fs::canonicalize(&pack_dir)?;
            if !pack_canon.starts_with(&manifests_root) {
                return Err(UtError::SecurityRefusal {
                    code: "INVALID_REGISTRY_IDENTIFIER".into(),
                    message: format!(
                        "Pack directory '{pack_id}' resolves outside registry manifests"
                    ),
                });
            }
            fs::remove_dir_all(&pack_canon)?;
        }
        let referenced: HashSet<String> = self
            .list_packs()?
            .into_iter()
            .flat_map(|p| p.files.into_iter().map(|f| f.sha256.0))
            .collect();
        let mut removed_blobs = 0usize;
        let blobs_dir = self.root.join("blobs").join("sha256");
        if blobs_dir.exists() {
            for entry in fs::read_dir(&blobs_dir)? {
                let entry = entry?;
                if let Some(name) = entry.file_name().to_str() {
                    if !referenced.contains(name) {
                        let _ = fs::remove_file(entry.path());
                        removed_blobs += 1;
                    }
                }
            }
        }
        Ok(removed_blobs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_core::JobId;

    #[test]
    fn cas_registry_imports_verifies_detects_tampering_and_gcs() {
        let root = std::env::temp_dir().join(format!("ut_reg_{}", JobId::new()));
        let reg = ModelRegistry::open(&root).expect("open");
        let fake_weights = root.join("tiny.gguf");
        fs::write(&fake_weights, b"GGUF-SYNTHETIC-TEST-PAYLOAD").expect("seed");

        let m = reg
            .import_local_file(
                "index-translate-9b-q4",
                "1.0.0",
                "llama_gguf",
                "Apache-2.0",
                vec!["en-de".into(), "en-ja".into()],
                8 * 1024 * 1024 * 1024,
                &fake_weights,
            )
            .expect("import");

        let (blob, hash) = reg
            .resolve_verified_weights("index-translate-9b-q4")
            .expect("resolve");
        assert_eq!(hash, m.files[0].sha256);

        // Tamper blob -> resolve_verified_weights MUST refuse with MODEL_DIGEST_MISMATCH!
        fs::write(&blob, b"TAMPERED-PAYLOAD").expect("tamper");
        let err = reg.resolve_verified_weights("index-translate-9b-q4");
        assert!(matches!(
            err,
            Err(UtError::SecurityRefusal { ref code, .. }) if code == "MODEL_DIGEST_MISMATCH"
        ));

        let gc_count = reg.remove_pack("index-translate-9b-q4").expect("gc");
        assert_eq!(gc_count, 1);

        // Adversarial path traversal / absolute path deletion attempts MUST be refused!
        for bad in [
            "../..",
            "..\\outside",
            "/etc/passwd",
            "C:\\Windows",
            "a/b",
            ".",
        ] {
            let r = reg.remove_pack(bad);
            assert!(
                matches!(r, Err(UtError::SecurityRefusal { .. })),
                "remove_pack('{bad}') must refuse with SecurityRefusal, got {r:?}"
            );
            let imp = reg.import_local_file(
                bad,
                "1.0.0",
                "llama_gguf",
                "Apache-2.0",
                vec![],
                0,
                &fake_weights,
            );
            assert!(
                matches!(imp, Err(UtError::SecurityRefusal { .. })),
                "import_local_file('{bad}') must refuse with SecurityRefusal"
            );
        }
        assert!(
            reg.blob_path_checked(&ContentHash("../../etc/passwd".into()))
                .is_err()
        );

        // Oversized manifest files (> 1 MiB) and non-file manifest entries are skipped cleanly,
        // and clean imports leave zero temporary staging artifacts.
        assert_eq!(
            fs::read_dir(root.join("staging"))
                .expect("staging dir")
                .count(),
            0
        );
        let odd_dir = root.join("manifests").join("oversized-pack");
        fs::create_dir_all(&odd_dir).expect("mkdir");
        fs::write(
            odd_dir.join("1.0.0.manifest.json"),
            vec![b' '; 1024 * 1024 + 8],
        )
        .expect("write large manifest");
        fs::create_dir_all(odd_dir.join("dir.manifest.json")).expect("mkdir manifest");
        assert!(
            reg.list_packs()
                .expect("list ignores odd entries")
                .is_empty()
        );

        let _ = fs::remove_dir_all(&root);
    }
}
