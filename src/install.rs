//! Installing apps: package files, package folders, and games already on this PC (~/Games, Lutris prefixes).
use crate::jobs::{Ctx, UiEvent};
use crate::runtime::Runtime;
use crate::{paths, util};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const PACKAGE_EXTENSIONS: [&str; 5] = ["appx", "msix", "appxbundle", "msixbundle", "xap"];

pub fn is_package_file(p: &Path) -> bool {
    p.extension().map(|e| PACKAGE_EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str())).unwrap_or(false)
}
pub fn is_encrypted_package(p: &Path) -> bool {
    p.extension().map(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "eappx" | "emsix" | "eappxbundle" | "emsixbundle")).unwrap_or(false)
        || is_gdk_package(p)
}
/// A GDK game's package as Microsoft serves it (.msixvc): encrypted, only Windows (Gaming Services) unpacks it.
pub fn is_gdk_package(p: &Path) -> bool {
    p.extension().map(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "msixvc" | "xvc")).unwrap_or(false)
}
pub const GDK_PACKAGE_MESSAGE: &str = n!("This is a GDK game's package (.msixvc), which is encrypted: only Windows can unpack it. \
    Install it on Windows (in PowerShell: Add-AppxPackage -Path <file>.msixvc), disconnect the network (online, the Xbox \
    app updates it to the newest version), start it once, and add its installed folder instead, \
    copied with Bedrock Downloader's gdk-export.ps1 (it copies the game from inside its package, where Windows decrypts \
    it, and writes a zip to add here): https://github.com/geoffwoollams/bedrock-downloader/blob/main/scripts/gdk-export.ps1");
/// A disc image: an .iso, or a CD's .cue/.bin.
pub fn is_iso(p: &Path) -> bool {
    crate::disc::is_disc_image(p)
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
    let x = crate::manifest::strip_comments(xml).to_lowercase().replace(' ', "");
    x.contains("framework>true</")
}

pub fn info_from_manifest(xml: &str) -> Option<PackageInfo> {
    let xml = &crate::manifest::strip_comments(xml);
    let name = util::xml_attr(xml, "Identity", "Name")?;
    let version = util::xml_attr(xml, "Identity", "Version").unwrap_or_else(|| "0".into());
    let display = util::xml_attr(xml, "VisualElements", "DisplayName")
        .filter(|d| !d.starts_with("ms-resource:"))
        .or_else(|| util::xml_text(xml, "DisplayName").filter(|d| !d.starts_with("ms-resource:")))
        .unwrap_or_else(|| name.clone());
    Some(PackageInfo { name, version, display_name: display, bundle: false, framework: manifest_is_framework(xml) })
}

pub fn inspect_package_file(path: &Path) -> Result<PackageInfo, String> {
    if is_gdk_package(path) {
        return Err(crate::i18n::tr(GDK_PACKAGE_MESSAGE).into());
    }
    if is_encrypted_package(path) {
        return Err(t!("This is an encrypted Store download (.eappx/.emsix). Only plain .appx and .msix packages can be used.").into());
    }
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| t!("{file} isn't a readable package file", file = path.display()))?;
    if let Ok(mut m) = z.by_name("WMAppManifest.xml") {
        // a Windows Phone 7/8.0 package (.xap): wine-pogue writes it an AppxManifest.xml when it unpacks it
        let mut xml = String::new();
        m.by_ref().take(MOST_OF_A_MANIFEST).read_to_string(&mut xml).map_err(|e| e.to_string())?;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
        return info_from_wmapp_manifest(&xml, &stem).ok_or_else(|| t!("its WMAppManifest.xml names no app").into());
    }
    for (member, bundle) in [("AppxMetadata/AppxBundleManifest.xml", true), ("AppxManifest.xml", false)] {
        if let Ok(mut m) = z.by_name(member) {
            let mut xml = String::new();
            m.by_ref().take(MOST_OF_A_MANIFEST).read_to_string(&mut xml).map_err(|e| e.to_string())?;
            let mut info = info_from_manifest(&xml).ok_or(t!("the package's manifest has no identity"))?;
            info.bundle = bundle;
            if bundle {
                // a bundle's manifest has no display name: the package name stands in
                info.display_name = info.name.clone();
            }
            return Ok(info);
        }
    }
    Err(t!("{file} has no AppxManifest.xml: is it a UWP package?", file = path.display()))
}

/// A bundle unpacked into a folder: its packages as files beside AppxMetadata/AppxBundleManifest.xml (set up like the
/// bundle file it came from).
/// A Windows Phone 7/8.0 package (.xap) unpacked into a folder counts too: it is set up like the file.
/// An installed GDK game counts too: wine-pogue copies it and gives it an AppxManifest.xml.
pub fn is_bundle_folder(dir: &Path) -> bool {
    (dir.join("AppxMetadata/AppxBundleManifest.xml").is_file() || is_xap_folder(dir) || is_gdk_folder(dir))
        && !dir.join("AppxManifest.xml").is_file()
}

/// A file in `dir` by its name in any case (Windows doesn't tell them apart; GDK games have "appxmanifest.xml").
fn file_any_case(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name) && e.path().is_file())
        .map(|e| e.path())
}

/// A game made with Microsoft's Game Development Kit, as Windows installs it: MicrosoftGame.config at its top.
pub fn is_gdk_folder(dir: &Path) -> bool {
    file_any_case(dir, "MicrosoftGame.config").is_some()
}

/// The game folder in `dir`: `dir` itself, or its Content folder when `dir` is the one Windows installed the game in
/// (C:\\XboxGames\\<game>, beside the game's own files).
pub fn gdk_content_dir(dir: &Path) -> Option<PathBuf> {
    if is_gdk_folder(dir) {
        return Some(dir.to_path_buf());
    }
    let content = std::fs::read_dir(dir).ok()?.flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("content") && e.path().is_dir())?.path();
    is_gdk_folder(&content).then_some(content)
}

pub const GDK_ENCRYPTED_MESSAGE: &str = n!("The game's files are still encrypted: Windows keeps GDK games encrypted on the \
    drive and decrypts them only for the game itself, so a copy made with Explorer or from outside Windows (a live Linux \
    system, or the drive opened in Linux) can't run. Copy it on Windows with Bedrock Downloader's \
    gdk-export.ps1, which copies it from inside the game's package: https://github.com/geoffwoollams/bedrock-downloader/blob/main/scripts/gdk-export.ps1");

/// Whether an installed GDK game's files are still encrypted as Windows stores them (copied from outside Windows): its
/// program, or a DLL beside it, doesn't start as Windows programs do.
pub fn gdk_encrypted(dir: &Path) -> bool {
    let Some(xml) = file_any_case(dir, "MicrosoftGame.config").and_then(|p| std::fs::read_to_string(p).ok()) else {
        return false;
    };
    let Some(exe) = util::xml_attr(&crate::manifest::strip_comments(&xml), "Executable", "Name") else { return false };
    let mut program = dir.to_path_buf();
    for part in exe.split(['\\', '/']).filter(|p| !p.is_empty()) {
        match file_any_case_entry(&program, part) {
            Some(p) => program = p,
            None => return false,
        }
    }
    let not_pe = |p: &Path| {
        let mut b = [0u8; 2];
        std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).map(|_| &b != b"MZ").unwrap_or(false)
    };
    if !program.is_file() {
        return false;
    }
    let here = program.parent().unwrap_or(dir);
    not_pe(&program) || std::fs::read_dir(here).into_iter().flatten().flatten().any(|e| {
        e.file_name().to_string_lossy().to_lowercase().ends_with(".dll") && e.path().is_file() && not_pe(&e.path())
    })
}

fn file_any_case_entry(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map(|e| e.path())
}

/// Package names as Pogue and wine-pogue spell them. A GDK game's MicrosoftGame.config may write its name in capitals
/// (Minecraft's MICROSOFT.MINECRAFTUWP); Windows doesn't tell them apart, but folders and settings files here do.
const KNOWN_PACKAGE_NAMES: &[&str] = &["Microsoft.MinecraftUWP", "Microsoft.MinecraftWindowsBeta"];

/// `name` as Pogue spells the package (the names above, the built-in fixes', the known-games list's), else as given.
pub fn canonical_package_name(name: &str) -> String {
    let builtin = KNOWN_PACKAGE_NAMES.iter().chain(crate::export::builtin_conf_names()).map(|n| n.to_string());
    if let Some(n) = builtin.into_iter().find(|n| n.eq_ignore_ascii_case(name)) {
        return n;
    }
    crate::knownapps::load().apps.iter().flat_map(|e| e.package.iter()).map(|p| p.trim())
        .find(|p| p.eq_ignore_ascii_case(name) && !p.contains('_')).map(String::from).unwrap_or_else(|| name.to_string())
}

/// What a GDK game's MicrosoftGame.config says.
pub fn info_from_gdk_config(xml: &str) -> Option<PackageInfo> {
    let xml = &crate::manifest::strip_comments(xml);
    let name = canonical_package_name(&util::xml_attr(xml, "Identity", "Name")?);
    let version = util::xml_attr(xml, "Identity", "Version").unwrap_or_else(|| "1.0.0.0".into());
    let display_name = util::xml_attr(xml, "ShellVisuals", "DefaultDisplayName").filter(|d| !d.starts_with("ms-resource:"))
        .unwrap_or_else(|| name.clone());
    Some(PackageInfo { name, version, display_name, bundle: false, framework: false })
}

pub fn inspect_gdk_folder(dir: &Path) -> Option<PackageInfo> {
    let xml = std::fs::read_to_string(file_any_case(dir, "MicrosoftGame.config")?).ok()?;
    info_from_gdk_config(xml.trim_start_matches('\u{feff}'))
}

/// An unpacked Windows Phone 7/8.0 package (.xap): WMAppManifest.xml and no AppxManifest.xml.
pub fn is_xap_folder(dir: &Path) -> bool {
    dir.join("WMAppManifest.xml").is_file() && !dir.join("AppxManifest.xml").is_file()
}

/// What a Windows Phone 7/8.0 WMAppManifest.xml says, named as wine-pogue's uwptool.py names the package it makes of
/// it: WindowsPhone.<title without spaces or punctuation>.<product id's first 8 characters>. `stem` (the file or folder name) stands in for a title kept
/// in the app's resources.
pub fn info_from_wmapp_manifest(xml: &str, stem: &str) -> Option<PackageInfo> {
    let xml = &crate::manifest::strip_comments(xml);
    let mut title = util::xml_attr(xml, "App", "Title").unwrap_or_default();
    if title.is_empty() || title.starts_with('@') {
        // "Game v1.2.0.0" -> "Game"
        let words: Vec<&str> = stem.split_whitespace().collect();
        let n = words.len() - words.last().map(|w| {
            let w = w.trim_start_matches(['v', 'V']);
            w.contains('.') && w.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        }).filter(|x| *x && words.len() > 1).map(|_| 1).unwrap_or(0);
        title = words[..n].join(" ");
    }
    let clean: String = title.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if clean.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = util::xml_attr(xml, "App", "Version").unwrap_or_else(|| "1.0.0.0".into())
        .split('.').map(|p| p.parse::<u64>().map(|n| n.to_string()).unwrap_or_else(|_| "0".into())).collect();
    parts.resize(4, "0".into());
    // two apps may share a title (Angry Birds Space calls itself Angry Birds): the product id tells them apart
    let product: String = util::xml_attr(xml, "App", "ProductID").unwrap_or_default().chars()
        .filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>().to_lowercase();
    let product = if product.is_empty() { "0".to_string() } else { product };
    // the name shown: the title, or its Start tile's token name when that says more (Angry Birds Space's title is
    // "Angry Birds", its token AngryBirdsSpaceToken), as wine-pogue's uwptool names it; the package name stays the title's
    let display_name = util::xml_attr(xml, "PrimaryToken", "TokenID").map(|t| token_words(t.strip_suffix("Token").unwrap_or(&t)))
        .filter(|w| {
            let squeeze = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
            squeeze(w).len() > clean.len() && squeeze(w).starts_with(&clean.to_lowercase())
        })
        .unwrap_or(title);
    Some(PackageInfo { name: format!("WindowsPhone.{clean}.{product}"), version: parts[..4].join("."), display_name, bundle: false, framework: false })
}

/// "AngryBirdsSpace" -> "Angry Birds Space": a space before each capital that follows a small letter or a digit
fn token_words(token: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in token.chars() {
        if c.is_ascii_uppercase() && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit()) {
            out.push(' ');
        }
        out.push(c);
        prev = Some(c);
    }
    out.trim().to_string()
}

pub fn inspect_bundle_folder(dir: &Path) -> Option<PackageInfo> {
    if is_gdk_folder(dir) && !dir.join("AppxMetadata/AppxBundleManifest.xml").is_file() {
        return inspect_gdk_folder(dir);
    }
    if is_xap_folder(dir) {
        let xml = std::fs::read_to_string(dir.join("WMAppManifest.xml")).ok()?;
        return info_from_wmapp_manifest(xml.trim_start_matches('\u{feff}'), &dir.file_name()?.to_string_lossy());
    }
    let xml = std::fs::read_to_string(dir.join("AppxMetadata/AppxBundleManifest.xml")).ok()?;
    let mut info = info_from_manifest(&xml)?;
    info.bundle = true;
    info.display_name = info.name.clone();
    Some(info)
}

pub fn inspect_folder(dir: &Path) -> Option<PackageInfo> {
    match std::fs::read_to_string(dir.join("AppxManifest.xml")) {
        Ok(xml) => info_from_manifest(&xml),
        Err(_) if is_gdk_folder(dir) => inspect_gdk_folder(dir),
        Err(_) => None,
    }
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
/// A folder holding package files rather than an unpacked package (a download with Game\*.appx for each
/// architecture beside a Dependencies folder): the app's package for this PC, x64 first, then a bundle or a neutral
/// one, then x86 (ARM ones only when there is nothing else). Framework packages are left out: Pogue fetches those.
pub fn package_file_in(dir: &Path) -> Option<PathBuf> {
    fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() && depth > 0 => walk(&p, depth - 1, out),
                Ok(t) if t.is_file() && is_package_file(&p) => out.push(p),
                _ => {}
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, 4, &mut files);
    let rank = |p: &Path| {
        let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let bundle = n.ends_with("bundle");
        if n.contains("_x64_") { 0 } else if bundle || n.contains("_neutral_") { 1 } else if n.contains("_x86_") { 2 }
        else if n.contains("_arm") { 4 } else { 3 }
    };
    let mut apps: Vec<(i32, PathBuf)> = files.into_iter()
        .filter(|p| inspect_package_file(p).map(|i| !i.framework).unwrap_or(false))
        .map(|p| (rank(&p), p)).collect();
    apps.sort();
    apps.into_iter().next().map(|(_, p)| p)
}

pub fn find_manifests(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().to_lowercase();
        if ft.is_file() && (name == "appxmanifest.xml" || name == "microsoftgame.config") {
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

/// Packages on this PC that aren't set up: in ~/Games and its folders (the prefixes there among them) and in the
/// prefixes Lutris's game configs name. `known` are the package folders already set up (and every version kept).
pub fn scan_existing(known: &[PathBuf], set_up: &[String]) -> Vec<Found> {
    let mut roots: Vec<(PathBuf, usize)> = Vec::new();
    // every folder in ~/Games, from its top (so ~/Games/UWP isn't passed over as a prefix's own uwp folder is), deep
    // enough for a prefix's drive_c/Program Files/WindowsApps/<package>
    if let Ok(rd) = std::fs::read_dir(paths::games_root()) {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) && !crate::gamesdir::is_passed_over(&e.path()) {
                roots.push((e.path(), 6));
            }
        }
    }
    // Lutris keeps each game's prefix in ~/.config/lutris/games/*.yml ("prefix: /path")
    for dir in [paths::desktop_config_home().join("lutris/games"), paths::desktop_data_home().join("lutris/games")] {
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
    /// Replace one of the versions set up (an index into the app's versions), keeping its saves.
    Replace(usize),
    /// Keep all, each ready to play, with its own prefix, saves, settings and logs.
    AddVersion,
}

/// Where and how to set up a package of an app that has the same package name as one set up already: its own data
/// folder and slot (a new version), or nothing special (the app is new, or this replaces a version).
pub fn new_version(name: &str, version: &str) -> (Option<String>, Option<PathBuf>) {
    let slot = slot_for(version);
    let home = crate::paths::version_home(name, &slot);
    (Some(slot), Some(home))
}

/// Make a version's data folder ready: its frameworks and logs are the shared ones, so nothing is downloaded or lost twice.
pub fn prepare_home(home: &Path) -> Result<(), String> {
    use std::os::unix::fs::symlink;
    std::fs::create_dir_all(home).map_err(|e| format!("{}: {e}", home.display()))?;
    for (name, target) in [("frameworks", crate::paths::uwp_data().join("frameworks")), ("logs", crate::paths::uwp_logs())] {
        let link = home.join(name);
        if link.symlink_metadata().is_err() {
            std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            symlink(&target, &link).map_err(|e| format!("{}: {e}", link.display()))?;
        }
    }
    Ok(())
}

/// Set up a package file or folder (uwp.rs; wine-pogue's setup-prefix.sh did this before pogue15).
pub fn setup(ctx: &Ctx, rt: &Runtime, path: &Path, name: &str, slot: Option<String>, home: Option<PathBuf>, launcher: bool,
             frameworks: Option<PathBuf>) -> Result<String, String> {
    let req = crate::uwp::Setup {
        path: path.to_path_buf(),
        frameworks: frameworks.into_iter().collect(),
        // a version's launcher would be named like the first one's
        shortcut: launcher && home.is_none(),
        download: true,
        slot,
        ..Default::default()
    };
    set_up(ctx, rt, name, home, req)
}

pub fn set_up(ctx: &Ctx, rt: &Runtime, name: &str, home: Option<PathBuf>, req: crate::uwp::Setup) -> Result<String, String> {
    let (path, slot) = (req.path.clone(), req.slot.clone());
    ctx.step(t!("Setting up {file}", file = path.file_name().unwrap_or_default().to_string_lossy()));
    if let Some(h) = &home {
        prepare_home(h)?;
    }
    let done = crate::uwp::setup(ctx, rt, &crate::uwp::Data::of(home.as_deref()), &req)?;
    let crate::uwp::SetUp::App(set_up) = done else {
        ctx.ui(UiEvent::RefreshApps { select: None });
        return Ok(t!("{file} is a framework package: imported, for the apps that need it", file = path.file_name().unwrap_or_default().to_string_lossy()));
    };
    let set_up = if set_up.is_empty() { name.to_string() } else { set_up };
    let select = match &slot {
        Some(s) if home.is_some() => format!("{set_up}@{s}"),
        _ => set_up.clone(),
    };
    // a game Pogue's list knows: its options and pictures now (its name the library takes from the list itself)
    if crate::knownapps::match_set_up(rt, &set_up).is_some() {
        ctx.line(t!("(a known game: {name} has its options and pictures from Pogue's list of games)", name = set_up));
    }
    ctx.ui(UiEvent::RefreshApps { select: Some(select) });
    Ok(t!("{name} is set up", name = set_up))
}

/// Move a version kept apart the old way (a slot of the first one, set up again on every switch) into one of its own that
/// is ready to play: its package folder (when wine-pogue unpacked it) and saves move with it, so nothing is lost.
pub fn migrate_version(ctx: &Ctx, rt: &Runtime, name: &str, slot: &str, source: &Path) -> Result<(), String> {
    let old = paths::uwp_data().join("versions").join(name).join(slot);
    let home = paths::version_home(name, slot);
    let new_dir = home.join("versions").join(name).join(slot);
    prepare_home(&home)?;
    std::fs::create_dir_all(&new_dir).map_err(|e| e.to_string())?;
    let mut src = source.to_path_buf();
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let undo = |moved: &[(PathBuf, PathBuf)]| {
        for (from, to) in moved.iter().rev() {
            let _ = std::fs::rename(to, from);
        }
    };
    if let Ok(rel) = source.strip_prefix(&old) {
        let to = new_dir.join(rel);
        std::fs::rename(source, &to).map_err(|e| t!("couldn't move {file}: {e}", file = source.display(), e))?;
        moved.push((source.to_path_buf(), to.clone()));
        src = to;
    }
    let (data_old, data_new) = (old.join("data"), new_dir.join("data"));
    if data_old.is_dir() && !data_new.exists() {
        if let Err(e) = std::fs::rename(&data_old, &data_new) {
            undo(&moved);
            return Err(t!("couldn't move the saves of {name} {slot}: {e}", name, slot, e));
        }
        moved.push((data_old, data_new));
    }
    if let Err(e) = setup(ctx, rt, &src, name, Some(slot.to_string()), Some(home.clone()), false, None) {
        undo(&moved);
        return Err(e);
    }
    let env = format!("{name}@{slot}.env");
    let (env_old, env_new) = (paths::uwp_data().join("apps").join(&env), home.join("apps").join(&env));
    if env_old.is_file() && !env_new.exists() {
        let _ = std::fs::rename(&env_old, &env_new);
    }
    let _ = std::fs::remove_file(old.join("source"));
    let _ = std::fs::remove_dir(&old);
    let _ = std::fs::remove_dir(paths::uwp_data().join("versions").join(name));
    Ok(())
}

/// More of a package's manifest than this isn't read.
const MOST_OF_A_MANIFEST: u64 = 16 << 20;

/// The slot name for a version: the version itself.
pub fn slot_for(version: &str) -> String {
    let s: String = version.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() || !s.starts_with(|c: char| c.is_ascii_alphanumeric()) { format!("v{s}") } else { s }
}

/// Copy a package into a folder of its own, and note what came with it.
pub fn copy_package(ctx: &Ctx, from: &Path, to: &Path) -> Result<(), String> {
    let new = to.symlink_metadata().is_err();
    let names: Vec<PathBuf> = crate::removal::all_in(from).unwrap_or_default().into_iter().filter(|f| new || to.join(f).symlink_metadata().is_err()).collect();
    let r = copy_dir(ctx, from, to);
    if new { crate::removal::note(to, &names, true) } else { crate::removal::add(to, &names, false) }
    r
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
        if ctx.cancelled() {
            return Err(t!("cancelled").into());
        }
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
    fn a_cancelled_copy_stops() {
        let dir = std::env::temp_dir().join(format!("pogue-test-copy-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("a"), "a").unwrap();
        let ctx = Ctx::quiet().with_cancel(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)));
        assert!(copy_dir(&ctx, &from, &to).is_err() && !to.join("a").exists());
        assert!(copy_dir(&Ctx::quiet(), &from, &to).is_ok() && to.join("a").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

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

    #[test]
    fn gdk_folder() {
        let dir = std::env::temp_dir().join(format!("pogue-gdk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("MicrosoftGame.Config"), r#"<?xml version="1.0" encoding="utf-8"?><Game configVersion="1">
            <Identity Name="Microsoft.MinecraftUWP" Publisher="CN=Microsoft" Version="1.26.3301.0" />
            <ShellVisuals DefaultDisplayName="Minecraft for Windows" PublisherDisplayName="Microsoft Studios"/></Game>"#).unwrap();
        std::fs::write(dir.join("appxmanifest.xml"), "<Package/>").unwrap();
        assert!(is_gdk_folder(&dir) && is_bundle_folder(&dir));
        assert_eq!(canonical_package_name("MICROSOFT.MINECRAFTUWP"), "Microsoft.MinecraftUWP");
        assert_eq!(canonical_package_name("MICROSOFT.MINECRAFTWINDOWSBETA"), "Microsoft.MinecraftWindowsBeta");
        assert_eq!(canonical_package_name("Some.Other"), "Some.Other");
        let i = inspect_bundle_folder(&dir).unwrap();
        assert_eq!((i.name.as_str(), i.version.as_str(), i.display_name.as_str()), ("Microsoft.MinecraftUWP", "1.26.3301.0", "Minecraft for Windows"));
        assert!(inspect_folder(&dir).is_some());
        let mut found = Vec::new();
        find_manifests(dir.parent().unwrap(), 1, &mut found);
        assert!(found.contains(&dir));
        // copied from outside Windows: still encrypted
        std::fs::write(dir.join("MicrosoftGame.Config"), r#"<Game><Identity Name="A.B" Version="1.0.0.0"/>
            <ExecutableList><Executable Name="Game.exe" Id="Game"/></ExecutableList></Game>"#).unwrap();
        std::fs::write(dir.join("Game.exe"), b"MZ\x90\0").unwrap();
        std::fs::write(dir.join("x.dll"), b"MZ\x90\0").unwrap();
        assert!(!gdk_encrypted(&dir));
        std::fs::write(dir.join("x.dll"), b"\x72\xe6\x62\xad").unwrap();
        assert!(gdk_encrypted(&dir));
        let outer = std::env::temp_dir().join(format!("pogue-gdk-outer-{}", std::process::id()));
        std::fs::create_dir_all(&outer).unwrap();
        std::fs::rename(&dir, outer.join("Content")).unwrap();
        assert_eq!(gdk_content_dir(&outer), Some(outer.join("Content")));
        std::fs::remove_dir_all(&outer).unwrap();
        assert!(is_gdk_package(Path::new("/x/Minecraft-GDK-1.26.70.3-x64.msixvc")) && is_encrypted_package(Path::new("a.MSIXVC")));
    }
}
