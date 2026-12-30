use serde::{Deserialize, Serialize};
use std::time::Duration;

const LATEST_RELEASE_API: &str = "https://api.github.com/repos/gomin90/piiscan/releases/latest";
const RELEASE_PAGE_PREFIX: &str = "https://github.com/gomin90/piiscan/releases/tag/";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct ReleaseStatus {
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub published_at: Option<String>,
    pub update_available: bool,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    published_at: Option<String>,
}

/// Fetch only public release metadata. This never downloads or installs a binary.
pub async fn latest_release_status() -> Result<ReleaseStatus, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("piiscan-desktop")
        .build()
        .map_err(|e| format!("failed to create release client: {e}"))?;
    let release = client
        .get(LATEST_RELEASE_API)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| format!("failed to query GitHub releases: {e}"))?
        .error_for_status()
        .map_err(|e| format!("GitHub releases request failed: {e}"))?
        .json::<GitHubRelease>()
        .await
        .map_err(|e| format!("invalid GitHub release response: {e}"))?;

    let release_url = release.html_url.trim();
    if !release_url.starts_with(RELEASE_PAGE_PREFIX) {
        return Err("GitHub returned a non-official release URL".into());
    }
    let update_available = is_newer_version(&release.tag_name, env!("CARGO_PKG_VERSION"))
        .ok_or_else(|| format!("unsupported release version: {}", release.tag_name))?;
    Ok(ReleaseStatus {
        current_version: env!("CARGO_PKG_VERSION").into(),
        latest_version: release.tag_name,
        release_url: release_url.into(),
        published_at: release.published_at,
        update_available,
    })
}

fn numeric_version(input: &str) -> Option<Vec<u64>> {
    let value = input.trim();
    let value = value
        .strip_prefix('v')
        .or_else(|| value.strip_prefix('V'))
        .unwrap_or(value);
    // The latest endpoint is for stable releases. Reject pre-release/build tags
    // rather than guessing their ordering.
    if value.is_empty() || value.contains('-') || value.contains('+') {
        return None;
    }
    value
        .split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse::<u64>().ok()
        })
        .collect()
}

/// Returns `None` for unsupported versions instead of guessing an update.
pub fn is_newer_version(latest: &str, current: &str) -> Option<bool> {
    let latest = numeric_version(latest)?;
    let current = numeric_version(current)?;
    let len = latest.len().max(current.len());
    for i in 0..len {
        let a = latest.get(i).copied().unwrap_or(0);
        let b = current.get(i).copied().unwrap_or(0);
        if a != b {
            return Some(a > b);
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::{is_newer_version, latest_release_status};

    #[test]
    fn compares_numeric_release_versions() {
        assert_eq!(is_newer_version("v0.9.0", "0.8.2"), Some(true));
        assert_eq!(is_newer_version("v0.8.10", "0.8.2"), Some(true));
        assert_eq!(is_newer_version("v0.8.2", "0.8.2"), Some(false));
        assert_eq!(is_newer_version("v0.8.1", "0.8.2"), Some(false));
        assert_eq!(is_newer_version("0.9", "0.8.2"), Some(true));
        assert_eq!(is_newer_version("v1.0", "0.9.9"), Some(true));
    }

    #[test]
    fn rejects_ambiguous_versions() {
        assert_eq!(is_newer_version("latest", "0.8.2"), None);
        assert_eq!(is_newer_version("v0.9.0-beta", "0.8.2"), None);
        assert_eq!(is_newer_version("", "0.8.2"), None);
        assert_eq!(is_newer_version("v0.9.0", "not-a-version"), None);
    }

    #[tokio::test]
    #[ignore = "requires network"]
    async fn live_github_release_status() {
        let status = latest_release_status()
            .await
            .expect("GitHub release status should be available");
        assert_eq!(status.current_version, env!("CARGO_PKG_VERSION"));
        assert!(!status.latest_version.is_empty());
        assert!(status
            .release_url
            .starts_with("https://github.com/gomin90/piiscan/releases/tag/"));
    }
}
