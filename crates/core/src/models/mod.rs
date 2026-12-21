//! Local model store: manifest, catalog/HF downloads, verification, removal.
//! Models live under `<data_dir>/models/<key>/` with a JSON manifest at
//! `<data_dir>/models.json`. After download, everything runs offline.
pub mod catalog;
pub mod hub;

use std::path::PathBuf;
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

    pub fn model_dir(&self, key: &str) -> PathBuf {
        self.paths.models_dir().join(key)
    }

    pub fn primary_path(&self, m: &InstalledModel) -> PathBuf {
        self.model_dir(&m.key).join(&m.file)
    }

    pub fn file_path(&self, m: &InstalledModel, repo_rel: &str) -> PathBuf {
        self.model_dir(&m.key).join(repo_rel)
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
        let refs: Vec<&str> = files.iter().map(|s| s.as_str()).collect();
        self.download(&key, repo, &refs, display_name, kind, "hf", on_progress)
            .await
    }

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
        let dir = self.model_dir(key);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
        let mut total = 0u64;
        let mut primary_sha: Option<String> = None;
        let first = files.first().copied();
        for f in files {
            let dest = dir.join(f);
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
            let _ = std::fs::remove_dir_all(self.model_dir(key));
            self.save()?;
        }
        Ok(removed)
    }

    /// Verify presence + SHA-256 (when known) of the primary file.
    pub fn verify(&self, m: &InstalledModel) -> bool {
        let p = self.primary_path(m);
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
