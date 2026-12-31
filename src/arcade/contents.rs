//! Games and settings from the owner's desk (Pogue Manager): what is here, by the names the desk knows, and what it sends put in
//! place. A game comes as a .pogue bundle (bundle.rs), which the protocol crate has received and checked; `install` is called when
//! nobody plays, and gives up when somebody comes. No saves are taken from a bundle: visitors have their own.
use super::updates::Between;
use super::{Config, Place};
use crate::apps::App;
use crate::bundle::{self, Manifest};
use crate::consoles::{read_json, write_json, Console};
use crate::jobs::{self, Ctx};
use crate::netlimit::{Net, On};
use crate::runtime::Runtime;
use crate::settings::{Settings, State, Theme, PRIVILEGES};
use pogue_arcade_protocol::contents::{Contents, Got, Holding};
use pogue_arcade_protocol::message::{Game, Setting, Takes, Value};
use crate::{gamesdir, others, paths, play, util, wingames};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

struct Desk {
    between: Arc<Between>,
    wake: Box<dyn Fn() + Send + Sync>,
}

pub fn options(between: Arc<Between>, wake: impl Fn() + Send + Sync + 'static) -> Holding {
    Holding { dir: super::dir().join("bundles"), with: Arc::new(Desk { between, wake: Box::new(wake) }) }
}

impl Desk {
    /// The library reads what changed.
    fn news<T>(&self, done: T) -> T {
        self.between.news.store(true, Ordering::SeqCst);
        (self.wake)();
        done
    }
}

impl Contents for Desk {
    fn games(&self) -> Vec<Game> {
        games()
    }
    fn settings(&self) -> Vec<Setting> {
        settings()
    }
    fn install(&self, bundle: &Path, stop: &dyn Fn() -> bool) -> Got {
        let busy = || self.between.busy.load(Ordering::SeqCst);
        self.news(install(bundle, &busy, &|| stop() || busy()))
    }
    fn show(&self, id: &str, shown: bool) -> Result<(), String> {
        let done = show(id, shown);
        (self.wake)();
        done
    }
    fn remove(&self, id: &str) -> Result<(), String> {
        self.news(remove(id))
    }
    fn set(&self, name: &str, value: &Value) -> Result<(), String> {
        let done = set(&self.between, name, value);
        (self.wake)();
        done
    }
}

/// A game that came from a desk.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Sent {
    /// What it was in its bundle: the same one again isn't set up twice.
    item: (String, String, u64),
    title: String,
    size: u64,
    /// The folder made for it.
    folder: PathBuf,
    /// A Store package's own folder, in that one.
    package: PathBuf,
    /// It is out of the library, and not all of its folder could go.
    out: bool,
}

/// By their ids in the library.
type AllSent = BTreeMap<String, Sent>;

fn sent_file() -> PathBuf {
    super::dir().join("sent.json")
}

/// The library's name for a game's kind, as the desk knows it.
pub fn kind(a: &App) -> String {
    match a.other.as_ref() {
        None => "store".into(),
        Some(g) => match (Console::of(g.source), g.kind) {
            (Some(_), _) => g.source.key().into(),
            (_, Some(wingames::GameKind::Dos)) => "dos".into(),
            (_, Some(wingames::GameKind::Win3x)) => "win3x".into(),
            _ => "windows".into(),
        },
    }
}

/// What Pogue calls a game here.
pub fn title(a: &App) -> String {
    State::load().renamed.get(&a.name).cloned().unwrap_or_else(|| a.title().to_string())
}

/// Every game that could be played in arcade mode.
pub(super) fn all() -> Vec<App> {
    ours().into_iter().filter(|a| crate::playable::why(a).is_none()).collect()
}

/// And those whose files aren't there at the moment.
fn ours() -> Vec<App> {
    crate::net::lobby::library().into_iter().filter(|a| super::place_of(&a.id()) != Place::No).collect()
}

pub fn games() -> Vec<Game> {
    let (config, sent, renamed) = (Config::load(), read_json::<AllSent>(&sent_file()), State::load().renamed);
    ours().iter().map(|a| Game {
        id: a.id(),
        title: renamed.get(&a.name).cloned().unwrap_or_else(|| a.title().to_string()),
        kind: kind(a),
        size: sent.get(&a.id()).map_or(0, |s| s.size),
        // (one that can't be played isn't among those visitors see)
        shown: config.offers(&a.id()) && crate::playable::why(a).is_none(),
        sent: false,
    }).collect()
}

pub fn show(id: &str, shown: bool) -> Result<(), String> {
    let place = super::place_of(id);
    if place == Place::No {
        return Err("it can't be played in arcade mode".into()); // not translated: for the log
    }
    let mut c = Config::load();
    c.hidden.retain(|h| h != id);
    if shown && place == Place::Layer {
        super::layer::works()?;
    }
    if !shown {
        c.hidden.push(id.into());
    }
    c.save()
}

// -------------------------------------------------------------------------------------------------------------- settings

const THEMES: [(&str, Theme); 3] = [("system", Theme::System), ("light", Theme::Light), ("dark", Theme::Dark)];

/// Before the name of a console: how large the pictures of its games are.
const RESOLUTION: &str = "resolution.";
/// Before what games run on (netlimit::On): what those games may reach.
const RUNNER_NET: &str = "games_net.";

/// What the desk may set, how it is, and what it takes. Nothing here leads to a file or an address, or opens the lock.
pub fn settings() -> Vec<Setting> {
    let s = Settings::load();
    let on = |name: &str, on: bool| Setting { name: name.into(), value: Value::On(on), takes: Takes::OnOff };
    let one_of = |name: &str, is: &str, all: Vec<&str>| Setting { name: name.into(), value: Value::Text(is.into()), takes: Takes::OneOf(all.into_iter().map(String::from).collect()) };
    let languages = std::iter::once("").chain(crate::i18n::LANGUAGES.iter().map(|l| l.code)).collect();
    let theme = THEMES.iter().find(|t| t.1 == s.theme).map_or("system", |t| t.0);
    let mut all = vec![
        one_of("language", s.language.as_deref().unwrap_or(""), languages),
        one_of("theme", theme, THEMES.map(|t| t.0).to_vec()),
        on("reduce_motion", s.reduce_motion),
        on("live_tiles", s.live_tiles),
        on("fullscreen_games", s.fullscreen_games),
        on("tile_web", s.tile_web),
        on("playstation_saves_power", s.playstation_saves_power),
        on("playstation_circle", s.playstation_circle),
        on("spread_instances", s.spread_instances),
        on("heavy_instances", s.heavy_instances),
        on("tray_icon", s.tray_icon),
        on("ge_proton_by_default", s.ge_proton_by_default),
        one_of("games_net", s.games_net.key(), Net::ALL.map(Net::key).to_vec()),
        Setting { name: "gamertag".into(), value: Value::Text(s.gamertag.clone()), takes: Takes::Text { longest: util::GAMERTAG_MAX as u32 } },
    ];
    all.extend(PRIVILEGES.iter().map(|p| on(&format!("allow.{}", p.key), !s.denied.iter().any(|d| d == p.key))));
    all.extend(Console::ALL.into_iter().filter(|c| c.installed() && !c.sizes().is_empty())
        .map(|c| one_of(&format!("{RESOLUTION}{}", c.source().key()), c.setting_size(&s), c.sizes().iter().map(|x| x.0).collect())));
    // ("": as for all games)
    all.extend(On::all().filter(|o| o.is_here() || s.runner_net(*o).is_some())
        .map(|o| one_of(&format!("{RUNNER_NET}{}", o.key()), s.runner_net(o).map_or("", Net::key), [""].into_iter().chain(Net::ALL.map(Net::key)).collect())));
    let c = Config::load();
    all.extend(super::LOCK_TEXTS.iter().map(|t| Setting {
        name: format!("lock.{t}"),
        value: Value::Text(c.text(t).unwrap_or_default().into()),
        takes: Takes::Text { longest: super::LOCK_TEXT_MAX as u32 },
    }));
    all.push(on("play_together", c.together));
    all.push(on("ask_name", !c.names_not_asked));
    all.push(on("say_keep", !c.keep_not_asked));
    all.push(on("own_downloads", c.own_downloads));
    all.push(Setting { name: "session.close_after".into(), value: Value::Number(c.closes_after().into()), takes: Takes::Number { from: 0, to: super::CLOSE_AFTER_MAX.into() } });
    all.push(Setting { name: "lock.page".into(), value: Value::Text(c.page), takes: Takes::Text { longest: super::PAGE_MAX as u32 } });
    all
}

/// Set one in `s`. False: there is none of this name, or it doesn't take this.
fn set_in(s: &mut Settings, name: &str, value: &Value) -> bool {
    match (name, value) {
        ("language", Value::Text(l)) if l.is_empty() => s.language = None,
        ("language", Value::Text(l)) if crate::i18n::LANGUAGES.iter().any(|k| k.code == l) => s.language = Some(l.clone()),
        ("theme", Value::Text(t)) => match THEMES.iter().find(|k| k.0 == t) {
            Some(k) => s.theme = k.1,
            None => return false,
        },
        ("reduce_motion", Value::On(on)) => s.reduce_motion = *on,
        ("live_tiles", Value::On(on)) => s.live_tiles = *on,
        ("fullscreen_games", Value::On(on)) => s.fullscreen_games = *on,
        ("tile_web", Value::On(on)) => s.tile_web = *on,
        ("playstation_saves_power", Value::On(on)) => s.playstation_saves_power = *on,
        ("playstation_circle", Value::On(on)) => s.playstation_circle = *on,
        ("spread_instances", Value::On(on)) => s.spread_instances = *on,
        ("heavy_instances", Value::On(on)) => s.heavy_instances = *on,
        ("tray_icon", Value::On(on)) => s.tray_icon = *on,
        ("ge_proton_by_default", Value::On(on)) => s.ge_proton_by_default = *on,
        ("games_net", Value::Text(n)) => match Net::from_key(n) {
            Some(n) => s.games_net = n,
            None => return false,
        },
        (n, Value::Text(level)) if n.starts_with(RUNNER_NET) => match (On::from_key(&n[RUNNER_NET.len()..]), Net::from_key(level)) {
            (Some(on), net) if net.is_some() || level.is_empty() => s.set_runner_net(on, net),
            _ => return false,
        },
        (n, Value::Text(size)) if n.starts_with(RESOLUTION) => {
            let console = Console::ALL.into_iter().find(|c| c.source().key() == &n[RESOLUTION.len()..]);
            match console.and_then(|c| Some((c, c.sizes().into_iter().find(|x| x.0 == size)?.0))) {
                Some((c, size)) => c.set_setting_size(s, size),
                None => return false,
            }
        }
        ("gamertag", Value::Text(t)) => s.gamertag = util::clean_gamertag(t),
        (n, Value::On(on)) => match n.strip_prefix("allow.").and_then(|k| PRIVILEGES.iter().find(|p| p.key == k)) {
            Some(p) => {
                s.denied.retain(|d| d != p.key);
                if !on {
                    s.denied.push(p.key.into());
                }
            }
            None => return false,
        },
        _ => return false,
    }
    true
}

pub fn set(between: &Between, name: &str, value: &Value) -> Result<(), String> {
    if let (Some(t), Value::Text(text)) = (name.strip_prefix("lock.").filter(|t| super::LOCK_TEXTS.contains(t)), value) {
        let mut c = Config::load();
        c.set_text(t, text);
        return c.save();
    }
    if let ("lock.page", Value::Text(page)) = (name, value) {
        let mut c = Config::load();
        return if c.set_page(page) { c.save() } else { Err("that is no address of a page".into()) }; // not translated: for the log
    }
    if let ("play_together", Value::On(on)) = (name, value) {
        let mut c = Config::load();
        c.together = *on;
        return c.save();
    }
    if let ("say_keep", Value::On(on)) = (name, value) {
        let mut c = Config::load();
        c.keep_not_asked = !on;
        return c.save();
    }
    if let ("own_downloads", Value::On(on)) = (name, value) {
        let mut c = Config::load();
        c.own_downloads = *on;
        return c.save();
    }
    if let ("session.close_after", Value::Number(n)) = (name, value) {
        let mut c = Config::load();
        c.close_after = Some(u32::try_from(*n).map_err(|_| "that is no number of minutes")?); // not translated: for the log
        return c.save();
    }
    if let ("ask_name", Value::On(on)) = (name, value) {
        let mut c = Config::load();
        c.names_not_asked = !on;
        let r = c.save();
        super::log::player();
        return r;
    }
    let mut s = Settings::load();
    if !set_in(&mut s, name, value) {
        return Err("there is no such setting, or it doesn't take this".into()); // not translated: for the log
    }
    s.save();
    if name.starts_with("games_net") {
        crate::android::keep_out_soon();
    }
    super::log::player();
    // (the window has its own copy of them)
    between.settings.store(true, Ordering::SeqCst);
    Ok(())
}

/// What the desk may set, taken over into the window's copy.
pub fn take_over(s: &mut Settings) {
    for k in settings() {
        set_in(s, &k.name, &k.value);
    }
    // (a choice taken back for what isn't here any more is no longer among them)
    s.runners_net = Settings::load().runners_net;
}

// ----------------------------------------------------------------------------------------------------------------- games

/// Where a bundle is unpacked: beside the games, so that they only have to be moved.
fn unpacked() -> PathBuf {
    paths::games_dir().join(".from-desk")
}

/// Nothing half done stays.
struct Unpacked(PathBuf);

impl Drop for Unpacked {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key(i: &bundle::Item) -> (String, String, u64) {
    (i.console.clone().unwrap_or_else(|| i.kind.clone()), i.id.clone(), i.size)
}

/// `busy`: Pogue is used or does something itself.
pub fn install(file: &Path, busy: &dyn Fn() -> bool, stop: &dyn Fn() -> bool) -> Got {
    if busy() || stop() || jobs::QUEUE_BUSY.load(Ordering::SeqCst) || !play::all_alive().is_empty() {
        return Got::Later;
    }
    let Some(_work) = super::ready::work() else { return Got::Later };
    let mut m = match bundle::read(file) {
        Ok(m) => m,
        Err(e) => return Got::Failed(crate::i18n::to_english(&e)),
    };
    m.games.iter_mut().for_each(|g| (g.saves, g.progress) = (Vec::new(), None));
    // (never the desk's: a station has its own, brought up to date by itself)
    (m.runner, m.dosbox) = (None, None);
    let before = all();
    let ids: BTreeSet<String> = before.iter().map(|a| a.id()).collect();
    let sent: AllSent = read_json(&sent_file());
    let mut here = Vec::new();
    let mut new: Vec<(String, String)> = Vec::new();
    for g in &m.games {
        let k = key(g);
        let known = sent.iter().find(|(id, s)| s.item == k && !s.out && ids.contains(*id)).map(|(id, _)| id.clone())
            .or_else(|| before.iter().find(|a| g.kind == "store" && a.is_uwp() && g.package.as_ref().is_some_and(|p| p.eq_ignore_ascii_case(&a.name))).map(|a| a.id()));
        match known {
            Some(id) => here.push(id),
            None => new.push((g.id.clone(), g.title.clone())),
        }
    }
    if new.is_empty() {
        return if here.is_empty() { Got::Failed("no games are in it".into()) } else { Got::Games(here) }; // not translated: for the log
    }
    let rt = Runtime::current(&Settings::load());
    // (on a new computer the desk sends what games run on as well, and it may come after them)
    if m.games.iter().filter(|g| new.iter().any(|(id, _)| *id == g.id)).any(|g| g.console().map_or(!rt.installed(), |c| !c.has_program())) {
        return Got::Later;
    }
    let _ = std::fs::remove_dir_all(unpacked());
    let room = bundle::unpacked_size(file).and_then(|n| gamesdir::ready(&paths::games_dir()).and_then(|_| std::fs::create_dir_all(paths::games_dir()).map_err(|e| e.to_string())).map(|_| n));
    match room {
        // (and some to live on)
        Ok(n) if bundle::free_space(&paths::games_dir()).is_some_and(|f| f < n.saturating_add(1 << 30)) => return Got::NoRoom,
        Ok(_) => {}
        Err(e) => return Got::Failed(e),
    }
    let place = Unpacked(unpacked());
    if let Err(e) = bundle::unpack_without_saves(file, &m, &place.0, stop) {
        return if stop() { Got::Later } else { Got::Failed(e) };
    }
    let roots = Roots::read(&m, &place.0);
    let mut src = bundle::DirSource { root: place.0.clone() };
    let target = bundle::Target { saves: bundle::SavesPolicy::Skip, own_prefixes: true, ..Default::default() };
    let r = bundle::import_from(&Ctx::quiet(), &rt, &m, &mut src, &new, false, &[], &target);
    drop(place);
    let made = target.made.take();
    // (another copy of Pogue may have added a game meanwhile: only those in the places made here came)
    let came: Vec<(App, PathBuf)> = all().into_iter().filter(|a| !ids.contains(&a.id())).filter_map(|a| Some((place_of(&a)?, a))).map(|(p, a)| (a, p)).collect();
    let mut sent: AllSent = read_json(&sent_file());
    let mut got = Vec::new();
    for (a, at) in &came {
        let of = |g: &bundle::Item| made.places.iter().find(|(id, p)| *id == g.id && at.starts_with(real(p)));
        // (one that its console has installed is in the console's own folder)
        let own = || a.other.as_ref().and_then(|o| Console::of(o.source)).is_some_and(|c| r.is_ok() && at.starts_with(real(&c.own_data())));
        let is = |g: &&bundle::Item| new.iter().any(|(id, _)| *id == g.id) && matches(a, g);
        let found = m.games.iter().filter(is).find_map(|g| Some((g, of(g)?.1.clone()))).or_else(|| m.games.iter().find(is).filter(|_| own()).map(|g| (g, PathBuf::new())));
        let Some((g, to)) = found else { continue };
        // (nothing beside what was made here goes when it didn't work)
        let folder = if r.is_ok() { roots.folder(a, g).unwrap_or_default() } else { made.folders.iter().find(|f| **f == to).cloned().unwrap_or_default() };
        sent.insert(a.id(), Sent { item: key(g), title: a.title().into(), size: g.size, folder, package: a.source.clone().filter(|_| a.is_uwp()).unwrap_or_default(), out: false });
        got.push(a.id());
    }
    if let Err(e) = write_json(&sent_file(), &sent) {
        eprintln!("pogue: {e}");
    }
    if let Err(e) = r {
        got.iter().for_each(|id| { let _ = remove(id); });
        for f in &made.folders {
            if let Err(e) = crate::removal::delete_made(&rt, f, Some(f)) {
                eprintln!("pogue: {}", crate::i18n::to_english(&e));
            }
            // (a Store app's is in one with its title, which may hold others)
            if f.parent().is_some_and(gamesdir::is_in_one) {
                let _ = f.parent().map(std::fs::remove_dir);
            }
        }
        return Got::Failed(crate::i18n::to_english(&e));
    }
    // (the owner has chosen it: visitors aren't asked whether they trust it. At the desk's own Pogue the owner is)
    for (c, id) in came.iter().filter(|(a, _)| super::is_on() && got.contains(&a.id())).filter_map(|(a, _)| a.other.as_ref()).filter_map(|g| Some((Console::of(g.source)?, g.native_id()))) {
        if c.asks_first(id) {
            let _ = c.allow(id);
        }
    }
    super::ready::again(false);
    here.append(&mut got);
    Got::Games(here)
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.into())
}

/// Where a game is.
fn place_of(a: &App) -> Option<PathBuf> {
    Some(real(&match &a.other {
        None => a.source.clone().unwrap_or_else(|| a.app_dir.clone()),
        Some(o) => match Console::of(o.source) {
            Some(c) => c.known(o.native_id())?.path,
            None => wingames::load(o.native_id())?.exe,
        },
    }))
}

/// Whether a game that is new in the library is this one of the bundle.
fn matches(a: &App, g: &bundle::Item) -> bool {
    match (&a.other, g.kind.as_str()) {
        (None, "store") => g.package.as_ref().is_some_and(|p| p.eq_ignore_ascii_case(&a.name)),
        (Some(o), "console") => g.console.as_deref() == Some(o.source.key()),
        (Some(o), k) => o.is_windows() && k != "store" && a.title() == g.title,
        _ => false,
    }
}

/// Where each Windows game's program is in its folder.
struct Roots(BTreeMap<String, usize>);

impl Roots {
    fn read(m: &Manifest, at: &Path) -> Roots {
        let depth = |g: &bundle::Item| {
            let f = at.join(bundle::safe_relative(&g.dir)?).join("game.json");
            let g: wingames::WinGame = serde_json::from_slice(&std::fs::read(f).ok()?).ok()?;
            Some(g.exe.components().count())
        };
        Roots(m.games.iter().filter_map(|g| Some((g.id.clone(), depth(g)?))).collect())
    }

    /// The folder that was made for a game: what goes with it when it is removed.
    fn folder(&self, a: &App, g: &bundle::Item) -> Option<PathBuf> {
        let top = gamesdir::game_folder;
        let Some(o) = &a.other else { return a.source.as_deref().and_then(top) };
        if let Some(c) = Console::of(o.source) {
            return top(&c.known(o.native_id())?.path);
        }
        let exe = wingames::load(o.native_id())?.exe;
        exe.ancestors().nth(*self.0.get(&g.id)?).map(Path::to_path_buf)
    }
}

/// Remove a game that came from a desk, with its files.
pub fn remove(id: &str) -> Result<(), String> {
    let mut sent: AllSent = read_json(&sent_file());
    let Some(s) = sent.get(id).cloned() else { return Err("it didn't come from a desk".into()) }; // not translated: for the log
    let rt = Runtime::current(&Settings::load());
    // (another one may have its name here by now)
    let app = all().into_iter().find(|a| a.id() == id && !s.out);
    if let Some(a) = &app {
        if play::running(&a.play_key()).is_some() {
            return Err("it is running".into()); // not translated: for the log
        }
        let clear = crate::removal::clearing(a, a.other.as_ref().and_then(|o| Console::of(o.source)).map(|c| c.own_data()))?;
        let mut left = Vec::new();
        match &a.other {
            None => {
                crate::uwp::remove(&Ctx::quiet(), &rt, &crate::uwp::Data::main(), &a.name, Some(&clear), false, &mut left)?;
            }
            Some(o) => match Console::of(o.source) {
                Some(c) => {
                    // (asked again, it goes on with the rest)
                    left = c.remove(o.native_id(), true, true, &clear)?;
                }
                None => {
                    if let Some(g) = wingames::load(o.native_id()) {
                        g.remove();
                    }
                    others::remove_launcher(id);
                }
            },
        }
        if !left.is_empty() {
            return Err(left.join("; "));
        }
        let _ = std::fs::remove_file(paths::play_dir().join(format!("{}.json", a.play_key())));
    }
    sent.insert(id.into(), Sent { out: true, ..s.clone() });
    write_json(&sent_file(), &sent)?;
    // (games of one folder share it: the last one takes it along)
    let mine = !s.folder.as_os_str().is_empty() && !sent.iter().any(|(i, o)| i != id && (o.folder.starts_with(&s.folder) || s.folder.starts_with(&o.folder) && !o.folder.as_os_str().is_empty()));
    let real = s.folder.canonicalize().unwrap_or_default();
    let deep = |top: PathBuf, n: usize| top.canonicalize().ok().and_then(|t| real.strip_prefix(t).ok().map(|r| r.components().count() >= n)).unwrap_or(false);
    if mine && (gamesdir::is_in_one(&real) || deep(paths::default_prefix().parent().map(Path::to_path_buf).unwrap_or_default(), 3)) {
        // (what the owner has put in it stays. A Store game's is in one with its title, which may have another version in it)
        let list = if !s.package.as_os_str().is_empty() { Some(s.package.as_path()) } else { Some(real.as_path()).filter(|_| s.item.0 != "store") };
        if let Err(e) = crate::removal::delete_made(&rt, &real, list) {
            // (asked again, it goes on with that)
            return Err(e);
        }
    }
    sent.remove(id);
    write_json(&sent_file(), &sent)?;
    let mut c = Config::load();
    c.hidden.retain(|k| k != id);
    c.save()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_for_each_console() {
        let mut s = Settings::default();
        let text = |t: &str| Value::Text(t.into());
        for c in Console::ALL.into_iter().filter(|c| !c.sizes().is_empty()) {
            let name = format!("{RESOLUTION}{}", c.source().key());
            for (size, _) in c.sizes() {
                assert!(set_in(&mut s, &name, &text(size)));
                assert_eq!(c.setting_size(&s), size);
            }
            assert!(!set_in(&mut s, &name, &text("77")) && !set_in(&mut s, &name, &Value::On(true)));
            assert!(set_in(&mut s, &name, &text("auto")));
        }
        assert!(s.console_resolutions.is_empty());
        assert!(!set_in(&mut s, "resolution.toaster", &text("2")) && !set_in(&mut s, "resolution.flash", &text("2")));
    }

    #[test]
    fn what_is_on_or_off() {
        let mut s = Settings::default();
        for name in ["tile_web", "playstation_saves_power", "playstation_circle", "spread_instances", "heavy_instances", "ge_proton_by_default"] {
            assert!(set_in(&mut s, name, &Value::On(true)) && !set_in(&mut s, name, &Value::Number(1)));
        }
        assert!(s.tile_web && s.playstation_saves_power && s.playstation_circle && s.spread_instances && s.heavy_instances && s.ge_proton_by_default);
        assert!(set_in(&mut s, "spread_instances", &Value::On(false)) && !s.spread_instances);
        assert!(set_in(&mut s, "games_net", &Value::Text("lan".into())) && s.games_net == Net::Lan);
        assert!(!set_in(&mut s, "games_net", &Value::Text("some".into())) && !set_in(&mut s, "games_net", &Value::On(true)) && s.games_net == Net::Lan);
        assert!(set_in(&mut s, "games_net.psx", &Value::Text("none".into())) && s.net_on(On::Console(Console::Psx)) == Net::None && s.net_on(On::Android) == Net::Lan);
        assert!(set_in(&mut s, "games_net", &Value::Text("remote".into())) && s.games_net == Net::Remote && set_in(&mut s, "games_net", &Value::Text("lan".into())));
        assert!(!set_in(&mut s, "games_net.psx", &Value::Text("some".into())) && !set_in(&mut s, "games_net.other", &Value::Text("none".into())));
        assert!(set_in(&mut s, "games_net.psx", &Value::Text(String::new())) && s.runners_net.is_empty());
    }
}
