//! What Pogue does around Wine to set up, list, remove and prepare apps (wine-pogue's player scripts did this before pogue15, which ships only runners),
//! done here with a runner's Wine and its share/wine/uwp/uwptool.py. Wine's runner mode does the rest as an app starts:
//! it reads the app's AppxManifest.xml (its WinRT classes, the frameworks it depends on), applies the app's defaults
//! (share/wine/uwp/apps/<package>.defaults) and uses its own DXVK and vkd3d-proton.
//!
//! The records are the scripts', so the command-line scripts and older versions of Pogue read the same ones. In a wine-pogue
//! data folder (~/.local/share/wine-pogue, or a version's own folder, paths::version_home):
//! - `prefix/`: the shared Wine prefix; each app's package is linked into C:\UWP\<package>;
//! - `apps/<package>.source`: four lines, the package folder, a VCLibs package (unused), the app's own prefix (empty:
//!   the shared one) and its version slot;
//! - `apps/<package>[@<slot>].env`: the per-user settings (bash, read before every start: apps.rs);
//! - `packages/<package>`: package files unpacked; `versions/<package>/<slot>/`: a slot's `source` (its package folder),
//!   `data/` (its saves) and the package unpacked into it;
//! - `icons/<package>.png`: the launcher's icon.
//! The framework store and the logs are shared by all: ~/.local/share/wine-pogue/frameworks and logs.
use crate::jobs::Ctx;
use crate::runtime::Runtime;
use crate::{paths, util};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const APPS_DIR: &str = "UWP";

/// A wine-pogue data folder and its shared prefix.
#[derive(Clone, Debug)]
pub struct Data {
    pub dir: PathBuf,
    pub prefix: PathBuf,
}

/// An app's record, apps/<package>.source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub pkg_dir: PathBuf,
    pub vclibs: String,
    pub prefix: Option<PathBuf>,
    pub slot: Option<String>,
}

impl Data {
    /// ~/.local/share/wine-pogue (UWP_DATA_DIR), its prefix (UWP_PREFIX).
    pub fn main() -> Data {
        let dir = paths::uwp_data();
        let prefix = match std::env::var_os("UWP_PREFIX") {
            Some(p) if !p.is_empty() => PathBuf::from(p),
            _ if std::env::var_os("UWP_DATA_DIR").map_or(true, |v| v.is_empty()) => paths::uwp_prefix(),
            _ => dir.join("prefix"),
        };
        Data { dir, prefix }
    }
    /// A version's own data folder (paths::version_home), with its own prefix.
    pub fn home(h: &Path) -> Data {
        Data { dir: h.to_path_buf(), prefix: h.join("prefix") }
    }
    pub fn of(home: Option<&Path>) -> Data {
        home.map(Data::home).unwrap_or_else(Data::main)
    }
    pub fn sources(&self) -> PathBuf {
        self.dir.join("apps")
    }
    pub fn packages(&self) -> PathBuf {
        self.dir.join("packages")
    }
    pub fn versions(&self) -> PathBuf {
        self.dir.join("versions")
    }
    pub fn icons(&self) -> PathBuf {
        self.dir.join("icons")
    }
    pub fn source_file(&self, name: &str) -> PathBuf {
        self.sources().join(format!("{name}.source"))
    }

    pub fn read_source(&self, name: &str) -> Option<Source> {
        let text = std::fs::read_to_string(self.source_file(name)).ok()?;
        Some(parse_source(&text))
    }
    pub fn write_source(&self, name: &str, s: &Source) -> Result<(), String> {
        std::fs::create_dir_all(self.sources()).map_err(|e| e.to_string())?;
        let text = format!("{}\n{}\n{}\n{}\n", s.pkg_dir.display(), s.vclibs,
                           s.prefix.as_ref().map(|p| p.display().to_string()).unwrap_or_default(), s.slot.clone().unwrap_or_default());
        util::write_atomic(&self.source_file(name), text.as_bytes()).map_err(|e| e.to_string())
    }

    /// The prefix an app was set up in: its own, or the shared one.
    pub fn app_prefix(&self, name: &str) -> PathBuf {
        self.read_source(name).and_then(|s| s.prefix).unwrap_or_else(|| self.prefix.clone())
    }
    pub fn app_slot(&self, name: &str) -> Option<String> {
        self.read_source(name).and_then(|s| s.slot)
    }
    /// The app's per-user settings file: one per version slot when it has them.
    pub fn settings_file(&self, name: &str) -> PathBuf {
        match self.app_slot(name) {
            Some(s) => self.sources().join(format!("{name}@{s}.env")),
            None => self.sources().join(format!("{name}.env")),
        }
    }
    pub fn app_dir(&self, name: &str) -> PathBuf {
        self.app_prefix(name).join("drive_c").join(APPS_DIR).join(name)
    }

    /// Every app set up: those in the shared prefix, and those recorded with a prefix of their own.
    pub fn list(&self) -> Vec<String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(self.prefix.join("drive_c").join(APPS_DIR)).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                out.push(e.file_name().to_string_lossy().to_string());
            }
        }
        for e in std::fs::read_dir(self.sources()).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let Some(name) = n.strip_suffix(".source") else { continue };
            if let Some(p) = self.read_source(name).and_then(|s| s.prefix) {
                if p.join("drive_c").join(APPS_DIR).join(name).is_dir() {
                    out.push(name.to_string());
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

fn parse_source(text: &str) -> Source {
    let lines: Vec<&str> = text.lines().collect();
    let get = |i: usize| lines.get(i).map(|s| s.to_string()).filter(|s| !s.is_empty());
    Source { pkg_dir: get(0).map(PathBuf::from).unwrap_or_default(), vclibs: get(1).unwrap_or_default(),
             prefix: get(2).map(PathBuf::from), slot: get(3) }
}

/// The Windows user folder in drive_c/users: Wine names it after the Unix user.
pub fn prefix_user() -> String {
    if let Some(u) = std::env::var("USER").ok().filter(|u| !u.is_empty()) {
        return u;
    }
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if !pw.is_null() && !(*pw).pw_name.is_null() {
            return std::ffi::CStr::from_ptr((*pw).pw_name).to_string_lossy().to_string();
        }
    }
    "user".into()
}

/// Package and slot names end up in paths: letters, digits, dots, dashes and underscores, not starting with a dot.
pub fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// uwptool.py's output (stdout), or why it failed.
pub fn tool(rt: &Runtime, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let out = rt.python().args(args).stdin(Stdio::null()).output().map_err(|e| t!("couldn't run python3: {e}", e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let what = args.first().map(|a| a.to_string_lossy().to_string()).unwrap_or_default();
        return Err(t!("uwptool.py {what} failed: {message}", what, message = err.trim().lines().last().unwrap_or(t!("no message"))));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

macro_rules! os {
    ($($a:expr),* $(,)?) => { &[$(std::ffi::OsStr::new($a)),*] };
}

/// `uwptool.py info`: the package name and its executable (a Windows path relative to the package folder).
pub fn package_info(rt: &Runtime, dir: &Path) -> Result<(String, String), String> {
    let out = tool(rt, os!("info", dir))?;
    let line = out.lines().next().unwrap_or("");
    let (name, exe) = line.split_once('\t').ok_or_else(|| t!("the package's manifest names no app").to_string())?;
    Ok((name.to_string(), exe.to_string()))
}

/// Run a Wine program in a prefix, quietly, and say whether it worked.
fn wine_ok(rt: &Runtime, prefix: &Path, args: &[&str], overrides: &str) -> bool {
    rt.wine_cmd("wine", prefix).args(args).env("WINEDLLOVERRIDES", overrides)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .status().map(|s| s.success()).unwrap_or(false)
}

fn wineserver_wait(rt: &Runtime, prefix: &Path) {
    let _ = rt.wine_cmd("wineserver", prefix).arg("-w").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// A prefix made by a Wine that shows no web pages: once one that does starts a game there, the prefix is updated so they
/// work. (Named after Wine Gecko, which showed them in older wine-pogue releases.)
const NO_WEB_MARKER: &str = ".wine-uwp-no-gecko";

/// Create the prefix if it isn't there, and set up the controllers.
pub fn prepare_prefix(ctx: &Ctx, rt: &Runtime, prefix: &Path) -> Result<(), String> {
    if !prefix.join("system.reg").is_file() {
        ctx.step(t!("Creating the Wine prefix in {folder}", folder = prefix.display()));
        std::fs::create_dir_all(prefix).map_err(|e| format!("{}: {e}", prefix.display()))?;
        let mut c = rt.wine_cmd("wineboot", prefix);
        // no "configuration is being updated" window (wine-pogue 12.0-rc2-pogue15 and later): the notice shows the step
        c.arg("-i").env("WINEDLLOVERRIDES", rt.setup_overrides()).env("WINEBOOT_HIDE_DIALOG", "1");
        if !crate::runtime::set_up(rt, prefix, || ctx.run(&mut c).is_ok_and(|rc| rc == 0)) {
            return Err(t!("Wine could not create the prefix in {folder} (run WINEPREFIX=\"{folder}\" {wineboot} -i to see why)",
                          folder = prefix.display(), wineboot = rt.wine_bin().join("wineboot").display()));
        }
        let _ = std::fs::write(prefix.join(".wine-pogue"), b"");
        if !rt.has_web() {
            let _ = std::fs::write(prefix.join(NO_WEB_MARKER), b"");
        }
    }
    setup_controllers(ctx, rt, prefix);
    Ok(())
}

/// Controllers: games see a pad only if it is an XInput (Xbox-style) gamepad. Wine's SDL backend presents every
/// controller SDL knows that way, but takes Sony (054C: DualShock 4, DualSense) and Nintendo (057E: Switch Pro, Joy-Con)
/// pads through raw hidraw instead, where they stay plain HID devices. Send them through SDL too, unless the prefix
/// already says otherwise (Hidraw set to 1 there gets the raw device back).
pub fn setup_controllers(ctx: &Ctx, rt: &Runtime, prefix: &Path) {
    let reg = std::fs::read_to_string(prefix.join("system.reg")).unwrap_or_default();
    for vid in ["054C", "057E"] {
        if reg.contains(&format!("\\\\WineBus\\\\Devices\\\\{vid}]")) {
            continue;
        }
        let key = format!("HKLM\\System\\CurrentControlSet\\Services\\WineBus\\Devices\\{vid}");
        if !wine_ok(rt, prefix, &["reg", "query", &key, "/v", "Hidraw"], rt.setup_overrides())
            && !wine_ok(rt, prefix, &["reg", "add", &key, "/v", "Hidraw", "/t", "REG_DWORD", "/d", "0", "/f"], rt.setup_overrides()) {
            ctx.warning(t!("could not set up {vid} controllers (WineBus\\Devices\\{vid})", vid));
        }
    }
}

/// A prefix made by a runner with less in it (Pogue 0.8 and older had one without web pages, and one without the 32-bit
/// side too), about to run a game with a complete one: Wine sets it up again, once, so web pages and 32-bit programs work.
pub fn complete_prefix(rt: &Runtime, prefix: &Path) {
    if !prefix.join("system.reg").is_file() {
        return;
    }
    complete(rt, prefix, false);
}

/// Before a game starts in a prefix: a new one is made, one of an older runner is brought up to date and one that was left half
/// made is finished, as Wine would only begin to with the game's own start. False when the game was stopped meanwhile.
pub fn ready_prefix(rt: &Runtime, prefix: &Path) -> bool {
    if std::fs::create_dir_all(prefix).is_ok() {
        complete(rt, prefix, true);
    }
    !crate::play::stop_requested()
}

fn complete(rt: &Runtime, prefix: &Path, starts: bool) {
    // (a game that runs there has found it as it should be, and isn't to be disturbed)
    if !crate::play::others_in(prefix, std::process::id() as i32).is_empty() {
        return;
    }
    let marker = prefix.join(NO_WEB_MARKER);
    let web = rt.has_web() && marker.exists();
    let half = prefix.join(crate::runtime::HALF).exists();
    let again = web || (rt.has_32bit() && lacks_32bit(prefix)) || crate::runtime::lacks_files(rt, prefix);
    if !again && !half && !(starts && (!prefix.join("system.reg").is_file() || crate::runtime::is_behind(rt, prefix))) {
        return;
    }
    if again {
        // Wine skips the update when this says the same release (another of its runners) made the last one
        let _ = std::fs::remove_file(prefix.join(".update-timestamp"));
    }
    let done = crate::runtime::set_up_again(rt, prefix, starts);
    if web && done {
        let _ = std::fs::remove_file(marker);
    }
}

/// A 64-bit prefix whose 32-bit system folder is empty: made by the 64-bit-only runner. (A 32-bit prefix has no such folder.)
fn lacks_32bit(prefix: &Path) -> bool {
    let d = prefix.join("drive_c/windows/syswow64");
    d.is_dir() && !d.join("ntdll.dll").exists()
}

/// What to set up.
#[derive(Clone, Debug, Default)]
pub struct Setup {
    /// A package folder, or a package file (.appx, .msix or a bundle), unpacked into packages/ (or the slot's folder).
    pub path: PathBuf,
    /// Framework packages to import first (folders, package files, or folders of them).
    pub frameworks: Vec<PathBuf>,
    /// Add a launcher to the applications menu and the desktop.
    pub shortcut: bool,
    /// Its own prefix instead of the shared one (remembered for later).
    pub prefix: Option<PathBuf>,
    /// A new app gets a prefix of its own, whatever Settings says.
    pub own_prefix: bool,
    /// Download the public frameworks it needs that the store lacks.
    pub download: bool,
    /// Keep this version apart: its saves and settings in versions/<package>/<slot>/data.
    pub slot: Option<String>,
}

/// What `setup` did.
#[derive(Debug, PartialEq)]
pub enum SetUp {
    App(String),
    /// A framework package (a runtime apps depend on): imported into the store, not set up as an app.
    Framework,
}

/// Set an app up (in a shared or its own prefix). Returns the package name.
/// The folders Pogue unpacked package files into, in the folder of games: they are its own, and go when their app goes.
fn unpacked_list() -> PathBuf {
    paths::uwp_data().join("unpacked")
}

fn unpacked() -> Vec<PathBuf> {
    std::fs::read_to_string(unpacked_list()).unwrap_or_default().lines().map(PathBuf::from).collect()
}

/// Whether Pogue unpacked a package into this folder of the folder of games.
pub fn made_here(p: &Path) -> bool {
    unpacked().iter().any(|u| u == p)
}

pub(crate) fn note_unpacked(dir: &Path, there: bool) {
    let _one = util::alone("unpacked");
    let mut all = unpacked();
    all.retain(|u| u != dir);
    if there {
        all.push(dir.to_path_buf());
    }
    let text: String = all.iter().map(|p| format!("{}\n", p.display())).collect();
    let _ = std::fs::create_dir_all(paths::uwp_data());
    let _ = util::write_atomic(&unpacked_list(), text.as_bytes());
}

/// A folder that was just unpacked, and goes again if the app isn't set up from it after all.
struct Fresh(Option<PathBuf>);

impl Drop for Fresh {
    fn drop(&mut self) {
        if let Some(d) = self.0.take() {
            if std::fs::remove_dir_all(&d).is_ok() {
                note_unpacked(&d, false);
            }
        }
    }
}

struct Unpack<'a> {
    file: &'a Path,
    name: &'a str,
    version: &'a str,
    slot: Option<&'a str>,
    beside: bool,
}

/// Where the version that is being set up was unpacked or copied before, if it was.
fn recorded(d: &Data, name: &str, slot: Option<&str>) -> Option<PathBuf> {
    let current = d.read_source(name).filter(|s| slot.is_none() || s.slot.as_deref() == slot).map(|s| s.pkg_dir);
    current.or_else(|| {
        let text = std::fs::read_to_string(d.versions().join(name).join(slot?).join("source")).ok()?;
        Some(PathBuf::from(text.lines().next()?.trim()))
    }).filter(|p| !p.as_os_str().is_empty())
}

fn extract(rt: &Runtime, file: &Path, root: &Path) -> Result<PathBuf, String> {
    let out = tool(rt, os!("extract-package", file, root)).map_err(|e| t!("could not unpack the package: {e}", e))?;
    out.lines().rev().find(|l| !l.trim().is_empty()).map(|l| PathBuf::from(l.trim())).ok_or_else(|| t!("could not unpack the package").to_string())
}

/// Unpack a package file: into `Windows Store/<title>` of the folder of games, or for a version beside another
/// `<title> <version>`. One that was unpacked elsewhere before is updated where it is.
fn unpack(extract: &dyn Fn(&Path, &Path) -> Result<PathBuf, String>, games: &Path, d: &Data, u: &Unpack, fresh: &mut Fresh) -> Result<PathBuf, String> {
    let old = recorded(d, u.name, u.slot);
    let before = match u.slot {
        Some(s) => d.versions().join(u.name).join(s),
        None => d.packages(),
    };
    // (unpacked by an earlier Pogue, or the folder of games can't be had just now)
    let in_place = old.as_ref().is_some_and(|o| o.starts_with(d.packages()) || o.starts_with(d.versions()));
    if in_place || crate::gamesdir::ready(games).is_err() {
        return extract(u.file, &before);
    }
    let old = old.filter(|o| made_here(o) && o.is_dir());
    if let Some(o) = &old {
        let same = crate::store_games::look(o).is_some_and(|g| g.info.version == u.version);
        if same && !u.version.is_empty() {
            return Ok(o.clone());
        }
    }
    let root = crate::gamesdir::place(games, Some(crate::gamesdir::STORE));
    // (a new one over an old one is made beside it, on its disk)
    let staging = old.as_ref().and_then(|o| o.parent()).unwrap_or(&root).join(format!(".unpacking-{}", std::process::id()));
    std::fs::create_dir_all(&staging).map_err(|e| crate::archives::plain(&e, &staging))?;
    let r = extract(u.file, &staging).and_then(|made| {
        if let Some(o) = &old {
            let aside = staging.join(".old");
            std::fs::rename(o, &aside).map_err(|e| crate::archives::plain(&e, o))?;
            if let Err(e) = std::fs::rename(&made, o) {
                let _ = std::fs::rename(&aside, o);
                return Err(crate::archives::plain(&e, o));
            }
            return Ok(o.clone());
        }
        let title = crate::store_games::look(&made).map_or_else(|| u.name.to_string(), |g| g.info.display_name);
        let title = if u.beside && !u.version.is_empty() { format!("{title} {}", u.version) } else { title };
        let to = crate::transfer::free_name(&root, &crate::transfer::name_for(&title));
        std::fs::rename(&made, &to).map_err(|e| crate::archives::plain(&e, &to))?;
        note_unpacked(&to, true);
        crate::removal::note(&to, &crate::removal::all_in(&to).unwrap_or_default(), true);
        fresh.0 = Some(to.clone());
        Ok(to)
    });
    let _ = std::fs::remove_dir_all(&staging);
    r
}

/// Delete a folder Pogue unpacked in the folder of games, when its app or version goes.
pub(crate) fn remove_unpacked(ctx: &Ctx, dir: &Path) {
    if made_here(dir) {
        remove_tree(ctx, dir);
        if dir.symlink_metadata().is_err() {
            note_unpacked(dir, false);
        }
    }
}

/// The package's program under the name the package's zip gives it ("Crossy%20Road.exe" for "Crossy Road.exe"), as a
/// folder unpacked by a plain unzip has it.
fn program_encoded(pkg_dir: &Path, exe: &str) -> bool {
    let rel = exe.replace('\\', "/");
    util::find_case_insensitive(pkg_dir, &crate::appx::part_name(&rel)).is_some_and(|p| p.is_file())
}

pub fn setup(ctx: &Ctx, rt: &Runtime, d: &Data, req: &Setup) -> Result<SetUp, String> {
    if let Some(s) = &req.slot {
        if !safe_name(s) {
            return Err(t!("a data slot name is letters, digits, dots, dashes and underscores (got '{s}')", s));
        }
    }
    if !rt.installed() {
        return Err(t!("wine-pogue isn't installed yet").into());
    }
    rt.stage_dev(ctx)?;
    let store = paths::uwp_data().join("frameworks");
    let path = std::fs::canonicalize(&req.path).map_err(|e| format!("{}: {e}", req.path.display()))?;
    #[cfg(feature = "dev")]
    let path = if path.is_dir() { crate::dev::own_place(&path, crate::gamesdir::STORE)? } else { path };
    // a framework package (the VC++ runtime from a game's redist folder, say) isn't an app: into the store, where every
    // app that depends on it finds it
    if rt.python().args([std::ffi::OsStr::new("is-framework"), path.as_os_str()]).stdin(Stdio::null()).stdout(Stdio::null())
        .stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false) {
        ctx.step(t!("{file} is a framework package: importing it", file = path.file_name().unwrap_or_default().to_string_lossy()));
        import_frameworks(ctx, rt, &path, &store)?;
        return Ok(SetUp::Framework);
    }
    let mut slot = req.slot.clone();
    let mut pkg_dir = path.clone();
    // (what is put into the folder of games isn't looked at there until it is set up)
    let mut _putting = None;
    let mut fresh = Fresh(None);
    if path.is_file() || crate::install::is_bundle_folder(&path) {
        // unpacked once into packages/ (again when it is a different version); with a version slot, into the slot's
        // own folder, so it doesn't replace another version's files
        let ident = tool(rt, os!("package-identity", &path))?;
        let file_name = ident.split('\t').next().unwrap_or("").trim().to_string();
        if !safe_name(&file_name) {
            return Err(t!("{file} names no package", file = path.display()));
        }
        let version = ident.split('\t').nth(1).unwrap_or("").trim().to_string();
        // another version beside one that is set up already
        let beside = slot.is_some() && (d.read_source(&file_name).is_some() || Data::main().read_source(&file_name).is_some());
        if slot.is_none() {
            slot = d.app_slot(&file_name);
        }
        ctx.step(t!("Unpacking {file}", file = path.file_name().unwrap_or_default().to_string_lossy()));
        _putting = crate::gamesdir::putting();
        let games = crate::settings::Settings::load().games_dir();
        let how = |file: &Path, root: &Path| extract(rt, file, root);
        pkg_dir = unpack(&how, &games, d, &Unpack { file: &path, name: &file_name, version: &version, slot: slot.as_deref(), beside }, &mut fresh)?;
    }
    let (name, exe) = package_info(rt, &pkg_dir)?;
    if !safe_name(&name) {
        return Err(t!("not a package name: '{name}'", name));
    }
    // the manifest's Executable is a Windows path, and its case need not match the file's: Windows and Wine ignore it.
    // A folder unpacked with its names as the package stores them ("Crossy%20Road.exe") has it encoded:
    // link-package below links those under their real names (wine-pogue 12.0-rc2-pogue15 and older don't resolve them)
    if tool(rt, os!("resolve", &pkg_dir, &exe)).is_err() && !program_encoded(&pkg_dir, &exe) {
        return Err(t!("{exe} (from AppxManifest.xml) not found in {folder}", exe, folder = pkg_dir.display()));
    }
    ctx.step(t!("Setting up {name}", name));
    ctx.line(format!("Package {name} ({exe})"));

    let old = d.read_source(&name);
    let own_prefix = req.prefix.clone().or_else(|| old.as_ref().and_then(|s| s.prefix.clone())).or_else(|| {
        // a new app, not a kept version (which has a prefix of its own already)
        let wanted = old.is_none() && d.prefix == paths::uwp_prefix() && (req.own_prefix || crate::settings::Settings::load().own_prefixes);
        wanted.then(|| paths::new_app_prefix(&name, &[]))
    });
    let prefix = own_prefix.clone().unwrap_or_else(|| d.prefix.clone());
    if own_prefix.is_some() {
        ctx.line(format!("Using the prefix {} for this app", prefix.display()));
        if prefix.join("system.reg").is_file() && !prefix.join(".wine-pogue").exists() && !prefix.join(".wine-uwp").exists() {
            ctx.warning(t!("{folder} was made by another Wine: wine-pogue's Wine upgrades it on first use, so the tool that made it may not run it properly afterwards", folder = prefix.display()));
        }
    }

    // framework packages into the shared store: given ones, and any the package carries in redist/
    let mut fw: Vec<PathBuf> = req.frameworks.clone();
    if pkg_dir.join("redist").is_dir() {
        fw.push(pkg_dir.join("redist"));
    }
    for src in &fw {
        if !src.exists() {
            return Err(t!("framework source {folder} not found", folder = src.display()));
        }
        ctx.step(t!("Importing framework packages from {folder}", folder = src.display()));
        import_frameworks(ctx, rt, src, &store)?;
    }

    prepare_prefix(ctx, rt, &prefix)?;
    let user = prefix_user();
    let packages_dir = prefix.join("drive_c/users").join(&user).join("AppData/Local/Packages");

    // Before 11.23-uwp10 every package family name of another publisher than Microsoft ended in thirteen zeros; it now
    // has the publisher id Windows makes, so saves made until then are found. Move them.
    let family = tool(rt, os!("family", &pkg_dir))?.trim().to_string();
    if let Some((stem, _)) = family.rsplit_once('_') {
        let old_family = format!("{stem}_0000000000000");
        let (old_dir, new_dir) = (packages_dir.join(&old_family), packages_dir.join(&family));
        if old_family != family && old_dir.symlink_metadata().is_ok() {
            if old_dir.is_symlink() {
                let _ = std::fs::remove_file(&old_dir); // a version slot's link: made again below under the new name
            } else if new_dir.symlink_metadata().is_err() {
                std::fs::rename(&old_dir, &new_dir).map_err(|e| e.to_string())?;
                ctx.line(format!("Moved its saves and settings from {old_family} to {family}"));
            } else {
                ctx.warning(t!("both {old_family} and {family} exist in {folder}: the app uses {family}; move saves over by hand", old_family, family, folder = packages_dir.display()));
            }
        }
    }

    // version slots: the app's saves folder becomes a link to the slot's data folder, so each version has its own
    let old_src = old.as_ref().map(|s| s.pkg_dir.clone()).filter(|p| !p.as_os_str().is_empty());
    let old_slot = old.as_ref().and_then(|s| s.slot.clone());
    if slot.is_none() {
        slot = old_slot.clone();
    }
    if let Some(slot) = &slot {
        slot_links(ctx, rt, d, &name, slot, &pkg_dir, old_src.as_deref(), old_slot.as_deref(), &packages_dir.join(&family))?;
    }

    let app = prefix.join("drive_c").join(APPS_DIR).join(&name);
    ctx.step(t!("Linking the package into C:\\{dir}\\{name}", dir = APPS_DIR, name));
    std::fs::create_dir_all(&app).map_err(|e| format!("{}: {e}", app.display()))?;
    // the VC++ runtime an earlier version copied in
    for e in std::fs::read_dir(&app).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if n.ends_with("_app.dll") && e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let mut c = rt.python();
    c.arg("link-package").arg(&pkg_dir).arg(&app);
    ctx.run_ok(&mut c, "uwptool.py link-package")?;
    // frameworks it needs that the store lacks, from Microsoft's public downloads
    if req.download {
        ctx.step(t!("Downloading the framework packages it needs"));
        // (for an ARM app the tool takes the x64 ones)
        let got = if is_arm(&pkg_dir) { arm_frameworks(rt, &pkg_dir, &store, &app)? } else { tool(rt, os!("download-frameworks", &pkg_dir, &store)).unwrap_or_default() };
        for line in got.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["DOWNLOADED", n, detail, ..] => ctx.line(format!("Downloaded the framework package {n} {detail}")),
                ["FAILED", n, detail, ..] => ctx.warning(t!("couldn't download the framework package {n}: {detail}", n, detail)),
                _ => {}
            }
        }
    }
    // the frameworks it depends on, from the store
    for line in tool(rt, os!("link-frameworks", &pkg_dir, &store, &app))?.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["LINKED", n, ..] => ctx.line(format!("Framework {n}")),
            ["MISSING", n, _, ..] if !crate::apps::framework_needed(n) => {}
            ["MISSING", n, v, ..] => ctx.warning(t!("{name} needs the framework package {n} (version {v} or later), which isn't imported: \
                                                      copy it from C:\\Program Files\\WindowsApps on a Windows PC and import it", name, n, v)),
            _ => {}
        }
    }
    d.write_source(&name, &Source { pkg_dir: pkg_dir.clone(), vclibs: String::new(), prefix: own_prefix, slot })?;
    // (it is set up from what was unpacked: that stays)
    fresh.0 = None;
    if req.shortcut {
        match write_launcher(rt, d, &name, &pkg_dir, &exe) {
            Ok(f) => ctx.line(format!("Added a launcher: {}", f.display())),
            Err(e) => ctx.warning(t!("couldn't add a launcher: {e}", e)),
        }
    }
    Ok(SetUp::App(name))
}

/// Whether an app is for 32-bit ARM, as Windows Phone's are.
fn is_arm(pkg_dir: &Path) -> bool {
    let manifest = std::fs::read_to_string(pkg_dir.join("AppxManifest.xml")).unwrap_or_default();
    util::xml_attr(&crate::manifest::strip_comments(&manifest), "Identity", "ProcessorArchitecture").is_some_and(|a| a.eq_ignore_ascii_case("arm"))
}

/// The ARM framework packages an app needs and the store lacks, downloaded where there are any: lines as the tool's
/// download-frameworks has them.
fn arm_frameworks(rt: &Runtime, pkg_dir: &Path, store: &Path, app: &Path) -> Result<String, String> {
    let mut said = String::new();
    for line in tool(rt, os!("link-frameworks", pkg_dir, store, app))?.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let ["MISSING", n, ..] = f.as_slice() else { continue };
        // (a phone's own build of one is the PC's)
        let n = n.strip_suffix(".Phone").unwrap_or(n);
        match tool(rt, os!("download-framework", n, store, "arm")) {
            Ok(_) => said += &format!("DOWNLOADED\t{n}\tarm\n"),
            Err(e) => match e.split_once(&format!("{n}: ")) {
                Some((_, why)) if !why.starts_with("no arm download") => said += &format!("FAILED\t{n}\t{}\n", why.replace('\t', " ")),
                // (there is none, or none that the tool knows of: said below, as it is still missing)
                _ => {}
            },
        }
    }
    Ok(said)
}

fn import_frameworks(ctx: &Ctx, rt: &Runtime, src: &Path, store: &Path) -> Result<(), String> {
    let mut c = rt.python();
    c.arg("import-frameworks").arg(src).arg(store);
    ctx.run_ok(&mut c, "uwptool.py import-frameworks")
}

/// Version slots: the first version kept apart turns the one set up until then into a slot of its own
/// (named after its version, keeping the saves made so far), and the saves folder links to the slot's data folder.
#[allow(clippy::too_many_arguments)]
fn slot_links(ctx: &Ctx, rt: &Runtime, d: &Data, name: &str, slot: &str, pkg_dir: &Path, old_src: Option<&Path>, old_slot: Option<&str>,
              pkg_data: &Path) -> Result<(), String> {
    let vers = d.versions().join(name);
    let is_dir_not_link = |p: &Path| p.is_dir() && !p.is_symlink();
    let mv = |from: &Path, to: &Path| -> Result<(), String> {
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::rename(from, to).map_err(|e| t!("couldn't move {from} to {to}: {e}", from = from.display(), to = to.display(), e))
    };
    match (old_slot, old_src) {
        (None, Some(old_src)) => {
            let keep = if old_src.join("AppxManifest.xml").is_file() {
                tool(rt, os!("version", old_src)).map(|v| v.trim().to_string()).unwrap_or_else(|_| "default".into())
            } else {
                "default".into()
            };
            let keep = crate::install::slot_for(&keep);
            if keep != slot {
                let kd = vers.join(&keep);
                std::fs::create_dir_all(&kd).map_err(|e| e.to_string())?;
                let mut src = old_src.to_path_buf();
                if src == d.packages().join(name) && src.is_dir() {
                    // unpacked from a package file: moved with its slot, so a later package file can't replace it
                    let to = kd.join(name);
                    if to.symlink_metadata().is_err() {
                        mv(&src, &to)?;
                    }
                    src = to;
                }
                util::write_atomic(&kd.join("source"), format!("{}\n", src.display()).as_bytes()).map_err(|e| e.to_string())?;
                ctx.line(format!("Kept the version set up until now as the data slot {keep}"));
            }
            if is_dir_not_link(pkg_data) {
                let to = vers.join(&keep).join("data");
                if to.exists() {
                    return Err(t!("both {a} and {b} exist: move one aside", a = pkg_data.display(), b = to.display()));
                }
                mv(pkg_data, &to)?;
                ctx.line(format!("Moved its saves and settings to {}", to.display()));
            }
            // its per-user settings go with it
            let (env, kept) = (d.sources().join(format!("{name}.env")), d.sources().join(format!("{name}@{keep}.env")));
            if env.is_file() && !kept.exists() {
                let _ = std::fs::rename(env, kept);
            }
        }
        (Some(old_slot), _) if is_dir_not_link(pkg_data) => {
            // a saves folder made while the app wasn't linked: it belongs to the slot in use
            let to = vers.join(old_slot).join("data");
            if to.exists() {
                return Err(t!("{folder} is a folder, not a link to {to}: move one aside", folder = pkg_data.display(), to = to.display()));
            }
            mv(pkg_data, &to)?;
        }
        _ => {}
    }
    let data = vers.join(slot).join("data");
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    if let Some(p) = pkg_data.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    if pkg_data.is_symlink() {
        let _ = std::fs::remove_file(pkg_data);
    }
    std::os::unix::fs::symlink(&data, pkg_data).map_err(|e| format!("{}: {e}", pkg_data.display()))?;
    util::write_atomic(&vers.join(slot).join("source"), format!("{}\n", pkg_dir.display()).as_bytes()).map_err(|e| e.to_string())?;
    ctx.line(format!("Data slot {slot}: saves and settings in {}", data.display()));
    Ok(())
}

/// Set an app up again from the folder a version slot was set up from (switching versions).
pub fn switch(ctx: &Ctx, rt: &Runtime, d: &Data, name: &str, slot: &str, shortcut: bool) -> Result<SetUp, String> {
    if !safe_name(name) || !safe_name(slot) {
        return Err(t!("not a package or slot name: {name} {slot}", name, slot));
    }
    let src = std::fs::read_to_string(d.versions().join(name).join(slot).join("source"))
        .map_err(|_| t!("{name} has no version slot {slot}", name, slot))?;
    let pkg_dir = PathBuf::from(src.lines().next().unwrap_or("").trim());
    if !pkg_dir.join("AppxManifest.xml").is_file() {
        return Err(t!("the package folder of {name} {slot} is gone: {folder}", name, slot, folder = pkg_dir.display()));
    }
    setup(ctx, rt, d, &Setup { path: pkg_dir, shortcut, download: true, slot: Some(slot.to_string()), ..Default::default() })
}

/// The desktop folder (xdg-user-dir DESKTOP), or ~/Desktop.
pub fn desktop_dir() -> PathBuf {
    if paths::DEV {
        return paths::data_home().join("home/Desktop");
    }
    Command::new("xdg-user-dir").arg("DESKTOP").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| paths::home().join("Desktop"))
}

pub fn launcher_files(name: &str) -> [PathBuf; 2] {
    let id = format!("wine-pogue-{name}.desktop");
    [paths::applications().join(&id), desktop_dir().join(&id)]
}

/// A launcher: ~/.local/share/applications/wine-pogue-<package>.desktop (the menu) and a copy on the desktop, with the
/// app's own icon, starting it through `pogue --run`. StartupWMClass is the name Wine gives the window (the
/// lowercased executable), so the desktop puts the running window under the launcher's icon.
pub fn write_launcher(rt: &Runtime, d: &Data, name: &str, pkg_dir: &Path, exe: &str) -> Result<PathBuf, String> {
    let info = tool(rt, os!("appinfo", pkg_dir))?;
    let line = info.lines().next().unwrap_or("");
    let (title, icon) = line.split_once('\t').unwrap_or((line, ""));
    let title = if title.trim().is_empty() { name } else { title.trim() };
    let mut icon_line = String::new();
    if !icon.trim().is_empty() {
        let dest = d.icons().join(format!("{name}.png"));
        std::fs::create_dir_all(d.icons()).map_err(|e| e.to_string())?;
        if std::fs::copy(icon.trim(), &dest).is_ok() {
            icon_line = format!("Icon={}\n", dest.display());
        }
    }
    // (an app without a picture of its own: one like its cover)
    if icon_line.is_empty() {
        if let Some(cover) = crate::covericon::file(title, crate::covericon::Logo::Wine) {
            icon_line = format!("Icon={}\n", cover.display());
        }
    }
    let exe_name = exe.replace('\\', "/").rsplit('/').next().unwrap_or(exe).to_lowercase();
    let launcher = crate::selfinstall::exec_quote(&paths::launcher_exe().to_string_lossy());
    let text = format!("[Desktop Entry]\nType=Application\nName={title}\nComment={title} (run with wine-pogue)\nExec={launcher} --run {}\n{icon_line}Terminal=false\nCategories=Game;\nStartupWMClass={exe_name}\n",
                       crate::selfinstall::exec_quote(name));
    let [menu, desk] = launcher_files(name);
    std::fs::create_dir_all(paths::applications()).map_err(|e| e.to_string())?;
    write_exec(&menu, &text)?;
    if desk.parent().map(Path::is_dir).unwrap_or(false) {
        write_exec(&desk, &text)?;
        // GNOME only starts desktop launchers marked as trusted
        let _ = Command::new("gio").args(["set"]).arg(&desk).args(["metadata::trusted", "true"])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    update_desktop_database();
    Ok(menu)
}

fn write_exec(p: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut f = std::fs::File::create(p).map_err(|e| format!("{}: {e}", p.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
    Ok(())
}

fn update_desktop_database() {
    let _ = Command::new("update-desktop-database").arg(paths::applications())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

pub fn remove_launcher(d: &Data, name: &str) {
    for f in launcher_files(name) {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_file(d.icons().join(format!("{name}.png")));
    update_desktop_database();
}

/// Every app set up, with its manifest's details (uwptool.py apps-json reads the manifests).
pub fn list_json(rt: &Runtime, d: &Data) -> Result<Vec<crate::apps::App>, String> {
    let mut lines = String::new();
    for name in d.list() {
        let src = d.read_source(&name);
        let prefix = d.app_prefix(&name);
        let launcher = launcher_files(&name)[0].clone();
        lines += &format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", name, prefix.display(),
                          src.as_ref().map(|s| s.pkg_dir.display().to_string()).unwrap_or_default(),
                          src.as_ref().and_then(|s| s.slot.clone()).unwrap_or_default(),
                          prefix.join("drive_c").join(APPS_DIR).join(&name).display(),
                          if launcher.is_file() { launcher.display().to_string() } else { String::new() },
                          d.settings_file(&name).display(),
                          if prefix != d.prefix { "1" } else { "0" });
    }
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let mut child = rt.python().arg("apps-json").arg(prefix_user()).env("UWP_VERSIONS", d.versions())
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| t!("couldn't run python3: {e}", e))?;
    let mut stdin = child.stdin.take().unwrap();
    std::thread::spawn(move || {
        let _ = stdin.write_all(lines.as_bytes());
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(t!("couldn't read the apps: {e}", e = String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("")));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| t!("uwptool.py apps-json printed something unexpected: {e}", e))
}

/// An existing path strictly inside `parent`, after resolving the path's parents (not the path itself).
fn inside(path: &Path, parent: &Path) -> bool {
    let (Some(dir), Some(base)) = (path.parent(), path.file_name()) else { return false };
    let (Ok(dir), Ok(parent)) = (std::fs::canonicalize(dir), std::fs::canonicalize(parent)) else { return false };
    dir.join(base).starts_with(&parent) && dir.join(base) != parent
}

/// A folder of wine-pogue's own: never follows the links in it.
fn remove_tree(ctx: &Ctx, p: &Path) {
    match p.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() || m.is_file() => {
            let _ = std::fs::remove_file(p);
        }
        Ok(_) => {
            if let Err(e) = std::fs::remove_dir_all(p) {
                ctx.warning(t!("couldn't remove {file}: {e}", file = p.display(), e));
                return;
            }
        }
        Err(_) => return,
    }
    ctx.line(format!("  removed {}", p.display()));
}

/// How saves go when an app is removed.
pub type Take<'a> = &'a dyn Fn(&Path) -> Result<(), String>;

/// Remove an app: what wine-pogue made for it, never the package folder it was set up from (unless wine-pogue unpacked it).
/// Its saves (and every version slot's) only with `data`, which takes them: to the Trash, or deleted. What it couldn't take is
/// added to `left`.
pub fn remove(ctx: &Ctx, rt: &Runtime, d: &Data, name: &str, data: Option<Take>, keep_package: bool, left: &mut Vec<String>) -> Result<String, String> {
    if !safe_name(name) {
        return Err(t!("not a package name: '{name}'", name));
    }
    let prefix = d.app_prefix(name);
    let app = prefix.join("drive_c").join(APPS_DIR).join(name);
    let src = d.read_source(name).map(|s| s.pkg_dir).filter(|p| !p.as_os_str().is_empty());
    if !app.is_dir() && src.is_none() && !d.source_file(name).is_file() {
        return Err(t!("{name} is not set up", name));
    }
    ctx.step(t!("Removing {name}", name));
    let family = [Some(app.clone()), src.clone()].into_iter().flatten().find(|p| p.join("AppxManifest.xml").is_file())
        .and_then(|p| tool(rt, os!("family", &p)).ok()).map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    let pkg_data = family.map(|f| prefix.join("drive_c/users").join(prefix_user()).join("AppData/Local/Packages").join(f));
    if app.is_symlink() {
        return Err(t!("{folder} is a link, not wine-pogue's folder of links: not touching it", folder = app.display()));
    }
    if app.is_dir() {
        if !inside(&app, &prefix.join("drive_c").join(APPS_DIR)) {
            return Err(t!("{folder} is not in the prefix's {dir} folder", folder = app.display(), dir = APPS_DIR));
        }
        remove_tree(ctx, &app);
    }
    // its own WinRT classes, registered under its package name by older versions of wine-pogue's set-up
    let reg = prefix.join("drive_c").join(format!("uwp-{name}.reg"));
    if reg.is_file() {
        if rt.wine().is_file() && prefix.join("system.reg").is_file() {
            let removal = prefix.join("drive_c").join(format!("uwp-{name}-remove.reg"));
            match tool(rt, os!("unregister", &reg)).and_then(|t| std::fs::write(&removal, t).map_err(|e| e.to_string())) {
                Ok(()) => {
                    let ov = "winemenubuilder.exe=d;mscoree=d;mshtml=d";
                    let file = format!("C:\\uwp-{name}-remove.reg");
                    wine_ok(rt, &prefix, &["regedit", "/S", &file], ov);
                    if prefix.join("drive_c/windows/syswow64/regedit.exe").is_file() {
                        wine_ok(rt, &prefix, &["C:\\windows\\syswow64\\regedit.exe", "/S", &file], ov);
                    }
                    wineserver_wait(rt, &prefix);
                    ctx.line("  removed its WinRT class registrations");
                }
                Err(e) => ctx.warning(t!("could not remove its registry entries: {e}", e)),
            }
            let _ = std::fs::remove_file(removal);
        }
        let _ = std::fs::remove_file(&reg);
    }
    for f in ["components", "prepared"] {
        let _ = std::fs::remove_file(prefix.join("drive_c").join(format!("uwp-{name}.{f}")));
    }
    remove_launcher(d, name);
    // wine-pogue's own unpacked copies
    let vers = d.versions().join(name);
    let slots: Vec<PathBuf> = std::fs::read_dir(&vers).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    if !keep_package {
        let recorded = slots.iter().filter_map(|s| std::fs::read_to_string(s.join("source")).ok()).filter_map(|t| t.lines().next().map(|l| PathBuf::from(l.trim())));
        for dir in recorded.chain(src.clone()).collect::<Vec<_>>() {
            remove_unpacked(ctx, &dir);
        }
        remove_tree(ctx, &d.packages().join(name));
        for s in &slots {
            remove_tree(ctx, &s.join(name));
        }
    }
    if let Some(take) = data {
        if let Some(p) = &pkg_data {
            if p.symlink_metadata().is_ok() {
                if !inside(p, &prefix.join("drive_c/users")) {
                    return Err(t!("{folder} is not in the prefix's users folder", folder = p.display()));
                }
                // (a link to the data of the version in use, which follows)
                if p.is_symlink() { remove_tree(ctx, p) } else { left.extend(take(p).err()) }
            }
        }
        left.extend(slots.iter().map(|s| s.join("data")).filter(|p| p.symlink_metadata().is_ok()).filter_map(|p| take(&p).err()));
    }
    for s in &slots {
        let _ = std::fs::remove_file(s.join("source"));
        let _ = std::fs::remove_dir(s);
    }
    let _ = std::fs::remove_dir(&vers);
    let _ = std::fs::remove_file(d.source_file(name));
    for e in std::fs::read_dir(d.sources()).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n == format!("{name}.env") || (n.starts_with(&format!("{name}@")) && n.ends_with(".env")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if let Some(s) = &src {
        if s.is_dir() && *s != d.packages().join(name) && !s.starts_with(&vers) && !made_here(s) {
            ctx.line(format!("Left alone: the package folder it was set up from, {}", s.display()));
        }
    }
    if data.is_none() {
        if let Some(p) = pkg_data.filter(|p| p.exists()) {
            ctx.line(format!("Kept its saves in {}", p.display()));
        }
        if vers.is_dir() {
            ctx.line(format!("Kept the saves of its versions in {}", vers.display()));
        }
    }
    Ok(format!("Removed {name}"))
}

/// Remove one version kept apart (not the one set up now): its unpacked copy, and with `data` its saves (see `remove`).
pub fn remove_slot(ctx: &Ctx, d: &Data, name: &str, slot: &str, data: Option<Take>, left: &mut Vec<String>) -> Result<String, String> {
    if !safe_name(name) || !safe_name(slot) {
        return Err(t!("not a package or slot name: {name} {slot}", name, slot));
    }
    let dir = d.versions().join(name).join(slot);
    if !dir.is_dir() {
        return Err(t!("{name} has no version slot {slot}", name, slot));
    }
    if d.app_slot(name).as_deref() == Some(slot) {
        return Err(t!("{slot} is the version of {name} set up now: switch to another one first, or remove the app", slot, name));
    }
    let src = std::fs::read_to_string(dir.join("source")).ok().map(|s| PathBuf::from(s.lines().next().unwrap_or("").trim()));
    remove_tree(ctx, &dir.join(name));
    if let Some(s) = &src {
        remove_unpacked(ctx, s);
    }
    let _ = std::fs::remove_file(dir.join("source"));
    if let Some(take) = data.filter(|_| dir.join("data").symlink_metadata().is_ok()) {
        left.extend(take(&dir.join("data")).err());
    }
    let _ = std::fs::remove_file(d.sources().join(format!("{name}@{slot}.env")));
    let _ = std::fs::remove_dir(&dir);
    let _ = std::fs::remove_dir(d.versions().join(name));
    if let Some(s) = src.filter(|s| s.is_dir() && *s != dir.join(name) && !made_here(s)) {
        ctx.line(format!("Left alone: the package folder {}", s.display()));
    }
    if dir.is_dir() {
        ctx.line(format!("Kept its saves in {}", dir.join("data").display()));
    }
    Ok(format!("Removed version {slot} of {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_of_the_64bit_only_runner() {
        let dir = std::env::temp_dir().join(format!("prefix-64only-{}", std::process::id()));
        let wow = dir.join("drive_c/windows/syswow64");
        std::fs::create_dir_all(dir.join("drive_c/windows")).unwrap();
        assert!(!lacks_32bit(&dir)); // a 32-bit prefix
        std::fs::create_dir(&wow).unwrap();
        assert!(lacks_32bit(&dir));
        std::fs::write(wow.join("ntdll.dll"), b"").unwrap();
        assert!(!lacks_32bit(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn programs_with_encoded_names() {
        let dir = std::env::temp_dir().join(format!("pogue-encoded-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Bin")).unwrap();
        std::fs::write(dir.join("Crossy%20Road.exe"), b"MZ").unwrap();
        std::fs::write(dir.join("Bin/My%20Game.exe"), b"MZ").unwrap();
        assert!(program_encoded(&dir, "Crossy Road.exe"));
        assert!(program_encoded(&dir, "bin\\my game.EXE"));
        assert!(!program_encoded(&dir, "Other Game.exe"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn source_records() {
        let s = parse_source("/pkgs/Foo\n\n/own/prefix\n1.2.3\n");
        assert_eq!(s, Source { pkg_dir: "/pkgs/Foo".into(), vclibs: String::new(), prefix: Some("/own/prefix".into()), slot: Some("1.2.3".into()) });
        let s = parse_source("/pkgs/Foo\n");
        assert_eq!((s.prefix, s.slot), (None, None));
        let dir = std::env::temp_dir().join(format!("uwp-data-{}", std::process::id()));
        let d = Data::home(&dir);
        d.write_source("Foo", &Source { pkg_dir: "/p".into(), slot: Some("2".into()), ..Default::default() }).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("apps/Foo.source")).unwrap(), "/p\n\n\n2\n");
        assert_eq!(d.settings_file("Foo"), dir.join("apps/Foo@2.env"));
        assert_eq!(d.app_prefix("Foo"), dir.join("prefix"));
        std::fs::create_dir_all(dir.join("prefix/drive_c/UWP/Bar")).unwrap();
        assert_eq!(d.list(), vec!["Bar".to_string()]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names() {
        assert!(safe_name("Microsoft.MinecraftUWP") && safe_name("1.21.114.1"));
        assert!(!safe_name("../x") && !safe_name(".x") && !safe_name("a/b") && !safe_name(""));
    }
}

#[cfg(test)]
mod unpacking {
    use super::*;

    /// What unpacking a package file does, without the file: a folder of its name with a manifest.
    fn fake(version: &'static str) -> impl Fn(&Path, &Path) -> Result<PathBuf, String> {
        move |_, root| {
            let dir = root.join("Maker.Boats");
            std::fs::create_dir_all(&dir).unwrap();
            let manifest = format!("<Package><Identity Name=\"Maker.Boats\" Publisher=\"CN=m\" Version=\"{version}\"/><Properties>\
                <DisplayName>Boats</DisplayName></Properties><Applications><Application Id=\"a\" Executable=\"b.exe\"/></Applications></Package>");
            std::fs::write(dir.join("AppxManifest.xml"), manifest).unwrap();
            Ok(dir)
        }
    }

    fn ask<'a>(version: &'a str, slot: Option<&'a str>, beside: bool) -> Unpack<'a> {
        Unpack { file: Path::new("Boats.appx"), name: "Maker.Boats", version, slot, beside }
    }

    #[test]
    fn into_the_folder_of_games_under_the_title() {
        let base = std::env::temp_dir().join(format!("pogue-unpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let games = base.join("Games");
        let d = Data { prefix: base.join("prefix"), dir: base.join("data") };
        let mut fresh = Fresh(None);
        std::fs::create_dir_all(&games).unwrap();
        let at = crate::gamesdir::place(&games, Some(crate::gamesdir::STORE));

        let first = unpack(&fake("1.0"), &games, &d, &ask("1.0", None, false), &mut fresh).unwrap();
        assert_eq!(first, at.join("Boats"));
        assert!(made_here(&first) && first.join("AppxManifest.xml").is_file());
        fresh.0 = None;

        let beside = unpack(&fake("2.0"), &games, &d, &ask("2.0", Some("2.0"), true), &mut fresh).unwrap();
        assert_eq!(beside, at.join("Boats 2.0"));
        fresh.0 = None;

        // an update is put where the old version was
        d.write_source("Maker.Boats", &Source { pkg_dir: first.clone(), vclibs: String::new(), prefix: None, slot: None }).unwrap();
        let updated = unpack(&fake("3.0"), &games, &d, &ask("3.0", None, false), &mut fresh).unwrap();
        assert_eq!(updated, first);
        assert!(std::fs::read_to_string(first.join("AppxManifest.xml")).unwrap().contains("3.0"));
        assert!(!at.read_dir().unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with('.')));

        // one that isn't set up in the end goes again
        std::fs::remove_file(d.source_file("Maker.Boats")).unwrap();
        let mut gone = Fresh(None);
        let failed = unpack(&fake("4.0"), &games, &d, &ask("4.0", None, false), &mut gone).unwrap();
        assert_eq!(failed, at.join("Boats (2)"));
        drop(gone);
        assert!(!failed.exists() && !made_here(&failed));
        note_unpacked(&first, false);
        note_unpacked(&beside, false);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn what_an_earlier_version_unpacked_stays_where_it_is() {
        let base = std::env::temp_dir().join(format!("pogue-unpack-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let games = base.join("Games");
        std::fs::create_dir_all(&games).unwrap();
        let d = Data { prefix: base.join("prefix"), dir: base.join("data") };
        let old = d.packages().join("Maker.Boats");
        d.write_source("Maker.Boats", &Source { pkg_dir: old.clone(), vclibs: String::new(), prefix: None, slot: None }).unwrap();
        let to = unpack(&fake("2.0"), &games, &d, &ask("2.0", None, false), &mut Fresh(None)).unwrap();
        assert_eq!(to, old);
        let _ = std::fs::remove_dir_all(&base);
    }
}
