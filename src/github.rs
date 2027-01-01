//! GitHub releases: the latest release of a repository, and downloads with progress and SHA-256 checks.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;

const USER_AGENT: &str = concat!("pogue/", env!("CARGO_PKG_VERSION"));

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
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
    #[serde(default)]
    pub prerelease: bool,
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

/// Where GitHub answers questions (for tests: a computer of their own).
fn api() -> String {
    #[cfg(debug_assertions)]
    if let Ok(a) = std::env::var("POGUE_TEST_GITHUB") {
        return a;
    }
    "https://api.github.com".into()
}

/// What fetches this address: an https one sends to no other kind.
pub fn agent(url: &str) -> ureq::Agent {
    patient_agent(url, SILENCE)
}

/// How long a download may be silent.
pub const SILENCE: std::time::Duration = std::time::Duration::from_secs(60);

/// The same, given up once nothing came for this long.
pub fn patient_agent(url: &str, silence: std::time::Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .https_only(url.starts_with("https://"))
        .timeout_connect(silence.min(std::time::Duration::from_secs(15)))
        .timeout_read(silence)
        .user_agent(USER_AGENT)
        .try_proxy_from_env(true)
        .build()
}

/// The newest release, a pre-release too when Settings asks for them.
pub fn newest_release(repo: &str) -> Result<Release, String> {
    crate::arcade::files::online()?;
    if !crate::settings::Settings::load().prereleases {
        return latest_release(repo);
    }
    let url = format!("{}/repos/{repo}/releases?per_page=10", api());
    let list: Vec<Release> = agent(&url)
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| t!("couldn't reach GitHub ({repo}): {e}", repo, e))?
        .into_json()
        .map_err(|e| t!("unexpected answer from GitHub: {e}", e))?;
    // newest first; drafts aren't listed to others
    list.into_iter().find(|r| !r.draft).ok_or_else(|| t!("{repo} has no releases", repo))
}

pub fn latest_release(repo: &str) -> Result<Release, String> {
    crate::arcade::files::online()?;
    let url = format!("{}/repos/{repo}/releases/latest", api());
    agent(&url)
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| t!("couldn't reach GitHub ({repo}): {e}", repo, e))?
        .into_json::<Release>()
        .map_err(|e| t!("unexpected answer from GitHub: {e}", e))
}

/// The release with this tag; None: there is none.
pub fn release(repo: &str, tag: &str) -> Result<Option<Release>, String> {
    let text = fetch_text_if_there(&format!("{}/repos/{repo}/releases/tags/{tag}", api()))?;
    text.map(|t| serde_json::from_str(&t).map_err(|e| t!("unexpected answer from GitHub: {e}", e))).transpose()
}

pub fn fetch_text(url: &str) -> Result<String, String> {
    crate::arcade::files::online()?;
    agent(url).get(url).call().map_err(|e| format!("{url}: {e}"))?.into_string().map_err(|e| e.to_string()) // not translated: only the URL and the error
}

/// The same; None when there is no such file.
pub fn fetch_text_if_there(url: &str) -> Result<Option<String>, String> {
    crate::arcade::files::online()?;
    match agent(url).get(url).call() {
        Ok(r) => r.into_string().map(Some).map_err(|e| e.to_string()),
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(e) => Err(format!("{url}: {e}")), // not translated: only the URL and the error
    }
}

/// The same, of at most `most` bytes.
pub fn fetch_text_up_to(url: &str, most: u64) -> Result<String, String> {
    crate::arcade::files::online()?;
    let r = agent(url).get(url).call().map_err(|e| format!("{url}: {e}"))?; // not translated: only the URL and the error
    let mut text = String::new();
    r.into_reader().take(most).read_to_string(&mut text).map_err(|e| format!("{url}: {e}"))?; // not translated: only the URL and the error
    Ok(text)
}

/// How large the file at this address is, if it is there.
pub fn size_of(url: &str) -> Option<u64> {
    crate::arcade::files::online().ok()?;
    agent(url).head(url).call().ok()?.header("Content-Length")?.parse().ok()
}

/// Download to `dest` (through a .part file), calling `progress` with the fraction done when the size is known.
pub fn download(url: &str, dest: &Path, progress: impl FnMut(Option<f32>, u64)) -> Result<(), String> {
    download_until(url, dest, SILENCE, &|| false, progress)
}

/// The same, given up once `stop` says so (asked whenever something came), or nothing came for so long. What fails leaves nothing.
pub fn download_until(url: &str, dest: &Path, silence: std::time::Duration, stop: &dyn Fn() -> bool, progress: impl FnMut(Option<f32>, u64)) -> Result<(), String> {
    let r = get(url, dest, silence, stop, progress);
    if r.is_err() {
        let _ = std::fs::remove_file(dest.with_extension("part"));
    }
    r
}

fn get(url: &str, dest: &Path, silence: std::time::Duration, stop: &dyn Fn() -> bool, mut progress: impl FnMut(Option<f32>, u64)) -> Result<(), String> {
    crate::arcade::files::online()?;
    let resp = patient_agent(url, silence).get(url).call().map_err(|e| t!("download failed: {url}: {e}", url, e))?;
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
        let n = reader.read(&mut buf).map_err(|e| t!("download interrupted: {e}", e))?;
        if n == 0 {
            break;
        }
        if stop() {
            return Err(crate::downloads::stopped());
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

pub fn sha256_of(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// The hash in a `sha256sum` line ("<hash>  <file name>").
pub fn parse_sha256(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_lowercase();
    (h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())).then_some(h)
}

/// Compare dotted versions, ignoring a leading "v" and treating non-numeric parts as 0: "0.10.0" > "0.9.3". A
/// pre-release ("-alpha", "-beta", "-pre", "-rc") comes before its release: "1.0.0-rc1" < "1.0.0-rc2" < "1.0.0".
pub fn newer(candidate: &str, current: &str) -> bool {
    /// The numbers, and for a pre-release which kind and number it is (a release is after every one).
    fn key(v: &str) -> (Vec<u64>, (u8, Vec<u64>)) {
        let number = |p: &str| p.parse().unwrap_or(0);
        let mut numbers = Vec::new();
        let v = v.trim_start_matches('v');
        let mut stage = (u8::MAX, Vec::new());
        for (i, part) in v.split('-').enumerate() {
            let lower = part.to_ascii_lowercase();
            let kind = ["alpha", "beta", "pre", "rc"].iter().position(|k| lower.starts_with(k)).filter(|_| i > 0);
            match kind {
                Some(k) if stage.0 == u8::MAX => {
                    stage = (k as u8, lower.split('.').map(|p| number(p.trim_start_matches(char::is_alphabetic))).filter(|n| *n > 0).collect());
                }
                _ if stage.0 == u8::MAX => numbers.extend(part.split('.').map(number)),
                _ => stage.1.extend(part.split('.').map(number)),
            }
        }
        // ("1.0" is "1.0.0")
        while numbers.last() == Some(&0) {
            numbers.pop();
        }
        (numbers, stage)
    }
    key(candidate) > key(current)
}

/// The N of a release's "-pogueN", as win16rt reads it: 0 where there is none.
pub fn pogue_number(tag: &str) -> &str {
    let n = tag.rsplit_once("-pogue").map_or("", |(_, n)| n);
    let n = &n[..n.bytes().take_while(u8::is_ascii_digit).count()];
    if n.is_empty() { "0" } else { n }
}

/// wine-pogue tags look like "12.0-rc1-pogue13": Wine's tag (a release candidate comes before its release), then
/// wine-pogue's own number. Before the rename they were wine-uwp's, "11.22-uwp6", without release candidates.
pub fn runtime_newer(candidate: &str, current: &str) -> bool {
    fn key(v: &str) -> (Vec<u64>, u64, u64) {
        let (wine, n) = v.rsplit_once("-pogue").or_else(|| v.rsplit_once("-uwp")).unwrap_or((v, "0"));
        let (wine, rc) = match wine.split_once("-rc") {
            Some((w, rc)) => (w, rc.parse().unwrap_or(0)),
            None => (wine, u64::MAX),
        };
        (wine.split('.').map(|p| p.parse().unwrap_or(0)).collect(), rc, n.split('.').next().unwrap_or("0").parse().unwrap_or(0))
    }
    key(candidate) > key(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(["12.0-rc3-pogue22", "12.0-pogue7.1", "12.0", "", "12.0-pogue"].map(pogue_number), ["22", "7", "0", "0", "0"]);
        assert!(newer("v0.10.0", "0.9.3"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(newer("0.1.1", "0.1"));
        assert!(!newer("1.0", "1.0.0") && !newer("1.0.0", "1.0"));
        for (old, new) in [("1.0.0-rc1", "1.0.0"), ("1.0.0-rc1", "1.0.0-rc2"), ("1.0.0-rc2", "1.0.0-rc10"), ("1.0.0-rc.1", "v1.0.0-rc.2"),
                           ("1.0.0-alpha", "1.0.0-beta1"), ("1.0.0-beta2", "1.0.0-rc1"), ("0.9.3", "1.0.0-rc1"), ("1.0.0", "1.0.1-rc1"), ("0.9.3", "0.10.0")] {
            assert!(newer(new, old) && !newer(old, new), "{old} < {new}");
        }
        assert!(!newer("1.0.0-rc1", "1.0.0-rc1"));
        assert!(runtime_newer("11.22-uwp6", "11.22-uwp5"));
        assert!(runtime_newer("11.23-uwp1", "11.22-uwp9"));
        assert!(!runtime_newer("11.22-uwp5", "11.22-uwp5"));
        assert!(runtime_newer("12.0-uwp13", "11.23-uwp12"));
        assert!(runtime_newer("12.0-uwp14", "12.0-uwp13"));
        assert!(!runtime_newer("11.23-uwp12", "12.0-uwp13"));
        assert!(runtime_newer("12.0-rc1-pogue13", "11.23-uwp12"));
        assert!(runtime_newer("12.0-rc1-pogue14", "12.0-rc1-pogue13"));
        assert!(runtime_newer("12.0-rc2-pogue14", "12.0-rc1-pogue13"));
        assert!(runtime_newer("12.0-pogue15", "12.0-rc2-pogue14"));
        assert!(!runtime_newer("12.0-rc1-pogue13", "12.0-rc1-pogue13"));
        assert!(!runtime_newer("11.23-uwp12", "12.0-rc1-pogue13"));
    }

    #[test]
    fn sha_line() {
        let h = "a".repeat(64);
        assert_eq!(parse_sha256(&format!("{h}  pogue-x86_64\n")), Some(h));
        assert_eq!(parse_sha256("nope"), None);
    }
}
