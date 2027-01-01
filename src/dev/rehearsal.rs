//! An update tried out: this PogueDev says it is an older version, and finds a newer program on this computer.
use super::Choices;
use crate::github::{Asset, Release};
use crate::{paths, selfinstall};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Rehearsal {
    /// The version it takes itself for.
    pub version: String,
    /// The program it updates to.
    pub file: PathBuf,
}

/// The version of a program that is a PogueDev: any other one would be a Pogue that uses the regular one's folders.
fn version_of(file: &Path) -> Result<String, String> {
    let bad = || format!("{} isn't a PogueDev", file.display());
    // (it is asked only once its own words are in it: anything could be started here)
    if !std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?.windows(super::MARK.len()).any(|w| w == super::MARK.as_bytes()) {
        return Err(bad());
    }
    let out = Command::new(file).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| format!("{}: {e}", file.display()))?;
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    said.strip_prefix(paths::PROGRAM).and_then(|v| v.split_whitespace().next()).map(str::to_string).ok_or_else(bad)
}

pub fn set(version: &str, file: &Path) -> Result<String, String> {
    let new = version_of(file)?;
    if !crate::github::newer(&new, version) {
        return Err(format!("{new} isn't newer than {version}"));
    }
    if !selfinstall::running_installed_copy() {
        return Err("only the installed PogueDev can be updated".into());
    }
    Choices::change(|c| c.rehearsal = Some(Rehearsal { version: version.into(), file: file.into() }))?;
    Ok(format!("PogueDev is {version} from its next start on, and updates to {new}"))
}

pub fn is_on() -> bool {
    Choices::load().rehearsal.is_some()
}

pub fn look() -> Result<Option<Release>, String> {
    let Some(r) = Choices::load().rehearsal else { return Ok(None) };
    let new = version_of(&r.file)?;
    let asset = |name: String| Asset { name, browser_download_url: r.file.display().to_string(), size: 0 };
    let assets = vec![asset(selfinstall::ASSET.into()), asset(format!("{}.sha256", selfinstall::ASSET))];
    Ok(crate::github::newer(&new, &r.version).then(|| Release { tag_name: format!("v{new}"), body: Some("An update that is tried out.".into()), assets, draft: false, prerelease: false }))
}

/// "Download" it: the file is copied, and has to be a PogueDev still.
pub fn fetch(r: &Release, to: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let file = PathBuf::from(&r.asset(selfinstall::ASSET).ok_or("no program")?.browser_download_url);
    version_of(&file)?;
    std::fs::copy(&file, to).map_err(|e| format!("{}: {e}", file.display()))?;
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())
}

/// It is in place: it is what it says from now on.
pub fn done() {
    let _ = Choices::change(|c| c.rehearsal = None);
}

/// The version shown and compared: the older one while an update is tried out.
pub fn version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| Choices::load().rehearsal.map(|r| r.version).unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()))
}
