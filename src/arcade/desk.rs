//! This Pogue as the one of the owner's desk (Pogue Manager on the same computer): where games are added and tried before they go
//! to the stations. The desk starts it with these commands; a computer that is a station itself takes nothing this way.
use super::files::{self, list_at, of_console, reads};
use crate::consoles::{read_json, Console};
use crate::downloads::Entry;
use crate::jobs::{Ctx, Event};
use crate::net::parts;
use crate::net::proto::Part;
use crate::runtime::Runtime;
use crate::settings::Settings;
use crate::{android, github, ipc, knownapps, ps3, selfinstall, setup};
use pogue_arcade_protocol::contents::Got;
use pogue_arcade_protocol::files::{Look, Put};
use pogue_arcade_protocol::message::{FileKind, SharedFile};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// `pogue --desk-state`: what the desk has to know of this Pogue.
pub fn state() -> String {
    let s = Settings::load();
    serde_json::json!({ "version": selfinstall::VERSION, "station": super::is_on(), "own_prefixes": s.own_prefixes, "runner": Runtime::current(&s).installed() }).to_string()
}

/// `pogue --own-prefixes`: apps that are added from now on get a prefix of their own, so that each can be packed whole.
pub fn own_prefixes() -> Result<(), String> {
    if super::is_on() {
        return Err("this computer is a station".into()); // not translated: for the desk's log
    }
    let mut s = Settings::load();
    s.own_prefixes = true;
    s.save();
    if !Settings::load().own_prefixes {
        return Err("the setting couldn't be saved".into()); // not translated: for the desk's log
    }
    // (an open window has its own copy)
    ipc::changed();
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Came {
    sha256: String,
    size: u64,
    name: String,
    version: String,
    /// One of the owner's own, for a console.
    own: bool,
}

/// How a file went: a word for the desk, and why.
type Went = (&'static str, String);
const HERE: Went = ("here", String::new());

/// `pogue --take-files FOLDER`: put in place what lies there under its checksum, as the list `files.json` beside it says. What is
/// here already stays, whatever its version. The files there are used up.
pub fn take_files(dir: &Path) -> Result<(), String> {
    if super::is_on() {
        return Err("this computer is a station".into()); // not translated: for the desk's log
    }
    let mut all: Vec<Came> = read_json(&dir.join("files.json"));
    all.retain(|c| github::parse_sha256(&c.sha256).as_deref() == Some(c.sha256.as_str()) && dir.join(&c.sha256).is_file());
    all.sort_by_key(order);
    let of = all.len().max(1);
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = Ctx::watched(tx, Default::default());
    for (n, c) in all.iter().enumerate() {
        let (how, why) = one(&ctx, dir, c);
        println!("{}", serde_json::json!({ "sha256": c.sha256, "how": how, "why": why }));
        println!("progress {:.2}", (n + 1) as f32 / of as f32);
        rx.try_iter().filter_map(|(_, e)| if let Event::Line(l) = e { Some(l) } else { None }).for_each(|l| eprintln!("{l}"));
    }
    files::look_again();
    ipc::changed();
    Ok(())
}

/// The lists come before what is compared with them, wine-pogue before what it unpacks, and a console's runner before its files.
fn order(c: &Came) -> u8 {
    match c.name.as_str() {
        _ if c.own => 9,
        n if n.starts_with("list/") => 0,
        "knownapps" => 1,
        "wine-pogue" => 2,
        n if n.ends_with("/runtime") => 3,
        n if n.starts_with("live/") => 8,
        _ => 5,
    }
}

fn put(done: Result<(), String>) -> Went {
    match done {
        Ok(()) => ("done", String::new()),
        Err(e) => ("failed", crate::i18n::to_english(&e)),
    }
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let new = to.with_extension(format!("new{}", std::process::id()));
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new("/"))).and_then(|()| std::fs::copy(from, &new)).and_then(|_| std::fs::rename(&new, to)).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("{}: {e}", to.display())
    })
}

fn one(ctx: &Ctx, dir: &Path, c: &Came) -> Went {
    let file = dir.join(&c.sha256);
    let no = |why: &str| ("failed", why.to_string()); // (English: for the desk's log)
    if !github::sha256_file(&file).is_ok_and(|s| s == c.sha256) {
        return no("it is another file");
    }
    if c.own {
        return own(c, &file);
    }
    match c.name.split_once('/') {
        Some(("list", name)) => {
            let Some(to) = list_at(name) else { return no("there is no such list") };
            if !reads(name, &file) {
                return no("it doesn't read as a list");
            }
            if to.is_file() && reads(name, &to) {
                return HERE;
            }
            let done = put(copy(&file, &to));
            files::look_again();
            done
        }
        Some(("live", what)) => match ps3::left_of_desk(what) {
            Some(to) if to.is_file() => HERE,
            Some(_) if file.metadata().map_or(true, |m| m.len() > ps3::MOST) => no("it is too large"),
            Some(to) => put(copy(&file, &to).and_then(|()| if Console::Ps3.has_program() { ps3::use_left(what) } else { Ok(()) })),
            None => no("there is no such file"),
        },
        Some(("font", "cjk")) if c.sha256 == crate::ui::CJK_SHA256 => {
            let to = crate::ui::cjk_download();
            if to.is_file() { HERE } else { put(copy(&file, &to)) }
        }
        Some(("android", _)) => {
            if android::is_here(&c.sha256) {
                HERE
            } else if android::knows(&c.sha256) {
                put(android::lay(&c.sha256, &file))
            } else {
                no("it isn't in the list here")
            }
        }
        None if c.name == "knownapps" => {
            if knownapps::sha256().is_some() {
                return HERE;
            }
            put(std::fs::read(&file).map_err(|e| e.to_string()).and_then(|d| knownapps::take(&d)).map(|_| ()))
        }
        None if c.name == "electron" => {
            let rt = Runtime::current(&Settings::load());
            match setup::electron_version(&rt) {
                _ if !rt.installed() => no("wine-pogue isn't here"),
                Some(v) if !github::newer(&c.version, &v) => HERE,
                _ => put(setup::install_electron(&rt, &c.version, &file).map(|()| crate::given::keep("electron", &c.version, &c.sha256, &file))),
            }
        }
        // (Pogue itself isn't put in place by one that runs)
        None if c.name == "pogue" => HERE,
        _ => {
            let p = Part { name: c.name.clone(), version: c.version.clone(), sha256: c.sha256.clone(), size: c.size, ..Part::default() };
            if !parts::is_sound(&p) {
                return no("no file has such a name");
            }
            if parts::is_in_place(&p) {
                return HERE;
            }
            // (a console's file that lies ready is as good as in place: it is put there with the first game)
            if let Some((k, part)) = of_console(&c.name).filter(|(k, part)| *part != crate::consoles::RUNTIME && !k.has_program()) {
                let known = k.list_here().iter().any(|e| e.name == part && e.sha256 == c.sha256);
                return if known { put(crate::consoles::move_in(&file, &k.cache().join(&c.sha256))) } else { no("it isn't in the list here") };
            }
            match parts::put(ctx, dir, std::slice::from_ref(&p)).pop() {
                Some(why) => no(&crate::i18n::to_english(&why)),
                None if parts::is_in_place(&p) => ("done", String::new()),
                None => no("it has no place here"),
            }
        }
    }
}

fn own(c: &Came, file: &Path) -> Went {
    let f = SharedFile { sha256: c.sha256.clone(), size: c.size, name: c.name.clone(), version: c.version.clone(), kind: FileKind::Own };
    // (an older one never replaces what the console has)
    let has = of_console(&c.name).filter(|(k, _)| *k == Console::Ps3).and_then(|(k, _)| k.system_software());
    if super::own::look(&f) == Look::Here || has.is_some_and(|v| c.version.is_empty() || !github::newer(&c.version, &v)) {
        return HERE;
    }
    match super::own::take(&f, file) {
        Put::Done => ("done", String::new()),
        Put::Later => ("later", "what the console's games run on isn't here, or a game is running".into()),
        Put::NoRoom => ("failed", "there is no room".into()),
        Put::Wrong(e) | Put::Failed(e) => ("failed", crate::i18n::to_english(&e)),
    }
}

/// `pogue --take-game FILE`: add the games of a bundle, without anybody's saves. One that is here already stays as it is.
/// The ids they have here.
pub fn take_game(file: &Path) -> (&'static str, Vec<String>, String) {
    if super::is_on() {
        return ("failed", vec![], "this computer is a station".into()); // not translated: for the desk's log
    }
    let went = match super::contents::install(file, &|| false, &|| false) {
        Got::Games(ids) => ("done", ids, String::new()),
        Got::Later => ("later", vec![], "what it runs on isn't here, or a game is running".into()),
        Got::NoRoom => ("failed", vec![], "there is no room".into()),
        Got::Failed(e) => ("failed", vec![], e),
    };
    ipc::changed();
    went
}

/// What of a list these files are, for the checks the desk makes with the lists that are here: name, version and checksum.
pub fn listed() -> String {
    let mut out: Vec<(String, Entry)> = Vec::new();
    let read = |f: Option<PathBuf>| f.and_then(|f| std::fs::read_to_string(f).ok()).map(|t| crate::downloads::parse(&t, "999", false)).unwrap_or_default();
    out.extend(read(list_at("downloads.txt")).into_iter().map(|e| (e.name.clone(), e)));
    out.extend(crate::runners::list_here().into_iter().map(|e| (format!("{}{}", crate::runners::PLACE, e.name), e)));
    out.extend(android::list_here().into_iter().map(|e| (format!("{}{}", android::PLACE, e.name), e)));
    for c in Console::ALL {
        out.extend(c.list_here().into_iter().map(|e| (c.named(&e.name), e)));
    }
    let all: Vec<serde_json::Value> = out.into_iter().map(|(name, e)| serde_json::json!({ "name": name, "version": e.version, "sha256": e.sha256 })).collect();
    serde_json::to_string(&all).unwrap_or_default()
}

/// For the commands' output: one line of JSON.
pub fn said(went: (&'static str, Vec<String>, String)) -> String {
    serde_json::json!({ "how": went.0, "ids": went.1, "why": went.2 }).to_string()
}
