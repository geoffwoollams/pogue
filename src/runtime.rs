//! wine-pogue's Wine: the runners Pogue downloads, or a folder of the user's own.
//!
//! wine-pogue has one runner for each kind of computer (x86-64, ARM64; Pogue only takes its own kind's, arch.rs): 64-bit and 32-bit games, and web pages in them (WebView, WebView2,
//! Internet Explorer's control) with Electron. It is a folder with bin/wine, lib/wine, share/wine and share/wine/uwp
//! (uwptool.py, the apps' defaults and the `runner` marker), kept in ~/.local/share/pogue/runners/wine-pogue with its
//! release tag in INSTALLED_TAG.
//!
//! wine-pogue's releases had three before (12.0-rc3-pogue19 and older): one with Wine Gecko for web pages (Pogue kept it
//! in runners/gecko), one without (runners/normal) and one without a 32-bit side either (runners/64only), and in Pogue
//! 0.8 and older a game could choose one (UWP_RUNNER in its settings file). An installation that has one of them still
//! plays on it until the usual update has brought the runner of today; from then on every game runs on that one, whatever
//! it was set to (it has all the others have), and the old ones are removed. The games, their settings and their prefixes
//! are elsewhere and stay as they are; a game's old choice stays in its settings file, unused.
//!
//! A folder of the user's own (WINE_UWP_DIR, or `custom_runtime` in settings.json) is either a runner folder (bin/wine and share/wine/uwp), used
//! as it is, or a wine-pogue checkout with its own build (build/wine-root and scripts/): its build is staged as a runner in
//! runners/dev by the checkout's own scripts/make-runner.sh (again whenever the build is newer), and its scripts/uwptool.py
//! and apps/ are used straight from the checkout.
use crate::arch::Arch;
use crate::downloads::newer::Update;
use crate::downloads::Inside;
use crate::jobs::Ctx;
use crate::net::signed::{self, Named};
use crate::netlimit::Net;
use crate::settings::Settings;
use crate::{github, paths, util};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const REPO: &str = "geoffwoollams/wine-pogue";

/// The release asset Pogue installs: the runner for the kind of computer it was built for.
pub const ASSET: &str = asset_for(Arch::HERE);
const fn asset_for(arch: Arch) -> &'static str {
    match arch {
        Arch::X86_64 => "wine-pogue-x86_64.tar.xz",
        Arch::Aarch64 => "wine-pogue-aarch64.tar.xz",
    }
}
/// The complete runner's names in older releases, which go before today's: up to 12.0-rc3-pogue19 releases had three runners (the plain one
/// without web pages), the first of them (11.23-uwp12) under wine-uwp's name, and in 12.0-rc1-pogue13 and pogue14 something
/// else is called as the runner is now. There were none for ARM64 until 12.0-rc3-pogue20.
const fn old_assets(arch: Arch) -> &'static [&'static str] {
    match arch {
        Arch::X86_64 => &["wine-pogue-runner-gecko-x86_64.tar.xz", "wine-uwp-runner-gecko-x86_64.tar.xz", "wine-pogue-runner-x86_64.tar.xz"],
        Arch::Aarch64 => &["wine-pogue-runner-aarch64.tar.xz"],
    }
}

/// The name `rel` has the complete runner for these computers under, if it has it.
fn asset_in(rel: &github::Release, arch: Arch) -> Option<&'static str> {
    old_assets(arch).iter().copied().chain([asset_for(arch)]).find(|a| rel.asset(a).is_some())
}

/// How big the download of a release's runner is.
pub fn asset_size(rel: &github::Release) -> u64 {
    asset_in(rel, Arch::HERE).and_then(|a| rel.asset(a)).map_or(0, |a| a.size)
}

/// The runner types that may be installed. Pogue installs only Main; the others are from before wine-pogue had one runner.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum RunnerKind {
    /// wine-pogue: 64-bit and 32-bit apps, and web pages in them.
    Main,
    /// The old wine-pogue-runner-gecko: 64-bit and 32-bit apps, with Wine Gecko for web pages.
    Gecko,
    /// The old wine-pogue-runner: without web pages.
    Normal,
    /// The old wine-pogue-runner-64only: 64-bit apps only, without web pages.
    Only64,
}

impl RunnerKind {
    pub const ALL: [RunnerKind; 4] = [RunnerKind::Main, RunnerKind::Gecko, RunnerKind::Normal, RunnerKind::Only64];

    /// Its folder under runners/, and its name in a game's settings file (UWP_RUNNER=...).
    pub fn key(self) -> &'static str {
        match self {
            RunnerKind::Main => "wine-pogue",
            RunnerKind::Gecko => "gecko",
            RunnerKind::Normal => "normal",
            RunnerKind::Only64 => "64only",
        }
    }
    pub fn from_key(s: &str) -> Option<RunnerKind> {
        RunnerKind::ALL.into_iter().find(|k| k.key() == s.trim())
    }
    /// It runs every game: 32-bit ones and web pages too.
    pub fn complete(self) -> bool {
        matches!(self, RunnerKind::Main | RunnerKind::Gecko)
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
    /// `kind` is here, and no older than any of `others`.
    fn current(&self, kind: RunnerKind, others: &[RunnerKind]) -> bool {
        self.0.iter().find(|(k, _)| *k == kind).is_some_and(|(_, tag)| !tag.as_deref().is_some_and(|t| self.any_newer(others, t)))
    }
    /// One of `kinds` is here, of a newer release than `tag`.
    fn any_newer(&self, kinds: &[RunnerKind], tag: &str) -> bool {
        self.0.iter().any(|(k, t)| kinds.contains(k) && t.as_deref().is_some_and(|t| github::runtime_newer(t, tag)))
    }
    /// The runner is here and no older than the old types: every game runs on it, and the others aren't needed.
    fn moved(&self) -> bool {
        self.current(RunnerKind::Main, &OLD_KINDS)
    }
    /// The same for the gecko one, in an installation from before there was one runner: it has all the other two have.
    fn on_gecko(&self) -> bool {
        self.current(RunnerKind::Gecko, &[RunnerKind::Normal, RunnerKind::Only64])
    }
    /// The runner for a game set to `want` (from Pogue 0.8 or older): the one there is today, except in an installation
    /// that hasn't moved to it yet: the gecko one, or without it the one the game was set to, else any (the 64-bit-only
    /// one last).
    fn pick(&self, want: Option<RunnerKind>) -> RunnerKind {
        if self.moved() {
            return RunnerKind::Main;
        }
        if self.on_gecko() {
            return RunnerKind::Gecko;
        }
        want.into_iter().chain([RunnerKind::Normal, RunnerKind::Gecko, RunnerKind::Only64]).find(|k| self.has(*k)).unwrap_or(RunnerKind::Main)
    }
    /// `rel`'s runner for these computers is to be installed: none is here, or an older one. Not when `rel` has none, nor when an
    /// installation yet to move plays on a newer one, or on this release's complete one (it moves with the next release
    /// then).
    fn outdated(&self, rel: &github::Release, arch: Arch) -> bool {
        let tag_of = |kind| self.0.iter().find(|(k, _)| *k == kind).map(|(_, t)| t.as_deref());
        let older = |tag: Option<&str>| tag.is_none_or(|t| github::runtime_newer(&rel.tag_name, t));
        asset_in(rel, arch).is_some() && match tag_of(RunnerKind::Main) {
            Some(tag) => older(tag),
            None => !self.any_newer(&OLD_KINDS, &rel.tag_name) && tag_of(RunnerKind::Gecko).is_none_or(older),
        }
    }
    /// The types no game uses any more: all the old ones once the runner of today is here, and the lesser two once the
    /// gecko one is.
    fn superseded(&self) -> &'static [RunnerKind] {
        if self.moved() { &OLD_KINDS } else if self.on_gecko() { &OLD_KINDS[1..] } else { &[] }
    }
}

/// The types from before wine-pogue had one runner, the complete one first.
const OLD_KINDS: [RunnerKind; 3] = [RunnerKind::Gecko, RunnerKind::Normal, RunnerKind::Only64];

/// A Wine (its bin/, lib/ and share/ in `tree`) shows web pages in programs: it has Electron, or an older one Wine Gecko.
/// The runner's marker says so too, for one that fetches Electron when it is first needed.
pub fn has_web_in(tree: &Path) -> bool {
    let share = tree.join("share/wine");
    share.join("electron").is_dir() || share.join("gecko").is_dir()
        || std::fs::read_to_string(share.join("uwp/runner")).is_ok_and(|s| s.lines().any(|l| l.starts_with("web ")))
}

/// Whether the wine-pogue there keeps a game to this level of the network by itself (WINE_UWP_NET).
fn knows_net_in(tree: &Path, net: Net) -> bool {
    std::fs::read_to_string(tree.join("share/wine/uwp/runner")).is_ok_and(|s| s.lines().any(|l| l.trim().strip_prefix("net ") == Some(net.key())))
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
    /// (it is used for every game), else the runner once it is here. With none installed, the runner (not installed: Pogue
    /// downloads it).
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

    /// A Wine and the helper are both there. A runner for the other kind of computer (a home folder copied from one)
    /// counts as none: Pogue puts the right one in its place. (A checkout's runner may still need staging: see `dev_stale`.)
    pub fn installed(&self) -> bool {
        if let Some(d) = &self.dev {
            return d.join("build/wine-root/usr/local/bin/wine").is_file() && self.tool().is_file();
        }
        self.wine().is_file() && self.tool().is_file() && (!self.managed() || Arch::HERE.runs_wine(&self.root))
    }

    /// Where this Wine's lib/ and share/ are: the runner, or a checkout's own build until a runner is staged from it.
    fn wine_tree(&self) -> PathBuf {
        match &self.dev {
            Some(d) if !self.wine().is_file() => d.join("build/wine-root/usr/local"),
            _ => self.root.clone(),
        }
    }
    /// A file of this Wine's lib/wine (i386-windows/user32.dll, …).
    pub fn lib_wine(&self, rel: &str) -> PathBuf {
        self.wine_tree().join("lib/wine").join(rel)
    }
    /// A DOSBox for Wine to run DOS programs in, if one is installed: wine-pogue's own DOSBox-X (win16rt puts it in
    /// wine-pogue's data folder, at first setup or when a DOS game first starts), else the system's (winevdm looks for
    /// these, in this order).
    pub fn dosbox() -> Option<PathBuf> {
        let own = crate::paths::uwp_data().join("dosbox-x/bin/dosbox-x");
        // (not one for the other kind of computer, in a home folder copied from it)
        if own.is_file() && Arch::of_program(&own).is_none_or(|a| a == Arch::HERE) {
            return Some(own);
        }
        ["dosbox-x", "dosbox-staging", "dosbox"].into_iter().find_map(crate::util::which)
    }
    /// wine-pogue has a DOSBox-X of its own to download for this computer, as far as is known here (its downloads.txt, as
    /// it last fetched it: the one for ARM64 came later than the one for x86-64).
    pub fn has_dosbox_download() -> bool {
        lists_dosbox(&std::fs::read_to_string(crate::paths::cache_home().join("wine-pogue/downloads.txt")).unwrap_or_default(), Arch::HERE)
    }
    /// Web pages in programs work with this Wine.
    pub fn knows_net(&self, net: Net) -> bool {
        knows_net_in(&self.wine_tree(), net)
    }
    /// Whether a controller can be kept to one start of a game.
    pub fn knows_controllers(&self) -> bool {
        std::fs::read_to_string(self.wine_tree().join("share/wine/uwp/runner")).is_ok_and(|s| s.lines().any(|l| l.trim() == "controllers"))
    }
    /// The same for a DOS game, whose DOSBox-X is a program of its own.
    pub fn dosbox_knows_controllers(&self) -> bool {
        self.knows_controllers()
            && Self::dosbox().and_then(|d| std::fs::read_to_string(d.parent()?.parent()?.join("FEATURES")).ok()).is_some_and(|s| s.split_whitespace().any(|w| w == "controllers"))
    }
    pub fn has_web(&self) -> bool {
        has_web_in(&self.wine_tree())
    }
    /// WINEDLLOVERRIDES for setting a prefix up and for programs with no .NET: no menu entries for what installers add, no
    /// Mono, and no HTML engine when this Wine has nothing to show a web page with (it would ask to download Gecko).
    pub fn setup_overrides(&self) -> &'static str {
        if self.has_web() { "winemenubuilder.exe=d;mscoree=d" } else { "winemenubuilder.exe=d;mscoree=d;mshtml=d" }
    }
    /// This Wine runs 32-bit programs.
    pub fn has_32bit(&self) -> bool {
        self.wine_tree().join("lib/wine/i386-windows/ntdll.dll").is_file()
    }
    /// This Wine build has a DLL of its own (mrt100.dll since wine-uwp 11.23-uwp12), so it isn't needed from Windows.
    pub fn has_builtin(&self, dll: &str) -> bool {
        let lib = self.wine_tree().join("lib/wine");
        lib.join(Arch::HERE.windows_dir()).join(dll).is_file() || lib.join("i386-windows").join(dll).is_file()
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
        c.arg("-I");
        let tool = crate::arcade::files::tool(&self.tool(), &mut c)
            .or_else(|| self.managed().then(|| crate::arcade::files::keeping_tool(&self.tool(), &mut c)).flatten()).unwrap_or_else(|| self.tool());
        c.arg(tool);
        c
    }

    /// Wine starts its helper by itself too, for what a program lacks.
    pub fn tool_env(&self, c: &mut Command) {
        if let Some(t) = crate::arcade::files::tool(&self.tool(), c) {
            c.env("WINE_UWP_TOOL", t);
        }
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
        self.tool_env(c);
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
        #[cfg(feature = "dev")]
        let _one = util::alone("dev-runner");
        #[cfg(feature = "dev")]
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
            let lock = swap_lock(ctx, self, background)?;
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
    std::env::var_os("WINE_UWP_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| settings.custom_runtime.clone()).or_else(local_build)
}

/// The build on this computer that PogueDev follows.
fn local_build() -> Option<PathBuf> {
    #[cfg(feature = "dev")]
    return crate::dev::builds::wine();
    #[cfg(not(feature = "dev"))]
    None
}

/// A wine-pogue git checkout: scripts and a place for a build.
pub fn is_checkout(dir: &Path) -> bool {
    dir.join("scripts/uwptool.py").is_file() && dir.join("scripts/make-runner.sh").is_file()
}

/// Is this folder something Pogue can use as wine-pogue?
pub fn usable_folder(dir: &Path) -> Result<(), String> {
    if [dir.to_path_buf(), dir.join("build/wine-root/usr/local")].iter().any(|w| !Arch::HERE.runs_wine(w)) {
        return Err(t!("{folder} is a wine-pogue for another kind of processor: this computer needs the one for {arch}", folder = dir.display(), arch = Arch::HERE.label()));
    }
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
/// copied in on its own counts too), share/wine's own files, DXVK, the web engine's scripts and make-runner.sh.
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
    scan(&dir.join("webengine"), 0);
    note(&dir.join("scripts/make-runner.sh"));
    newest.max(0) as u64
}

/// The runner types installed now.
pub fn installed_kinds() -> Vec<RunnerKind> {
    RunnerKind::ALL.into_iter().filter(|k| k.installed()).collect()
}

/// Is `rel`'s runner to be downloaded: none is installed (a new user, or one who has a type of an older release), or an
/// older one is.
pub fn outdated(rel: &github::Release) -> bool {
    Installed::now().outdated(rel, Arch::HERE)
}

/// The newest release of wine-pogue that counts: with a signed list, the newest one that it names. One that isn't in it is as
/// one with nothing to download.
pub fn newest_release() -> Result<github::Release, String> {
    let r = github::newest_release(REPO)?;
    let none = github::Release { assets: Vec::new(), ..r.clone() };
    Ok(signed::release(REPO, "wine-pogue", r)?.unwrap_or(none))
}

/// What a release's archive has to be, and who says what is in it: the signed list where one counts (the release only says where
/// the file is then), else the release's own checksum file.
fn sums_of(rel: &github::Release, name: &str) -> Result<(String, Inside), String> {
    let tag = &rel.tag_name;
    match Named::of("wine-pogue", tag)? {
        // (without its word on what is in the file no delta makes that: all of it is downloaded)
        Named::Is { sha256, contents } => Ok((sha256, if contents.is_empty() { Inside::Unknown } else { Inside::Listed(contents) })),
        Named::No => Err(t!("wine-{tag} has no checksum for {file}", tag, file = "wine-pogue")),
        Named::NoList => {
            let sum = rel.asset(&format!("{name}.sha256")).ok_or_else(|| t!("wine-{tag} has no checksum for {file}", tag, file = "wine-pogue"))?;
            let expected = github::parse_sha256(&github::fetch_text(&sum.browser_download_url)?).ok_or_else(|| t!("the runner's checksum file is unreadable").to_string())?;
            Ok((expected, Inside::Release))
        }
    }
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

/// The same without the window (quiet.rs): the games' prefixes aren't touched.
pub fn install_quietly(ctx: &Ctx, rel: &github::Release) -> Result<String, String> {
    let r = put_release(ctx, rel, true);
    remove_leftovers_of("wine-pogue", std::process::id() as i32);
    r.map(|_| String::new())
}

fn install_inner(ctx: &Ctx, rel: &github::Release, background: bool) -> Result<String, String> {
    let replacing = !installed_kinds().is_empty();
    if put_release(ctx, rel, background)? && replacing {
        update_prefixes(ctx, &Runtime::runner(RunnerKind::Main));
    }
    ctx.ui(crate::jobs::UiEvent::RuntimeReady);
    Ok(t!("{runner} {tag} is installed", runner = "wine-pogue", tag = rel.tag_name))
}

/// Download and put in place. False: it was there already.
fn put_release(ctx: &Ctx, rel: &github::Release, background: bool) -> Result<bool, String> {
    let kind = RunnerKind::Main;
    let tag = &rel.tag_name;
    let rt = Runtime::runner(kind);
    // (also of one that was ended when it was in place, but not kept yet)
    crate::downloads::newer::remove_leftovers(&crate::given::dir());
    remove_leftovers("gecko"); // (an older Pogue's)
    remove_leftovers("wine-pogue");
    if rt.installed() && rt.installed_tag().as_deref() == Some(tag.as_str()) {
        return Ok(false);
    }
    let name = asset_in(rel, Arch::HERE).ok_or_else(|| t!("wine-{tag} has nothing Pogue can download", tag))?;
    let asset = rel.asset(name).ok_or_else(|| t!("wine-{tag} has nothing Pogue can download", tag))?;
    let (expected, inside) = sums_of(rel, name)?;
    let cache = paths::gui_cache();
    // named for this process: another copy of Pogue (a launcher's game start) may be downloading it too
    let download_dir = cache.join(format!("runner-download.{}", std::process::id()));
    let archive = download_dir.join("wine-pogue.tar.xz"); // the Updating popup's output shows it
    ctx.step(t!("Downloading {name}", name = format!("wine-{tag}")));
    let e = crate::downloads::Entry { name: "wine-pogue".into(), version: tag.clone(), sha256: expected.clone(), sources: vec![asset.browser_download_url.clone()], inside };
    let (stop, fetched) = (|| ctx.cancelled(), paths::fetched());
    let mut got = Update::look(&stop, "wine-pogue", &e, &fetched, asset.size, Vec::new())
        .fetch(&stop, &|l| ctx.line(l), false, &mut |n, of| ctx.progress(Some((n as f32 / of as f32).min(1.0))))?;
    ctx.progress(None);
    // the downloaded file stays where it is until the runner is in place: another Pogue that waits for it finds it there
    let mut downloaded = None;
    if !got.is_contents() {
        if let Err(e) = std::fs::create_dir_all(&download_dir).and_then(|()| take_along(&got.file, &archive)) {
            // (another Pogue has installed it and removed the file just now)
            if rt.installed() && rt.installed_tag().as_deref() == Some(tag.as_str()) {
                return Ok(false);
            }
            return Err(format!("{}: {e}", archive.display()));
        }
        downloaded = Some(std::mem::replace(&mut got.file, archive));
    }
    let r = put_archive(ctx, tag, &got.file, background);
    if r.is_ok() {
        if got.is_to_pack() {
            ctx.step(t!("Packing {name}", name = format!("wine-{tag}")));
        }
        got.keep("wine-pogue", &e);
    }
    if let Some(f) = downloaded {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_dir_all(&download_dir);
    r
}

/// A second name for a file, or a copy where the file system has no such thing.
fn take_along(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(to);
    std::fs::hard_link(from, to).or_else(|_| std::fs::copy(from, to).map(drop))
}

/// A release's archive as it is published.
pub struct Published {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// What wine-pogue publishes under this tag; None: nothing.
pub fn published(tag: &str) -> Result<Option<Published>, String> {
    // (with a signed list the file is what that says, or nothing)
    let signed = match Named::of("wine-pogue", tag)? {
        Named::Is { sha256, .. } => Some(sha256),
        Named::No => return Ok(None),
        Named::NoList => None,
    };
    let Some(rel) = github::release(REPO, tag)? else { return Ok(None) };
    let Some((name, asset)) = asset_in(&rel, Arch::HERE).and_then(|n| Some((n, rel.asset(n)?))) else { return Ok(None) };
    let sha256 = match signed {
        Some(s) => Some(s),
        None => {
            let Some(sum) = rel.asset(&format!("{name}.sha256")) else { return Ok(None) };
            github::parse_sha256(&github::fetch_text(&sum.browser_download_url)?)
        }
    };
    Ok(sha256.map(|sha256| Published { url: asset.browser_download_url.clone(), sha256, size: asset.size }))
}

/// The same with a runner's archive that is here and has been checked (an arcade's desk sent it).
pub fn install_archive(ctx: &Ctx, tag: &str, archive: &Path) -> Result<(), String> {
    remove_leftovers("wine-pogue");
    let replacing = !installed_kinds().is_empty();
    if put_archive(ctx, tag, archive, false)? && replacing {
        update_prefixes(ctx, &Runtime::runner(RunnerKind::Main));
    }
    Ok(())
}

/// Unpack a runner and put it in place of the one there. False: another Pogue did meanwhile.
fn put_archive(ctx: &Ctx, tag: &str, archive: &Path, background: bool) -> Result<bool, String> {
    let kind = RunnerKind::Main;
    let rt = Runtime::runner(kind);
    let parent = paths::runners();
    std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    let staging = parent.join(format!(".wine-pogue.new.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    ctx.step(t!("Unpacking"));
    let result = (|| {
        let mut tar = Command::new("tar");
        tar.arg("-C").arg(&staging).arg("--no-same-owner").arg("-xf").arg(archive);
        ctx.run_ok(&mut tar, "tar")?;
        // one folder: wine-12.0-rc3-pogue20
        let tops: Vec<PathBuf> = std::fs::read_dir(&staging).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
        let [top] = tops.as_slice() else { return Err(t!("{file} doesn't hold one folder", file = format!("wine-{tag}"))) };
        if !top.join("bin/wine").is_file() || !top.join("share/wine/uwp/uwptool.py").is_file() {
            return Err(t!("{file} isn't a wine-pogue runner (no bin/wine or share/wine/uwp/uwptool.py)", file = format!("wine-{tag}")));
        }
        std::fs::write(top.join("INSTALLED_TAG"), format!("{tag}\n")).map_err(|e| e.to_string())?;
        let lock = swap_lock(ctx, &rt, background)?;
        if rt.installed() && rt.installed_tag().as_deref() == Some(tag) {
            // another copy of Pogue (a game's launcher, say) installed it while this one downloaded
            return Ok((lock, false));
        }
        replace_dir(ctx, top, &rt.root, &parent.join(format!(".{}.old", kind.key())))?;
        // the types an older Pogue installed: no game is running, and every one starts on this runner now
        remove_superseded_in(&parent);
        Ok((lock, true))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    let (_lock, swapped) = result?;
    Ok(swapped)
}

/// Put the runner made in `new` in place of the one in `root`. `old`: where an older Pogue set that aside.
fn replace_dir(ctx: &Ctx, new: &Path, root: &Path, old: &Path) -> Result<(), String> {
    util::switch(&[(new, root)]).map_err(|e| t!("couldn't put the new runner in place: {e}", e))?;
    ctx.step(t!("Removing the old wine-pogue"));
    let _ = std::fs::remove_dir_all(new);
    let _ = std::fs::remove_dir_all(old);
    Ok(())
}

/// Downloads and runners made or unpacked by a copy of Pogue that stopped (or restarted into a new version) part way.
/// `name`: what they were named after (wine-pogue, dev; a runner's folder in an older Pogue).
fn remove_leftovers(name: &str) {
    remove_leftovers_of(name, 0);
}

/// The same, and this process's.
fn remove_leftovers_of(name: &str, own: i32) {
    let dead = |name: &str, prefix: &str| {
        name.strip_prefix(prefix).and_then(|pid| pid.parse::<i32>().ok()).is_some_and(|pid| pid > 0 && (pid == own || !util::is_alive(pid)))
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

/// The prefixes there are for games that run on this runner's Wine: the shared ones, and those of single games.
fn prefixes(settings: &Settings, target: &Runtime) -> Vec<PathBuf> {
    let own = crate::apps::load(target).unwrap_or_default().into_iter()
        .filter(|a| !a.broken() && crate::play::runner_for(settings, a).root == target.root).map(|a| a.prefix);
    let windows = crate::wingames::load_all().into_iter().filter(|g| g.runner.on_ours()).map(|g| g.prefix);
    // (Windows programs run on the runner that is picked for all)
    let windows: Vec<PathBuf> = if Runtime::current(settings).root == target.root {
        windows.chain([paths::default_prefix(), paths::retro_prefix(), paths::uwp_prefix()]).collect()
    } else {
        Vec::new()
    };
    let mut all: Vec<PathBuf> = Vec::new();
    for p in own.chain(windows).filter(|p| p.join("system.reg").is_file()) {
        if !all.contains(&p) {
            all.push(p);
        }
    }
    all
}

/// Whether Wine would bring this prefix up to date at the next start in it: it notes the time of the wine.inf it was made with.
pub fn is_behind(rt: &Runtime, prefix: &Path) -> bool {
    if prefix.join(HALF).exists() {
        return true;
    }
    let Some(inf) = made_with(rt) else { return true };
    // (Wine is told to leave some as they are)
    !std::fs::read_to_string(prefix.join(".update-timestamp")).is_ok_and(|t| t.trim() == "disable" || t.trim().parse() == Ok(inf))
}

/// What a prefix notes of the Wine it was made or updated with.
pub fn made_with(rt: &Runtime) -> Option<i64> {
    use std::os::unix::fs::MetadataExt;
    Some(std::fs::metadata(rt.root.join("share/wine/wine.inf")).ok()?.mtime())
}

/// The games' prefixes that are.
pub fn behind(settings: &Settings, rt: &Runtime) -> Vec<PathBuf> {
    prefixes(settings, rt).into_iter().filter(|p| is_behind(rt, p)).collect()
}

/// Whether this Wine can bring a prefix up to date without its window that says so (update_prefix asks for that).
pub fn updates_unseen(rt: &Runtime) -> bool {
    let word: Vec<u8> = "WINEBOOT_HIDE_DIALOG".encode_utf16().flat_map(u16::to_le_bytes).collect();
    ["x86_64-windows", "aarch64-windows"].iter().filter_map(|d| std::fs::read(rt.lib_wine(&format!("{d}/wineboot.exe"))).ok())
        .any(|f| f.windows(word.len()).any(|w| w == word))
}

/// Held while a prefix is brought up to date with nobody watching (quiet.rs): a game that starts in it waits for that.
pub struct PrefixLock;

fn prefix_lock() -> PathBuf {
    paths::gui_data().join("updating-prefix.lock")
}

impl PrefixLock {
    pub fn take(prefix: &Path) -> PrefixLock {
        let _ = util::write_atomic(&prefix_lock(), format!("{}\n{}", std::process::id(), prefix.display()).as_bytes());
        PrefixLock
    }
}

impl Drop for PrefixLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(prefix_lock());
    }
}

/// Before a game starts in a prefix, its running marker written (so the updates leave off after this one).
pub fn wait_for_prefix(prefix: &Path) {
    let held = || {
        let text = std::fs::read_to_string(prefix_lock()).ok()?;
        let (pid, p) = text.split_once('\n')?;
        let same = Path::new(p) == prefix || std::fs::canonicalize(p).ok().is_some_and(|a| std::fs::canonicalize(prefix).is_ok_and(|b| a == b));
        (same && util::is_alive(pid.parse().ok()?)).then_some(())
    };
    while held().is_some() && !crate::play::stop_requested() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// In a prefix while Wine makes it or brings it up to date. Wine notes that it is done before it begins: when the game is
/// stopped in the middle, or the power goes, this says that it isn't. Whoever is at it holds a lock on it.
pub const HALF: &str = ".pogue-updating";
/// In a prefix that was seen to have everything: the runner it has it from, as `made_with` says it.
const WHOLE: &str = ".pogue-complete";

/// One of Wine's programs, run in a prefix to its end, or until the game it is for is stopped: then all that runs there is ended.
pub fn run_in(rt: &Runtime, prefix: &Path, c: &mut Command) -> bool {
    let Ok(mut c) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if crate::play::stop_requested() => {
                rt.kill_prefix(prefix);
                let _ = c.kill();
                let _ = c.wait();
                rt.kill_prefix(prefix);
                return false;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => return false,
        }
    }
}

/// Have Wine make a prefix, or set it up again, with `boot` (which runs its wineboot), and wait until all of it is written. Not
/// finished (the game was stopped meanwhile, say): the next start sees to it. Nothing that Wine didn't put there itself is
/// touched. Another game's start may be at it: then only that is waited for.
pub fn set_up(rt: &Runtime, prefix: &Path, boot: impl FnOnce() -> bool) -> bool {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let half = prefix.join(HALF);
    let began = half.exists();
    let Ok(f) = std::fs::File::options().create(true).truncate(false).write(true).open(&half) else { return false };
    let mut waited = false;
    while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock {
        waited = true;
        if crate::play::stop_requested() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    if waited && std::fs::metadata(&half).ok().map(|m| m.ino()) != f.metadata().ok().map(|m| m.ino()) {
        return prefix.join("system.reg").is_file(); // (the other one has finished it)
    }
    let on_disk = |p: &Path| std::fs::File::open(p).and_then(|d| d.sync_all());
    let _ = f.sync_all().and_then(|()| on_disk(prefix));
    if began {
        // what is left of that one, if its Pogue was ended and it wasn't
        rt.kill_prefix(prefix);
    }
    if began || !prefix.join("system.reg").is_file() {
        let _ = std::fs::remove_file(prefix.join(".update-timestamp"));
    }
    let mut done = boot();
    run_in(rt, prefix, rt.wine_cmd("wineserver", prefix).arg("-w"));
    done &= !crate::play::stop_requested() && prefix.join("system.reg").is_file();
    if done {
        // (all of it is on the disk before anything says so)
        let _ = util::sync(prefix);
        let _ = std::fs::write(prefix.join(WHOLE), made_with(rt).unwrap_or_default().to_string());
        let _ = std::fs::remove_file(&half);
    }
    done
}

/// Whether much of what this runner's Wine puts in a prefix is missing, though Wine takes it for done: Pogue 0.9.3 and older
/// left nothing in one whose first start was stopped. Looked at once for each runner.
pub fn lacks_files(rt: &Runtime, prefix: &Path) -> bool {
    let (Some(with), Ok(noted)) = (made_with(rt), std::fs::read_to_string(prefix.join(".update-timestamp"))) else { return false };
    if noted.trim().parse() != Ok(with) || std::fs::read_to_string(prefix.join(WHOLE)).is_ok_and(|t| t.trim().parse() == Ok(with)) {
        return false;
    }
    let is_32bit = std::fs::File::open(prefix.join("system.reg")).is_ok_and(|f| {
        use std::io::BufRead;
        std::io::BufReader::new(f).lines().take(6).map_while(Result::ok).any(|l| l.trim() == "#arch=win32")
    });
    let host = crate::arch::Arch::HERE.windows_dir();
    let folders = if is_32bit { vec![("i386-windows", "system32")] } else { vec![(host.as_str(), "system32"), ("i386-windows", "syswow64"), ("arm-windows", "sysarm32")] };
    let dlls = |d: PathBuf| -> BTreeSet<String> {
        std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).filter(|n| n.ends_with(".dll")).collect()
    };
    let lacks = folders.into_iter().any(|(from, to)| {
        let (all, has) = (dlls(rt.lib_wine(from)), dlls(prefix.join("drive_c/windows").join(to)));
        // (a few are for other folders)
        all.difference(&has).count() * 20 > all.len()
    });
    if !lacks {
        let _ = std::fs::write(prefix.join(WHOLE), with.to_string());
    }
    lacks
}

/// Wine's own update of a prefix, or its making. `seen`: with its window that says so.
pub fn set_up_again(rt: &Runtime, prefix: &Path, seen: bool) -> bool {
    let mut c = rt.wine_cmd("wineboot", prefix);
    // (with -u it would do all of it a second time: it has begun by itself, as any program's start there makes it)
    c.arg("-i").env("WINEDLLOVERRIDES", rt.setup_overrides());
    if !seen {
        c.env("WINEBOOT_HIDE_DIALOG", "1");
    }
    set_up(rt, prefix, || run_in(rt, prefix, &mut c))
}

/// Bring a prefix up to date with this Wine, with the fixes Pogue makes before a start.
pub fn update_prefix(rt: &Runtime, prefix: &Path) -> bool {
    let done = set_up_again(rt, prefix, false);
    crate::uwp::complete_prefix(rt, prefix);
    done && !is_behind(rt, prefix)
}

/// After a runner is replaced, if Settings asks for it: bring the prefixes of the games that run on it up to date with
/// the new Wine now (else Wine does it as each game next starts).
pub fn update_prefixes(ctx: &Ctx, target: &Runtime) {
    let settings = crate::settings::Settings::load();
    if !settings.update_prefixes_now {
        return;
    }
    let todo = behind(&settings, target);
    let n = todo.len();
    for (i, prefix) in todo.iter().enumerate() {
        ctx.step(if n > 1 {
            t!("Updating the games' Wine prefixes for the new Wine ({i} of {n})", i = i + 1, n)
        } else {
            t!("Updating the games' Wine prefix for the new Wine").to_string()
        });
        ctx.progress(Some(i as f32 / n as f32));
        ctx.line(format!("Updating {}", prefix.display()));
        if !update_prefix(target, prefix) {
            // (Wine tries again as a game there starts)
            ctx.line(format!("{}: it couldn't be updated", prefix.display()));
        }
    }
    ctx.progress(None);
}

/// The folders of the old types that no game uses any more.
fn superseded(runners: &Path) -> Vec<PathBuf> {
    Installed::read(runners).superseded().iter().map(|k| runners.join(k.key())).filter(|d| d.is_dir()).collect()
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
    let rt = Runtime::runner(Installed::now().pick(None));
    let _lock = swap_lock(ctx, &rt, true)?;
    remove_superseded_in(&paths::runners());
    let tag = rt.installed_tag().unwrap_or_default();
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
    (pid != std::process::id() as i32 && util::is_alive(pid)).then_some(pid)
}

/// Wait until `rt` can be replaced, and hold the update lock for it: no game is running (a game being started waits in
/// play::begin while the lock is held, its running marker written, so one or the other goes first) and, in the
/// background, no queued job is running either (which waits while SWAPPING is set).
fn swap_lock(ctx: &Ctx, rt: &Runtime, background: bool) -> Result<UpdateLock, String> {
    use std::sync::atomic::Ordering;
    let mut said = false;
    // games may run on another type than the runner `rt` that is first installed now (one of an older release)
    let used = || rt.root.exists() || (rt.managed() && !installed_kinds().is_empty());
    loop {
        if used() {
            crate::play::wait_until_idle(ctx);
        }
        if ctx.cancelled() {
            return Err(crate::downloads::stopped());
        }
        let lock = UpdateLock::take(ctx);
        if background {
            crate::jobs::SWAPPING.store(true, Ordering::SeqCst);
        }
        let games = used() && !crate::play::others_running().is_empty();
        let queue = background && crate::jobs::QUEUE_BUSY.load(Ordering::SeqCst);
        if !games && !queue {
            return Ok(lock);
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
struct UpdateLock(#[allow(dead_code)] Option<util::Alone>);

impl UpdateLock {
    fn take(ctx: &Ctx) -> UpdateLock {
        let mut said = false;
        let mut wait = || {
            if !said {
                ctx.step(t!("Waiting for another copy of Pogue to finish updating wine-pogue"));
                said = true;
            }
        };
        // (two that begin at the same moment: only one of them has this)
        let one = match util::alone_unless("wine-pogue", &|| true) {
            Ok(None) => {
                wait();
                util::alone("wine-pogue")
            }
            one => one.ok().flatten(),
        };
        // an older Pogue has only the file
        while update_in_progress().is_some() {
            wait();
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        let _ = util::write_atomic(&lock_path(), format!("{}\n", std::process::id()).as_bytes());
        UpdateLock(one)
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        crate::jobs::SWAPPING.store(false, std::sync::atomic::Ordering::SeqCst);
        let _ = std::fs::remove_file(lock_path());
    }
}

/// A downloads.txt names a DOSBox-X for a kind of computer (or none at all: then it says nothing about it).
fn lists_dosbox(downloads: &str, arch: Arch) -> bool {
    let has = |name: &str| downloads.lines().any(|l| l.split_whitespace().next() == Some(name));
    arch == Arch::X86_64 || has("dosbox-x/arm64") || !has("dosbox-x")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_taken_along_stays() {
        let dir = std::env::temp_dir().join(format!("pogue-test-along-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::write(&from, "runner").unwrap();
        std::fs::write(&to, "old").unwrap();
        take_along(&from, &to).unwrap();
        std::fs::remove_file(&to).unwrap();
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "runner");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_runner_is_replaced() {
        let d = std::env::temp_dir().join(format!("rt-replaced-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (root, staging, old) = (d.join("in/wine-pogue"), d.join("in/.wine-pogue.new.1"), d.join("in/.wine-pogue.old"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("INSTALLED_TAG"), "1").unwrap();
        util::switching::check(&root, "INSTALLED_TAG", "1", "2", &|| {
            std::fs::create_dir_all(staging.join("wine-2")).unwrap();
            std::fs::write(staging.join("wine-2/INSTALLED_TAG"), "2").unwrap();
            let r = replace_dir(&Ctx::quiet(), &staging.join("wine-2"), &root, &old);
            std::fs::remove_dir_all(&staging).unwrap();
            r
        });
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn builtin_dlls_of_an_unstaged_checkout() {
        let dir = std::env::temp_dir().join(format!("rt-checkout-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("build/wine-root/usr/local/lib/wine").join(Arch::HERE.windows_dir())).unwrap();
        std::fs::write(dir.join("build/wine-root/usr/local/lib/wine").join(Arch::HERE.windows_dir()).join("mrt100.dll"), b"").unwrap();
        let rt = Runtime { root: dir.join("not-staged"), kind: None, dev: Some(dir.clone()), dir: dir.clone() };
        assert!(rt.has_builtin("mrt100.dll") && !rt.has_builtin("nope.dll"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn release(tag: &str, assets: &[&str]) -> github::Release {
        github::Release { tag_name: tag.into(), body: None, draft: false, prerelease: false,
                          assets: assets.iter().map(|a| github::Asset { name: a.to_string(), browser_download_url: String::new(), size: 0 }).collect() }
    }
    /// A release as wine-pogue publishes them.
    fn full(tag: &str) -> github::Release {
        release(tag, &["wine-pogue-aarch64.tar.xz", "wine-pogue-aarch64.tar.xz.sha256", "wine-pogue-x86_64.tar.xz", "wine-pogue-x86_64.tar.xz.sha256"])
    }
    /// As 12.0-rc3-pogue20 is.
    fn older(tag: &str) -> github::Release {
        release(tag, &["wine-pogue-runner-aarch64.tar.xz", "wine-pogue-runner-aarch64.tar.xz.sha256", "wine-pogue-runner-x86_64.tar.xz", "wine-pogue-runner-x86_64.tar.xz.sha256"])
    }
    /// A release with the three runners there were up to 12.0-rc3-pogue19.
    fn three(tag: &str) -> github::Release {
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
    use Arch::{Aarch64, X86_64};
    use RunnerKind::{Gecko, Main, Normal, Only64};
    const WANTS: [Option<RunnerKind>; 5] = [None, Some(Main), Some(Gecko), Some(Normal), Some(Only64)];

    #[test]
    fn the_complete_runner_is_picked() {
        assert_eq!(asset_in(&full("12.0-pogue21"), X86_64), Some("wine-pogue-x86_64.tar.xz"));
        assert_eq!(asset_in(&full("12.0-pogue21"), Aarch64), Some("wine-pogue-aarch64.tar.xz"));
        assert_eq!(asset_in(&older("12.0-rc3-pogue20"), X86_64), Some("wine-pogue-runner-x86_64.tar.xz"));
        assert_eq!(asset_in(&older("12.0-rc3-pogue20"), Aarch64), Some("wine-pogue-runner-aarch64.tar.xz"));
        // (each has its checksum beside it)
        for (rel, arch) in [(full("a"), X86_64), (full("a"), Aarch64), (older("a"), X86_64), (older("a"), Aarch64)] {
            assert!(rel.asset(&format!("{}.sha256", asset_in(&rel, arch).unwrap())).is_some());
        }
        // one with every name there ever was: what has today's name there is something else
        let mut all = three("12.0-rc1-pogue14");
        all.assets.extend(full("").assets);
        assert_eq!(asset_in(&all, X86_64), Some("wine-pogue-runner-gecko-x86_64.tar.xz"));
        all.assets.retain(|a| !a.name.contains("gecko"));
        assert_eq!(asset_in(&all, X86_64), Some("wine-pogue-runner-x86_64.tar.xz"));
        // older releases: the one with web pages, whose plain runner had none
        assert_eq!(asset_in(&three("12.0-rc3-pogue19"), X86_64), Some("wine-pogue-runner-gecko-x86_64.tar.xz"));
        assert_eq!(asset_in(&release("11.23-uwp12", &["wine-uwp-runner-x86_64.tar.xz", "wine-uwp-runner-gecko-x86_64.tar.xz"]), X86_64),
                   Some("wine-uwp-runner-gecko-x86_64.tar.xz"));
        // a release without one for this computer: nothing
        assert_eq!(asset_in(&release("12.0-pogue99", &["wine-pogue-runner-aarch64.tar.xz"]), X86_64), None);
        for k in RunnerKind::ALL {
            assert_eq!(RunnerKind::from_key(k.key()), Some(k));
        }
        assert_eq!(RunnerKind::from_key("nope"), None);
        assert_eq!(RunnerKind::ALL.into_iter().filter(|k| k.complete()).collect::<Vec<_>>(), [Main, Gecko]);
    }

    /// Neither kind of computer ever takes the other's: a release without its own is no update.
    #[test]
    fn dosbox_for_this_computer() {
        let old = "# dosbox-x/arm64 is only in a comment\ndosbox-x dosbox-x-2026-pogue5 00 0 https://x/a.tar.xz\n";
        let new = format!("{old}dosbox-x/arm64 dosbox-x-2026-pogue7 00 0 https://x/b.tar.xz\n");
        assert!(lists_dosbox(old, X86_64) && lists_dosbox(&new, X86_64) && lists_dosbox("", X86_64));
        assert!(!lists_dosbox(old, Aarch64) && lists_dosbox(&new, Aarch64));
        assert!(lists_dosbox("", Aarch64) && lists_dosbox("# not available\n", Aarch64)); // not known: not refused
    }
    #[test]
    fn each_computer_gets_its_own_runner() {
        let only = |arch| release("12.0-pogue21", &[asset_for(arch)]);
        for (arch, other) in [(X86_64, Aarch64), (Aarch64, X86_64)] {
            assert_eq!(asset_for(arch), format!("wine-pogue-{}.tar.xz", arch.name()));
            assert_eq!(asset_in(&full("12.0-pogue21"), arch), Some(asset_for(arch)));
            assert_eq!(asset_in(&only(arch), arch), Some(asset_for(arch)));
            assert_eq!(asset_in(&only(other), arch), None);
            for here in [installed(&[]), installed(&[(Main, "12.0-rc3-pogue20")])] {
                assert!(here.outdated(&only(arch), arch) && here.outdated(&full("12.0-pogue21"), arch));
                assert!(!here.outdated(&only(other), arch));
            }
            assert!(!installed(&[(Main, "12.0-pogue21")]).outdated(&full("12.0-pogue21"), arch));
        }
        assert_eq!(ASSET, asset_for(Arch::HERE));
        // the releases with three runners, and wine-uwp's: all for x86-64
        for old in [three("12.0-rc3-pogue19"), release("11.23-uwp12", &["wine-uwp-runner-x86_64.tar.xz", "wine-uwp-runner-gecko-x86_64.tar.xz"])] {
            assert_eq!(asset_in(&old, Aarch64), None);
            assert!(!installed(&[]).outdated(&old, Aarch64));
        }
    }

    /// A home folder copied from the other kind of computer: its runner is as good as none, and is replaced.
    #[test]
    fn the_other_computers_runner_is_none() {
        for arch in Arch::ALL {
            let dir = folder(&format!("for-{}", arch.name()), &[(Main, "12.0-pogue21")]);
            std::fs::create_dir_all(dir.join("wine-pogue/lib/wine").join(format!("{}-unix", arch.name()))).unwrap();
            let i = Installed::read(&dir);
            assert_eq!((i.has(Main), i.outdated(&full("12.0-pogue21"), Arch::HERE)), (arch == Arch::HERE, arch != Arch::HERE));
            assert_eq!(usable_folder(&dir.join("wine-pogue")).is_ok(), arch == Arch::HERE);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_new_player_gets_the_runner() {
        let none = installed(&[]);
        for want in WANTS {
            assert_eq!(none.pick(want), Main);
        }
        assert!(none.outdated(&full("12.0-rc3-pogue20"), X86_64) && none.outdated(&three("12.0-rc3-pogue19"), X86_64));
        assert!(!none.outdated(&release("11.23-uwp11", &["wine-uwp-x86_64.tar.xz"]), X86_64));
    }

    #[test]
    fn the_runner_is_kept_up_to_date() {
        let i = installed(&[(Main, "12.0-rc3-pogue20")]);
        assert!(!i.outdated(&full("12.0-rc3-pogue20"), X86_64) && !i.outdated(&three("12.0-rc3-pogue19"), X86_64));
        assert!(i.outdated(&full("12.0-pogue21"), X86_64));
        assert!(!i.outdated(&release("12.0-pogue21", &["wine-pogue-runner-aarch64.tar.xz"]), X86_64));
        assert!(installed(&[(Main, "")]).outdated(&full("12.0-rc3-pogue20"), X86_64));
    }

    /// A player with the gecko runner (what Pogue installed before): it isn't downloaded again for the release it is of,
    /// games stay on it until a release with the one runner, and then it goes.
    #[test]
    fn a_player_moves_from_gecko() {
        let dir = folder("from-gecko", &[(Gecko, "12.0-rc3-pogue19"), (Normal, "12.0-rc3-pogue19")]);
        let i = Installed::read(&dir);
        for want in WANTS {
            assert_eq!(i.pick(want), Gecko, "set to {want:?}");
        }
        assert!(!i.outdated(&three("12.0-rc3-pogue19"), X86_64) && !i.outdated(&full("12.0-rc2-pogue18"), X86_64));
        assert!(i.outdated(&full("12.0-rc3-pogue20"), X86_64) && installed(&[(Gecko, "")]).outdated(&full("12.0-rc3-pogue20"), X86_64));
        remove_superseded_in(&dir);
        assert!(dir.join("gecko/bin/wine").is_file() && !dir.join("normal").exists());
        std::fs::remove_dir_all(&dir).unwrap();

        let dir = folder("to-main", &[(Main, "12.0-rc3-pogue20"), (Gecko, "12.0-rc3-pogue19")]);
        let i = Installed::read(&dir);
        for want in WANTS {
            assert_eq!(i.pick(want), Main, "set to {want:?}");
        }
        assert!(!i.outdated(&full("12.0-rc3-pogue20"), X86_64));
        remove_superseded_in(&dir);
        assert!(!dir.join("gecko").exists() && dir.join("wine-pogue/bin/wine").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A player with one of the lesser old types: it keeps working until the update, which comes even without a new
    /// release; after it every game is on the one runner, one set to an old type too, and the old one is removed.
    #[test]
    fn a_player_moves_from_each_lesser_type() {
        for old in [Normal, Only64] {
            let dir = folder(old.key(), &[(old, "12.0-rc3-pogue19")]);
            let i = Installed::read(&dir);
            for want in WANTS {
                assert_eq!(i.pick(want), old, "{old:?}, set to {want:?}");
            }
            assert!(i.outdated(&three("12.0-rc3-pogue19"), X86_64) && i.outdated(&full("12.0-pogue20"), X86_64));
            // nothing to move to: it stays on what it has
            assert!(!i.outdated(&release("12.0-pogue20", &["wine-pogue-runner-aarch64.tar.xz"]), X86_64));
            // on a pre-release newer than the latest release: it isn't taken back
            assert!(!i.outdated(&three("12.0-rc2-pogue18"), X86_64));
            remove_superseded_in(&dir);
            assert!(dir.join(old.key()).is_dir());
            std::fs::remove_dir_all(&dir).unwrap();

            for new in [Main, Gecko] {
                let dir = folder(&format!("{}-{}", old.key(), new.key()), &[(old, "12.0-rc3-pogue19"), (new, "12.0-rc3-pogue19")]);
                let i = Installed::read(&dir);
                for want in WANTS {
                    assert_eq!(i.pick(want), new, "{old:?} and {new:?}, set to {want:?}");
                }
                remove_superseded_in(&dir);
                assert!(!dir.join(old.key()).exists() && dir.join(new.key()).join("bin/wine").is_file());
                std::fs::remove_dir_all(&dir).unwrap();
            }
        }
    }

    /// With a real runner (HOME: a folder for this alone, with the runner in it), and run with --ignored.
    #[test]
    #[ignore]
    fn every_kind_of_prefix_is_updated() {
        let settings = Settings { update_prefixes_now: true, ..Default::default() };
        settings.save();
        let rt = Runtime::current(&settings);
        let own = paths::app_prefixes().join("kites");
        let ctx = Ctx::quiet();
        for p in [&own, &paths::default_prefix()] {
            crate::wingames::ensure_prefix_quietly(&ctx, &rt, p).unwrap();
            assert!(!is_behind(&rt, p));
            std::fs::write(p.join(".update-timestamp"), "1\n").unwrap();
        }
        let exe = own.join("drive_c/kites/kites.bat");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        crate::wingames::WinGame { id: "kites".into(), title: "Kites".into(), exe, prefix: own.clone(), ..Default::default() }.save().unwrap();
        update_prefixes(&ctx, &rt);
        assert!(!is_behind(&rt, &own) && !is_behind(&rt, &paths::default_prefix()));
        // (nothing to do: at once)
        let t = std::time::Instant::now();
        update_prefixes(&ctx, &rt);
        assert!(t.elapsed().as_secs() < 2);
    }

    #[test]
    fn a_game_keeps_its_old_type_until_the_update() {
        let i = installed(&[(Normal, "12.0-rc2-pogue18"), (Only64, "12.0-rc2-pogue18")]);
        assert_eq!((i.pick(None), i.pick(Some(Only64)), i.pick(Some(Normal))), (Normal, Only64, Normal));
        // an old complete runner beside a newer one of another type: games don't go back to an older Wine
        for new in [Main, Gecko] {
            let dir = folder(&format!("older-{}", new.key()), &[(Normal, "12.0-rc3-pogue19"), (new, "12.0-rc1-pogue14")]);
            let i = Installed::read(&dir);
            assert_eq!((i.pick(None), i.pick(Some(new))), (Normal, new));
            assert!(i.outdated(&three("12.0-rc3-pogue19"), X86_64));
            remove_superseded_in(&dir);
            assert!(dir.join("normal/bin/wine").is_file());
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn which_wines_show_web_pages() {
        let dir = std::env::temp_dir().join(format!("rt-web-{}", std::process::id()));
        for (made, text, web) in [("share/wine/electron", "", true), ("share/wine/gecko", "", true), ("share/wine/fonts", "", false),
                                  ("share/wine/uwp", "wine-12.0-rc3-pogue20\nweb electron 45.8.2\n", true), ("share/wine/uwp", "wine-12.0-rc3-pogue19\n", false)] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join(made)).unwrap();
            if !text.is_empty() {
                std::fs::write(dir.join("share/wine/uwp/runner"), text).unwrap();
            }
            assert_eq!(has_web_in(&dir), web, "{made} {text:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
