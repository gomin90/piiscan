//! Local model store: manifest, catalog/HF downloads, verification, removal.
//! Models live under `<data_dir>/models/<key>/` with a JSON manifest at
//! `<data_dir>/models.json`. After download, everything runs offline.
pub mod catalog;
pub mod hub;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use catalog::ModelKind;
use hub::{DownloadProgress, HubClient, HubFileInfo};

use crate::config::AppPaths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledModel {
    pub key: String,
    pub repo: String,
    /// Primary inference file (repo-relative path).
    pub file: String,
    /// All downloaded files (repo-relative paths).
    pub files: Vec<String>,
    pub display_name: String,
    pub kind: ModelKind,
    pub size_bytes: u64,
    /// SHA-256 of the primary file (verified on load/use).
    pub sha256: Option<String>,
    pub installed_at: String,
    /// "catalog" | "hf"
    pub source: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ModelManifest {
    #[serde(default)]
    pub installed: Vec<InstalledModel>,
}

struct ManifestState {
    manifest: ModelManifest,
}

/// Manifest keys become directory names under `models/` (B4). Reject
/// separators, control characters, and dot-segments — the same key feeds
/// `remove_dir_all`, so this guard blocks the deletion sink too.
fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key == "." || key == ".." {
        bail!("invalid model key: {key:?}");
    }
    if key
        .chars()
        .any(|c| c == '/' || c == '\\' || c == ':' || c.is_control())
    {
        bail!("invalid model key (separator/drive prefix/control character): {key:?}");
    }
    Ok(())
}

/// Repo-relative download paths (B4): reject `..` segments, absolute paths
/// (RootDir/Prefix), and backslashes. Internal `/` is legal
/// (`snapshots/<rev>/file.bin`) and passes.
fn validate_repo_rel(rel: &str) -> Result<()> {
    if rel.is_empty() {
        bail!("empty repo-relative path");
    }
    if rel.contains('\\') || rel.contains(':') {
        bail!("invalid repo-relative path (backslash or drive prefix): {rel:?}");
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        bail!("invalid repo-relative path (absolute): {rel:?}");
    }
    if p.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        bail!("invalid repo-relative path (unsafe component): {rel:?}");
    }
    Ok(())
}

/// Resolve `<models_dir>/<key>/<rel>` and verify the result stays under the
/// models directory. The check is lexicographic (canonicalize is unavailable
/// for paths that do not exist yet); the segment validation above already
/// makes escape impossible — this is defense in depth.
fn resolve_model_path(models_dir: &Path, key: &str, rel: &str) -> Result<PathBuf> {
    validate_key(key)?;
    validate_repo_rel(rel)?;
    let dest = models_dir.join(key).join(rel);
    if !dest.starts_with(models_dir) {
        bail!("resolved path escapes the models directory: {rel:?}");
    }
    Ok(dest)
}

pub struct ModelManager {
    paths: AppPaths,
    inner: Mutex<ManifestState>,
    hub: HubClient,
}

impl ModelManager {
    pub fn new(paths: &AppPaths) -> Self {
        let manifest =
            crate::config::read_json_file(&Self::manifest_path_for(paths)).unwrap_or_default();
        Self {
            paths: paths.clone(),
            inner: Mutex::new(ManifestState { manifest }),
            hub: HubClient::new(),
        }
    }

    fn manifest_path_for(paths: &AppPaths) -> PathBuf {
        paths.data_dir.join("models.json")
    }

    fn manifest_path(&self) -> PathBuf {
        Self::manifest_path_for(&self.paths)
    }

    pub fn installed(&self) -> Vec<InstalledModel> {
        self.inner
            .lock()
            .expect("manifest lock")
            .manifest
            .installed
            .clone()
    }

    pub fn find(&self, key: &str) -> Option<InstalledModel> {
        self.inner
            .lock()
            .expect("manifest lock")
            .manifest
            .installed
            .iter()
            .find(|m| m.key == key)
            .cloned()
    }

    pub fn model_dir(&self, key: &str) -> Result<PathBuf> {
        validate_key(key)?;
        let dir = self.paths.models_dir().join(key);
        if !dir.starts_with(self.paths.models_dir()) {
            bail!("model key escapes the models directory: {key:?}");
        }
        Ok(dir)
    }

    pub fn primary_path(&self, m: &InstalledModel) -> Result<PathBuf> {
        resolve_model_path(&self.paths.models_dir(), &m.key, &m.file)
    }

    pub fn file_path(&self, m: &InstalledModel, repo_rel: &str) -> Result<PathBuf> {
        resolve_model_path(&self.paths.models_dir(), &m.key, repo_rel)
    }

    fn save(&self) -> Result<()> {
        let guard = self.inner.lock().expect("manifest lock");
        crate::config::write_json_atomic(&self.manifest_path(), &guard.manifest)
    }
    /// Download a model from the built-in recommendation catalog.
    pub async fn download_catalog_model(
        &self,
        key: &str,
        on_progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<InstalledModel> {
        let c = catalog::find(key).context("unknown catalog model")?;
        if !c.runnable {
            bail!(
                "{} is listed for reference only (not directly runnable)",
                c.key
            );
        }
        self.download(
            c.key,
            c.repo,
            c.files,
            c.display_name,
            c.kind,
            "catalog",
            on_progress,
        )
        .await
    }

    /// Download arbitrary files from any HF repo (search-result installs).
    pub async fn download_repo_files(
        &self,
        repo: &str,
        files: &[String],
        kind: ModelKind,
        display_name: &str,
        on_progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<InstalledModel> {
        if files.is_empty() {
            bail!("no files selected");
        }
        let key = repo.replace('/', "__").to_lowercase();
        validate_key(&key)?;
        let refs: Vec<&str> = files.iter().map(|s| s.as_str()).collect();
        self.download(&key, repo, &refs, display_name, kind, "hf", on_progress)
            .await
    }

    // Internal download pipeline; arguments map directly to manifest fields.
    #[allow(clippy::too_many_arguments)]
    async fn download(
        &self,
        key: &str,
        repo: &str,
        files: &[&str],
        display_name: &str,
        kind: ModelKind,
        source: &str,
        on_progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<InstalledModel> {
        let dir = self.model_dir(key)?;
        crate::config::create_dir_private(&dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
        let mut total = 0u64;
        let mut primary_sha: Option<String> = None;
        let first = files.first().copied();
        for f in files {
            let dest = resolve_model_path(&self.paths.models_dir(), key, f)?;
            let (bytes, sha) = self.hub.download_file(repo, f, &dest, on_progress).await?;
            total += bytes;
            if Some(*f) == first {
                primary_sha = Some(sha);
            }
        }
        let m = InstalledModel {
            key: key.to_string(),
            repo: repo.to_string(),
            file: files[0].to_string(),
            files: files.iter().map(|s| s.to_string()).collect(),
            display_name: display_name.to_string(),
            kind,
            size_bytes: total,
            sha256: primary_sha,
            installed_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            source: source.to_string(),
        };
        {
            let mut guard = self.inner.lock().expect("manifest lock");
            guard.manifest.installed.retain(|x| x.key != m.key);
            guard.manifest.installed.push(m.clone());
        }
        self.save()?;
        Ok(m)
    }

    /// Remove an installed model (manifest entry + files).
    pub fn remove(&self, key: &str) -> Result<bool> {
        let removed = {
            let mut guard = self.inner.lock().expect("manifest lock");
            let before = guard.manifest.installed.len();
            guard.manifest.installed.retain(|m| m.key != key);
            guard.manifest.installed.len() != before
        };
        if removed {
            let dir = self.model_dir(key)?;
            let _ = std::fs::remove_dir_all(dir);
            self.save()?;
        }
        Ok(removed)
    }

    /// Verify presence + SHA-256 (when known) of the primary file.
    pub fn verify(&self, m: &InstalledModel) -> bool {
        let p = match self.primary_path(m) {
            Ok(p) => p,
            Err(_) => return false,
        };
        let data = match std::fs::read(&p) {
            Ok(d) => d,
            Err(_) => return false,
        };
        match &m.sha256 {
            Some(expected) => hex::encode(Sha256::digest(&data)) == *expected,
            None => true,
        }
    }

    /// Search the HF hub (network required; results are informational).
    pub async fn search_hf(&self, query: &str, limit: u8) -> Result<Vec<hub::HubModel>> {
        self.hub.search(query, limit).await
    }

    /// File list of an HF repo (for the download picker).
    pub async fn hf_files(&self, repo: &str) -> Result<Vec<HubFileInfo>> {
        self.hub.list_files(repo).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_rel_rejects_traversal_absolute_and_backslash() {
        assert!(validate_repo_rel("../../.zshrc").is_err());
        assert!(validate_repo_rel("/etc/passwd").is_err());
        assert!(validate_repo_rel("a\\..\\b").is_err());
        assert!(validate_repo_rel("C:/Users/test/db.bin").is_err());
        assert!(validate_repo_rel("C:db.bin").is_err());
        assert!(validate_repo_rel("..").is_err());
        assert!(validate_repo_rel("").is_err());
    }

    #[test]
    fn repo_rel_accepts_plain_and_nested_paths() {
        assert!(validate_repo_rel("model.safetensors").is_ok());
        assert!(validate_repo_rel("snapshots/abc/w.bin").is_ok());
    }

    #[test]
    fn key_rejects_separators_control_chars_and_dot_segments() {
        assert!(validate_key("owner__model").is_ok());
        assert!(validate_key("a/b").is_err());
        assert!(validate_key("a\\b").is_err());
        assert!(validate_key("C:foo").is_err());
        assert!(validate_key(".").is_err());
        assert!(validate_key("..").is_err());
        assert!(validate_key("a\u{7}b").is_err());
        assert!(validate_key("").is_err());
    }

    #[test]
    fn resolve_model_path_stays_under_models_dir() {
        let base = Path::new("/tmp/piiscan-models");
        let ok = resolve_model_path(base, "owner__model", "snapshots/abc/w.bin")
            .expect("legal nested path");
        assert_eq!(ok, base.join("owner__model").join("snapshots/abc/w.bin"));
        assert!(resolve_model_path(base, "owner__model", "../../.zshrc").is_err());
        assert!(resolve_model_path(base, "owner__model", "/etc/passwd").is_err());
        assert!(resolve_model_path(base, "../evil", "x.bin").is_err());
    }
}
