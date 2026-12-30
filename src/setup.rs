//! A new installation's first setup (`pogue --fetch-frameworks`, and once in the background after wine-pogue is first
//! installed): the three prefixes Pogue keeps (prefixes/default for Windows programs, prefixes/retro for Windows 3.x and
//! DOS games, prefixes/uwp for Store apps) made ahead of time without Wine's setup window, and everything wine-pogue knows how to download fetched
//! now, so no game waits for a download the first time it starts:
//!   - the Windows 3.x runtimes (Visual Basic 1-3, the Entertainment Packs' libraries) into the retro prefix, from
//!     wine-pogue's win16rt (Wine's download cache keeps them for other prefixes too);
//!   - every framework package UWP apps depend on that Microsoft publishes (VC++ runtimes, .NET Native, WinUI 2), x64
//!     and x86, into the shared framework store (uwptool.py fetch-frameworks).
//!   - the .NET Core runtime (x64, x86) and the WinRT metadata for .NET apps not compiled to native code (Windows 8.x,
//!     Windows Phone 8.1), into the same store (fetch-frameworks too);
//!   - Microsoft's Visual C++ 2005, 2008, 2010, 2012, 2013 and 2015-2022 redistributables (x64, x86), whole, into the
//!     store (fetch-frameworks too): the MFC DLLs are unpacked from them into a game's prefix when the game starts
//!     (vcredist.rs);
//!   - Microsoft's Visual Basic 5 and 6 runtimes and the Visual Basic 6 common controls, NVIDIA's PhysX legacy system
//!     software, Wine Mono (.NET) and the DirectX June 2010 redistributable (fetch-frameworks too): put into a game's
//!     prefix when the game starts and needs them (vcredist.rs; the DirectX DLLs only when its knownapps entry names them);
//!   - Cisco's OpenH264 (games' video recording when the GPU has no encoder), into the store's codecs folder
//!     (fetch-frameworks too);
//!   - Electron, which shows web pages in games (WebView, WebView2, Internet Explorer's control), when the one in
//!     wine-pogue isn't the newest wine-pogue's list of downloads names (fetch-frameworks too; update_electron);
//!   - wine-pogue's DOSBox-X for DOS games, and S3's display driver for a whole Windows 3.1 (win16rt --all).
//! It runs again whenever wine-pogue's version changes, as a new release may download more.
//! Each download is checked against its pinned SHA-256 by wine-pogue before it is used.
use crate::jobs::Ctx;
use crate::paths;
use crate::runtime::Runtime;
use crate::settings::State;
use crate::wingames;
use std::path::{Path, PathBuf};

/// English, as jobs are told apart by their title: translated where it is shown (i18n::tr).
pub const JOB_TITLE: &str = n!("Setting up Pogue's prefixes and downloading frameworks");

/// What the first setup gets ready, one after the other: its job's stage.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    /// Windows 3.x and DOS games.
    Retro,
    /// Newer Windows games and Store apps.
    Modern,
}

impl Part {
    /// The job's warning when not all of it could be downloaded.
    pub fn failed(self) -> &'static str {
        match self {
            Part::Retro => t!("warning: not every Windows 3.x runtime could be downloaded"),
            Part::Modern => t!("warning: not every framework package could be downloaded"),
        }
    }
}

/// A newer Electron than this wine-pogue came with, once wine-pogue's list of downloads names one: its web engine is kept
/// up to date without a new wine-pogue. Quiet, for a thread of its own: the helper looks at the list at most once a day,
/// checks what it downloads, and leaves alone the copy a running game uses; without a newer one it does nothing.
pub fn update_electron(rt: &Runtime) {
    if rt.installed() {
        crate::net::source::together::runtimes(&Ctx::quiet());
        update_dosbox(&Ctx::quiet());
        let _ = rt.python().arg("fetch-electron").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()).status();
    }
}

/// The newest Electron that is here: the runner's own, or one that came later.
pub fn electron_version(rt: &Runtime) -> Option<String> {
    electron_in(&rt.root.join("share/wine/electron")).into_iter().chain(later_electron()).reduce(|a, b| if crate::github::newer(&b, &a) { b } else { a })
}
/// The newest that came later than the runner.
pub fn later_electron() -> Option<String> {
    std::fs::read_dir(electrons()).into_iter().flatten().flatten().filter_map(|f| electron_in(&f.path()).filter(|v| f.file_name().to_string_lossy() == format!("{v}-x64")))
        .reduce(|a, b| if crate::github::newer(&b, &a) { b } else { a })
}
fn electron_in(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("version")).ok().filter(|_| crate::util::is_executable(&dir.join("electron"))).map(|v| v.trim().trim_start_matches('v').to_string())
}

fn electrons() -> PathBuf {
    paths::uwp_data().join("electron")
}

/// Put Electron in place from its archive, where wine-pogue looks for it, and remove the older ones that nothing uses.
pub fn install_electron(rt: &Runtime, version: &str, archive: &Path) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let _one = crate::util::alone("electron");
    let name = format!("{version}-x64");
    let (new, to) = (electrons().join(format!(".new-{name}")), electrons().join(&name));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(electrons()).map_err(|e| e.to_string())?;
    let r = (|| {
        let out = rt.python().arg("unpack-electron").arg(archive).arg(&new).stdin(std::process::Stdio::null()).output().map_err(|e| format!("python3: {e}"))?; // not translated: a program's name and the error
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let is = std::fs::read_to_string(new.join("version")).unwrap_or_default();
        if is.trim().trim_start_matches('v') != version {
            return Err(format!("it is Electron {}", is.trim())); // not translated: for the log
        }
        std::fs::write(new.join(LOCK), b"").map_err(|e| e.to_string())?;
        swap(&new, &to)
    })();
    let _ = std::fs::remove_dir_all(&new);
    r?;
    for f in std::fs::read_dir(electrons()).into_iter().flatten().flatten() {
        let old = f.file_name().to_string_lossy().strip_suffix("-x64").filter(|v| !v.starts_with('.')).is_some_and(|v| crate::github::newer(version, v));
        // (a program that uses one holds its lock)
        let free = || std::fs::File::open(f.path().join(LOCK)).is_ok_and(|l| unsafe { libc::flock(l.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0);
        if old && free() {
            let _ = std::fs::remove_dir_all(f.path());
        }
    }
    Ok(())
}
const LOCK: &str = ".pogue-lock";

pub(crate) fn dosbox() -> PathBuf {
    paths::uwp_data().join("dosbox-x")
}

/// The release of the DOSBox-X that is here (win16rt writes it down too).
pub fn dosbox_version() -> Option<String> {
    std::fs::read_to_string(dosbox().join(".release")).ok().filter(|_| dosbox().join("bin/dosbox-x").is_file()).map(|v| v.trim().to_string())
}

/// A newer DOSBox-X, when it can be made from the one that is here: all of one is win16rt's to download, once a game needs it.
pub fn update_dosbox(ctx: &Ctx) {
    use crate::downloads::newer::{Is, Start, Update};
    let Some(is) = dosbox_version().filter(|_| !crate::arcade::files::from()) else { return };
    let Some(e) = crate::net::parts::listed_dosbox().filter(|e| e.version != is) else { return };
    // (where win16rt keeps what it downloaded)
    let kept = paths::cache_home().join("wine/win16").join(format!("wine-pogue-{is}.tar.xz"));
    let (stop, fetched) = (|| ctx.cancelled(), paths::fetched());
    ctx.step(t!("Downloading {name}", name = "DOSBox-X"));
    let start = Start { version: is, file: kept, is: Is::Published(String::new()) };
    let got = Update::look(&stop, "dosbox-x", &e, &fetched, DOSBOX_SIZE, vec![start]).only_from_here(&stop, &|l| ctx.line(l), &mut |_, _| {});
    if let Some(got) = got.filter(|_| crate::play::all_alive().is_empty()) {
        match install_dosbox(&e.version, &got.file) {
            Ok(()) => got.keep("dosbox-x", &e),
            Err(e) => eprintln!("pogue: dosbox-x: {e}"),
        }
    }
}
/// About how large it is to download.
pub const DOSBOX_SIZE: u64 = 33_000_000;

/// Put DOSBox-X in place from its archive, as win16rt does.
pub fn install_dosbox(version: &str, archive: &Path) -> Result<(), String> {
    let _one = crate::util::alone("dosbox-x");
    let new = paths::uwp_data().join("dosbox-x.new");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    let r = (|| {
        let out = std::process::Command::new("tar").arg("-C").arg(&new).args(["--no-same-owner", "-xf"]).arg(archive).output().map_err(|e| format!("tar: {e}"))?; // not translated: a program's name and the error
        let top = new.join("dosbox-x");
        if !out.status.success() || !crate::util::is_executable(&top.join("bin/dosbox-x")) {
            return Err(format!("it can't be unpacked: {}", String::from_utf8_lossy(&out.stderr).trim())); // not translated: for the log
        }
        std::fs::write(top.join(".release"), version).map_err(|e| e.to_string())?;
        swap(&top, &dosbox())
    })();
    let _ = std::fs::remove_dir_all(&new);
    r
}

/// Put a folder in place of another, which comes back if that fails.
fn swap(new: &Path, to: &Path) -> Result<(), String> {
    let old = to.with_file_name(format!(".old-{}", to.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&old);
    if to.exists() {
        std::fs::rename(to, &old).map_err(|e| e.to_string())?;
    }
    let r = std::fs::rename(new, to).map_err(|e| {
        let _ = std::fs::rename(&old, to);
        e.to_string()
    });
    let _ = std::fs::remove_dir_all(&old);
    r
}

/// Whether each file that wine-pogue would download is here: those of newer games, or the Windows 3.x runtimes.
fn all_here(modern: bool) -> bool {
    use crate::arcade::files;
    let Some(out) = files::helper(&["--table".as_ref(), files::store().as_os_str()]).filter(|o| o.status.success()) else { return false };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut of = text.lines().filter(|l| l.split('\t').next().is_some_and(|n| n.contains('/') == modern)).peekable();
    of.peek().is_some() && of.all(|l| l.ends_with("\t1"))
}

/// Make both prefixes and download everything; Err when a prefix couldn't be made, a warning for each download that
/// failed (the run is done again on the next start then).
pub fn fetch_frameworks(ctx: &Ctx, rt: &Runtime) -> Result<String, String> {
    if !rt.installed() {
        return Err(t!("wine-pogue isn't installed yet: open Pogue once to set it up").into());
    }
    // in arcade mode only what is here already: the rest comes from the owner's desk, and is put in place then
    let desk = crate::arcade::files::from();
    let mut failed = Vec::new();
    ctx.step(t!("Making the Wine prefixes games start in"));
    for prefix in [paths::default_prefix(), paths::retro_prefix()] {
        wingames::ensure_prefix_quietly(ctx, rt, &prefix)?;
    }
    // the one Store apps share, so the first app set up doesn't wait for it
    crate::uwp::prepare_prefix(ctx, rt, &paths::uwp_prefix())?;

    if !desk {
        crate::net::source::together::runtimes(ctx);
        update_dosbox(ctx);
    }
    if rt.has_32bit() {
        ctx.step(t!("Downloading the Windows 3.x runtimes (Visual Basic, Entertainment Pack libraries)"));
        let retro = paths::retro_prefix();
        let mut c = wingames::wine_command(rt, &retro);
        c.args([r"C:\windows\syswow64\win16rt.exe", "--all"]);
        if desk {
            c.env("WINE_NO_RUNTIME_DOWNLOADS", "1");
        }
        if ctx.run(&mut c).map(|code| code != 0).unwrap_or(true) && !desk {
            if !(all_here(false) && dosbox_version().is_some()) {
                ctx.warning(Part::Retro.failed());
                failed.push(t!("Windows 3.x runtimes"));
            }
        }
    }

    let mut later = false;
    if !desk {
        ctx.stage(Part::Modern as usize);
        ctx.step(t!("Downloading the framework packages and the .NET runtime UWP apps use"));
        let store = paths::uwp_data().join("frameworks");
        let mut c = rt.python();
        c.arg("fetch-frameworks").arg(&store);
        if ctx.run(&mut c).map(|code| code != 0).unwrap_or(true) {
            // (OpenH264 is in no such list: no other computer gives it)
            later = all_here(true);
            if !later {
                ctx.warning(Part::Modern.failed());
                failed.push(t!("framework packages"));
            }
        }
    }

    if failed.is_empty() {
        let mut state = State::load();
        state.first_setup_done = true;
        state.first_setup_for = rt.wine_version();
        state.encoder_later = later;
        state.save();
        Ok(t!("Pogue's prefixes are ready and every runtime and framework is downloaded").into())
    } else {
        Ok(t!("Pogue's prefixes are ready; some downloads failed ({what}), tried again on the next start", what = failed.join(", ")))
    }
}
