//! wine-pogue's Wine: the runners Pogue downloads, or a folder of the user's own.
//!
//! Pogue installs one runner, wine-pogue-runner-gecko: 64-bit and 32-bit games, with Wine Gecko for web views (WebView,
//! WebView2, casual games' ads). It is a folder with bin/wine, lib/wine, share/wine and share/wine/uwp (uwptool.py, the
//! apps' defaults and the `runner` marker), kept in ~/.local/share/pogue/runners/gecko with its release tag in
//! INSTALLED_TAG. wine-pogue's releases have two more, for other launchers: wine-pogue-runner (no Wine Gecko) and
//! wine-pogue-runner-64only (no 32-bit side either).
//!
//! Pogue 0.8 and older installed those two as well (runners/normal, runners/64only), and a game could choose one
//! (UWP_RUNNER in its settings file). An installation that has one still plays on it until the usual update has brought
//! the gecko runner; from then on every game runs on that one, whatever it was set to (it has all the others have), and
//! the old ones are removed. A game's old choice stays in its settings file, unused.
//!
//! A folder of the user's own (WINE_UWP_DIR, or `custom_runtime` in settings.json) is either a runner folder (bin/wine and share/wine/uwp), used
//! as it is, or a wine-pogue checkout with its own build (build/wine-root and scripts/): its build is staged as a runner in
//! runners/dev by the checkout's own scripts/make-runner.sh (again whenever the build is newer), and its scripts/uwptool.py
//! and apps/ are used straight from the checkout.
use crate::jobs::Ctx;
use crate::settings::Settings;
use crate::{github, paths, util};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const REPO: &str = "geoffwoollams/wine-pogue";

/// The release asset Pogue installs, and its name in releases from before wine-uwp became wine-pogue (11.23-uwp12, the
/// first with runners). Every release with runners has it.
pub const ASSET: &str = "wine-pogue-runner-gecko-x86_64.tar.xz";
const OLD_ASSET: &str = "wine-uwp-runner-gecko-x86_64.tar.xz";

/// The name `rel` has the runner under, if it has it: its own, or the one from before the rename.
pub fn asset_in(rel: &github::Release) -> Option<&'static str> {
    [ASSET, OLD_ASSET].into_iter().find(|a| rel.asset(a).is_some())
}

/// The runner types that may be installed. Pogue installs only Gecko; the others are from Pogue 0.8 and older.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum RunnerKind {
    /// wine-pogue-runner-gecko: 64-bit and 32-bit apps, with Wine Gecko for web views.
    Gecko,
    /// wine-pogue-runner: without Wine Gecko.
    Normal,
    /// wine-pogue-runner-64only: 64-bit apps only, without Wine Gecko.
    Only64,
}

impl RunnerKind {
    pub const ALL: [RunnerKind; 3] = [RunnerKind::Gecko, RunnerKind::Normal, RunnerKind::Only64];

    /// Its folder under runners/, and its name in a game's settings file (UWP_RUNNER=...).
    pub fn key(self) -> &'static str {
        match self {
            RunnerKind::Gecko => "gecko",
            RunnerKind::Normal => "normal",
            RunnerKind::Only64 => "64only",
        }
    }
    pub fn from_key(s: &str) -> Option<RunnerKind> {
        RunnerKind::ALL.into_iter().find(|k| k.key() == s.trim())
    }
    pub fn dir(self) -> PathBuf {
        paths::runners().join(self.key())
    }
    pub fn installed(self) -> bool {
        Runtime::runner(self).installed()
    }
}

/// The runners installed in a folder (paths::runners()), each with its release tag.
struct Installed(Vec<(RunnerKind, Option<String>)>);

impl Installed {
    fn read(runners: &Path) -> Installed {
        Installed(RunnerKind::ALL.into_iter().filter_map(|k| {
            let rt = Runtime::at(runners, k);
            rt.installed().then(|| (k, rt.installed_tag()))
        }).collect())
    }
    fn now() -> Installed {
        Installed::read(&paths::runners())
    }
    fn has(&self, kind: RunnerKind) -> bool {
        self.0.iter().any(|(k, _)| *k == kind)
    }
    /// An old type here is of a newer release than `tag`.
    fn old_newer_than(&self, tag: &str) -> bool {
        self.0.iter().any(|(k, t)| *k != RunnerKind::Gecko && t.as_deref().is_some_and(|t| github::runtime_newer(t, tag)))
    }
    /// The gecko runner is here and no older than the others: every game runs on it, and the others aren't needed.
    fn moved(&self) -> bool {
        self.0.iter().find(|(k, _)| *k == RunnerKind::Gecko)
            .is_some_and(|(_, tag)| !tag.as_deref().is_some_and(|t| self.old_newer_than(t)))
    }
    /// The runner for a game set to `want` (from Pogue 0.8 or older): the gecko one, except in an installation that
    /// hasn't moved to it yet: the one the game was set to, else any (the 64-bit-only one last).
    fn pick(&self, want: Option<RunnerKind>) -> RunnerKind {
        if self.moved() {
            return RunnerKind::Gecko;
        }
        want.into_iter().chain([RunnerKind::Normal, RunnerKind::Gecko, RunnerKind::Only64]).find(|k| self.has(*k)).unwrap_or(RunnerKind::Gecko)
    }
    /// `rel`'s gecko runner is to be installed: none is here, or an older one. Not when `rel` has none, nor when it is
    /// older than the runner an installation yet to move plays on (it moves with the next release then).
    fn outdated(&self, rel: &github::Release) -> bool {
        asset_in(rel).is_some() && match self.0.iter().find(|(k, _)| *k == RunnerKind::Gecko) {
            Some((_, tag)) => tag.as_deref().is_none_or(|t| github::runtime_newer(&rel.tag_name, t)),
            None => !self.old_newer_than(&rel.tag_name),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Runtime {
    /// The Wine: bin/wine, lib/wine, share/wine (share/wine/uwp in a runner).
    pub root: PathBuf,
    /// A runner Pogue downloaded and keeps up to date.
    pub kind: Option<RunnerKind>,
    /// A wine-pogue checkout: its scripts/uwptool.py and apps/ are used, and its build is staged into `root`.
    pub dev: Option<PathBuf>,
    /// The folder to show: the runner's, or the user's own.
    pub dir: PathBuf,
}

impl Runtime {
    /// The runner, or the user's own folder.
    pub fn current(settings: &Settings) -> Runtime {
        Runtime::choose(settings, None)
    }

    /// The runner for a game set to `want` by an older Pogue (Installed::pick): the user's own folder when one is set
    /// (it is used for every game), else the gecko runner once it is here. With none installed, the gecko runner (not
    /// installed: Pogue downloads it).
    pub fn choose(settings: &Settings, want: Option<RunnerKind>) -> Runtime {
        match custom_dir(settings) {
            Some(dir) => Runtime::custom(&dir),
            None => Runtime::runner(Installed::now().pick(want)),
        }
    }

    pub fn runner(kind: RunnerKind) -> Runtime {
        Runtime::at(&paths::runners(), kind)
    }
    fn at(runners: &Path, kind: RunnerKind) -> Runtime {
        let dir = runners.join(kind.key());
        Runtime { root: dir.clone(), kind: Some(kind), dev: None, dir }
    }

    /// A folder of the user's own: a runner folder, or a wine-pogue checkout (staged as a runner in runners/dev).
    pub fn custom(dir: &Path) -> Runtime {
        if dir.join("bin/wine").is_file() || !is_checkout(dir) {
            return Runtime { root: dir.to_path_buf(), kind: None, dev: None, dir: dir.to_path_buf() };
        }
        Runtime { root: paths::runners().join("dev"), kind: None, dev: Some(dir.to_path_buf()), dir: dir.to_path_buf() }
    }

    /// Pogue downloads and updates it.
    pub fn managed(&self) -> bool {
        self.kind.is_some()
    }

    pub fn wine_bin(&self) -> PathBuf {
        self.root.join("bin")
    }
    pub fn wine(&self) -> PathBuf {
        self.root.join("bin/wine")
    }
    /// wine-pogue's helper: the runner's copy, or the checkout's.
    pub fn tool(&self) -> PathBuf {
        match &self.dev {
            Some(d) => d.join("scripts/uwptool.py"),
            None => self.root.join("share/wine/uwp/uwptool.py"),
        }
    }
    /// The apps' defaults (apps/<package>.defaults, which Wine reads itself) and, in a checkout, their .conf files.
    pub fn apps_dir(&self) -> PathBuf {
        match &self.dev {
            Some(d) => d.join("apps"),
            None => self.root.join("share/wine/uwp/apps"),
        }
    }

    /// A Wine and the helper are both there. (A checkout's runner may still need staging: see `dev_stale`.)
    pub fn installed(&self) -> bool {
        if let Some(d) = &self.dev {
            return d.join("build/wine-root/usr/local/bin/wine").is_file() && self.tool().is_file();
        }
        self.wine().is_file() && self.tool().is_file()
    }

    /// Where this Wine's lib/ and share/ are: the runner, or a checkout's own build until a runner is staged from it.
    fn wine_tree(&self) -> PathBuf {
        match &self.dev {
            Some(d) if !self.wine().is_file() => d.join("build/wine-root/usr/local"),
            _ => self.root.clone(),
        }
    }
    /// A file of this Wine's lib/wine (x86_64-windows/user32.dll, …).
    pub fn lib_wine(&self, rel: &str) -> PathBuf {
        self.wine_tree().join("lib/wine").join(rel)
    }
    /// A DOSBox for Wine to run DOS programs in, if one is installed: wine-pogue's own DOSBox-X (win16rt puts it in
    /// wine-pogue's data folder, at first setup or when a DOS game first starts), else the system's (winevdm looks for
    /// these, in this order).
    pub fn dosbox() -> Option<PathBuf> {
        let own = crate::paths::uwp_data().join("dosbox-x/bin/dosbox-x");
        if own.is_file() {
            return Some(own);
        }
        ["dosbox-x", "dosbox-staging", "dosbox"].into_iter().find_map(crate::util::which)
    }
    /// This Wine has Wine Gecko: web views work.
    pub fn has_gecko(&self) -> bool {
        self.wine_tree().join("share/wine/gecko").is_dir()
    }
    /// This Wine runs 32-bit programs.
    pub fn has_32bit(&self) -> bool {
        self.wine_tree().join("lib/wine/i386-windows/ntdll.dll").is_file()
    }
    /// This Wine build has a DLL of its own (mrt100.dll since wine-uwp 11.23-uwp12), so it isn't needed from Windows.
    pub fn has_builtin(&self, dll: &str) -> bool {
        let lib = self.wine_tree().join("lib/wine");
        lib.join("x86_64-windows").join(dll).is_file() || lib.join("i386-windows").join(dll).is_file()
    }

    /// The release tag a downloaded runner came from.
    pub fn installed_tag(&self) -> Option<String> {
        std::fs::read_to_string(self.root.join("INSTALLED_TAG")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// The version for showing: the release tag, or what this Wine reports ("wine-12.0-rc1-pogue13" is shown as 12.0-rc1-pogue13).
    pub fn version(&self) -> Option<String> {
        self.installed_tag()
    }
    pub fn wine_version(&self) -> Option<String> {
        if let Some(v) = self.version() {
            return Some(v);
        }
        let wine = if let Some(d) = &self.dev { d.join("build/wine-root/usr/local/bin/wine") } else { self.wine() };
        if !wine.is_file() {
            return None;
        }
        let out = Command::new(wine).arg("--version").stdin(Stdio::null()).output().ok()?;
        let v = String::from_utf8_lossy(&out.stdout).trim().trim_start_matches("wine-").to_string();
        (!v.is_empty()).then_some(v)
    }

    /// `python3 -I uwptool.py`, ready for its arguments.
    pub fn python(&self) -> Command {
        let mut c = Command::new("python3");
        c.arg("-I").arg(self.tool());
        c
    }

    /// Wine's environment for a prefix: the runner first on PATH, and in a checkout its helper and the apps' defaults.
    pub fn wine_env(&self, c: &mut Command, prefix: &Path) {
        c.env("WINEPREFIX", prefix)
            .env("WINEARCH", "win64")
            .env("PATH", format!("{}:{}", self.wine_bin().display(), std::env::var("PATH").unwrap_or_default()))
            .env("WINE_UWP_FRAMEWORKS", paths::uwp_data().join("frameworks"));
        if let Some(d) = &self.dev {
            c.env("WINE_UWP_TOOL", d.join("scripts/uwptool.py")).env("WINE_UWP_APPS_DIR", d.join("apps"));
        }
    }

    /// A Wine program (wine, wineserver, wineboot) for a prefix, quiet.
    pub fn wine_cmd(&self, program: &str, prefix: &Path) -> Command {
        let mut c = Command::new(self.wine_bin().join(program));
        util::restore_env(&mut c);
        self.wine_env(&mut c, prefix);
        c.env("WINEDEBUG", "-all");
        c
    }

    /// Stop everything running in a prefix (wineserver -k).
    pub fn kill_prefix(&self, prefix: &Path) {
        let _ = self.wine_cmd("wineserver", prefix).arg("-k").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }

    /// A checkout's build is newer than the runner staged from it (or none is staged yet).
    pub fn dev_stale(&self) -> bool {
        let Some(d) = &self.dev else { return false };
        let staged = std::fs::read_to_string(self.root.join(".staged")).ok().and_then(|s| s.trim().parse::<u64>().ok());
        match staged {
            Some(t) => build_stamp(d) > t || !self.wine().is_file(),
            None => true,
        }
    }

    /// Stage a checkout's build as a runner (its scripts/make-runner.sh), when the build is newer than the staged one.
    /// Waits for running games before it replaces the runner there.
    pub fn stage_dev(&self, ctx: &Ctx) -> Result<(), String> {
        self.stage_dev_inner(ctx, false)
    }

    /// The same while Pogue stays usable (a job of its own thread): the runner is made beside the one there, which
    /// games keep starting on, and put in place once no game and no queued job is running.
    pub fn stage_dev_in_background(&self, ctx: &Ctx) -> Result<(), String> {
        self.stage_dev_inner(ctx, true)
    }

    fn stage_dev_inner(&self, ctx: &Ctx, background: bool) -> Result<(), String> {
        let Some(d) = &self.dev else { return Ok(()) };
        if !self.dev_stale() {
            return Ok(());
        }
        let stamp = build_stamp(d);
        let parent = self.root.parent().ok_or_else(|| t!("bad runner folder").to_string())?;
        let name = self.root.file_name().ok_or_else(|| t!("bad runner folder").to_string())?.to_string_lossy().to_string();
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        remove_leftovers(&name);
        let staging = parent.join(format!(".{name}.new.{}", std::process::id()));
        ctx.step(t!("Making a runner from the build in {folder}", folder = d.display()));
        let result: Result<(UpdateLock, bool), String> = (|| {
            let mut cmd = Command::new("bash");
            util::restore_env(&mut cmd);
            cmd.arg(d.join("scripts/make-runner.sh")).arg(parent).arg(staging.file_name().unwrap());
            ctx.run_ok(&mut cmd, "make-runner.sh")?;
            std::fs::write(staging.join(".staged"), format!("{stamp}\n")).map_err(|e| e.to_string())?;
            let lock = swap_lock(ctx, self, background);
            if !self.dev_stale() {
                // another copy of Pogue (a game's launcher, say) made it while this one did
                return Ok((lock, false));
            }
            replace_dir(ctx, &staging, &self.root, &parent.join(format!(".{name}.old")))?;
            Ok((lock, true))
        })();
        let _ = std::fs::remove_dir_all(&staging);
        let (_lock, swapped) = result?;
        if swapped {
            update_prefixes(ctx, self);
        }
        Ok(())
    }

    /// For a game started outside a job (`--run`): stage a checkout's runner first, printing what happens.
    pub fn stage_dev_quietly(&self) -> Result<(), String> {
        if !self.dev_stale() {
            return Ok(());
        }
        let mut jobs = crate::jobs::Jobs::new(std::sync::Arc::new(|| {}));
        let rt = self.clone();
        jobs.queue(t!("Making a runner from your wine-pogue build"), move |ctx| rt.stage_dev(ctx).map(|_| "done".into()));
        loop {
            let (_, fin) = jobs.poll();
            if let Some((_, r)) = fin.into_iter().next() {
                return r.map(|_| ());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

/// The user's own wine-pogue folder: WINE_UWP_DIR, or `custom_runtime` in settings.json.
pub fn custom_dir(settings: &Settings) -> Option<PathBuf> {
    std::env::var_os("WINE_UWP_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| settings.custom_runtime.clone())
}

/// A wine-pogue git checkout: scripts and a place for a build.
pub fn is_checkout(dir: &Path) -> bool {
    dir.join("scripts/uwptool.py").is_file() && dir.join("scripts/make-runner.sh").is_file()
}

/// Is this folder something Pogue can use as wine-pogue?
pub fn usable_folder(dir: &Path) -> Result<(), String> {
    if dir.join("bin/wine").is_file() && dir.join("share/wine/uwp/uwptool.py").is_file() {
        return Ok(());
    }
    if is_checkout(dir) {
        if !dir.join("build/wine-root/usr/local/bin/wine").is_file() {
            return Err(t!("{folder} has no build yet (build/wine-root): run scripts/build-wine.sh and scripts/build-dxvk.sh", folder = dir.display()));
        }
        return Ok(());
    }
    Err(t!("{folder} is neither a wine-pogue runner (bin/wine, share/wine/uwp) nor a wine-pogue checkout (scripts/make-runner.sh)", folder = dir.display()))
}

/// When the checkout's build last changed: the newest change time (ctime, which copying a file can't keep old, unlike
/// its mtime) of anything the runner is made from: Wine's programs, every module of lib/wine (a module rebuilt and
/// copied in on its own counts too), share/wine's own files, DXVK and make-runner.sh.
fn build_stamp(dir: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let w = dir.join("build/wine-root/usr/local");
    let mut newest = 0i64;
    let mut note = |p: &Path| {
        if let Ok(m) = std::fs::symlink_metadata(p) {
            newest = newest.max(m.ctime()).max(m.mtime());
        }
    };
    let mut scan = |d: &Path, depth: u32| {
        // files of a folder, and of its subfolders down to `depth`
        let mut stack = vec![(d.to_path_buf(), 0u32)];
        while let Some((d, level)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                match e.file_type() {
                    Ok(t) if t.is_dir() => {
                        if level < depth {
                            stack.push((p, level + 1));
                        }
                    }
                    _ => note(&p),
                }
            }
        }
    };
    scan(&w.join("bin"), 0);
    scan(&w.join("lib/wine"), 1);
    scan(&w.join("share/wine"), 0);
    scan(&dir.join("build/dxvk"), 1);
    note(&dir.join("scripts/make-runner.sh"));
    newest.max(0) as u64
}

/// The runner types installed now.
pub fn installed_kinds() -> Vec<RunnerKind> {
    RunnerKind::ALL.into_iter().filter(|k| k.installed()).collect()
}

/// Is `rel`'s runner to be downloaded: no gecko runner is installed (a new user, or one an older Pogue gave another
/// type), or an older one is.
pub fn outdated(rel: &github::Release) -> bool {
    Installed::now().outdated(rel)
}

/// Download, check and unpack `rel`'s runner into its folder, replacing the one there (and the types older Pogues
/// installed). Waits for running games first when there is one to replace.
pub fn install(ctx: &Ctx, rel: &github::Release) -> Result<String, String> {
    install_inner(ctx, rel, false)
}

/// The same, while Pogue stays usable (a job of its own thread, not the queue): games start on the runner there now
/// while the new one downloads, and it is put in place once no game is running and no queued job (an install, say) is.
pub fn install_in_background(ctx: &Ctx, rel: &github::Release) -> Result<String, String> {
    install_inner(ctx, rel, true)
}

fn install_inner(ctx: &Ctx, rel: &github::Release, background: bool) -> Result<String, String> {
    let kind = RunnerKind::Gecko;
    let tag = &rel.tag_name;
    let rt = Runtime::runner(kind);
    if rt.installed() && rt.installed_tag().as_deref() == Some(tag.as_str()) {
        ctx.ui(crate::jobs::UiEvent::RuntimeReady);
        return Ok(t!("{runner} {tag} is installed", runner = "wine-pogue", tag));
    }
    remove_leftovers(kind.key()); // (an older Pogue's)
    remove_leftovers("wine-pogue");
    let replacing = !installed_kinds().is_empty();
    let name = asset_in(rel).ok_or_else(|| t!("wine-{tag} has nothing Pogue can download", tag))?;
    let asset = rel.asset(name).ok_or_else(|| t!("wine-{tag} has nothing Pogue can download", tag))?;
    let sum = rel.asset(&format!("{name}.sha256")).ok_or_else(|| t!("wine-{tag} has no checksum for {file}", tag, file = "wine-pogue"))?;
    let expected = github::parse_sha256(&github::fetch_text(&sum.browser_download_url)?).ok_or_else(|| t!("the runner's checksum file is unreadable").to_string())?;
    let cache = paths::gui_cache();
    // named for this process: another copy of Pogue (a launcher's game start) may be downloading it too
    let download_dir = cache.join(format!("runner-download.{}", std::process::id()));
    let archive = download_dir.join("wine-pogue.tar.xz"); // the Updating popup's output shows it
    ctx.step(t!("Downloading {name}", name = format!("wine-{tag}")));
    github::download(&asset.browser_download_url, &archive, |p, _| ctx.progress(p))?;
    ctx.progress(None);
    ctx.step(t!("Checking the download"));
    let got = github::sha256_file(&archive)?;
    if got != expected {
        let _ = std::fs::remove_dir_all(&download_dir);
        return Err(t!("the download of {file} is damaged (its SHA-256 doesn't match the release's): try again", file = "wine-pogue"));
    }
    let parent = paths::runners();
    std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    let staging = parent.join(format!(".wine-pogue.new.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    ctx.step(t!("Unpacking"));
    let result = (|| {
        let mut tar = Command::new("tar");
        tar.arg("-C").arg(&staging).arg("--no-same-owner").arg("-xJf").arg(&archive);
        ctx.run_ok(&mut tar, "tar")?;
        // one folder: wine-12.0-rc1-pogue13-gecko
        let tops: Vec<PathBuf> = std::fs::read_dir(&staging).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
        let [top] = tops.as_slice() else { return Err(t!("{file} doesn't hold one folder", file = format!("wine-{tag}"))) };
        if !top.join("bin/wine").is_file() || !top.join("share/wine/uwp/uwptool.py").is_file() {
            return Err(t!("{file} isn't a wine-pogue runner (no bin/wine or share/wine/uwp/uwptool.py)", file = format!("wine-{tag}")));
        }
        std::fs::write(top.join("INSTALLED_TAG"), format!("{tag}\n")).map_err(|e| e.to_string())?;
        let lock = swap_lock(ctx, &rt, background);
        if rt.installed() && rt.installed_tag().as_deref() == Some(tag.as_str()) {
            // another copy of Pogue (a game's launcher, say) installed it while this one downloaded
            return Ok((lock, false));
        }
        replace_dir(ctx, top, &rt.root, &parent.join(format!(".{}.old", kind.key())))?;
        // the types an older Pogue installed: no game is running, and every one starts on this runner now
        remove_superseded_in(&parent);
        Ok((lock, true))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    let _ = std::fs::remove_dir_all(&download_dir);
    let (_lock, swapped) = result?;
    if replacing && swapped {
        update_prefixes(ctx, &rt);
    }
    ctx.ui(crate::jobs::UiEvent::RuntimeReady);
    Ok(t!("{runner} {tag} is installed", runner = "wine-pogue", tag))
}

/// Put the runner made in `new` in place of the one in `root` (moved aside to `old` first, then removed).
fn replace_dir(ctx: &Ctx, new: &Path, root: &Path, old: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(old);
    if root.exists() {
        std::fs::rename(root, old).map_err(|e| t!("couldn't move the old runner aside: {e}", e))?;
    }
    if let Err(e) = std::fs::rename(new, root) {
        let _ = std::fs::rename(old, root);
        return Err(t!("couldn't put the new runner in place: {e}", e));
    }
    ctx.step(t!("Removing the old wine-pogue"));
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

/// Downloads and runners made or unpacked by a copy of Pogue that stopped (or restarted into a new version) part way.
/// `name`: what they were named after (wine-pogue, dev; a runner's folder in an older Pogue).
fn remove_leftovers(name: &str) {
    let dead = |name: &str, prefix: &str| {
        name.strip_prefix(prefix).and_then(|pid| pid.parse::<i32>().ok())
            .is_some_and(|pid| pid > 0 && unsafe { libc::kill(pid, 0) } != 0)
    };
    for (dir, prefix) in [(paths::gui_cache(), "runner-download.".to_string()), (paths::runners(), format!(".{name}.new."))] {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if dead(&e.file_name().to_string_lossy(), &prefix) {
                let p = e.path();
                let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
            }
        }
    }
}

/// After a runner is replaced, if Settings asks for it: bring the prefixes of the games that run on it up to date with
/// the new Wine now (else Wine does it as each game next starts), with the fixes Pogue makes before a start.
pub fn update_prefixes(ctx: &Ctx, target: &Runtime) {
    let settings = crate::settings::Settings::load();
    if !settings.update_prefixes_now {
        return;
    }
    let Ok(apps) = crate::apps::load(target) else { return };
    let mut todo: Vec<(PathBuf, Runtime)> = Vec::new();
    for app in apps.iter().filter(|a| a.is_uwp() && !a.broken()) {
        let rt = crate::play::runner_for(&settings, app);
        if rt.root == target.root && app.prefix.join("system.reg").is_file() && !todo.iter().any(|(p, _)| *p == app.prefix) {
            todo.push((app.prefix.clone(), rt));
        }
    }
    let n = todo.len();
    for (i, (prefix, rt)) in todo.into_iter().enumerate() {
        ctx.step(if n > 1 {
            t!("Updating the games' Wine prefixes for the new Wine ({i} of {n})", i = i + 1, n)
        } else {
            t!("Updating the games' Wine prefix for the new Wine").to_string()
        });
        ctx.progress(Some(i as f32 / n as f32));
        ctx.line(format!("Updating {}", prefix.display()));
        let overrides = if rt.has_gecko() { "winemenubuilder.exe=d;mscoree=d" } else { "winemenubuilder.exe=d;mscoree=d;mshtml=d" };
        let _ = rt.wine_cmd("wineboot", &prefix).arg("-u").env("WINEDLLOVERRIDES", overrides)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = rt.wine_cmd("wineserver", &prefix).arg("-w").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        crate::uwp::complete_prefix(&rt, &prefix);
    }
    ctx.progress(None);
}

/// The folders of the types Pogue 0.8 and older installed that no game uses any more: all of them once the gecko runner
/// is here and no older than they are.
fn superseded(runners: &Path) -> Vec<PathBuf> {
    if !Installed::read(runners).moved() {
        return Vec::new();
    }
    [RunnerKind::Normal, RunnerKind::Only64].into_iter().map(|k| runners.join(k.key())).filter(|d| d.is_dir()).collect()
}

/// Remove them, except one something is still running from (a program opened outside the library, say): the next start of
/// Pogue does then. The caller holds the update lock.
fn remove_superseded_in(runners: &Path) {
    let old = superseded(runners);
    if old.is_empty() {
        return;
    }
    let running = crate::procs::scan();
    for d in old {
        let real = std::fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
        if !running.iter().any(|p| p.exe.as_ref().is_some_and(|e| e.starts_with(&real))) {
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}

/// Is there an old runner to remove as Pogue starts (one left by an update, or by the offline installer)? Not while a
/// game runs, nor with a folder of the user's own (which may be one of them).
pub fn has_superseded(settings: &Settings) -> bool {
    custom_dir(settings).is_none() && !superseded(&paths::runners()).is_empty() && crate::play::all_alive().is_empty()
}

pub fn remove_superseded(ctx: &Ctx) -> Result<String, String> {
    ctx.step(t!("Removing the old wine-pogue"));
    let _lock = swap_lock(ctx, &Runtime::runner(RunnerKind::Gecko), true);
    remove_superseded_in(&paths::runners());
    let tag = Runtime::runner(RunnerKind::Gecko).installed_tag().unwrap_or_default();
    Ok(t!("wine-{tag} is installed: games start on it from now on", tag))
}

/// The wine-pogue release and scripts Pogue kept before the runners (paths::managed_runtime()): removed once a runner
/// is installed. The prefix and every app's records are in wine-pogue's data folder, so nothing needs setting up again.
pub fn remove_old_managed(ctx: &Ctx) -> Result<String, String> {
    let old = paths::managed_runtime();
    if !old.exists() || installed_kinds().is_empty() {
        return Ok(t!("Nothing to remove").into());
    }
    ctx.step(t!("Removing the old wine-uwp copy in {folder}", folder = old.display()));
    crate::play::wait_until_idle(ctx);
    std::fs::remove_dir_all(&old).map_err(|e| t!("couldn't delete {folder}: {e}", folder = old.display(), e))?;
    Ok(t!("Removed the old wine-uwp copy: games run on the runner now").into())
}

fn lock_path() -> PathBuf {
    paths::gui_data().join("updating-wine-pogue.lock")
}

/// The pid of a copy of Pogue updating wine-pogue now, if one is.
pub fn update_in_progress() -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(lock_path()).ok()?.trim().parse().ok()?;
    (pid > 0 && pid != std::process::id() as i32 && unsafe { libc::kill(pid, 0) } == 0).then_some(pid)
}

/// Wait until `rt` can be replaced, and hold the update lock for it: no game is running (a game being started waits in
/// play::begin while the lock is held, its running marker written, so one or the other goes first) and, in the
/// background, no queued job is running either (which waits while SWAPPING is set).
fn swap_lock(ctx: &Ctx, rt: &Runtime, background: bool) -> UpdateLock {
    use std::sync::atomic::Ordering;
    let mut said = false;
    // games may run on another type than the gecko runner `rt` that is first installed now (from Pogue 0.8 or older)
    let used = || rt.root.exists() || (rt.managed() && !installed_kinds().is_empty());
    loop {
        if used() {
            crate::play::wait_until_idle(ctx);
        }
        let lock = UpdateLock::take(ctx);
        if background {
            crate::jobs::SWAPPING.store(true, Ordering::SeqCst);
        }
        let games = used() && !crate::play::others_running().is_empty();
        let queue = background && crate::jobs::QUEUE_BUSY.load(Ordering::SeqCst);
        if !games && !queue {
            return lock;
        }
        drop(lock);
        if queue && !said {
            ctx.step(t!("Waiting for Pogue's other jobs to finish"));
            said = true;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// Held while a runner is replaced: games started from launchers (`--run`) and the library wait for it, and so does
/// a second Pogue's update.
struct UpdateLock;

impl UpdateLock {
    fn take(ctx: &Ctx) -> UpdateLock {
        let mut said = false;
        while update_in_progress().is_some() {
            if !said {
                ctx.step(t!("Waiting for another copy of Pogue to finish updating wine-pogue"));
                said = true;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        let _ = util::write_atomic(&lock_path(), format!("{}\n", std::process::id()).as_bytes());
        UpdateLock
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        crate::jobs::SWAPPING.store(false, std::sync::atomic::Ordering::SeqCst);
        let _ = std::fs::remove_file(lock_path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_dlls_of_an_unstaged_checkout() {
        let dir = std::env::temp_dir().join(format!("rt-checkout-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("build/wine-root/usr/local/lib/wine/x86_64-windows")).unwrap();
        std::fs::write(dir.join("build/wine-root/usr/local/lib/wine/x86_64-windows/mrt100.dll"), b"").unwrap();
        let rt = Runtime { root: dir.join("not-staged"), kind: None, dev: Some(dir.clone()), dir: dir.clone() };
        assert!(rt.has_builtin("mrt100.dll") && !rt.has_builtin("nope.dll"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn release(tag: &str, assets: &[&str]) -> github::Release {
        github::Release { tag_name: tag.into(), body: None, draft: false,
                          assets: assets.iter().map(|a| github::Asset { name: a.to_string(), browser_download_url: String::new() }).collect() }
    }
    /// A release as wine-pogue publishes them, with all three runners.
    fn full(tag: &str) -> github::Release {
        release(tag, &["wine-pogue-runner-64only-x86_64.tar.xz", "wine-pogue-runner-x86_64.tar.xz", "wine-pogue-runner-gecko-x86_64.tar.xz"])
    }
    fn installed(l: &[(RunnerKind, &str)]) -> Installed {
        Installed(l.iter().map(|(k, t)| (*k, (!t.is_empty()).then(|| t.to_string()))).collect())
    }
    /// A runners folder with these installed.
    fn folder(name: &str, l: &[(RunnerKind, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runners-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (k, tag) in l {
            let r = dir.join(k.key());
            std::fs::create_dir_all(r.join("bin")).unwrap();
            std::fs::create_dir_all(r.join("share/wine/uwp")).unwrap();
            std::fs::write(r.join("bin/wine"), b"").unwrap();
            std::fs::write(r.join("share/wine/uwp/uwptool.py"), b"").unwrap();
            std::fs::write(r.join("INSTALLED_TAG"), format!("{tag}\n")).unwrap();
        }
        dir
    }
    use RunnerKind::{Gecko, Normal, Only64};

    #[test]
    fn only_the_gecko_asset_is_picked() {
        assert_eq!(asset_in(&full("12.0-rc3-pogue19")), Some("wine-pogue-runner-gecko-x86_64.tar.xz"));
        assert_eq!(asset_in(&release("11.23-uwp12", &["wine-uwp-runner-x86_64.tar.xz", "wine-uwp-runner-gecko-x86_64.tar.xz"])),
                   Some("wine-uwp-runner-gecko-x86_64.tar.xz"));
        // a release without it: nothing, never another type
        assert_eq!(asset_in(&release("12.0-pogue99", &["wine-pogue-runner-x86_64.tar.xz", "wine-pogue-runner-64only-x86_64.tar.xz"])), None);
        for k in RunnerKind::ALL {
            assert_eq!(RunnerKind::from_key(k.key()), Some(k));
        }
        assert_eq!(RunnerKind::from_key("nope"), None);
    }

    #[test]
    fn a_new_player_gets_gecko() {
        let none = installed(&[]);
        assert_eq!(none.pick(None), Gecko);
        assert_eq!(none.pick(Some(Only64)), Gecko);
        assert!(none.outdated(&full("12.0-rc3-pogue19")));
        assert!(!none.outdated(&release("11.23-uwp11", &["wine-uwp-x86_64.tar.xz"])));
    }

    #[test]
    fn gecko_is_kept_up_to_date() {
        let i = installed(&[(Gecko, "12.0-rc3-pogue19")]);
        assert!(!i.outdated(&full("12.0-rc3-pogue19")) && !i.outdated(&full("12.0-rc2-pogue18")));
        assert!(i.outdated(&full("12.0-pogue20")));
        assert!(!i.outdated(&release("12.0-pogue20", &["wine-pogue-runner-x86_64.tar.xz"])));
        assert!(installed(&[(Gecko, "")]).outdated(&full("12.0-rc3-pogue19")));
    }

    /// A player with one of the old types: it keeps working until the update, which comes even without a new release;
    /// after it every game is on the gecko runner, one set to an old type too, and the old one is removed.
    #[test]
    fn a_player_moves_from_each_old_type() {
        for old in [Normal, Only64] {
            let before = [(old, "12.0-rc3-pogue19")];
            let dir = folder(old.key(), &before);
            let i = Installed::read(&dir);
            for want in [None, Some(Gecko), Some(Normal), Some(Only64)] {
                assert_eq!(i.pick(want), old, "{old:?}, set to {want:?}");
            }
            assert!(i.outdated(&full("12.0-rc3-pogue19")) && i.outdated(&full("12.0-pogue20")));
            // no gecko runner to move to: it stays on what it has
            assert!(!i.outdated(&release("12.0-pogue20", &["wine-pogue-runner-x86_64.tar.xz", "wine-pogue-runner-64only-x86_64.tar.xz"])));
            // on a pre-release newer than the latest release: it isn't taken back
            assert!(!i.outdated(&full("12.0-rc2-pogue18")));
            remove_superseded_in(&dir);
            assert!(dir.join(old.key()).is_dir());
            std::fs::remove_dir_all(&dir).unwrap();

            let dir = folder(old.key(), &[before[0], (Gecko, "12.0-rc3-pogue19")]);
            let i = Installed::read(&dir);
            for want in [None, Some(Gecko), Some(Normal), Some(Only64)] {
                assert_eq!(i.pick(want), Gecko, "{old:?} and gecko, set to {want:?}");
            }
            assert!(!i.outdated(&full("12.0-rc3-pogue19")));
            remove_superseded_in(&dir);
            assert!(!dir.join(old.key()).exists() && dir.join("gecko/bin/wine").is_file());
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_game_keeps_its_old_type_until_the_update() {
        let i = installed(&[(Normal, "12.0-rc2-pogue18"), (Only64, "12.0-rc2-pogue18")]);
        assert_eq!((i.pick(None), i.pick(Some(Only64)), i.pick(Some(Normal))), (Normal, Only64, Normal));
        // an old gecko runner beside a newer one of another type: games don't go back to an older Wine
        let dir = folder("older", &[(Normal, "12.0-rc3-pogue19"), (Gecko, "12.0-rc1-pogue14")]);
        let i = Installed::read(&dir);
        assert_eq!((i.pick(None), i.pick(Some(Gecko))), (Normal, Gecko));
        assert!(i.outdated(&full("12.0-rc3-pogue19")));
        remove_superseded_in(&dir);
        assert!(dir.join("normal/bin/wine").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
