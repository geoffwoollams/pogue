//! Installing Pogue into the applications menu (Games), file associations for package files, and self-update.
use crate::arch::Arch;
use crate::net::signed::Named;
use crate::downloads::newer::{Is, Start, Update};
use crate::{github, icon, paths, util};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const REPO: &str = "geoffwoollams/pogue";
/// Pogue's file in its releases, for the kind of computer this one was built for: it updates itself from no other.
pub const ASSET: &str = asset_for(Arch::HERE);
const fn asset_for(arch: Arch) -> &'static str {
    match arch {
        Arch::X86_64 => "pogue-x86_64",
        Arch::Aarch64 => "pogue-aarch64",
    }
}
/// The binary's name in releases before 0.5 (Pogue was wine-uwp-gui): 0.5 and later releases carry it too for a while,
/// for older copies to update from. (x86-64 only, as Pogue was.)
const OLD_ASSET: &str = "wine-uwp-gui-x86_64";
pub const APP_ID: &str = paths::ID;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The version this one takes itself for: its own.
pub fn version() -> &'static str {
    #[cfg(feature = "dev")]
    return crate::dev::rehearsal::version();
    #[cfg(not(feature = "dev"))]
    VERSION
}

/// The package types Pogue opens, with their file patterns. Package files are zip archives.
pub const MIME_TYPES: [(&str, &str, &str); 9] = [
    ("application/vnd.ms-appx", "*.appx", "UWP app package"),
    ("application/x-msix", "*.msix", "MSIX app package"),
    ("application/x-appxbundle", "*.appxbundle", "UWP app bundle"),
    ("application/x-msixbundle", "*.msixbundle", "MSIX app bundle"),
    ("application/x-pogue-bundle", "*.pogue", "Pogue game bundle"),
    (APK_MIME, "*.apk", "Android game or app"),
    ("application/x-xapk", "*.xapk", "Android game bundle"),
    ("application/x-apks", "*.apks", "Android game bundle"),
    ("application/x-apkm", "*.apkm", "Android game bundle"),
];
/// The desktop knows these files itself, and other programs open them too.
const APK_MIME: &str = "application/vnd.android.package-archive";

/// Android games' files, which have an entry of their own: they are played, without the library's window.
const ANDROID_MIME_TYPES: [&str; 4] = [APK_MIME, "application/x-xapk", "application/x-apks", "application/x-apkm"];
const ANDROID_ENTRY: &str = "pogue-android.desktop";

pub fn android_desktop_file() -> PathBuf {
    paths::applications().join(ANDROID_ENTRY)
}
/// Pogue was made the desktop's app for them once: what the player chooses after that stays.
fn android_marker() -> PathBuf {
    paths::gui_data().join("opens-android-games")
}

/// A path as a word of an entry's Exec line, where a single % begins a field code.
pub fn exec_quote(s: &str) -> String {
    util::desktop_quote(&s.replace('%', "%%"))
}

/// The entry that plays Android games' files. Whether it changed.
fn write_android_entry(exe: &Path) -> std::io::Result<bool> {
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Pogue\nGenericName=Game Launcher\nComment=Play Android games\nExec={} --android %f\nIcon={}\n\
         Terminal=false\nNoDisplay=true\nMimeType={};\nStartupNotify=true\n",
        exec_quote(&exe.to_string_lossy()),
        icon_file().display(),
        ANDROID_MIME_TYPES.join(";")
    );
    util::write_if_changed(&android_desktop_file(), entry.as_bytes())
}

/// Make Pogue the desktop's app for Android games' files.
pub fn open_android_games() -> Result<(), String> {
    if paths::DEV {
        return Ok(());
    }
    if write_android_entry(&paths::launcher_exe()).map_err(|e| format!("{}: {e}", android_desktop_file().display()))? {
        refresh_caches();
    }
    write_default_entries(&ANDROID_MIME_TYPES.map(|m| (m.to_string(), ANDROID_ENTRY.to_string())), None)?;
    let _ = util::write_atomic(&android_marker(), b"");
    Ok(())
}

/// Whether it is, by what the desktop says of .apk files.
pub fn opens_android_games() -> bool {
    let said = util::desktop_env(Command::new("xdg-mime").args(["query", "default", APK_MIME])).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty());
    let opens = said.or_else(|| default_in(&std::fs::read_to_string(paths::config_home().join("mimeapps.list")).ok()?, APK_MIME));
    opens.is_some_and(|d| d == ANDROID_ENTRY)
}

/// The first app that a mimeapps.list has as the default for this type.
fn default_in(list: &str, mime: &str) -> Option<String> {
    let defaults = list.lines().map(str::trim).skip_while(|l| *l != "[Default Applications]").skip(1).take_while(|l| !l.starts_with('['));
    let apps = defaults.filter_map(|l| l.split_once('=')).find(|(m, _)| m.trim() == mime)?.1;
    apps.split(';').map(str::trim).find(|a| !a.is_empty()).map(str::to_string)
}

/// The Windows program types the desktop opens with wine-pogue when it's the desktop's Wine (as Wine's own wine.desktop).
pub const WINE_MIME_TYPES: [&str; 7] = [
    "application/x-ms-dos-executable",
    "application/x-msdownload",
    "application/vnd.microsoft.portable-executable",
    "application/x-ms-ne-executable",
    "application/x-msi",
    "application/x-ms-shortcut",
    "application/x-bat",
];
const WINE_ENTRY: &str = "pogue-wine.desktop";

pub fn wine_desktop_file() -> PathBuf {
    paths::applications().join(WINE_ENTRY)
}

/// Make wine-pogue the desktop's app for Windows programs (`pogue --wine <file>`, in its own prefix), or stop being it.
pub fn set_wine_default(on: bool) {
    if paths::DEV {
        return;
    }
    let file = wine_desktop_file();
    if on {
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Wine (wine-pogue)\nGenericName=Windows program loader\n\
             Comment=Run Windows programs with wine-pogue\nExec={} --wine %f\nIcon={}\nTerminal=false\nNoDisplay=true\n\
             MimeType={};\nStartupNotify=true\n",
            exec_quote(&paths::launcher_exe().to_string_lossy()),
            icon_file().display(),
            WINE_MIME_TYPES.join(";")
        );
        let _ = util::write_atomic(&icon_file(), &icon::png());
        if util::write_if_changed(&file, entry.as_bytes()).unwrap_or(false) {
            refresh_caches();
        }
        set_default_entries(&WINE_MIME_TYPES.iter().map(|m| (m.to_string(), WINE_ENTRY.to_string())).collect::<Vec<_>>(), None);
    } else if file.exists() {
        let _ = std::fs::remove_file(&file);
        set_default_entries(&[], Some(WINE_ENTRY));
        refresh_caches();
    }
}

pub fn desktop_file() -> PathBuf {
    paths::desktop_data_home().join("applications").join(format!("{APP_ID}.desktop"))
}
pub fn icon_file() -> PathBuf {
    paths::desktop_data_home().join("icons/hicolor/256x256/apps").join(format!("{APP_ID}.png"))
}
pub fn mime_file() -> PathBuf {
    paths::data_home().join("mime/packages").join(format!("{APP_ID}.xml"))
}

/// Running from a source checkout (cargo's target/ inside Pogue's repository): no first-start install offer
/// and no self-update, which would replace the build.
pub fn dev_build() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    exe.ancestors().skip(1).any(|d| {
        std::fs::read_to_string(d.join("Cargo.toml")).map(|t| (t.contains("name = \"pogue\"") || t.contains("name = \"wine-uwp-gui\""))).unwrap_or(false)
    })
}

pub fn is_installed() -> bool {
    paths::installed_exe().exists() && std::fs::read_to_string(desktop_file()).map(|t| !t.contains("NoDisplay=true")).unwrap_or(false)
}

pub fn running_installed_copy() -> bool {
    let cur = std::env::current_exe().ok().and_then(|p| std::fs::canonicalize(p).ok());
    let inst = std::fs::canonicalize(paths::installed_exe()).ok();
    cur.is_some() && cur == inst
}

fn quiet(cmd: &mut Command) {
    let _ = util::desktop_env(cmd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn copy_exe(to: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let cur = std::env::current_exe().map_err(|e| e.to_string())?;
    if std::fs::canonicalize(&cur).ok() == std::fs::canonicalize(to).ok() {
        return Ok(());
    }
    if cfg!(debug_assertions) && to.exists() {
        return if same_file(&cur, to) { Ok(()) } else { Err("a debug build doesn't replace the installed Pogue".into()) }; // not translated: for whoever builds Pogue
    }
    let dir = to.parent().ok_or(t!("bad path"))?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{APP_ID}.new"));
    std::fs::copy(&cur, &tmp).map_err(|e| t!("couldn't copy Pogue to {folder}: {e}", folder = dir.display(), e))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    util::switch(&[(&tmp, to)]).map_err(|e| e.to_string())
}

/// What happened at the start of a library window (`handoff`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    /// This is the installed copy (or the handoff was skipped).
    Already,
    /// Pogue wasn't installed: this copy is now (the first start).
    Fresh,
}

/// The version the installed copy says it is.
pub fn installed_version(exe: &Path) -> Option<String> {
    let out = Command::new(exe).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.trim().strip_prefix(paths::PROGRAM)?.split_whitespace().next().map(str::to_string)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Pogue always runs as its installed copy, ~/.local/share/pogue/bin/pogue (which keeps the menu entry current). Any
/// other copy started for the library (a download, a build) installs itself when none is installed, or puts itself in
/// place of the installed one when it's a newer version (or a development build that differs from it), then starts
/// the installed copy with the same arguments in its place. Returns only when this process is to carry on: it's the
/// installed copy, or the hand-off couldn't be made. `POGUE_FIRST_START` tells the installed copy it was just installed.
pub fn handoff() -> Installed {
    // (a build runs as itself beside the installed one, and the first start is the one that finds nothing)
    #[cfg(feature = "dev")]
    return if crate::dev::is_first_start() { Installed::Fresh } else { Installed::Already };
    #[cfg(not(feature = "dev"))]
    handed_off()
}

#[cfg(not(feature = "dev"))]
fn handed_off() -> Installed {
    if std::env::var_os("POGUE_FIRST_START").is_some() {
        std::env::remove_var("POGUE_FIRST_START");
        return Installed::Fresh;
    }
    // the tests' screenshots run the build itself, and one made for finding faults never takes the installed one's place
    if cfg!(debug_assertions) || running_installed_copy() || std::env::vars_os().any(|(k, _)| k.to_string_lossy().starts_with("POGUE_TEST_")) {
        return Installed::Already;
    }
    let inst = paths::installed_exe();
    let Some(cur) = exe_path() else { return Installed::Already };
    let fresh = !inst.exists();
    let version = installed_version(&inst);
    // the installed one is for another kind of computer, and works here (emulated): it stays, and this one runs as it is
    if version.is_some() && Arch::of_program(&inst).is_some_and(|a| a != Arch::HERE) {
        return Installed::Already;
    }
    let replace = fresh || match version {
        None => true,
        Some(v) => github::newer(VERSION, &v) || (v == VERSION && dev_build() && !same_file(&cur, &inst)),
    };
    if replace {
        if let Err(e) = copy_exe(&inst) {
            eprintln!("Pogue couldn't install itself ({e}): running this copy");
            return Installed::Already;
        }
    }
    let _ = write_menu_entry(&inst);
    use std::os::unix::process::CommandExt;
    let mut c = Command::new(&inst);
    c.args(std::env::args_os().skip(1));
    if fresh {
        c.env("POGUE_FIRST_START", "1");
    }
    let e = c.exec();
    eprintln!("Pogue couldn't start its installed copy ({e}): running this one");
    if fresh { Installed::Fresh } else { Installed::Already }
}

/// Pogue's launchers (games' menu and desktop entries, its file associations' entries) and Steam shortcuts that start
/// another copy of it (a download, a build, one from before 0.5) start the installed one instead: run by the installed
/// copy at every start, so a copy that's gone never leaves a launcher broken.
pub fn repoint_launchers() {
    if paths::DEV {
        return;
    }
    let exe = paths::installed_exe();
    let mut changed = false;
    for dir in [paths::applications(), crate::uwp::desktop_dir()] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.ends_with(".desktop") || !(name.starts_with("pogue") || name.starts_with("wine-pogue-")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            let pictured = crate::others::with_picture(&text);
            if let Some(fixed) = repoint_text(pictured.as_deref().unwrap_or(&text), &exe).or(pictured) {
                if util::write_if_changed(&e.path(), fixed.as_bytes()).unwrap_or(false) {
                    crate::others::may_start_it(&e.path());
                    changed = true;
                }
            }
        }
    }
    if changed {
        refresh_caches();
    }
    crate::steam::repoint_shortcuts(&exe);
}

/// A desktop entry's text with its Exec lines that start a copy of Pogue other than `exe` starting `exe`; None when
/// none do.
fn repoint_text(text: &str, exe: &Path) -> Option<String> {
    let mut out = String::new();
    let mut changed = false;
    for line in text.lines() {
        if let Some(cmd) = line.strip_prefix("Exec=").or_else(|| line.strip_prefix("TryExec=")) {
            let key = &line[..line.len() - cmd.len()];
            let (first, rest) = match cmd.strip_prefix('"') {
                Some(q) => match q.find('"') {
                    Some(end) => (&q[..end], &q[end + 1..]),
                    None => (q, ""),
                },
                None => cmd.split_at(cmd.find(' ').unwrap_or(cmd.len())),
            };
            let file = Path::new(first).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if (file.starts_with("pogue") || file.starts_with("wine-uwp-gui")) && Path::new(&first.replace("%%", "%")) != exe {
                out += &format!("{key}{}{rest}\n", exec_quote(&exe.to_string_lossy()));
                changed = true;
                continue;
            }
        }
        out += line;
        out.push('\n');
    }
    changed.then_some(out)
}

/// The same, but one that is there already and is newer stays.
pub fn install_newest() -> Result<(), String> {
    let exe = paths::installed_exe();
    if installed_version(&exe).is_some_and(|v| github::newer(&v, VERSION)) {
        return write_menu_entry(&exe);
    }
    install()
}

/// Copy this binary to ~/.local/share/pogue/bin and add the menu entry, icon and file associations.
pub fn install() -> Result<(), String> {
    let exe = paths::installed_exe();
    copy_exe(&exe)?;
    write_menu_entry(&exe)?;
    Ok(())
}

/// The menu entry, icon and file associations (also refreshed by every start of the installed copy).
pub fn write_menu_entry(exe: &Path) -> Result<(), String> {
    #[cfg(feature = "dev")]
    return crate::dev::write_menu_entry(exe);
    #[cfg(not(feature = "dev"))]
    write_entry(exe)
}

#[cfg(not(feature = "dev"))]
fn write_entry(exe: &Path) -> Result<(), String> {
    let mut changed = util::write_if_changed(&icon_file(), &icon::png()).map_err(|e| e.to_string())?;
    let mimes: Vec<&str> = MIME_TYPES.iter().map(|m| m.0).collect();
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Pogue\nGenericName=Game Launcher\n\
         Comment=Install and play Windows games and apps with wine-pogue: Microsoft Store and UWP, Windows 8, Windows Phone, Silverlight, Windows 3.x and DOS, and Linux, Android and console games\n\
         Exec={} %U\nIcon={}\nTerminal=false\nCategories=Game;\nKeywords=pogue;uwp;appx;msix;xap;wine;xbox;store;windows;phone;silverlight;dos;retro;android;apk;xbox360;playstation;ps1;ps2;ps3;\n\
         MimeType={};x-scheme-handler/pogue;\nStartupWMClass={APP_ID}\nStartupNotify=true\n",
        exec_quote(&exe.to_string_lossy()),
        icon_file().display(),
        mimes.join(";")
    );
    changed |= util::write_if_changed(&desktop_file(), entry.as_bytes()).map_err(|e| e.to_string())?;
    changed |= write_android_entry(exe).map_err(|e| e.to_string())?;
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n");
    // (the desktop knows .apk files itself)
    for (t, glob, comment) in MIME_TYPES.into_iter().filter(|m| m.0 != APK_MIME) {
        xml += &format!("  <mime-type type=\"{t}\">\n    <comment>{comment}</comment>\n    <sub-class-of type=\"application/zip\"/>\n    \
                         <glob pattern=\"{glob}\" weight=\"60\"/>\n    <icon name=\"{APP_ID}\"/>\n  </mime-type>\n");
    }
    xml += "</mime-info>\n";
    changed |= util::write_if_changed(&mime_file(), xml.as_bytes()).map_err(|e| e.to_string())?;
    // the desktop's caches take seconds of CPU (KDE's rebuild stalls the whole desktop): only when something changed
    if changed {
        refresh_caches();
    }
    let desktop = format!("{APP_ID}.desktop");
    // and pogue:// links (a game's link: pogue://run/<its id>)
    let entries: Vec<(String, String)> = mimes.iter().copied().filter(|m| !ANDROID_MIME_TYPES.contains(m)).chain(["x-scheme-handler/pogue"]).map(|m| (m.to_string(), desktop.clone())).collect();
    set_default_entries(&entries, None);
    if !android_marker().exists() {
        // (the next time, then)
        if let Err(e) = open_android_games() {
            eprintln!("pogue: {e}");
        }
    }
    Ok(())
}

/// Make `desktop` the default for each `(mime, desktop)` in ~/.config/mimeapps.list (xdg-mime loses the first entry
/// it writes into a new file on some desktops, and on KDE every call rebuilds the service cache, so the file is
/// edited directly). Other entries are kept, except desktop entries that start with `drop_prefix`.
/// The file is only written when it changes.
pub fn set_default_entries(entries: &[(String, String)], drop_prefix: Option<&str>) {
    if let Err(e) = write_default_entries(entries, drop_prefix) {
        eprintln!("pogue: {e}");
    }
}

/// The same. A list that is there but can't be read stays as it is.
fn write_default_entries(entries: &[(String, String)], drop_prefix: Option<&str>) -> Result<(), String> {
    if paths::DEV {
        return Ok(());
    }
    // (one at a time: read, changed and written)
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let file = linked_from(paths::config_home().join("mimeapps.list"));
    let bad = |e: std::io::Error| format!("{}: {e}", file.display());
    let text = std::fs::read_to_string(&file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(String::new()) } else { Err(e) }).map_err(bad)?;
    let mut out: Vec<String> = Vec::new();
    let mut section = String::new();
    let mut done = false;
    let add = |out: &mut Vec<String>| {
        for (m, d) in entries {
            out.push(format!("{m}={d};"));
        }
    };
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if section == "[Default Applications]" && !done {
                add(&mut out);
                done = true;
            }
            section = t.to_string();
        } else if section == "[Default Applications]" && entries.iter().any(|(m, _)| t.starts_with(&format!("{m}="))) {
            continue; // replaced
        } else if let Some((mime, apps)) = drop_prefix.filter(|p| line.contains(p)).and_then(|_| line.split_once('=')) {
            // (others that the player has for it stay)
            let left: Vec<&str> = apps.split(';').filter(|a| !a.trim().is_empty() && !drop_prefix.is_some_and(|p| a.contains(p))).collect();
            if !left.is_empty() {
                out.push(format!("{mime}={};", left.join(";")));
            }
            continue;
        }
        out.push(line.to_string());
    }
    if section == "[Default Applications]" && !done {
        add(&mut out);
        done = true;
    }
    if !done && !entries.is_empty() {
        if !out.is_empty() && !out.last().map(|l| l.is_empty()).unwrap_or(true) {
            out.push(String::new());
        }
        out.push("[Default Applications]".into());
        add(&mut out);
    }
    if out.is_empty() && text.is_empty() {
        return Ok(());
    }
    util::write_if_changed(&file, out.join("\n").trim_end().to_string().add_newline().as_bytes()).map(drop).map_err(bad)
}

/// The file that a link leads to, which may not be there yet: the link stays when it is written. (Not in a circle.)
fn linked_from(mut file: PathBuf) -> PathBuf {
    for _ in 0..40 {
        let Ok(to) = std::fs::read_link(&file) else { break };
        file = file.parent().unwrap_or(Path::new("/")).join(to);
    }
    file
}

trait AddNewline {
    fn add_newline(self) -> String;
}
impl AddNewline for String {
    fn add_newline(mut self) -> String {
        self.push('\n');
        self
    }
}

pub fn refresh_caches() {
    // (PogueDev has no kinds of files, and its entry names its picture's file: these lists stay as they are)
    if paths::DEV {
        return;
    }
    if util::have("update-mime-database") {
        quiet(Command::new("update-mime-database").arg(paths::data_home().join("mime")));
    }
    if util::have("update-desktop-database") {
        quiet(Command::new("update-desktop-database").arg(paths::desktop_data_home().join("applications")));
    }
    if util::have("gtk-update-icon-cache") {
        quiet(Command::new("gtk-update-icon-cache").args(["-f", "-t"]).arg(paths::desktop_data_home().join("icons/hicolor")));
    }
    if util::have("kbuildsycoca6") {
        quiet(&mut Command::new("kbuildsycoca6"));
    } else if util::have("kbuildsycoca5") {
        quiet(&mut Command::new("kbuildsycoca5"));
    }
}

/// Remove Pogue from the menu (and its binary). Games, wine-pogue and its data stay.
pub fn uninstall() -> Result<(), String> {
    set_wine_default(false);
    crate::android::forget_icons();
    set_default_entries(&[], Some(ANDROID_ENTRY));
    crate::autostart::set(crate::autostart::PLAYER, false)?;
    // (what gave the games' windows their names)
    for e in std::fs::read_dir(paths::applications()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("pogue-window-") && name.ends_with(".desktop") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    for f in [desktop_file(), android_desktop_file(), android_marker(), icon_file(), mime_file(), crate::assoc::mime_file(), paths::installed_exe()] {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", f.display())),
            _ => {}
        }
    }
    refresh_caches();
    Ok(())
}

/// The name a release has the binary for these computers under: pogue-x86_64 or pogue-aarch64 (wine-uwp-gui-x86_64 in one
/// from before 0.5). None when it has none: it is no update then.
fn release_asset(r: &github::Release, arch: Arch) -> Option<&'static str> {
    [Some(asset_for(arch)), (arch == Arch::X86_64).then_some(OLD_ASSET)].into_iter().flatten().find(|a| r.asset(a).is_some())
}

/// Whether a release is an update for the Pogue of this version for these computers.
fn is_update(r: &github::Release, version: &str, arch: Arch) -> bool {
    github::newer(&r.tag_name, version) && release_asset(r, arch).is_some()
}

/// A newer Pogue on GitHub, if there is one.
pub fn check_update() -> Result<Option<github::Release>, String> {
    #[cfg(feature = "dev")]
    return crate::dev::rehearsal::look();
    #[cfg(not(feature = "dev"))]
    newer_release()
}

#[cfg(not(feature = "dev"))]
fn newer_release() -> Result<Option<github::Release>, String> {
    let r = github::newest_release(REPO)?;
    if !is_update(&r, VERSION, Arch::HERE) {
        return Ok(None);
    }
    // (one that the signed list doesn't name yet is no release yet: the newest that it names is)
    Ok(crate::net::signed::release(REPO, "pogue", r)?.filter(|r| is_update(r, VERSION, Arch::HERE)))
}

/// This binary's path. After an update has replaced the file, /proc/self/exe says "<path> (deleted)": that suffix
/// is dropped, so a restart starts the new file.
pub fn exe_path() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?;
    let s = p.to_string_lossy();
    Some(PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s)))
}

/// Can this binary replace itself?
pub fn can_self_update() -> bool {
    #[cfg(feature = "dev")]
    if !crate::dev::rehearsal::is_on() {
        return false;
    }
    if dev_build() {
        return false;
    }
    let Some(cur) = exe_path() else { return false };
    let Some(dir) = cur.parent() else { return false };
    let c = std::ffi::CString::new(dir.to_string_lossy().as_bytes()).unwrap_or_default();
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

/// Download the release's binary, check it, and put it in place of this one. The caller restarts.
pub fn apply_update(r: &github::Release, progress: impl FnMut(Option<f32>)) -> Result<PathBuf, String> {
    let cur = exe_path().ok_or(t!("can't tell where Pogue is"))?;
    let tmp = download_name(cur.parent().ok_or(t!("bad path"))?);
    fetch_update(r, &tmp, &|| false, progress).and_then(|()| util::switch(&[(&tmp, &cur)]).map_err(|e| e.to_string()))
        .inspect_err(|_| drop(std::fs::remove_file(&tmp)))?;
    #[cfg(feature = "dev")]
    crate::dev::rehearsal::done();
    Ok(cur)
}

/// The file a newer Pogue is made in, beside the one it replaces: each process has its own, as two may update at once.
/// Those that others left more than a day ago go.
pub fn download_name(dir: &Path) -> PathBuf {
    const NAME: &str = ".pogue.download";
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = || f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a.as_secs() > 86400));
        if f.file_name().to_string_lossy().starts_with(NAME) && old() {
            let _ = std::fs::remove_file(f.path());
        }
    }
    dir.join(format!("{NAME}.{}", std::process::id()))
}

/// Download the release's binary to this file, and check it.
pub fn fetch_update(r: &github::Release, tmp: &Path, stop: &dyn Fn() -> bool, mut progress: impl FnMut(Option<f32>)) -> Result<(), String> {
    #[cfg(feature = "dev")]
    if let Some(done) = crate::dev::rehearsal::is_on().then(|| crate::dev::rehearsal::fetch(r, tmp)) {
        return done;
    }
    let name = release_asset(r, Arch::HERE).ok_or(t!("the release has no binary"))?;
    let asset = r.asset(name).ok_or(t!("the release has no binary"))?;
    // (the signed list's, where one counts: the release only says where the file is then)
    let expected = match Named::of("pogue", &r.tag_name)? {
        Named::Is { sha256, .. } => sha256,
        Named::No => return Err(t!("the release has no checksum").into()),
        Named::NoList => {
            let sum = r.asset(&format!("{name}.sha256")).ok_or(t!("the release has no checksum"))?;
            github::parse_sha256(&github::fetch_text(&sum.browser_download_url)?).ok_or(t!("unreadable checksum"))?
        }
    };
    let e = crate::downloads::Entry { name: "Pogue".into(), version: r.tag_name.trim_start_matches('v').into(), sha256: expected, sources: vec![asset.browser_download_url.clone()], inside: crate::downloads::Inside::Release };
    // (where nothing is kept, what runs is mostly the released one itself)
    let own = exe_path().map(|file| Start { version: VERSION.into(), file, is: Is::Unknown });
    let fetched = paths::fetched();
    let mut u = Update::look(stop, "pogue", &e, &fetched, asset.size, own.into_iter().collect());
    if let Some(packed) = r.asset(&format!("{name}.xz")) {
        u = u.or_packed(&packed.browser_download_url, packed.size);
    }
    let got = u.fetch(stop, &|_| {}, false, &mut |n, of| progress(Some((n as f32 / of as f32).min(1.0))))?;
    lay_program(&got.file, tmp, &e.version, &e.sha256)
}

/// A downloaded Pogue that was checked: a copy that can be started, and the file itself kept for others.
pub fn lay_program(got: &Path, tmp: &Path, version: &str, sha256: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::copy(got, tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    if github::sha256_file(tmp)? != sha256 {
        let _ = std::fs::remove_file(tmp);
        return Err(t!("the download doesn't match its checksum").into());
    }
    crate::given::keep("pogue", version, sha256, got);
    std::fs::set_permissions(tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    std::fs::File::open(tmp).and_then(|f| f.sync_all()).map_err(|e| e.to_string())
}

/// Whether the program says it is this version.
pub fn says(program: &Path, version: &str) -> Result<(), String> {
    let mut tries = 0;
    let mut child = loop {
        match Command::new(program).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            // (just written: another thread that starts something may have it open for a moment)
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            r => break r.map_err(|e| e.to_string())?,
        }
    };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if std::time::Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("it doesn't say its version".into()); // not translated: for the log
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if said == format!("pogue {version}") || paths::DEV && said.starts_with(&format!("{} {version} ", paths::PROGRAM)) { Ok(()) } else { Err(format!("it says it is {said:?}")) } // not translated: for the log
}


/// Replace this process with the binary at `exe` (after an update). The library restarts without its arguments
/// (files it was opened with were offered already); `--run` restarts with them, to start its game.
pub fn restart(exe: &Path) -> ! {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    restart_with(exe, if args.first().is_some_and(|a| a == "--run") { args } else { Vec::new() })
}

/// The same with these arguments.
pub fn restart_with(exe: &Path, args: Vec<std::ffi::OsString>) -> ! {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(exe);
    // (the library's: what came for it meanwhile)
    match crate::ipc::before_restart() {
        Some(Err(())) => {
            crate::ipc::end();
            std::process::exit(0)
        }
        late => cmd.args(args).args(late.and_then(Result::ok).unwrap_or_default()),
    };
    crate::ipc::goes_along(&mut cmd, exe);
    let err = util::restore_env(&mut cmd).exec();
    eprintln!("couldn't restart: {err}");
    std::process::exit(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_are_this_computers() {
        let release = |tag: &str, assets: &[&str]| github::Release { tag_name: tag.into(), body: None, draft: false, prerelease: false,
            assets: assets.iter().map(|a| github::Asset { name: a.to_string(), browser_download_url: String::new(), size: 0 }).collect() };
        use Arch::{Aarch64, X86_64};
        let both = release("v0.9.0", &["pogue-aarch64", "pogue-aarch64.sha256", "pogue-x86_64", "pogue-x86_64.sha256"]);
        for (arch, other) in [(X86_64, Aarch64), (Aarch64, X86_64)] {
            assert_eq!(release_asset(&both, arch), Some(asset_for(arch)));
            assert_eq!(asset_for(arch), format!("pogue-{}", arch.name()));
            assert!(is_update(&both, "0.8.0", arch) && !is_update(&both, "0.9.0", arch));
            let theirs = release("v0.9.0", &[asset_for(other)]);
            assert!(release_asset(&theirs, arch).is_none() && !is_update(&theirs, "0.8.0", arch));
        }
        assert_eq!(ASSET, asset_for(Arch::HERE));
        // the names from before 0.5, for x86-64 only
        let old = release("v0.4.0", &["wine-uwp-gui-x86_64"]);
        assert_eq!((release_asset(&old, X86_64), release_asset(&old, Aarch64)), (Some(OLD_ASSET), None));
        let two = release("v0.5.0", &["wine-uwp-gui-x86_64", "pogue-x86_64"]);
        assert_eq!(release_asset(&two, X86_64), Some("pogue-x86_64"));
    }

    #[test]
    fn what_opens_a_type() {
        let list = "[Added Associations]\nx/y=a.desktop;\n[Default Applications]\nx/z=c.desktop\nx/y= ;pogue-android.desktop;b.desktop;\n[Other]\nx/w=d.desktop\n";
        assert_eq!((default_in(list, "x/y").as_deref(), default_in(list, "x/z").as_deref()), (Some(ANDROID_ENTRY), Some("c.desktop")));
        assert_eq!((default_in(list, "x/w"), default_in("", "x/y")), (None, None));
        assert!(ANDROID_MIME_TYPES.iter().all(|m| MIME_TYPES.iter().any(|t| t.0 == *m)));
    }

    #[test]
    fn launchers_repointed() {
        let exe = Path::new("/h/.local/share/pogue/bin/pogue");
        let t = "[Desktop Entry]\nName=Kye\nExec=\"/h/src/pogue/app/pogue-x86_64\" --run \"win:kye\"\nIcon=/i.png\n";
        assert_eq!(repoint_text(t, exe).as_deref(), Some("[Desktop Entry]\nName=Kye\nExec=\"/h/.local/share/pogue/bin/pogue\" --run \"win:kye\"\nIcon=/i.png\n"));
        assert_eq!(repoint_text("Exec=/h/Downloads/wine-uwp-gui-x86_64 --run X\n", exe).as_deref(), Some("Exec=\"/h/.local/share/pogue/bin/pogue\" --run X\n"));
        assert_eq!(repoint_text("Exec=/h/Downloads/pogue-x86_64 --android %f\n", exe).as_deref(), Some("Exec=\"/h/.local/share/pogue/bin/pogue\" --android %f\n"));
        // already the installed copy, or not Pogue at all: left alone
        assert_eq!(repoint_text("Exec=\"/h/.local/share/pogue/bin/pogue\" --run X\n", exe), None);
        assert_eq!(repoint_text("Exec=/usr/bin/wine game.exe\n", exe), None);
        // a % in the path is written twice
        let exe = Path::new("/h/100% Games/pogue");
        let fixed = repoint_text("Exec=/h/Downloads/pogue-x86_64 %f\n", exe).unwrap();
        assert_eq!(fixed, "Exec=\"/h/100%% Games/pogue\" %f\n");
        assert_eq!(repoint_text(&fixed, exe), None);
    }

    #[test]
    fn a_download_of_its_own() {
        let dir = std::env::temp_dir().join(format!("pogue-test-download-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new, other) = (dir.join(".pogue.download.1"), dir.join(".pogue.download.2"), dir.join("pogue"));
        for f in [&old, &new, &other] {
            std::fs::write(f, "x").unwrap();
        }
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86400);
        for f in [&old, &other] {
            std::fs::File::options().write(true).open(f).unwrap().set_modified(long_ago).unwrap();
        }
        assert_eq!(download_name(&dir), dir.join(format!(".pogue.download.{}", std::process::id())));
        assert!(!old.exists() && new.exists() && other.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
