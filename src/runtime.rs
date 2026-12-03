//! wine-uwp itself: the managed copy (~/.local/share/wine-uwp-gui/wine-uwp), or a folder the user chose.
//!
//! The managed copy is GitHub's source archive of a release tag (scripts/ and apps/, no git needed) with that tag's
//! binary release unpacked into its build/ by its own fetch-release.sh. It keeps one path across updates, because
//! launchers made by setup-prefix.sh name it.
use crate::jobs::Ctx;
use crate::settings::Settings;
use crate::{github, paths, util};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const REPO: &str = "geoffwoollams/wine-uwp";

#[derive(Clone, Debug)]
pub struct Runtime {
    pub dir: PathBuf,
    pub managed: bool,
}

impl Runtime {
    pub fn current(settings: &Settings) -> Runtime {
        if let Some(dir) = std::env::var_os("WINE_UWP_DIR").map(PathBuf::from).or_else(|| settings.custom_runtime.clone()) {
            return Runtime { dir, managed: false };
        }
        Runtime { dir: paths::managed_runtime(), managed: true }
    }

    pub fn script(&self, name: &str) -> PathBuf {
        self.dir.join("scripts").join(name)
    }

    /// A wine-uwp script, run with bash, with launchers it makes pointing at UWP Launcher's --run.
    pub fn command(&self, script: &str) -> Command {
        self.command_in(None, script)
    }

    /// The same for a version kept ready beside the first: in its own wine-uwp data folder and prefix.
    pub fn command_in(&self, home: Option<&Path>, script: &str) -> Command {
        let mut c = Command::new("bash");
        if let Some(h) = home {
            c.env("UWP_DATA_DIR", h).env("UWP_PREFIX", h.join("prefix"));
        }
        util::restore_env(&mut c);
        c.arg(self.script(script));
        c.env("UWP_LAUNCHER_EXEC", format!("{} --run", util::desktop_quote(&paths::launcher_exe().to_string_lossy())));
        c
    }

    pub fn build_dir(&self) -> PathBuf {
        std::env::var_os("UWP_BUILD_DIR").map(PathBuf::from).unwrap_or_else(|| self.dir.join("build"))
    }
    pub fn wine_bin(&self) -> PathBuf {
        self.build_dir().join("wine-root/usr/local/bin")
    }

    /// This Wine build has a DLL of its own (mrt100.dll since wine-uwp 11.23-uwp12), so it isn't needed from Windows.
    pub fn has_builtin(&self, dll: &str) -> bool {
        self.wine_bin().join("../lib/wine/x86_64-windows").join(dll).is_file()
    }

    /// Scripts and a Wine build are both there.
    pub fn installed(&self) -> bool {
        self.script("run-app.sh").is_file() && self.wine_bin().join("wine").is_file()
    }

    /// Has the scripts this version of UWP Launcher drives (wine-uwp 11.22-uwp6 and later).
    pub fn supports_gui(&self) -> bool {
        self.script("list-apps.sh").is_file() && self.script("remove-app.sh").is_file()
    }

    /// The release tag the managed copy came from.
    pub fn installed_tag(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.join("INSTALLED_TAG")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// What `wine --version` would say, from the build's VERSION file (a release) or the managed tag.
    pub fn version(&self) -> Option<String> {
        std::fs::read_to_string(self.build_dir().join("VERSION")).ok().map(|s| s.trim().to_string()).or_else(|| self.installed_tag())
    }

    /// The version for showing: the release's VERSION file, the managed tag, or what this Wine build reports
    /// (a source build: "wine-11.22-uwp5" is shown as 11.22-uwp5).
    pub fn wine_version(&self) -> Option<String> {
        if let Some(v) = self.version() {
            return Some(v);
        }
        if !self.installed() {
            return None;
        }
        let out = Command::new(self.wine_bin().join("wine")).arg("--version").stdin(std::process::Stdio::null()).output().ok()?;
        let v = String::from_utf8_lossy(&out.stdout).trim().trim_start_matches("wine-").to_string();
        (!v.is_empty()).then_some(v)
    }

    /// Stop everything running in a prefix (wineserver -k).
    pub fn kill_prefix(&self, prefix: &Path) {
        let _ = Command::new(self.wine_bin().join("wineserver"))
            .arg("-k")
            .env("WINEPREFIX", prefix)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// Install or update the managed copy to `tag`. Waits for running games first.
pub fn install(ctx: &Ctx, rt: &Runtime, tag: &str) -> Result<String, String> {
    if !rt.managed {
        return Err("a custom wine-uwp folder is set in Settings: it isn't updated by UWP Launcher".into());
    }
    let _lock = UpdateLock::take(ctx);
    if rt.installed() && rt.installed_tag().as_deref() == Some(tag) {
        // another UWP Launcher (a game's launcher, say) installed it while this one waited
        ctx.ui(crate::jobs::UiEvent::RuntimeReady);
        return Ok(format!("wine-uwp {tag} is installed"));
    }
    crate::play::wait_until_idle(ctx);
    let cache = paths::gui_cache();
    let archive = cache.join(format!("wine-uwp-{tag}.tar.gz"));
    ctx.step(format!("Downloading the wine-uwp {tag} scripts"));
    github::download(&format!("https://github.com/{REPO}/archive/refs/tags/{tag}.tar.gz"), &archive, |p, _| ctx.progress(p))?;
    let parent = rt.dir.parent().ok_or("bad wine-uwp folder")?.to_path_buf();
    std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    let staging = parent.join(".wine-uwp-new");
    let _ = std::fs::remove_dir_all(&staging);
    ctx.step("Unpacking the scripts");
    unpack_source(&archive, &staging)?;
    let _ = std::fs::remove_file(&archive);
    if !staging.join("scripts/fetch-release.sh").is_file() {
        return Err(format!("the {tag} source archive has no scripts/fetch-release.sh"));
    }
    replace_keeping_build(&staging, &rt.dir)?;
    ctx.step(format!("Downloading and installing the wine-uwp {tag} build"));
    let mut cmd = rt.command("fetch-release.sh");
    cmd.arg(tag);
    ctx.run_ok(&mut cmd, "fetch-release.sh")?;
    // the versions kept ready beside the first have prefixes of their own: they need the new build too
    for home in crate::apps::version_homes() {
        ctx.step(format!("Updating {} for the new build", home.strip_prefix(paths::versions_home()).unwrap_or(&home).display()));
        let mut cmd = rt.command_in(Some(&home), "setup-prefix.sh");
        cmd.args(["--update-all", "--no-shortcut"]);
        if ctx.run(&mut cmd).map(|rc| rc != 0).unwrap_or(true) {
            ctx.warning(format!("couldn't update {}: set that version up again", home.display()));
        }
    }
    std::fs::write(rt.dir.join("INSTALLED_TAG"), format!("{tag}\n")).map_err(|e| e.to_string())?;
    ctx.ui(crate::jobs::UiEvent::RuntimeReady);
    ctx.ui(crate::jobs::UiEvent::RefreshApps { select: None });
    Ok(format!("wine-uwp {tag} is installed"))
}

fn lock_path() -> PathBuf {
    paths::gui_data().join("updating-wine-uwp.lock")
}

/// The pid of a UWP Launcher updating wine-uwp now, if one is.
pub fn update_in_progress() -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(lock_path()).ok()?.trim().parse().ok()?;
    (pid > 0 && pid != std::process::id() as i32 && unsafe { libc::kill(pid, 0) } == 0).then_some(pid)
}

/// Held while wine-uwp is replaced: games started from launchers (`--run`) wait for it, and so does a second
/// UWP Launcher's update.
struct UpdateLock;

impl UpdateLock {
    fn take(ctx: &Ctx) -> UpdateLock {
        let mut said = false;
        while update_in_progress().is_some() {
            if !said {
                ctx.step("Waiting for another UWP Launcher to finish updating wine-uwp");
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
        let _ = std::fs::remove_file(lock_path());
    }
}

/// Unpack GitHub's source archive (one top-level folder) into `dest`, without that folder.
fn unpack_source(archive: &Path, dest: &Path) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(f));
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let rel: PathBuf = path.components().skip(1).collect();
        if rel.as_os_str().is_empty() {
            continue;
        }
        if rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("unsafe path in the archive: {}", path.display()));
        }
        let target = dest.join(&rel);
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        entry.unpack(&target).map_err(|e| format!("{}: {e}", rel.display()))?;
    }
    Ok(())
}

/// Move the new files into place, replacing everything but build/ (the binaries) and INSTALLED_TAG.
fn replace_keeping_build(staging: &Path, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let old = dest.join(".old");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::create_dir_all(&old).map_err(|e| e.to_string())?;
    let keep = |n: &std::ffi::OsStr| n == "build" || n == "INSTALLED_TAG" || n == ".old";
    for e in std::fs::read_dir(dest).map_err(|e| e.to_string())?.flatten() {
        if !keep(&e.file_name()) {
            std::fs::rename(e.path(), old.join(e.file_name())).map_err(|e| e.to_string())?;
        }
    }
    for e in std::fs::read_dir(staging).map_err(|e| e.to_string())?.flatten() {
        if !keep(&e.file_name()) {
            std::fs::rename(e.path(), dest.join(e.file_name())).map_err(|e| e.to_string())?;
        }
    }
    let _ = std::fs::remove_dir_all(&old);
    let _ = std::fs::remove_dir_all(staging);
    Ok(())
}
