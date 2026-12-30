//! Minimal Hugging Face Hub REST client: model search, file listing, and
//! streaming downloads with SHA-256 verification. Only used for the one-time
//! model download; all inference stays local afterwards.
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

const HF_BASE: &str = "https://huggingface.co";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubModel {
    pub id: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub likes: u32,
    #[serde(default)]
    pub pipeline_tag: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubFileInfo {
    pub rfilename: String,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubModelInfo {
    pub id: String,
    #[serde(default)]
    pub sha: Option<String>,
    #[serde(default)]
    pub pipeline_tag: Option<String>,
    #[serde(default)]
    pub siblings: Vec<HubFileInfo>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DownloadProgress {
    pub file: String,
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Percent-encode each `/`-separated segment of an HF repo id or file path
/// (slashes stay as structural separators). Pure function — no network (B4).
fn encode_segments(s: &str) -> String {
    s.split('/')
        .map(crate::db::connection::url_encode)
        .collect::<Vec<_>>()
        .join("/")
}

/// Pure URL builders (unit-testable without network).
fn model_info_url(repo: &str) -> String {
    format!("{HF_BASE}/api/models/{}?files=true", encode_segments(repo))
}

fn resolve_url(repo: &str, path: &str) -> String {
    format!(
        "{HF_BASE}/{}/resolve/main/{}",
        encode_segments(repo),
        encode_segments(path)
    )
}

/// Unique `.part` temp name: `{stem}.{pid}.{nanos}.{uuid8}.part` — a fixed
/// `.part` name collides across concurrent downloads of the same file (S4).
fn unique_part_name(dest: &Path) -> PathBuf {
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "piiscan".into());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let uuid = uuid::Uuid::new_v4().to_string();
    let tag = &uuid[..8];
    dest.with_file_name(format!(
        "{stem}.{id}.{nanos}.{tag}.part",
        id = std::process::id()
    ))
}

pub struct HubClient {
    http: reqwest::Client,
}

impl HubClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("piiscan/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(15))
            .build()
            .expect("reqwest client");
        Self { http }
    }

    /// Search models by free text, sorted by download count.
    pub async fn search(&self, query: &str, limit: u8) -> Result<Vec<HubModel>> {
        let url = format!("{HF_BASE}/api/models");
        let resp = self
            .http
            .get(&url)
            .query(&[
                ("search", query),
                ("limit", &limit.to_string()),
                ("sort", "downloads"),
            ])
            .send()
            .await
            .context("HF search request failed")?;
        if !resp.status().is_success() {
            bail!("HF search failed: HTTP {}", resp.status());
        }
        let models = resp.json::<Vec<HubModel>>().await?;
        Ok(models)
    }

    /// Full model info including the file list.
    pub async fn model_info(&self, repo: &str) -> Result<HubModelInfo> {
        let url = model_info_url(repo);
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            bail!("HF model info failed for {repo}: HTTP {}", resp.status());
        }
        Ok(resp.json::<HubModelInfo>().await?)
    }

    /// List files of a repo.
    pub async fn list_files(&self, repo: &str) -> Result<Vec<HubFileInfo>> {
        Ok(self.model_info(repo).await?.siblings)
    }

    /// Stream-download `repo/path` into `dest` (atomic via `.part` rename).
    /// Returns (bytes, sha256_hex). `on_progress` is called per chunk.
    pub async fn download_file(
        &self,
        repo: &str,
        path: &str,
        dest: &Path,
        on_progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<(u64, String)> {
        let url = resolve_url(repo, path);
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            bail!("download failed for {repo}/{path}: HTTP {}", resp.status());
        }
        let total = resp.content_length();
        let part = unique_part_name(dest);
        if let Some(parent) = part.parent() {
            crate::config::create_dir_private(parent)?;
        }
        // TempPath::persist uses MoveFileExW with replacement on Windows and
        // rename on Unix, so an existing model file can be replaced safely.
        let part_path = tempfile::TempPath::try_from_path(part.clone())
            .context("failed to prepare model download temporary path")?;
        let result: Result<(u64, String)> = async {
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part)
                .await?;
            let mut hasher = Sha256::new();
            let mut downloaded: u64 = 0;
            let mut stream = resp.bytes_stream();
            use futures::StreamExt;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.context("download stream error")?;
                hasher.update(&chunk);
                file.write_all(&chunk).await?;
                downloaded += chunk.len() as u64;
                on_progress(DownloadProgress {
                    file: path.to_string(),
                    downloaded,
                    total,
                });
            }
            file.flush().await?;
            drop(file);
            let sha = hex::encode(hasher.finalize());
            part_path
                .persist(dest)
                .map_err(|e| e.error)
                .context("failed to replace downloaded model file")?;
            Ok((downloaded, sha))
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        result
    }
}

impl Default for HubClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_url_keeps_plain_ids_and_encodes_unsafe_chars() {
        assert_eq!(
            resolve_url("gomin90/model", "snapshots/abc/w.bin"),
            "https://huggingface.co/gomin90/model/resolve/main/snapshots/abc/w.bin"
        );
        let url = resolve_url("own er/name", "a b/c?d");
        assert!(!url.contains(' '), "raw space must be encoded: {url}");
        assert!(
            url.contains("own%20er/name"),
            "owner segment encoded: {url}"
        );
        assert!(url.contains("a%20b/c%3Fd"), "path segment encoded: {url}");
    }

    #[test]
    fn model_info_url_encodes_repo_segments() {
        assert_eq!(
            model_info_url("a/b"),
            "https://huggingface.co/api/models/a/b?files=true"
        );
        assert!(model_info_url("x y/z").contains("x%20y/z"));
    }

    #[test]
    fn part_names_are_unique_per_call() {
        let dest = Path::new("/tmp/piiscan-models/k/model.safetensors");
        let a = unique_part_name(dest);
        let b = unique_part_name(dest);
        assert_ne!(a, b, "part names must never repeat");
        assert_eq!(a.extension().and_then(|e| e.to_str()), Some("part"));
        assert!(a.starts_with("/tmp/piiscan-models/k"));
    }

    /// Live network test against the real HF API.
    /// Run explicitly: cargo test -p piiscan-core --lib -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "requires network"]
    async fn hf_search_live() {
        let client = HubClient::new();
        let hits = client
            .search("korean ner", 5)
            .await
            .expect("live search failed");
        assert!(!hits.is_empty(), "HF returned no models");
        for h in &hits {
            println!("{} · downloads={} · likes={}", h.id, h.downloads, h.likes);
        }
    }
}
