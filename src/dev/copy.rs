//! A game copied from the regular Pogue, with its saves. A process of its own packs it as a .pogue bundle, as the regular one
//! would, but in a view of the system where nothing can be written except in the folder the bundle goes into, and without a
//! network. Only once that is proven does it look at the regular one's folders. PogueDev then opens the bundle as any other.
use crate::jobs::{Ctx, Jobs};
use crate::{apps, bundle, others, paths, play, runtime, settings, util};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Game {
    pub id: String,
    pub title: String,
}

/// A folder for what comes, which goes with it.
struct Out(PathBuf);
impl Out {
    fn new() -> Result<Out, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let at = paths::gui_cache().join(format!("copy-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&at).map_err(|e| format!("{}: {e}", at.display()))?;
        Ok(Out(at))
    }
}
impl Drop for Out {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn asked(out: &Out, id: Option<&str>) -> Result<Command, String> {
    let mut c = Command::new(crate::selfinstall::exe_path().ok_or("PogueDev's program isn't there")?);
    c.args(["--dev", "copy-from"]).arg(&out.0).args(id).stdin(Stdio::null());
    Ok(c)
}

/// The regular Pogue's games that can be copied.
pub fn list() -> Result<Vec<Game>, String> {
    let out = Out::new()?;
    let said = asked(&out, None)?.output().map_err(|e| e.to_string())?;
    if !said.status.success() {
        return Err(String::from_utf8_lossy(&said.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&said.stdout).to_string();
    serde_json::from_str(text.lines().last().unwrap_or_default()).map_err(|e| format!("the regular Pogue's games can't be read: {e}"))
}

/// Copy one of them, with its saves.
pub fn game(ctx: &Ctx, id: &str) -> Result<String, String> {
    let out = Out::new()?;
    ctx.step("Reading it from the regular Pogue");
    let mut child = asked(&out, Some(id))?.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let mut errors = child.stderr.take().ok_or("")?;
    let said = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = errors.read_to_string(&mut s);
        s
    });
    for l in BufReader::new(child.stdout.take().ok_or("")?).lines().map_while(Result::ok) {
        match l.strip_prefix("progress ").and_then(|p| p.parse().ok()) {
            Some(p) => ctx.progress(Some(p)),
            None => ctx.line(l),
        }
        if ctx.cancelled() {
            let _ = child.kill();
        }
    }
    let done = child.wait().map_err(|e| e.to_string())?.success();
    let said = said.join().unwrap_or_default();
    if ctx.cancelled() {
        return Err("cancelled".into());
    }
    if !done {
        return Err(said.trim().to_string());
    }
    let path = out.0.join("game.pogue");
    let games = bundle::read(&path)?.games.iter().map(|g| (g.id.clone(), g.title.clone())).collect();
    let rt = runtime::Runtime::current(&settings::Settings::load());
    bundle::import(ctx, &rt, bundle::Import { path, games, launcher: false, set_up: Vec::new() })
}

/// `PogueDev --dev copy-from OUT [ID]`: the process that reads the regular one's.
pub fn inside(out: &Path, id: Option<&str>) -> i32 {
    if let Err(e) = shut(out) {
        eprintln!("nothing is copied, as it can't be made sure that the regular Pogue's files stay as they are: {e}");
        return 1;
    }
    be_regular(out);
    let rt = runtime::Runtime::current(&settings::Settings::load());
    let mut all = if rt.installed() { apps::load(&rt).unwrap_or_default() } else { Vec::new() };
    all.extend(others::scan(&[]).iter().map(others::to_app));
    all.retain(bundle::can_export);
    let Some(id) = id else {
        let names = settings::State::load().renamed;
        let games: Vec<Game> = all.iter().map(|a| Game { id: a.id(), title: names.get(&a.name).cloned().unwrap_or_else(|| a.title().to_string()) }).collect();
        println!("{}", serde_json::to_string(&games).unwrap_or_default());
        return 0;
    };
    let Some(app) = all.into_iter().find(|a| a.id() == id) else {
        eprintln!("the regular Pogue has no game {id} that can be copied");
        return 1;
    };
    if play::all_running().contains(&app.play_key()) {
        eprintln!("{} is being played in the regular Pogue: close it first", app.title());
        return 1;
    }
    let mut jobs = Jobs::new(std::sync::Arc::new(|| {}));
    let to = out.join("game.pogue");
    jobs.queue("copy", move |ctx| bundle::export(ctx, &rt, &[app], &to, bundle::Options::BUNDLE));
    crate::watch_job(jobs, true)
}

/// From here on this process takes the regular Pogue's folders for its own.
fn be_regular(out: &Path) {
    let mut c = Command::new("true");
    super::desktop_env(&mut c);
    let set: Vec<_> = c.get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect();
    for (k, v) in set {
        match v {
            Some(v) => std::env::set_var(k, v),
            None => std::env::remove_var(k),
        }
    }
    std::env::set_var("TMPDIR", out);
    paths::AS_REGULAR.store(true, Ordering::SeqCst);
}

#[repr(C)]
struct MountAttr {
    set: u64,
    clear: u64,
    propagation: u64,
    userns: u64,
}
const READ_ONLY: u64 = 1;
const RECURSIVE: libc::c_uint = 0x8000;

fn set(at: &Path, set: u64, clear: u64, flags: libc::c_uint) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let p = std::ffi::CString::new(at.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let a = MountAttr { set, clear, propagation: 0, userns: 0 };
    let r = unsafe { libc::syscall(libc::SYS_mount_setattr, libc::AT_FDCWD, p.as_ptr(), flags, &a as *const MountAttr, std::mem::size_of::<MountAttr>()) };
    if r == 0 { Ok(()) } else { Err(format!("{}: {}", at.display(), std::io::Error::last_os_error())) }
}

/// Make everything this process sees only readable, but for `out`, and make sure of it.
fn shut(out: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let out = out.canonicalize().map_err(|e| format!("{}: {e}", out.display()))?;
    crate::arcade::layer::own_view().map_err(|e| e.to_string())?;
    // (no program of the regular one's can be told anything by the network's sockets)
    if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let at = std::ffi::CString::new(out.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    if unsafe { libc::mount(at.as_ptr(), at.as_ptr(), std::ptr::null(), libc::MS_BIND, std::ptr::null()) } != 0 {
        return Err(format!("{}: {}", out.display(), std::io::Error::last_os_error()));
    }
    set(Path::new("/"), READ_ONLY, 0, RECURSIVE)?;
    set(&out, 0, READ_ONLY, 0)?;
    let text = std::fs::read_to_string("/proc/self/mountinfo").map_err(|e| e.to_string())?;
    let (mut seen, plain) = (0, util::unescaped);
    for l in text.lines() {
        let f: Vec<&str> = l.split(' ').collect();
        let (Some(at), Some(how)) = (f.get(4), f.get(5)) else { continue };
        seen += 1;
        if Path::new(&plain(at)) != out && !how.split(',').any(|o| o == "ro") {
            return Err(format!("{} can still be written to", plain(at)));
        }
    }
    if seen < 2 {
        return Err("what is mounted can't be read".into());
    }
    // tried, too, on each of its folders
    for d in super::regulars().iter().filter(|d| d.is_dir()) {
        let p = std::ffi::CString::new(d.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        if unsafe { libc::access(p.as_ptr(), libc::W_OK) } == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EROFS) {
            return Err(format!("{} can still be written to", d.display()));
        }
    }
    Ok(())
}
