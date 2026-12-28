//! What the runners besides wine-pogue (android.rs, consoles.rs) are downloaded with: a list in each one's repository
//! (one line each: name, version, SHA-256, the oldest Pogue it is for, where it is), files kept by their SHA-256 until
//! they are in place, and a record of what is.
//!
//! A name ending in `/arm64` is a file for ARM64 computers ("runtime/arm64" beside "runtime"): there it is read under the
//! name without that, and x86-64 ones never see it. The other lines are for both, but for the ones in X86_ONLY.
use crate::arch::Arch;
use crate::jobs::Ctx;
use crate::{github, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What is in place, by its name in the list.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Installed {
    #[serde(skip)]
    dir: PathBuf,
    pub parts: BTreeMap<String, Part>,
    /// Everything needed was put in place once.
    pub ready: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct Part {
    pub version: String,
    pub sha256: String,
}

impl Installed {
    fn file(&self) -> PathBuf {
        self.dir.join("installed.json")
    }
    /// What `dir` (a runner's folder) says is in place there.
    pub fn load(dir: PathBuf) -> Installed {
        let read = std::fs::read(dir.join("installed.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        Installed { dir, ..read }
    }
    pub fn save(&self) -> Result<(), String> {
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&self.dir).and_then(|_| util::write_atomic(&self.file(), &data)).map_err(|e| format!("{}: {e}", self.file().display()))
    }
    pub fn has(&self, e: &Entry) -> bool {
        self.parts.get(&e.name).is_some_and(|p| p.sha256 == e.sha256)
    }
    pub fn set(&mut self, e: &Entry) -> Result<(), String> {
        self.parts.insert(e.name.clone(), Part { version: e.version.clone(), sha256: e.sha256.clone() });
        self.save()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub sha256: String,
    pub sources: Vec<String>,
}

/// What is for x86-64 computers only, by its plain name: programs, and Android's system.
const X86_ONLY: [&str; 3] = ["runtime", "system", "vendor"];

/// The list's entries for a Pogue of this version on this kind of computer: for each name, the last line it can use.
pub fn parse(text: &str, pogue: &str, testing: bool) -> Vec<Entry> {
    parse_for(text, pogue, testing, Arch::HERE)
}

fn parse_for(text: &str, pogue: &str, testing: bool, arch: Arch) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut own: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [name, version, sha256, min, sources @ ..] = f.as_slice() else { continue };
        let sources: Vec<String> = sources.iter().filter(|s| testing || s.starts_with("https://") || is_sonys(s)).map(|s| s.to_string()).collect();
        if github::parse_sha256(sha256).is_none() || github::newer(min, pogue) {
            continue;
        }
        let name = &match (name.strip_suffix("/arm64"), arch) {
            (Some(_), Arch::X86_64) => continue,
            (Some(n), Arch::Aarch64) => {
                own.push(n);
                n
            }
            (None, Arch::Aarch64) if X86_ONLY.contains(name) || own.contains(name) => continue,
            (None, _) => name,
        };
        out.retain(|e| e.name != *name);
        out.push(Entry { name: name.to_string(), version: version.to_string(), sha256: sha256.to_lowercase(), sources });
    }
    out
}

/// Sony's own server for its console's software, which has no https: the checksum is what makes sure of the file, as of
/// every other one.
fn is_sonys(url: &str) -> bool {
    url.strip_prefix("http://").and_then(|u| u.split('/').next()).is_some_and(|host| host.ends_with(".ps3.update.playstation.net"))
}

pub fn entry<'a>(list: &'a [Entry], name: &str) -> Result<&'a Entry, String> {
    list.iter().find(|e| e.name == name).ok_or_else(|| t!("the list of downloads has no {name} for this Pogue", name))
}

pub fn stopped() -> String {
    t!("cancelled: what was downloaded is kept, and carries on from there next time").to_string()
}

/// The file with this entry's checksum: the one here already, or downloaded from the first source that gives it. One
/// cut short carries on where it stopped. `progress` gets the bytes there so far.
pub fn fetch(ctx: &Ctx, e: &Entry, cache: &Path, testing: bool, progress: &mut dyn FnMut(u64)) -> Result<PathBuf, String> {
    let dest = cache.join(&e.sha256);
    if dest.is_file() {
        if github::sha256_file(&dest)? == e.sha256 {
            return Ok(dest);
        }
        let _ = std::fs::remove_file(&dest);
    }
    std::fs::create_dir_all(cache).map_err(|err| format!("{}: {err}", cache.display()))?;
    let part = cache.join(format!("{}.part", e.sha256));
    let mut why = t!("nowhere to download it from").to_string();
    if crate::arcade::files::from() && e.sources.iter().all(|s| s.contains("://")) {
        use crate::arcade::files::{get, may_itself, Not};
        match get(&e.sha256, &part, &|| ctx.cancelled(), progress) {
            Ok(()) if github::sha256_file(&part)? == e.sha256 => {
                std::fs::rename(&part, &dest).map_err(|err| format!("{}: {err}", dest.display()))?;
                crate::given::came_from_desk(&e.sha256);
                return Ok(dest);
            }
            Err(Not::Stopped) => return Err(stopped()),
            Err(Not::Away) if may_itself() => {}
            _ => return Err(t!("{name} isn't at the owner's desk", name = e.name)),
        }
    }
    for url in &e.sources {
        // a line dropped a few times over a big file: carried on each time
        for attempt in 0..4 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(if testing { 0 } else { attempt * 2 }));
            }
            if ctx.cancelled() {
                return Err(stopped());
            }
            let before = part.metadata().map(|m| m.len()).unwrap_or(0);
            match fetch_from(ctx, url, &part, progress) {
                Ok(()) => {
                    if github::sha256_file(&part)? == e.sha256 {
                        std::fs::rename(&part, &dest).map_err(|err| format!("{}: {err}", dest.display()))?;
                        return Ok(dest);
                    }
                    // not the right file, or carried on from another one: from the start once, then the next source
                    let _ = std::fs::remove_file(&part);
                    why = t!("{url}: not the right file (its SHA-256 doesn't match)", url = place(url));
                    if before == 0 {
                        break;
                    }
                }
                Err(_) if ctx.cancelled() => return Err(stopped()),
                Err(err) => {
                    why = err;
                    // nothing came this time: another try gives the same
                    if part.metadata().map(|m| m.len()).unwrap_or(0) == before {
                        break;
                    }
                }
            }
            ctx.line(why.clone());
        }
    }
    Err(t!("couldn't download {name}: {why}", name = e.name, why))
}

/// Where a download comes from, for the player: the server and the file, not whose folder there it is in.
fn place(url: &str) -> String {
    match url.split_once("://").and_then(|(_, rest)| Some((rest.split_once('/')?.0, rest.rsplit_once('/')?.1))) {
        Some((server, file)) => format!("{server}: {file}"),
        None => url.to_string(),
    }
}

/// Download `url` to `part`, after what `part` has already.
fn fetch_from(ctx: &Ctx, url: &str, part: &Path, progress: &mut dyn FnMut(u64)) -> Result<(), String> {
    ctx.line(place(url));
    let mut have = part.metadata().map(|m| m.len()).unwrap_or(0);
    let mut reader: Box<dyn Read> = if let Some(p) = Path::new(url).is_absolute().then(|| Path::new(url)) {
        have = 0;
        let file = std::fs::File::open(p).map_err(|e| format!("{url}: {e}"))?; // not translated: a file's path and the system's error
        Box::new(file)
    } else {
        let mut req = github::agent(url).get(url);
        if have > 0 {
            req = req.set("Range", &format!("bytes={have}-"));
        }
        match req.call() {
            Ok(r) => {
                if r.status() != 206 {
                    have = 0; // the whole file again
                }
                Box::new(r.into_reader())
            }
            // everything was here already
            Err(ureq::Error::Status(416, _)) if have > 0 => return Ok(()),
            // (the error itself starts with the whole address)
            Err(e) => return Err(t!("download failed: {url}: {e}", url = place(url), e = e.to_string().trim_start_matches(url).trim_start_matches(": "))),
        }
    };
    let mut out = std::fs::OpenOptions::new().create(true).write(true).append(have > 0).truncate(have == 0).open(part)
        .map_err(|e| format!("{}: {e}", part.display()))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut last = Instant::now();
    progress(have);
    loop {
        if ctx.cancelled() {
            return Err(stopped());
        }
        let n = reader.read(&mut buf).map_err(|e| t!("download interrupted: {e}", e))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", part.display()))?;
        have += n as u64;
        if last.elapsed().as_millis() > 100 {
            progress(have);
            last = Instant::now();
        }
    }
    progress(have);
    Ok(())
}

pub fn free_space(p: &Path) -> Option<u64> {
    let there = p.ancestors().find(|a| a.exists())?;
    let c = std::ffi::CString::new(there.as_os_str().as_encoded_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_from() {
        assert_eq!((place("https://github.com/Somebody/packs/archive/1b2f.tar.gz").as_str(), place("/srv/a").as_str()), ("github.com: 1b2f.tar.gz", "/srv/a"));
    }

    #[test]
    fn each_computer_gets_its_own_files() {
        let sha = |c: &str| c.repeat(64);
        let old = format!("runtime v1 {} 0 https://x/x86\npatches p1 {} 0 https://x/p\nsystem s1 {} 0 https://x/s\n", sha("a"), sha("b"), sha("c"));
        let new = format!("runtime/arm64 v2 {} 0 https://x/arm\n{old}patches/arm64 p2 {} 0 https://x/q\n", sha("d"), sha("e"));
        let of = |text: &str, a: Arch| parse_for(text, "0.9.0", false, a).into_iter().map(|e| (e.name, e.version)).collect::<BTreeMap<_, _>>();
        let map = |l: &[(&str, &str)]| l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<BTreeMap<_, _>>();
        // the ARM64 lines change nothing for x86-64 computers
        assert_eq!(of(&old, Arch::X86_64), map(&[("runtime", "v1"), ("patches", "p1"), ("system", "s1")]));
        assert_eq!(of(&new, Arch::X86_64), of(&old, Arch::X86_64));
        // an ARM64 one never gets an x86-64 program, whatever is there and in whatever order; what is for both, it does
        assert_eq!(of(&old, Arch::Aarch64), map(&[("patches", "p1")]));
        assert_eq!(of(&new, Arch::Aarch64), map(&[("runtime", "v2"), ("patches", "p2")]));
    }

    #[test]
    fn the_last_line_this_pogue_can_use() {
        let (a, b, c) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
        let text = format!("# comment\n\nsystem v1 {a} 0 https://x/1\nsystem v2 {b} 0.8.0 https://x/2 http://plain/2\nsystem v3 {c} 9.0 https://x/3\n\
                            vendor v1 nothash 0 https://x/v\nshort v1\n");
        let l = parse(&text, "0.8.0", false);
        assert_eq!(l, vec![Entry { name: "system".into(), version: "v2".into(), sha256: b, sources: vec!["https://x/2".into()] }]);
        assert_eq!(parse(&text, "0.7.0", false)[0].version, "v1");
        assert_eq!(parse(&text, "0.8.0", true)[0].sources.len(), 2);
        // plain http only from the one server that has nothing else
        let a = "a".repeat(64);
        let l = parse(&format!("firmware 4.93 {a} 0 http://dus01.ps3.update.playstation.net/PS3UPDAT.PUP http://x/ps3.update.playstation.net http://ps3.update.playstation.net.x/a\n"), "0.8.0", false);
        assert_eq!(l[0].sources, ["http://dus01.ps3.update.playstation.net/PS3UPDAT.PUP"]);
    }
}
