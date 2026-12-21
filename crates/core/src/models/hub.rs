//! Minimal Hugging Face Hub REST client: model search, file listing, and
//! streaming downloads with SHA-256 verification. Only used for the one-time
//! model download; all inference stays local afterwards.
use std::path::Path;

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
        let url = format!("{HF_BASE}/api/models/{repo}?files=true");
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
        let url = format!("{HF_BASE}/{repo}/resolve/main/{path}");
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            bail!("download failed for {repo}/{path}: HTTP {}", resp.status());
        }
        let total = resp.content_length();
        let part = dest.with_extension("part");
        if let Some(parent) = part.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = tokio::fs::File::create(&part).await?;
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
        tokio::fs::rename(&part, dest).await?;
        let sha = hex::encode(hasher.finalize());
        Ok((downloaded, sha))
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
