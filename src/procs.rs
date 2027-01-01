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
    /// Its second: for a script, the script's path.
    pub arg1: String,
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
        let mut args = cmdline.split(|&b| b == 0).map(|a| String::from_utf8_lossy(a).to_string());
        let (arg0, arg1) = (args.next().unwrap_or_default(), args.next().unwrap_or_default());
        let comm = std::fs::read_to_string(dir.join("comm")).unwrap_or_default().trim().to_string();
        let exe = std::fs::read_link(dir.join("exe")).ok();
        out.push(Proc { pid, comm, exe, arg0, arg1, env });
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
    /// This very program (one in a folder that holds much else, /usr/bin say).
    pub exes: Vec<PathBuf>,
    /// A Windows program in this prefix, outside C:\windows ...
    pub prefix: Option<PathBuf>,
    /// ... whose path names this folder (the game's own folder: the prefix may hold other games too).
    pub hint: Option<String>,
}

/// A folder that holds far more than one game: the system's programs, or the home folder or one above it.
fn shared(dir: &Path, home: &Path) -> bool {
    const SYSTEM: [&str; 11] = ["/bin", "/sbin", "/usr", "/usr/bin", "/usr/sbin", "/usr/games", "/usr/local", "/usr/local/bin",
                                "/usr/local/sbin", "/usr/local/games", "/opt"];
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    SYSTEM.iter().any(|s| dir == Path::new(s)) || home.starts_with(dir) || real(home).starts_with(dir)
        || [".local/bin", "bin"].iter().any(|b| dir == home.join(b))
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
    /// A game's folder, `program` in it when that is known: a folder that holds much else counts only by the program itself.
    pub fn folder(&mut self, dir: &Path, program: Option<&Path>, home: &Path) {
        if !shared(dir, home) {
            self.dirs.push(dir.to_path_buf());
        } else if let Some(p) = program {
            self.exes.push(p.to_path_buf());
            // (what /proc names is where a link leads)
            if let Some(real) = p.canonicalize().ok().filter(|r| r != p) {
                self.exes.push(real);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.env.is_empty() && self.dirs.is_empty() && self.exes.is_empty() && self.prefix.is_none()
    }

    /// Whether the process is one of `exes`.
    fn is_program(&self, p: &Proc, paths: &[Option<PathBuf>]) -> bool {
        self.exes.iter().any(|e| {
            // a script runs in its interpreter, which has it as its second argument and is called after it (15 bytes of that)
            let script = || Path::new(&p.arg1) == e && e.file_name().is_some_and(|n| {
                let n = n.as_encoded_bytes();
                p.comm.as_bytes() == &n[..n.len().min(15)]
            });
            paths.iter().flatten().any(|x| x == e) || script()
        })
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
        if self.is_program(p, &paths) || self.dirs.iter().any(|d| paths.iter().flatten().any(|x| x.is_absolute() && x.starts_with(d))) {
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

/// The wineserver that what runs in this prefix really uses: the one running there, or the one named by what runs there.
pub fn wineserver_of(procs: &[Proc], prefix: &Path) -> Option<PathBuf> {
    let there = |p: &&Proc| p.var("WINEPREFIX").is_some_and(|w| same_dir(w, prefix))
        || p.var("STEAM_COMPAT_DATA_PATH").is_some_and(|w| Path::new(w).join("pfx") == prefix);
    let running = procs.iter().filter(there).filter(|p| p.comm == "wineserver").filter_map(|p| p.exe.clone());
    let named = procs.iter().filter(there).filter_map(|p| {
        p.var("WINESERVER").map(PathBuf::from).or_else(|| Some(Path::new(p.var("WINELOADER")?).parent()?.join("wineserver")))
    });
    running.chain(named).find(|w| w.is_absolute() && w.is_file())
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
        Proc { pid: 2, comm: comm.into(), exe: None, arg0: arg0.into(), arg1: String::new(), env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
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

    #[test]
    fn shared_folders_match_the_program_only() {
        let home = Path::new("/home/player");
        for dir in ["/usr/bin", "/usr/games", "/usr/local/bin", "/opt", "/bin", "/", "/home", "/home/player"] {
            let program = Path::new(dir).join("pogue-test-kites");
            let mut m = Matcher::default();
            m.folder(Path::new(dir), Some(&program), home);
            assert!(m.dirs.is_empty() && !m.is_empty(), "{dir}");
            let at = program.to_str().unwrap();
            assert!(m.matches(&proc("pogue-test-kite", at, &[])), "{dir}");
            assert!(!m.matches(&proc("other", &format!("{}/other", dir.trim_end_matches('/')), &[])), "{dir}");
        }
        let mut m = Matcher::default();
        m.folder(Path::new("/usr/games"), Some(Path::new("/usr/games/pogue-test-kites")), home);
        let mut script = proc("pogue-test-kite", "/bin/sh", &[]);
        script.arg1 = "/usr/games/pogue-test-kites".into();
        assert!(m.matches(&script));
        script.comm = "vim".into();
        assert!(!m.matches(&script));
        let mut none = Matcher::default();
        none.folder(Path::new("/usr/bin"), None, home);
        assert!(none.is_empty());
        let mut own = Matcher::default();
        own.folder(Path::new("/opt/kites"), Some(Path::new("/opt/kites/kites")), home);
        assert!(own.exes.is_empty() && own.matches(&proc("helper", "/opt/kites/lib/helper", &[])));
    }

    #[test]
    fn the_prefixes_own_wineserver() {
        let dir = std::env::temp_dir().join(format!("pogue-test-ws-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ws = dir.join("wineserver");
        std::fs::write(&ws, "").unwrap();
        let prefix = Path::new("/p/x");
        let mut running = proc("wineserver", "wineserver", &[("WINEPREFIX", "/p/x/")]);
        running.exe = Some(ws.clone());
        assert_eq!(wineserver_of(&[running.clone()], prefix), Some(ws.clone()));
        assert_eq!(wineserver_of(&[running], Path::new("/p/y")), None);
        let loader = dir.join("wine");
        let game = proc("a.exe", "a.exe", &[("WINEPREFIX", "/p/x"), ("WINELOADER", loader.to_str().unwrap())]);
        assert_eq!(wineserver_of(&[game], prefix), Some(ws));
        let _ = std::fs::remove_dir_all(dir);
    }
}
