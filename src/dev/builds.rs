//! The runners built on this computer. The repositories are only read: a build is packed as a release is, and put in place by
//! what puts releases in place.
use super::Choices;
use crate::consoles::{read_json, write_json, Console, RUNTIME};
use crate::downloads::{Entry, Installed};
use crate::jobs::Ctx;
use crate::{github, paths, runtime, util};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const ANDROID: &str = "android";
pub const WINE: &str = "wine";
const WAYDROID: &str = "waydroid-pogue";

/// What a runner is, for Settings and the command line.
pub struct Runner {
    pub key: &'static str,
    pub name: String,
    /// The version in place, or that there is none.
    pub used: String,
    /// The commit and date of the build here.
    pub local: Option<String>,
}

/// A build in a repository: what it is made of, each with its name in the archive.
struct Build {
    repository: PathBuf,
    files: Vec<(PathBuf, String)>,
    /// A released archive it goes over, for what a build alone hasn't.
    over: Option<PathBuf>,
    /// When it was made.
    at: i64,
}

/// One that was packed: what of, and as which file.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
struct Packed {
    of: String,
    version: String,
    sha256: String,
}

fn place() -> PathBuf {
    paths::gui_cache().join("local-builds")
}

pub fn date(at: i64) -> String {
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&at, &mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min)
}

/// The newest file's time and all their bytes.
fn newest(p: &Path, at: &mut i64, size: &mut u64) {
    let Ok(m) = p.symlink_metadata() else { return };
    if m.is_dir() {
        std::fs::read_dir(p).into_iter().flatten().flatten().for_each(|e| newest(&e.path(), at, size));
    } else {
        *at = (*at).max(m.mtime());
        *size += m.len();
    }
}

fn is_program(p: &Path) -> bool {
    p.is_file() && util::is_executable(p) && crate::arch::Arch::of_program(p) == Some(crate::arch::Arch::HERE)
}

/// The build for this console (or Android), if there is one.
fn find(key: &str) -> Option<Build> {
    let sources = Choices::load().sources()?;
    let (files, over, repository) = if key == ANDROID {
        let repository = sources.join(WAYDROID);
        let program = repository.join("target/x86_64-unknown-linux-gnu/release").join(WAYDROID);
        let packed = std::fs::read_dir(repository.join("dist")).ok()?.flatten().map(|e| e.path().join(format!("{WAYDROID}-x86_64.tar.xz"))).filter(|p| p.is_file())
            .max_by_key(|p| p.metadata().map(|m| m.mtime()).unwrap_or(0))?;
        (is_program(&program).then(|| vec![(program, WAYDROID.to_string())])?, Some(packed), repository)
    } else {
        let c = crate::others::Source::from_key(key).and_then(Console::of)?;
        let program = c.runner().program();
        let repository = sources.join(program);
        let made = repository.join("dist").join(program);
        let mut files = if made.is_dir() {
            is_program(&made.join(program)).then_some(())?;
            let mut all: Vec<_> = std::fs::read_dir(&made).ok()?.flatten().map(|e| (e.path(), e.file_name().to_string_lossy().to_string())).collect();
            all.sort();
            all
        } else {
            is_program(&made).then(|| vec![(made.clone(), program.to_string())])?
        };
        // (what lies beside the program in the repository belongs to it)
        for beside in ["sys", "mods"] {
            let p = repository.join("dist").join(beside);
            if !made.is_dir() && p.is_dir() {
                files.push((p, beside.to_string()));
            }
        }
        (files, None, repository)
    };
    let (mut at, mut size) = (0, 0);
    files.iter().for_each(|f| newest(&f.0, &mut at, &mut size));
    Some(Build { repository, files, over, at })
}

impl Build {
    /// What tells it from an earlier one.
    fn stamp(&self) -> String {
        self.files.iter().map(|f| &f.0).chain(&self.over).map(|p| {
            let (mut at, mut size) = (0, 0);
            newest(p, &mut at, &mut size);
            format!("{} {at} {size}", p.display())
        }).collect::<Vec<_>>().join("\n")
    }

    /// The commit it was most likely made of: the last one before it.
    fn commit(&self) -> String {
        let out = Command::new("git").arg("-C").arg(&self.repository).args(["log", "-1", "--format=%h", &format!("--before={}", self.at)])
            .env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null()).stderr(Stdio::null()).output();
        let said = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        if said.is_empty() { "no-commit".into() } else { said }
    }

    /// Pack it into `to`, named by its checksum, which is returned.
    fn pack(&self, to: &Path) -> Result<String, String> {
        let bad = |e: std::io::Error| format!("{}: {e}", to.display());
        let new = to.join(format!(".pack.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&new);
        std::fs::create_dir_all(&new).map_err(bad)?;
        let run = |c: &mut Command| {
            let out = c.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
            if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
        };
        let r = (|| {
            let (all, tar) = (new.join("all"), new.join("tar"));
            std::fs::create_dir(&all).map_err(bad)?;
            if let Some(o) = &self.over {
                run(Command::new("tar").arg("-xf").arg(o).arg("-C").arg(&all).arg("--no-same-owner"))?;
            }
            for (p, name) in &self.files {
                run(Command::new("cp").args(["-aL", "--reflink=auto", "--remove-destination", "-T", "--"]).arg(p).arg(all.join(name)))?;
            }
            // (Android's is read with xz's option, which a file that isn't of its kind stops)
            run(Command::new("tar").args(["-c", if self.over.is_some() { "-J" } else { "-z" }, "-f"]).arg(&tar).arg("-C").arg(&all).arg(".").env("XZ_OPT", "-0"))?;
            let sum = github::sha256_file(&tar)?;
            std::fs::rename(&tar, to.join(&sum)).map_err(bad)?;
            Ok(sum)
        })();
        let _ = std::fs::remove_dir_all(&new);
        r
    }
}

fn runners_folder(key: &str) -> PathBuf {
    if key == ANDROID { paths::gui_data().join("android") } else { crate::others::Source::from_key(key).and_then(Console::of).map(|c| c.dir()).unwrap_or_default() }
}
fn runners_cache(key: &str) -> PathBuf {
    if key == ANDROID { paths::gui_cache().join("android") } else { crate::others::Source::from_key(key).and_then(Console::of).map(|c| c.cache()).unwrap_or_default() }
}

/// The build here as something to put in place, packed if it wasn't yet. None: there is none, or the released one is wanted.
fn entry(key: &str) -> Option<Entry> {
    if Choices::load().released.contains(key) {
        return None;
    }
    let build = find(key)?;
    let note = place().join(format!("{key}.json"));
    let (of, cache) = (build.stamp(), runners_cache(key));
    let mut p: Packed = read_json(&note);
    let there = cache.join(&p.sha256).is_file() || Installed::load(runners_folder(key)).parts.get(RUNTIME).is_some_and(|i| i.sha256 == p.sha256);
    if p.of != of || p.sha256.is_empty() || !there {
        let _one = util::alone("local-builds");
        let sha256 = build.pack(&cache).map_err(|e| eprintln!("PogueDev: {}: {e}", build.repository.display())).ok()?;
        p = Packed { of, version: format!("local-{}-{}", build.commit(), date(build.at).replace(' ', "-")), sha256 };
        let _ = std::fs::create_dir_all(place());
        let _ = write_json(&note, &p);
    }
    Some(Entry { name: RUNTIME.into(), version: p.version, sha256: p.sha256, sources: Vec::new(), inside: crate::downloads::Inside::Unknown })
}

/// A list of downloads, with the build here in place of the released program.
pub fn with_local(key: &str, mut list: Vec<Entry>) -> Vec<Entry> {
    // (a test's list is the test's)
    if let Some(e) = entry(key) {
        list.retain(|l| l.name != RUNTIME);
        list.insert(0, e);
    }
    list
}

/// Put the builds here in place, where they are newer or there is none yet. Nothing is downloaded: what needs more than its
/// program, and what is to be the released one, waits to be told.
pub fn follow(ctx: &Ctx) -> Result<Vec<String>, String> {
    let mut new = Vec::new();
    for c in Console::ALL {
        let key = c.source().key();
        let needs_more = c.runner().parts().iter().any(|p| !p.optional && p.name != RUNTIME);
        if !c.installed() && needs_more {
            continue;
        }
        if let Some(e) = entry(key).filter(|e| !Installed::load(c.dir()).has(e)) {
            ctx.step(format!("{}: {}", c.name(), e.version));
            c.put_in_place(ctx, std::slice::from_ref(&e), !c.installed())?;
            new.push(format!("{} {}", c.name(), e.version));
        }
    }
    if crate::android::installed() {
        if let Some(e) = entry(ANDROID).filter(|e| !Installed::load(runners_folder(ANDROID)).has(e)) {
            ctx.step(format!("Android: {}", e.version));
            crate::android::put_local(ctx, &e, &runners_cache(ANDROID).join(&e.sha256))?;
            new.push(format!("Android {}", e.version));
        }
    }
    Ok(new)
}

/// wine-pogue's repository, when its build is to be used.
pub fn wine() -> Option<PathBuf> {
    let c = Choices::load();
    if c.released.contains(WINE) {
        return None;
    }
    let sources = c.sources()?;
    ["wine-uwp", "wine-pogue"].iter().map(|n| sources.join(n)).find(|d| runtime::usable_folder(d).is_ok())
}

/// Each runner, as it is.
pub fn all() -> Vec<Runner> {
    let c = Choices::load();
    let said = |b: &Build| format!("{}, {}", b.commit(), date(b.at));
    let one = |key: &'static str, name: String| {
        let used = Installed::load(runners_folder(key)).parts.get(RUNTIME).map(|p| p.version.clone());
        Runner { key, name, used: used.unwrap_or_else(|| "not installed".into()), local: find(key).as_ref().map(said) }
    };
    let settings = crate::settings::Settings::load();
    let rt = runtime::Runtime::current(&settings);
    let at = wine().map(|d| {
        let mut b = Build { at: 0, repository: d.clone(), files: Vec::new(), over: None };
        newest(&d.join("build/wine-root/usr/local/bin"), &mut b.at, &mut 0);
        b
    });
    let used = if rt.installed() { rt.wine_version().unwrap_or_default() } else { "not installed".into() };
    let mut all = vec![Runner { key: WINE, name: "wine-pogue".into(), used, local: at.as_ref().map(said) }];
    all.push(one(ANDROID, "Android".into()));
    all.extend(Console::ALL.into_iter().map(|c| one(c.source().key(), c.name().to_string())));
    all
}

/// Use the released one, or the build here.
pub fn choose(key: &str, released: bool) -> Result<(), String> {
    if key != WINE && key != ANDROID && crate::others::Source::from_key(key).and_then(Console::of).is_none() {
        return Err(format!("there is no runner {key}"));
    }
    Choices::change(|c| {
        if released { c.released.insert(key.into()); } else { c.released.remove(key); }
    })
}

/// Put the one that is chosen in place now, downloading it if it is the released one.
pub fn put(ctx: &Ctx, key: &str) -> Result<String, String> {
    match crate::others::Source::from_key(key).and_then(Console::of) {
        Some(c) => c.set_up(ctx),
        None if key == ANDROID => crate::android::set_up(ctx),
        None => Err("wine-pogue is put in place when its next game starts".into()),
    }
}
