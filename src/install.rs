//! Installing apps: package files, package folders, and games already on this PC (Lutris prefixes, ~/Games/UWP).
use crate::jobs::{Ctx, UiEvent};
use crate::runtime::Runtime;
use crate::{paths, util};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const PACKAGE_EXTENSIONS: [&str; 4] = ["appx", "msix", "appxbundle", "msixbundle"];

pub fn is_package_file(p: &Path) -> bool {
    p.extension().map(|e| PACKAGE_EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str())).unwrap_or(false)
}
pub fn is_encrypted_package(p: &Path) -> bool {
    p.extension().map(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "eappx" | "emsix" | "eappxbundle" | "emsixbundle")).unwrap_or(false)
}
pub fn is_iso(p: &Path) -> bool {
    p.extension().map(|e| e.to_string_lossy().eq_ignore_ascii_case("iso")).unwrap_or(false)
}

/// What a package file or folder is, read from its manifest.
#[derive(Debug, Clone, Default)]
pub struct PackageInfo {
    pub name: String,
    pub version: String,
    pub display_name: String,
    pub bundle: bool,
    /// A framework package (VCLibs, .NET Native, WinUI): a runtime apps depend on, imported rather than set up.
    pub framework: bool,
}

pub fn manifest_is_framework(xml: &str) -> bool {
    let x = xml.to_lowercase().replace(' ', "");
    x.contains("framework>true</")
}

pub fn info_from_manifest(xml: &str) -> Option<PackageInfo> {
    let name = util::xml_attr(xml, "Identity", "Name")?;
    let version = util::xml_attr(xml, "Identity", "Version").unwrap_or_else(|| "0".into());
    let display = util::xml_attr(xml, "VisualElements", "DisplayName")
        .filter(|d| !d.starts_with("ms-resource:"))
        .or_else(|| util::xml_text(xml, "DisplayName").filter(|d| !d.starts_with("ms-resource:")))
        .unwrap_or_else(|| name.clone());
    Some(PackageInfo { name, version, display_name: display, bundle: false, framework: manifest_is_framework(xml) })
}

pub fn inspect_package_file(path: &Path) -> Result<PackageInfo, String> {
    if is_encrypted_package(path) {
        return Err("This is an encrypted Store download (.eappx/.emsix). Only plain .appx and .msix packages can be used.".into());
    }
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| format!("{} isn't a readable package file", path.display()))?;
    for (member, bundle) in [("AppxMetadata/AppxBundleManifest.xml", true), ("AppxManifest.xml", false)] {
        if let Ok(mut m) = z.by_name(member) {
            let mut xml = String::new();
            m.read_to_string(&mut xml).map_err(|e| e.to_string())?;
            let mut info = info_from_manifest(&xml).ok_or("the package's manifest has no identity")?;
            info.bundle = bundle;
            if bundle {
                // a bundle's manifest has no display name: the package name stands in
                info.display_name = info.name.clone();
            }
            return Ok(info);
        }
    }
    Err(format!("{} has no AppxManifest.xml: is it a UWP package?", path.display()))
}

pub fn inspect_folder(dir: &Path) -> Option<PackageInfo> {
    let xml = std::fs::read_to_string(dir.join("AppxManifest.xml")).ok()?;
    info_from_manifest(&xml)
}

/// The folder with AppxManifest.xml: this one, or one or two levels down.
pub fn find_manifest_dir(dir: &Path) -> Option<PathBuf> {
    if dir.join("AppxManifest.xml").is_file() {
        return Some(dir.to_path_buf());
    }
    let mut found = Vec::new();
    find_manifests(dir, 2, &mut found);
    found.into_iter().next()
}

/// Folders holding AppxManifest.xml under `dir`, to `depth` levels, skipping Windows' own folders.
pub fn find_manifests(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().to_lowercase();
        if ft.is_file() && name == "appxmanifest.xml" {
            out.push(dir.to_path_buf());
            return; // a package's subfolders are its own files
        }
        if ft.is_dir() && !matches!(name.as_str(), "windows" | "users" | "programdata" | "dosdevices" | "uwp" | "$recycle.bin") {
            subdirs.push(e.path());
        }
    }
    if depth == 0 {
        return;
    }
    subdirs.sort();
    for d in subdirs {
        find_manifests(&d, depth - 1, out);
    }
}

#[derive(Debug, Clone)]
pub struct Found {
    pub dir: PathBuf,
    pub info: PackageInfo,
}

/// Packages on this PC that aren't set up: in Lutris-style prefixes under ~/Games, in Lutris's game configs, and in
/// ~/Games/UWP. `known` are the package folders already set up (and every version kept).
pub fn scan_existing(known: &[PathBuf], set_up: &[String]) -> Vec<Found> {
    let mut roots: Vec<(PathBuf, usize)> = Vec::new();
    let games = paths::games_dir();
    if let Ok(rd) = std::fs::read_dir(&games) {
        for e in rd.flatten() {
            let drive_c = e.path().join("drive_c");
            if drive_c.is_dir() {
                roots.push((drive_c, 5));
            }
        }
    }
    roots.push((games.join("UWP"), 3));
    // Lutris keeps each game's prefix in ~/.config/lutris/games/*.yml ("prefix: /path")
    for dir in [paths::config_home().join("lutris/games"), paths::data_home().join("lutris/games")] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if let Ok(text) = std::fs::read_to_string(e.path()) {
                    for line in text.lines() {
                        if let Some(p) = line.trim().strip_prefix("prefix:") {
                            let p = PathBuf::from(p.trim().trim_matches(|c| c == '\'' || c == '"')).join("drive_c");
                            if p.is_dir() && !roots.iter().any(|(r, _)| *r == p) {
                                roots.push((p, 5));
                            }
                        }
                    }
                }
            }
        }
    }
    let mut dirs = Vec::new();
    for (root, depth) in roots {
        find_manifests(&root, depth, &mut dirs);
    }
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let known: Vec<PathBuf> = known.iter().map(|p| canon(p)).collect();
    let mut out: Vec<Found> = Vec::new();
    for d in dirs {
        if known.contains(&canon(&d)) {
            continue;
        }
        let Some(info) = inspect_folder(&d) else { continue };
        // frameworks (VCLibs in a game's redist folder) aren't apps
        if let Ok(xml) = std::fs::read_to_string(d.join("AppxManifest.xml")) {
            if xml.contains("<Framework>true</Framework>") || xml.contains("ResourceId=\"split") {
                continue;
            }
        }
        let _ = set_up; // another version of an app set up is offered too: it can become a version of its own
        out.push(Found { dir: d, info });
    }
    out.sort_by(|a, b| a.info.display_name.to_lowercase().cmp(&b.info.display_name.to_lowercase()).then(a.dir.cmp(&b.dir)));
    out
}

/// How to set up an app that has the same package name as one set up already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameName {
    /// Replace the version set up, keeping its saves.
    Replace,
    /// Keep both, each with its own saves, settings and logs.
    AddVersion,
}

/// Set up a package file or folder with setup-prefix.sh.
pub fn setup(ctx: &Ctx, rt: &Runtime, path: &Path, name: &str, slot: Option<String>, launcher: bool, frameworks: Option<PathBuf>)
    -> Result<String, String> {
    ctx.step(format!("Setting up {}", path.file_name().unwrap_or_default().to_string_lossy()));
    let mut cmd = rt.command("setup-prefix.sh");
    cmd.arg(path).arg(if launcher { "--shortcut" } else { "--no-shortcut" });
    if let Some(s) = &slot {
        cmd.args(["--data-slot", s]);
    }
    if let Some(f) = &frameworks {
        cmd.arg("--frameworks").arg(f);
    }
    ctx.run_ok(&mut cmd, "setup-prefix.sh")?;
    ctx.ui(UiEvent::RefreshApps { select: Some(name.to_string()) });
    Ok(format!("{name} is set up"))
}

/// The slot name for a version: the version itself.
pub fn slot_for(version: &str) -> String {
    let s: String = version.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() || !s.starts_with(|c: char| c.is_ascii_alphanumeric()) { format!("v{s}") } else { s }
}

/// Copy a folder (from a disc) recursively.
pub fn copy_dir(ctx: &Ctx, from: &Path, to: &Path) -> Result<(), String> {
    let mut total = 0u64;
    let mut files = Vec::new();
    fn walk(d: &Path, out: &mut Vec<PathBuf>, total: &mut u64) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                match e.file_type() {
                    Ok(t) if t.is_dir() => walk(&p, out, total),
                    Ok(_) => {
                        *total += e.metadata().map(|m| m.len()).unwrap_or(0);
                        out.push(p);
                    }
                    _ => {}
                }
            }
        }
    }
    walk(from, &mut files, &mut total);
    let mut done = 0u64;
    for f in files {
        let rel = f.strip_prefix(from).unwrap();
        let dest = to.join(rel);
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        done += std::fs::copy(&f, &dest).map_err(|e| format!("{}: {e}", f.display()))?;
        ctx.progress(Some(done as f32 / total.max(1) as f32));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots() {
        assert_eq!(slot_for("1.21.114.1"), "1.21.114.1");
        assert_eq!(slot_for("a b"), "a_b");
        assert_eq!(slot_for(".5"), "v.5");
    }

    #[test]
    fn manifest_info() {
        let m = r#"<Package><Identity Name="Microsoft.MinecraftUWP" Version="1.21.11401.0"/><Properties><DisplayName>ms-resource:x</DisplayName></Properties>
            <Applications><Application><uap:VisualElements DisplayName="Minecraft"/></Application></Applications></Package>"#;
        let i = info_from_manifest(m).unwrap();
        assert_eq!((i.name.as_str(), i.version.as_str(), i.display_name.as_str()), ("Microsoft.MinecraftUWP", "1.21.11401.0", "Minecraft"));
    }
}
