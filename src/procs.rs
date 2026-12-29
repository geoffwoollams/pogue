//! Finding a game's processes, for games another launcher starts (it hands the game to its own client and returns):
//! whether the game is running yet, when it has closed, and what to stop.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Proc {
    pub pid: i32,
    pub comm: String,
    /// The program's path (/proc/<pid>/exe), when it can be read.
    pub exe: Option<PathBuf>,
    /// Its first argument: for a Windows program under Wine, its Windows path ("C:\Games\X\x.exe").
    pub arg0: String,
    pub env: Vec<(String, String)>,
}

impl Proc {
    pub fn var(&self, k: &str) -> Option<&str> {
        self.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
}

/// This user's processes (others' can't be read), with their environment.
pub fn scan() -> Vec<Proc> {
    let me = std::process::id() as i32;
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/proc") else { return out };
    for e in rd.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() else { continue };
        if pid == me {
            continue;
        }
        let dir = e.path();
        let Ok(environ) = std::fs::read(dir.join("environ")) else { continue };
        let env = environ.split(|&b| b == 0).filter_map(|kv| {
            let s = String::from_utf8_lossy(kv);
            s.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))
        }).collect();
        let cmdline = std::fs::read(dir.join("cmdline")).unwrap_or_default();
        let arg0 = cmdline.split(|&b| b == 0).next().map(|a| String::from_utf8_lossy(a).to_string()).unwrap_or_default();
        let comm = std::fs::read_to_string(dir.join("comm")).unwrap_or_default().trim().to_string();
        let exe = std::fs::read_link(dir.join("exe")).ok();
        out.push(Proc { pid, comm, exe, arg0, env });
    }
    out
}

/// Launchers' own clients and Wine's helpers, which outlive the game or start before it: never the game.
const NOT_THE_GAME: &[&str] = &["steam", "steamwebhelper", "steam-runtime-l", "lutris", "heroic", "bottles", "bottles-cli",
                                "wineserver", "pogue", crate::paths::PROGRAM, "pogue-x86_64", "pogue-aarch64", "wine-uwp-gui", "umu-run", "xdg-open", "flatpak", "bwrap", "python3", "python",
                                "services.exe", "winedevice.exe", "plugplay.exe", "explorer.exe", "rpcss.exe", "svchost.exe",
                                "tabtip.exe", "conhost.exe", "start.exe", "winedbg.exe", "wineboot.exe", "rundll32.exe"];

/// The programs this user runs, but this one: their files.
pub fn programs() -> Vec<PathBuf> {
    let me = std::process::id().to_string();
    std::fs::read_dir("/proc").into_iter().flatten().flatten()
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) && e.file_name() != me.as_str())
        .filter_map(|e| std::fs::read_link(e.path().join("exe")).ok()).collect()
}

/// What tells a game's processes from the rest.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Matcher {
    /// Any of these environment variables set to the value (Steam's SteamAppId for its games).
    pub env: Vec<(String, String)>,
    /// A program inside one of these folders (a native game, or a Windows one run from a Linux path).
    pub dirs: Vec<PathBuf>,
    /// A Windows program in this prefix, outside C:\windows ...
    pub prefix: Option<PathBuf>,
    /// ... whose path names this folder (the game's own folder: the prefix may hold other games too).
    pub hint: Option<String>,
}

fn same_dir(a: &str, b: &Path) -> bool {
    a.trim_end_matches('/') == b.to_string_lossy().trim_end_matches('/')
}

/// A Windows path Wine was given on the Linux side ("Z:\home\u\Games\x.exe") as that Linux path.
fn unix_of(win: &str) -> Option<PathBuf> {
    let rest = win.strip_prefix("Z:").or_else(|| win.strip_prefix("z:"))?;
    Some(PathBuf::from(rest.replace('\\', "/")))
}

impl Matcher {
    pub fn is_empty(&self) -> bool {
        self.env.is_empty() && self.dirs.is_empty() && self.prefix.is_none()
    }

    pub fn matches(&self, p: &Proc) -> bool {
        if NOT_THE_GAME.iter().any(|n| p.comm.eq_ignore_ascii_case(n)) {
            return false;
        }
        let arg0 = p.arg0.to_lowercase();
        let base = arg0.rsplit(['\\', '/']).next().unwrap_or("");
        if NOT_THE_GAME.iter().any(|n| base == *n) {
            return false;
        }
        if self.env.iter().any(|(k, v)| p.var(k) == Some(v.as_str())) {
            return true;
        }
        let paths = [p.exe.clone(), Some(PathBuf::from(&p.arg0)), unix_of(&p.arg0)];
        if self.dirs.iter().any(|d| paths.iter().flatten().any(|x| x.is_absolute() && x.starts_with(d))) {
            return true;
        }
        if let Some(prefix) = &self.prefix {
            if p.var("WINEPREFIX").map(|w| same_dir(w, prefix)).unwrap_or(false)
                && arg0.ends_with(".exe") && !arg0.starts_with("c:\\windows\\") && !arg0.contains("\\windows\\system32\\") {
                return match &self.hint {
                    Some(h) => arg0.contains(&h.to_lowercase()),
                    None => true,
                };
            }
        }
        false
    }

    /// The pids of the game's processes now.
    pub fn find(&self, procs: &[Proc]) -> Vec<i32> {
        if self.is_empty() {
            return Vec::new();
        }
        procs.iter().filter(|p| self.matches(p)).map(|p| p.pid).collect()
    }

    /// The Wine prefixes the game's processes run in (to stop their wineserver too).
    pub fn prefixes(&self, procs: &[Proc]) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for p in procs.iter().filter(|p| self.matches(p)) {
            if let Some(w) = p.var("WINEPREFIX").or_else(|| p.var("STEAM_COMPAT_DATA_PATH")) {
                let w = PathBuf::from(w);
                let w = if w.join("pfx").is_dir() { w.join("pfx") } else { w };
                if !out.contains(&w) {
                    out.push(w);
                }
            }
        }
        out
    }
}

pub fn signal(pids: &[i32], sig: i32) {
    for &pid in pids {
        if pid > 1 {
            unsafe { libc::kill(pid, sig) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(comm: &str, arg0: &str, env: &[(&str, &str)]) -> Proc {
        Proc { pid: 2, comm: comm.into(), exe: None, arg0: arg0.into(), env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }

    #[test]
    fn matching() {
        let steam = Matcher { env: vec![("SteamAppId".into(), "13210".into())], ..Default::default() };
        assert!(steam.matches(&proc("UT3.exe", "C:\\x\\UT3.exe", &[("SteamAppId", "13210")])));
        assert!(!steam.matches(&proc("steam", "/usr/bin/steam", &[("SteamAppId", "13210")])));
        assert!(!steam.matches(&proc("other", "/x", &[("SteamAppId", "1")])));
        let lutris = Matcher { prefix: Some("/home/u/Games/mp3".into()), hint: Some("Max Payne 3".into()), ..Default::default() };
        assert!(lutris.matches(&proc("MaxPayne3.exe", "C:\\Games\\Max Payne 3\\MaxPayne3.exe", &[("WINEPREFIX", "/home/u/Games/mp3/")])));
        assert!(!lutris.matches(&proc("services.exe", "C:\\windows\\system32\\services.exe", &[("WINEPREFIX", "/home/u/Games/mp3")])));
        assert!(!lutris.matches(&proc("Other.exe", "C:\\Games\\Other\\Other.exe", &[("WINEPREFIX", "/home/u/Games/mp3")])));
        let native = Matcher { dirs: vec!["/home/u/Games/native".into()], ..Default::default() };
        assert!(native.matches(&proc("game", "/home/u/Games/native/bin/game", &[])));
        assert!(native.matches(&proc("game.exe", "Z:\\home\\u\\Games\\native\\game.exe", &[])));
        assert!(!native.matches(&proc("game", "/home/u/Games/native2/game", &[])));
    }
}
