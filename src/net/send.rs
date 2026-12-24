//! Sending games to another Pogue: a job. The games are gathered as for a .pogue bundle (with whole prefixes and
//! saves, as the receiver can take them), offered, and once accepted (and paired, the first time) sent file by file,
//! each with its SHA-256. A connection cut off is made again for a few minutes, and the transfer goes on where it stopped.
use super::identity::{self, hex, unhex, Identity};
use super::proto::{self, Decision, Extra, FileEntry, Hello, Msg, Offer, OfferGame, Want};
use super::receive::{my_hello, compatible, CHUNK};
use super::wire::{Channel, MAX_PAYLOAD};
use super::{clean_title, Peer};
use crate::apps::App;
use crate::arcade::log::{self, What};
use crate::bundle::{self, Entry, Options, Plan};
use crate::jobs::{Ctx, UiEvent};
use crate::runtime::{Runtime, RunnerKind};
use sha2::Digest;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// What to send, and where.
pub struct Request {
    pub peer: Peer,
    pub apps: Vec<App>,
    /// Send the games' saves too.
    pub saves: bool,
    /// Send only their saves (the receiver has the games).
    pub saves_only: bool,
    /// This computer's name, as the receiver shows it.
    pub name: String,
}

/// How long to keep trying when the connection is cut off.
const RECONNECT_FOR: Duration = Duration::from_secs(300);

pub(super) enum Stop {
    Cut(String),
    Fatal(String),
}

impl From<String> for Stop {
    fn from(e: String) -> Self {
        Stop::Cut(e)
    }
}

/// Connect to the peer (each address it was found at), as the Pogue discovery found: its key must be the one announced.
pub(super) fn connect(id: &Identity, peer: &Peer, me: &str) -> Result<(Channel, Hello), String> {
    let mut last = t!("{name} can't be reached", name = peer.name).to_string();
    for a in &peer.addrs {
        if !super::reach::near(a.ip()) {
            continue;
        }
        match Channel::connect(*a, id, Duration::from_secs(8)) {
            Ok(mut ch) => {
                if identity::fingerprint(&ch.remote) != peer.id {
                    return Err(t!("{name} answered with another key than it announced: not sending", name = peer.name));
                }
                ch.set_timeout(Duration::from_secs(60));
                let trusted = identity::is_trusted(&ch.remote);
                ch.send_json(&Msg::Hello(my_hello(me, trusted)))?;
                let theirs = match ch.recv_json::<Msg>(proto::HELLO_LIMIT)? {
                    Msg::Hello(h) => h,
                    _ => return Err("no hello".into()),
                };
                if !compatible(&my_hello("", false), &theirs) {
                    return Err(t!("{name} has a Pogue too old or too new to receive from this one: update both", name = peer.name));
                }
                return Ok((ch, theirs));
            }
            Err(e) => last = format!("{a}: {e}"),
        }
    }
    Err(last)
}

/// A small picture for the offer: the game's icon, at most 128 pixels a side.
pub(super) fn small_icon(p: &Path) -> String {
    let Ok(img) = image::open(p) else { return String::new() };
    let img = img.thumbnail(128, 128);
    let mut png = Vec::new();
    if img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).is_err() || png.len() > proto::ICON_BYTES {
        return String::new();
    }
    hex(&png)
}

/// The game's picture: its icon, else its square logo.
pub(super) fn icon_of(a: &App) -> Option<std::path::PathBuf> {
    if let Some(id) = a.id().strip_prefix("win:") {
        let g = crate::wingames::load(id)?;
        return Some(g.icon()).filter(|p| p.is_file());
    }
    [a.square_image.clone(), a.icon.clone()].into_iter().flatten().find(|p| p.is_file())
}

fn dir_size(d: &Path) -> u64 {
    crate::saves::size_and_newest(d).0
}

/// The offer, from the plan of everything that could be sent.
fn make_offer(transfer: &str, req: &Request, plan: &Plan, theirs: &Hello) -> Offer {
    let settings = crate::settings::Settings::load();
    let mut games = Vec::new();
    let mut needs = std::collections::BTreeSet::new();
    for item in &plan.manifest.games {
        let Some(a) = req.apps.iter().find(|a| a.id() == format!("win:{}", item.id) || (a.is_uwp() && a.name == item.id)) else { continue };
        let (saves, newest) = if item.kind == "store" {
            if req.saves || req.saves_only { crate::saves::size_and_newest(&a.data_dir) } else { (0, 0) }
        } else {
            (item.saves.iter().map(|s| s.size).sum(), item.saves.iter().map(|s| s.newest).max().unwrap_or(0))
        };
        let g = a.id().strip_prefix("win:").and_then(crate::wingames::load);
        let runner = if item.kind == "store" {
            crate::play::runner_for(&settings, a).kind
        } else {
            Runtime::current(&settings).kind
        };
        if let Some(k) = runner {
            needs.insert(k.key().to_string());
        }
        games.push(OfferGame {
            id: item.id.clone(),
            kind: item.kind.clone(),
            title: item.title.clone(),
            size: if req.saves_only { 0 } else { item.size.saturating_sub(saves) },
            saves,
            saves_newest: newest,
            icon: icon_of(a).map(|p| small_icon(&p)).unwrap_or_default(),
            package: item.package.clone(),
            version: item.version.clone(),
            exe: g.as_ref().and_then(|g| g.exe.file_name().map(|n| n.to_string_lossy().to_string())),
            exe_sha256: g.as_ref().and_then(|g| g.exe_hash.as_ref().map(|h| h.sha256.clone())),
            runner: runner.map(|k| k.key().to_string()),
            dosbox: item.kind == "dos",
        });
    }
    // the runner (only a complete one, and only if none is there) and DOSBox-X the other side hasn't, should it need
    // them: never one for another kind of computer
    let mut runners = Vec::new();
    let mut dosbox = None;
    if !req.saves_only && theirs.same_kind(crate::arch::Arch::HERE) {
        for k in &needs {
            if theirs.runners.iter().filter_map(|k| RunnerKind::from_key(k)).any(|k| k.complete()) || theirs.runners.contains(k) {
                continue;
            }
            if let Some(kind) = RunnerKind::from_key(k).filter(|k| k.complete() && k.installed()) {
                let rt = Runtime::runner(kind);
                runners.push(Extra { kind: k.clone(), version: rt.version().unwrap_or_default(), size: dir_size(&kind.dir()) });
            }
        }
        let own = crate::paths::uwp_data().join("dosbox-x");
        if !theirs.dosbox && games.iter().any(|g| g.dosbox) && own.join("bin/dosbox-x").is_file() {
            dosbox = Some(Extra { kind: "dosbox-x".into(), version: String::new(), size: dir_size(&own) });
        }
    }
    Offer { transfer: transfer.to_string(), what: if req.saves_only { "saves" } else { "games" }.into(), games, runners, dosbox }
}

/// Wait for the receiver's decision (it says "wait" while its player decides).
fn decision(ctx: &Ctx, ch: &mut Channel) -> Result<Decision, Stop> {
    loop {
        if ctx.cancelled() {
            let _ = ch.send_json(&Msg::Cancel { reason: t!("cancelled").into() });
            return Err(Stop::Fatal(t!("Cancelled").into()));
        }
        match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Wait => continue,
            Msg::Decision(d) => return Ok(d),
            Msg::Cancel { reason } => return Err(Stop::Fatal(clean_title(&reason))),
            _ => return Err(Stop::Fatal("a decision expected".into())),
        }
    }
}

/// Ask the player here for the code shown on the other computer (None: they cancelled).
fn ask_code(ctx: &Ctx, transfer: &str, peer: &str, tries: u32, wrong: bool) -> Option<String> {
    let (tx, rx): (Sender<Option<String>>, _) = std::sync::mpsc::channel();
    ctx.ui(UiEvent::NetAskCode { transfer: transfer.to_string(), peer: peer.to_string(), tries, wrong, reply: tx });
    loop {
        if ctx.cancelled() {
            return None;
        }
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(c) => return c,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(_) => {}
        }
    }
}

/// Pairing, on the sending side: the code typed here, up to the tries the receiver allows.
fn pair_sender(ctx: &Ctx, ch: &mut Channel, id: &Identity, transfer: &str, peer: &str) -> Result<(), Stop> {
    let mut wrong = false;
    let mut tries = 3;
    loop {
        ctx.step(t!("Type the code {name} shows", name = peer));
        let Some(code) = ask_code(ctx, transfer, peer, tries, wrong) else {
            let _ = ch.send_json(&Msg::Cancel { reason: t!("cancelled").into() });
            return Err(Stop::Fatal(t!("Cancelled").into()));
        };
        let (pake, mine) = super::pair::start(&code, true, &id.public, &ch.remote);
        ch.send_json(&Msg::Pake { msg: hex(&mine) })?;
        let theirs = match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Pake { msg } => unhex(&msg).ok_or_else(|| Stop::Fatal(t!("The other computer sent something it shouldn't have").into()))?,
            Msg::Cancel { reason } => return Err(Stop::Fatal(clean_title(&reason))),
            _ => return Err(Stop::Fatal("pairing expected".into())),
        };
        let keys = pake.finish(&theirs).map_err(Stop::Fatal)?;
        let hash = ch.hash.clone();
        ch.send_json(&Msg::Proof { mac: hex(&keys.proof(&hash)) })?;
        match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Paired { ok: true, mac, trust, .. } => {
                if !keys.check(&hash, &unhex(&mac).unwrap_or_default()) {
                    return Err(Stop::Fatal(t!("{name} couldn't prove it's the computer the code came from", name = peer)));
                }
                if trust {
                    identity::trust(&ch.remote, peer);
                }
                ctx.ui(UiEvent::NetPaired { transfer: transfer.to_string(), ok: true, tries });
                return Ok(());
            }
            Msg::Paired { ok: false, tries: left, .. } => {
                tries = left;
                wrong = true;
                if left == 0 {
                    ctx.ui(UiEvent::NetPaired { transfer: transfer.to_string(), ok: false, tries: 0 });
                    return Err(Stop::Fatal(t!("the pairing code was typed wrong three times").into()));
                }
            }
            Msg::Cancel { reason } => return Err(Stop::Fatal(clean_title(&reason))),
            _ => return Err(Stop::Fatal("a pairing answer expected".into())),
        }
    }
}

/// The plan of what goes, as the receiver chose: the games it wants whole, the saves of those it has, the runner and
/// DOSBox-X it asked for.
fn chosen_plan(rt: &Runtime, req: &Request, d: &Decision, theirs: &Hello, offer: &Offer) -> Result<Plan, String> {
    let want = |a: &App| {
        let id = a.id().strip_prefix("win:").map(str::to_string).unwrap_or_else(|| a.name.clone());
        d.games.iter().find(|(g, _)| *g == id).map(|(_, w)| *w).unwrap_or(Want::None)
    };
    let whole: Vec<App> = req.apps.iter().filter(|a| want(a) == Want::All && !req.saves_only).cloned().collect();
    let saves: Vec<App> = req.apps.iter().filter(|a| want(a) == Want::Saves || (req.saves_only && want(a) == Want::All)).cloned().collect();
    let mut plan = Plan::default();
    if !whole.is_empty() {
        plan = bundle::plan(rt, &whole, Options { saves: req.saves && theirs.can("saves"), prefixes: theirs.can("prefix"), saves_only: false, clean: false })?;
    }
    if !saves.is_empty() && theirs.can("saves-only") {
        let p = bundle::plan(rt, &saves, Options { saves: true, prefixes: false, saves_only: true, clean: false })?;
        plan.manifest.games.extend(p.manifest.games);
        plan.entries.extend(p.entries);
    }
    if let Some(k) = d.runners.first().and_then(|k| RunnerKind::from_key(k)).filter(|k| offer.runners.iter().any(|r| r.kind == k.key())) {
        let version = Runtime::runner(k).version().unwrap_or_default();
        plan.manifest.runner = Some(bundle::add_part(&mut plan, &k.dir(), &format!("runner/{}/", k.key()), k.key(), &version));
    }
    if d.dosbox && offer.dosbox.is_some() {
        let own = crate::paths::uwp_data().join("dosbox-x");
        plan.manifest.dosbox = Some(bundle::add_part(&mut plan, &own, "dosbox/", "dosbox-x", ""));
    }
    plan.manifest.format = 1;
    plan.manifest.made_by = format!("Pogue {}", crate::selfinstall::VERSION);
    Ok(plan)
}

/// A file's list entry.
pub(super) fn entry_of(e: &Entry, p: &str) -> FileEntry {
    match e {
        Entry::File(f) => {
            let m = std::fs::metadata(f).ok();
            FileEntry { p: p.to_string(), s: m.as_ref().map(|m| m.len()).unwrap_or(0), m: m.as_ref().map(|m| m.mode() & 0o777).unwrap_or(0o644),
                        t: m.as_ref().map(|m| m.mtime()).unwrap_or(0), d: false }
        }
        Entry::Bytes(b) => FileEntry { p: p.to_string(), s: b.len() as u64, m: 0o644, t: super::now() as i64, d: false },
        Entry::Dir => FileEntry { p: p.to_string(), d: true, m: 0o755, ..Default::default() },
    }
}

/// Send one file from `from`: its contents (compressed where that helps and the receiver can take it), then its SHA-256.
fn send_file(ch: &mut Channel, i: u32, e: &Entry, f: &FileEntry, from: u64, compress: bool, gentle: bool, sent: &mut u64, total: u64, ctx: &Ctx,
             last: &mut Instant) -> Result<(), Stop> {
    ch.send_json(&Msg::File { i, from })?;
    let mut hash = sha2::Sha256::new();
    let mut reader: Box<dyn Read> = match e {
        Entry::File(p) => Box::new(std::fs::File::open(p).map_err(|e| Stop::Fatal(format!("{}: {e}", p.display())))?),
        Entry::Bytes(b) => Box::new(std::io::Cursor::new(b.clone())),
        Entry::Dir => return Ok(()),
    };
    let mut buf = vec![0u8; CHUNK];
    let mut at = 0u64;
    let compressible = compress && !Path::new(&f.p).extension().map(|x| x.to_string_lossy().to_lowercase())
        .is_some_and(|x| ["png", "jpg", "jpeg", "ogg", "mp3", "mp4", "webm", "wmv", "bik", "bk2", "zip", "7z", "rar", "gz", "xz", "cab",
                          "appx", "msix", "xnb", "wma", "m4a", "opus", "flac", "zst"].contains(&x.as_str()));
    let mut z = if compressible { zstd::bulk::Compressor::new(3).ok() } else { None };
    while at < f.s {
        if ctx.cancelled() {
            return Err(Stop::Fatal(t!("Cancelled").into()));
        }
        let want = ((f.s - at) as usize).min(CHUNK);
        let mut got = 0;
        while got < want {
            let k = reader.read(&mut buf[got..want]).map_err(|e| Stop::Fatal(format!("{}: {e}", f.p)))?;
            if k == 0 {
                return Err(Stop::Fatal(t!("{file} changed while it was being sent", file = f.p)));
            }
            got += k;
        }
        let chunk = &buf[..got];
        hash.update(chunk);
        let start = at;
        at += got as u64;
        if at <= from {
            continue;
        }
        // only what's past `from` goes
        let chunk = &chunk[(from.saturating_sub(start)) as usize..];
        // for testing (debug builds): a byte changed on the way
        #[cfg(debug_assertions)]
        let flipped: Vec<u8>;
        #[cfg(debug_assertions)]
        let chunk = if std::env::var("POGUE_TEST_EVIL").as_deref() == Ok("hash") && start == 0 && !chunk.is_empty() {
            flipped = chunk.iter().enumerate().map(|(k, b)| if k == 0 { b ^ 1 } else { *b }).collect();
            &flipped[..]
        } else {
            chunk
        };
        let packed = z.as_mut().and_then(|z| z.compress(chunk).ok()).filter(|p| p.len() <= MAX_PAYLOAD && p.len() < chunk.len() * 9 / 10);
        match packed {
            Some(p) => ch.send_data(&p, true)?,
            None => {
                for piece in chunk.chunks(MAX_PAYLOAD) {
                    ch.send_data(piece, false)?;
                }
            }
        }
        *sent += chunk.len() as u64;
        // (the match goes first)
        if gentle && somebody_plays() {
            std::thread::sleep(Duration::from_secs_f64(chunk.len() as f64 / WHILE_PLAYING));
        }
        // for testing (debug builds): the connection cut once, this far in
        #[cfg(debug_assertions)]
        if let Some(n) = std::env::var("POGUE_TEST_CUT_AFTER").ok().and_then(|v| v.parse::<u64>().ok()) {
            static CUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if *sent > n && !CUT.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return Err(Stop::Cut("cut for testing".into()));
            }
        }
        if last.elapsed() > Duration::from_millis(250) {
            *last = Instant::now();
            ctx.progress(Some((*sent as f64 / total.max(1) as f64).min(1.0) as f32));
        }
    }
    ch.send_json(&Msg::End { i, sha256: hex(&hash.finalize()) })?;
    Ok(())
}

/// How fast a game goes to somebody invited while one is played here (bytes a second).
const WHILE_PLAYING: f64 = 2e6;

/// Whether a game is running here, looked at every other second.
fn somebody_plays() -> bool {
    static SEEN: std::sync::Mutex<Option<(Instant, bool)>> = std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap();
    match *seen {
        Some((t, plays)) if t.elapsed() < Duration::from_secs(2) => plays,
        _ => {
            let plays = !crate::play::all_running().is_empty();
            *seen = Some((Instant::now(), plays));
            plays
        }
    }
}

/// After Ready: the file list, then the files the receiver hasn't, then any it asks for again.
pub(super) fn send_files(ctx: &Ctx, ch: &mut Channel, plan: &Plan, files: &[FileEntry], compress: bool, gentle: bool) -> Result<(), Stop> {
    loop {
        match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Ready => break,
            Msg::Wait => continue,
            Msg::Cancel { reason } => return Err(Stop::Fatal(clean_title(&reason))),
            _ => return Err(Stop::Fatal("ready expected".into())),
        }
    }
    #[allow(unused_mut)]
    let mut files = files.to_vec();
    // for testing (debug builds): a sender that lies about its files
    #[cfg(debug_assertions)]
    match std::env::var("POGUE_TEST_EVIL").as_deref() {
        Ok("path") => files.push(FileEntry { p: "folders/0/../../../../evil.sh".into(), s: 4, m: 0o755, t: 0, d: false }),
        Ok("top") => files.push(FileEntry { p: "home/.bashrc".into(), s: 4, m: 0o644, t: 0, d: false }),
        Ok("size") => files.push(FileEntry { p: "folders/0/huge.bin".into(), s: 50 << 30, m: 0o644, t: 0, d: false }),
        _ => {}
    }
    let files = &files[..];
    ch.send_json(&Msg::Files { manifest: Box::new(plan.manifest.clone()), files: files.to_vec() })?;
    let (done, partial) = match ch.recv_json::<Msg>(proto::FILES_LIMIT)? {
        Msg::Have { done, partial } => (done, partial),
        Msg::Cancel { reason } => return Err(Stop::Fatal(clean_title(&reason))),
        _ => return Err(Stop::Fatal("have expected".into())),
    };
    let done: std::collections::HashSet<u32> = done.into_iter().collect();
    let partial: std::collections::HashMap<u32, u64> = partial.into_iter().collect();
    let mut todo: Vec<(u32, u64)> = files.iter().enumerate().filter(|(i, f)| !f.d && !done.contains(&(*i as u32)))
        .map(|(i, f)| (i as u32, partial.get(&(i as u32)).copied().filter(|p| *p <= f.s).unwrap_or(0))).collect();
    let total: u64 = files.iter().filter(|f| !f.d).map(|f| f.s).sum();
    let mut sent: u64 = files.iter().enumerate().filter(|(i, f)| !f.d && done.contains(&(*i as u32))).map(|(_, f)| f.s).sum::<u64>()
        + todo.iter().map(|(_, from)| *from).sum::<u64>();
    let mut last = Instant::now();
    if !done.is_empty() || !partial.is_empty() {
        ctx.line(format!("{} files already there, {} partly", done.len(), partial.len()));
    }
    ctx.step(t!("Sending"));
    for _round in 0..3 {
        for (i, from) in &todo {
            let (e, _) = &plan.entries[*i as usize];
            send_file(ch, *i, e, &files[*i as usize], *from, compress, gentle, &mut sent, total, ctx, &mut last)?;
        }
        ch.send_json(&Msg::Done)?;
        let bad = loop {
            match ch.recv_json::<Msg>(proto::FILES_LIMIT)? {
                Msg::Verify { bad } => break bad,
                Msg::Wait => continue,
                Msg::Cancel { reason } => return Err(Stop::Fatal(clean_title(&reason))),
                _ => return Err(Stop::Fatal("verify expected".into())),
            }
        };
        if bad.is_empty() {
            ctx.progress(Some(1.0));
            return Ok(());
        }
        ctx.line(format!("{} files to send again", bad.len()));
        todo = bad.into_iter().filter(|i| (*i as usize) < files.len() && !files[*i as usize].d).map(|i| (i, 0)).collect();
        for (i, _) in &todo {
            sent = sent.saturating_sub(files[*i as usize].s);
        }
    }
    Err(Stop::Fatal(t!("files kept arriving wrong").into()))
}

/// Tells the owner of a computer in arcade mode what is sent from it, and at its end whether that worked.
struct Told {
    to: String,
    games: Vec<String>,
    sent: bool,
}

impl Told {
    fn new(to: &str, games: Vec<String>) -> Told {
        games.iter().for_each(|g| log::tell(What::SendingGame { to: to.into(), game: g.clone() }));
        Told { to: to.into(), games, sent: false }
    }
}

impl Drop for Told {
    fn drop(&mut self) {
        for game in std::mem::take(&mut self.games) {
            let to = self.to.clone();
            log::tell(if self.sent { What::GameSent { to, game } } else { What::GameNotSent { to, game } });
        }
    }
}

pub fn run(ctx: &Ctx, rt: &Runtime, id: Identity, req: Request) -> Result<String, String> {
    let peer = req.peer.name.clone();
    ctx.step(t!("Connecting to {name}", name = peer));
    let (mut ch, theirs) = connect(&id, &req.peer, &req.name)?;
    let transfer = hex(&identity::random::<16>());
    ctx.step(t!("Gathering the games' files"));
    // everything that could go, for the offer's sizes
    let opts = Options { saves: (req.saves || req.saves_only) && theirs.can("saves"), prefixes: theirs.can("prefix"), saves_only: req.saves_only, clean: false };
    if req.saves_only && !theirs.can("saves-only") {
        return Err(t!("{name}'s Pogue can't take saves on their own: update it", name = peer));
    }
    let all = bundle::plan(rt, &req.apps, opts)?;
    #[allow(unused_mut)]
    let mut offer = make_offer(&transfer, &req, &all, &theirs);
    #[cfg(debug_assertions)]
    match std::env::var("POGUE_TEST_EVIL").as_deref() {
        Ok("offer-big") => offer.games[0].title = "x".repeat(5 << 20),
        Ok("offer-many") => offer.games = std::iter::repeat_n(offer.games[0].clone(), 500).collect(),
        Ok("offer-title") => offer.games[0].title = "Evil\u{202e}\n<b>\x1b[31m".into(),
        _ => {}
    }
    drop(all);
    ctx.step(t!("Waiting for {name} to accept", name = peer));
    ch.send_json(&Msg::Offer(offer.clone()))?;
    ch.set_timeout(Duration::from_secs(60));
    let d = match decision(ctx, &mut ch) {
        Ok(d) => d,
        Err(Stop::Fatal(e)) | Err(Stop::Cut(e)) => return Err(e),
    };
    if !d.accept {
        let why = clean_title(&d.reason);
        return Err(if why.is_empty() { t!("{name} declined", name = peer).into() } else { t!("{name} declined: {reason}", name = peer, reason = why).into() });
    }
    ctx.step(t!("Gathering the games' files"));
    let plan = chosen_plan(rt, &req, &d, &theirs, &offer)?;
    if d.pair {
        match pair_sender(ctx, &mut ch, &id, &transfer, &peer) {
            Ok(()) => {}
            Err(Stop::Fatal(e)) | Err(Stop::Cut(e)) => return Err(e),
        }
    }
    let mut told = Told::new(&peer, if req.saves_only { Vec::new() } else { plan.manifest.games.iter().map(|g| g.title.clone()).collect() });
    let files: Vec<FileEntry> = plan.entries.iter().map(|(e, p)| entry_of(e, p)).collect();
    let compress = theirs.can("zstd");
    let started = Instant::now();
    let mut ch = Some(ch);
    loop {
        let r = match ch.as_mut() {
            Some(c) => send_files(ctx, c, &plan, &files, compress, false),
            None => Err(Stop::Cut(String::new())),
        };
        match r {
            Ok(()) => break,
            Err(Stop::Fatal(e)) => {
                if let Some(c) = ch.as_mut() {
                    let _ = c.send_json(&Msg::Cancel { reason: e.clone() });
                }
                return Err(e);
            }
            Err(Stop::Cut(e)) => {
                // connect again and offer the same transfer: the receiver takes it up where it stopped
                if !e.is_empty() {
                    ctx.line(format!("The connection was cut off: {e}"));
                }
                ctx.step(t!("Connecting to {name} again", name = peer));
                ctx.progress(None);
                let since = Instant::now();
                ch = None;
                while ch.is_none() {
                    if ctx.cancelled() {
                        return Err(t!("Cancelled").into());
                    }
                    if since.elapsed() > RECONNECT_FOR {
                        return Err(t!("{name} can't be reached any more", name = peer));
                    }
                    std::thread::sleep(Duration::from_secs(3));
                    if let Ok((mut c, _)) = connect(&id, &req.peer, &req.name) {
                        if c.send_json(&Msg::Offer(offer.clone())).is_err() {
                            continue;
                        }
                        match decision(ctx, &mut c) {
                            Ok(d2) if d2.accept => ch = Some(c),
                            Ok(d2) => return Err(t!("{name} declined: {reason}", name = peer, reason = clean_title(&d2.reason))),
                            Err(Stop::Fatal(e)) => return Err(e),
                            Err(Stop::Cut(_)) => {}
                        }
                    }
                }
            }
        }
    }
    told.sent = true;
    let size: u64 = files.iter().map(|f| f.s).sum();
    ctx.line(format!("Sent {} in {:.0} s", crate::util::human_size(size), started.elapsed().as_secs_f64()));
    let n = plan.manifest.games.len();
    Ok(tn!(n, "Sent {n} game to {name}", "Sent {n} games to {name}", name = peer))
}
