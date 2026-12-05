//! GitHub releases: the latest release of a repository, and downloads with progress and SHA-256 checks.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;

const USER_AGENT: &str = concat!("wine-uwp-gui/", env!("CARGO_PKG_VERSION"));

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
    #[serde(default)]
    pub draft: bool,
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent(USER_AGENT)
        .try_proxy_from_env(true)
        .build()
}

/// The newest release, a pre-release too when Settings asks for them.
pub fn newest_release(repo: &str) -> Result<Release, String> {
    if !crate::settings::Settings::load().prereleases {
        return latest_release(repo);
    }
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=10");
    let list: Vec<Release> = agent()
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("couldn't reach GitHub ({repo}): {e}"))?
        .into_json()
        .map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    // newest first; drafts aren't listed to others
    list.into_iter().find(|r| !r.draft).ok_or_else(|| format!("{repo} has no releases"))
}

pub fn latest_release(repo: &str) -> Result<Release, String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    agent()
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("couldn't reach GitHub ({repo}): {e}"))?
        .into_json::<Release>()
        .map_err(|e| format!("unexpected answer from GitHub: {e}"))
}

pub fn fetch_text(url: &str) -> Result<String, String> {
    agent().get(url).call().map_err(|e| format!("{url}: {e}"))?.into_string().map_err(|e| e.to_string())
}

/// Download to `dest` (through a .part file), calling `progress` with the fraction done when the size is known.
pub fn download(url: &str, dest: &Path, mut progress: impl FnMut(Option<f32>, u64)) -> Result<(), String> {
    let resp = agent().get(url).call().map_err(|e| format!("download failed: {url}: {e}"))?;
    let total: Option<u64> = resp.header("Content-Length").and_then(|v| v.parse().ok());
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let part = dest.with_extension("part");
    let mut out = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 1 << 16];
    let mut done: u64 = 0;
    let mut last = std::time::Instant::now();
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if last.elapsed().as_millis() > 100 {
            progress(total.map(|t| done as f32 / t.max(1) as f32), done);
            last = std::time::Instant::now();
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    progress(Some(1.0), done);
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The hash in a `sha256sum` line ("<hash>  <file name>").
pub fn parse_sha256(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_lowercase();
    (h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())).then_some(h)
}

/// Compare dotted versions, ignoring a leading "v" and treating non-numeric parts as 0: "0.10.0" > "0.9.3".
pub fn newer(candidate: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim_start_matches('v').split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
    }
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// wine-uwp tags look like "11.22-uwp6": the Wine version, then wine-uwp's own number.
pub fn runtime_newer(candidate: &str, current: &str) -> bool {
    fn key(v: &str) -> (Vec<u64>, u64) {
        let (wine, uwp) = v.split_once("-uwp").unwrap_or((v, "0"));
        (wine.split('.').map(|p| p.parse().unwrap_or(0)).collect(), uwp.split('.').next().unwrap_or("0").parse().unwrap_or(0))
    }
    key(candidate) > key(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("v0.10.0", "0.9.3"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(newer("0.1.1", "0.1"));
        assert!(runtime_newer("11.22-uwp6", "11.22-uwp5"));
        assert!(runtime_newer("11.23-uwp1", "11.22-uwp9"));
        assert!(!runtime_newer("11.22-uwp5", "11.22-uwp5"));
        assert!(runtime_newer("12.0-uwp13", "11.23-uwp12"));
        assert!(runtime_newer("12.0-uwp14", "12.0-uwp13"));
        assert!(!runtime_newer("11.23-uwp12", "12.0-uwp13"));
    }

    #[test]
    fn sha_line() {
        let h = "a".repeat(64);
        assert_eq!(parse_sha256(&format!("{h}  wine-uwp-gui-x86_64\n")), Some(h));
        assert_eq!(parse_sha256("nope"), None);
    }
}
