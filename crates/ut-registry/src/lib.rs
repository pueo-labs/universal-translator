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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReport {
    pub pack_id: String,
    pub version: String,
    pub verified: bool,
    pub missing_files: Vec<String>,
    pub mismatched_files: Vec<String>,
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
        if !source_file.exists() {
            return Err(UtError::ModelNotInstalled(format!(
                "Source weight file does not exist: {}",
                source_file.display()
            )));
        }
        let digest = sha256_file(source_file)?;
        let bytes = fs::metadata(source_file)?.len();
        let blob_dest = self.blob_path(&digest);

        if !blob_dest.exists() {
            let staging = self
                .root
                .join("staging")
                .join(format!("{}.part", digest.as_str()));
            fs::copy(source_file, &staging)?;
            let verify_stage = sha256_file(&staging)?;
            if verify_stage != digest {
                let _ = fs::remove_file(&staging);
                return Err(UtError::Internal("staged blob digest mismatch".into()));
            }
            fs::rename(&staging, &blob_dest)?;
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
            supported_modes: vec!["text".into()],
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
        let tmp_manifest = pack_dir.join(format!(".{version}.manifest.json.tmp"));
        fs::write(&tmp_manifest, serde_json::to_string_pretty(&manifest)?)?;
        fs::rename(&tmp_manifest, &manifest_path)?;

        Ok(manifest)
    }

    pub fn list_packs(&self) -> UtResult<Vec<ModelPackManifest>> {
        let mut packs = Vec::new();
        let manifests_dir = self.root.join("manifests");
        if !manifests_dir.exists() {
            return Ok(packs);
        }
        for pack_entry in fs::read_dir(&manifests_dir)? {
            let pack_entry = pack_entry?;
            if !pack_entry.file_type()?.is_dir() {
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
                    let data = fs::read_to_string(&path)?;
                    if let Ok(m) = serde_json::from_str::<ModelPackManifest>(&data) {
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
        validate_registry_ident("pack_id", pack_id)?;
        let packs = self.list_packs()?;
        let pack = packs
            .into_iter()
            .rfind(|p| p.pack_id == pack_id)
            .ok_or_else(|| {
                UtError::ModelNotInstalled(format!(
                    "Model pack '{pack_id}' is not installed. Run `translator models import ...` explicitly."
                ))
            })?;
        let wf = pack
            .files
            .iter()
            .find(|f| f.role == "weights")
            .ok_or_else(|| UtError::Internal(format!("Pack '{pack_id}' manifest has no weights file")))?;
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
                    message: format!("Pack directory '{pack_id}' resolves outside registry manifests"),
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

        let (blob, hash) = reg.resolve_verified_weights("index-translate-9b-q4").expect("resolve");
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
        for bad in ["../..", "..\\outside", "/etc/passwd", "C:\\Windows", "a/b", "."] {
            let r = reg.remove_pack(bad);
            assert!(
                matches!(r, Err(UtError::SecurityRefusal { .. })),
                "remove_pack('{bad}') must refuse with SecurityRefusal, got {r:?}"
            );
            let imp = reg.import_local_file(bad, "1.0.0", "llama_gguf", "Apache-2.0", vec![], 0, &fake_weights);
            assert!(
                matches!(imp, Err(UtError::SecurityRefusal { .. })),
                "import_local_file('{bad}') must refuse with SecurityRefusal"
            );
        }
        assert!(reg.blob_path_checked(&ContentHash("../../etc/passwd".into())).is_err());

        let _ = fs::remove_dir_all(&root);
    }
}
