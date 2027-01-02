//! Several players at one computer, each with a console of their own: a game started 2 to 4 times at once, side by side on
//! one screen or spread over several. The players meet through the game's own LAN, System Link or link cable menu.
//!
//! The first console is the one the player always has (`data`). The others have lasting folders of their own beside it
//! (`data-2` ...), with their own saves and their own console identity. What is large or was downloaded isn't there twice:
//! it is a link to the first one's, or, where a console changes it, a copy.
//!
//! The windows are held by `pogue --share-screens` (share.rs), which gets what to start from here.
use crate::consoles::{launch_args, overlay_env, read_json, write_json, Console, Controller, Known, Options, Players, KEYBOARD};
use crate::netlimit;
use crate::{controllers, play, util};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The most that can play at one computer.
pub const MOST: usize = 4;
/// The time they have to write their saves when they are asked to end.
pub const STOP_WAIT: Duration = Duration::from_secs(20);
/// Set for `--run`: start the game for the players chosen for it. Where the library's window is ("x,y"), or nothing.
pub const SEVERAL_VAR: &str = "POGUE_SEVERAL";
/// For testing: a program to hold the windows in place of Pogue's own.
const TEST_SHARE_VAR: &str = "POGUE_TEST_SHARE";
/// The option that keeps a runner to the controllers it is given.
pub const ONLY_PLAYERS: &str = "--only-players";

// ------------------------------------------------------------------------------------------ computers that aren't found

/// The computers typed into the settings, as the runners take them ("" when there are none), or what is wrong.
pub fn peers(typed: &str) -> Result<String, String> {
    let mut all: Vec<String> = Vec::new();
    // (or as an Arabic or a Chinese keyboard has them)
    for one in typed.split([',', '،', '，', '、']).map(str::trim).filter(|p| !p.is_empty()) {
        if one.contains(char::is_whitespace) {
            return Err(t!("“{address}”: put a comma between two computers", address = one));
        }
        if one.matches(':').count() > 1 {
            return Err(t!("“{address}”: only IPv4 addresses (like 192.168.1.20) and names can be used", address = one));
        }
        let (host, port) = one.split_once(':').map_or((one, None), |(h, p)| (h, Some(p)));
        if port.is_some_and(|p| !p.chars().all(|c| c.is_ascii_digit()) || p.parse::<u16>().unwrap_or(0) == 0) {
            return Err(t!("“{address}”: the port after the colon is a number from 1 to 65535", address = one));
        }
        let digits = !host.is_empty() && host.chars().all(|c| c.is_ascii_digit() || c == '.');
        let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let good = if digits { host.parse::<std::net::Ipv4Addr>().is_ok() } else { host.len() <= 253 && host.trim_end_matches('.').split('.').all(label) };
        if !good {
            return Err(if digits { t!("“{address}” isn't a whole address: it has four numbers from 0 to 255, like 192.168.1.20", address = one) }
                       else { t!("“{address}” isn't an address or a computer's name", address = one) });
        }
        if !all.iter().any(|a| a == one) {
            all.push(one.to_string());
        }
    }
    Ok(all.join(","))
}

/// The settings that name them, for a runner that knows what that is.
pub fn peers_set(c: Console, s: &crate::settings::Settings) -> Option<String> {
    let all = peers(&s.lan_peers).ok().filter(|p| !p.is_empty())?;
    knows(c, "lan_peers").then(|| format!("lan_peers={all}"))
}

/// What the players of a network game see this computer's `player` as (1 to 4): the gamertag, with a number for the others,
/// for a runner that takes a name. None leaves it to the runner, which has names of its own.
pub fn name_set(c: Console, player: usize) -> Option<String> {
    let mut own = plain(&super::consoles::gamertag());
    // (a visitor's in other letters: each computer still has a name of its own)
    if own.is_empty() && crate::arcade::is_on() {
        own = plain(&crate::arcade::suggested_name());
    }
    let name = numbered(&own, player)?;
    knows(c, "player_name").then(|| format!("player_name={name}"))
}

/// A console's names have the letters A to Z only: accents go, and what has no such letter is left out.
fn plain(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        // (its small letter is two characters, an i and a dot)
        let c = if c == 'İ' { 'I' } else { c };
        let upper = c.is_uppercase();
        let base = match c.to_lowercase().next().unwrap_or(c) {
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' => "ae",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ĥ' | 'ħ' => "h",
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
            'ĵ' => "j",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
            'œ' => "oe",
            'ŕ' | 'ŗ' | 'ř' => "r",
            'ß' => "ss",
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
            'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
            'þ' => "th",
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
            'ŵ' => "w",
            'ý' | 'ÿ' | 'ŷ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            _ => {
                out.extend(Some(c).filter(|c| c.is_ascii_alphanumeric() || *c == ' '));
                continue;
            }
        };
        if upper {
            out.push_str(&(base[..1].to_uppercase() + &base[1..]));
        } else {
            out.push_str(base);
        }
    }
    crate::util::clean_gamertag(&out)
}

/// "Kiri", "Kiri 2", "Kiri 3": never longer than a gamertag may be.
fn numbered(name: &str, player: usize) -> Option<String> {
    if name.is_empty() || player < 2 {
        return Some(name.to_string()).filter(|n| !n.is_empty());
    }
    let end = format!(" {player}");
    let kept: String = name.chars().take(crate::util::GAMERTAG_MAX - end.len()).collect();
    Some(kept.trim_end().to_string() + &end)
}

/// Whether the runner that is here has this among its settings (an older one would refuse it). Options are listed there
/// too, some with their dashes.
pub fn knows(c: Console, what: &str) -> bool {
    c.command().arg("settings").stdin(Stdio::null()).output().is_ok_and(|o| lists(&o.stdout, what))
}

fn lists(settings: &[u8], what: &str) -> bool {
    let plain = |n: &str| n.trim_start_matches('-').replace('-', "_");
    let all: Vec<serde_json::Value> = serde_json::from_slice(settings).unwrap_or_default();
    all.iter().filter_map(|s| s["name"].as_str()).any(|n| plain(n) == plain(what))
}

// ---------------------------------------------------------------------------------------------------- the data folders

/// Caches this small are copied, so that a console doesn't start with none.
const SEED: u64 = 256 << 20;
/// Of an installed game, files up to this size are copied (a game changes its small ones), as long as they aren't too much
/// together, and larger ones are links.
const SMALL: u64 = 128 << 10;
const SMALL_ALL: u64 = 64 << 20;
/// The room a console's passing files can take, when it isn't known from the first one's.
const PASSING: u64 = 1 << 30;

impl Console {
    /// The data folder of the console with this number.
    pub fn data_of(self, n: usize) -> PathBuf {
        if n < 2 { self.data() } else { self.place().join(format!("data-{n}")) }
    }
    /// Those that are there, the first one's before the others.
    pub fn all_data(self) -> Vec<PathBuf> {
        std::iter::once(self.data()).chain((2..=MOST).map(|n| self.data_of(n)).filter(|d| d.is_dir())).collect()
    }
    /// How many can play its games at this computer, each with a console of their own (1: it isn't offered).
    pub fn most_instances(self, s: &crate::settings::Settings) -> usize {
        if self.runner().is_heavy() && !s.heavy_instances { 1 } else { self.runner().most_instances() }
    }
}

/// Make another player's console ready for a game: its data folder `own` has what it can from the first one's (`main`).
/// `busy`: another of the console's games is running, whose caches change.
fn prepare(c: Console, main: &Path, own: &Path, k: &Known, busy: bool) -> std::io::Result<()> {
    let r = c.runner();
    std::fs::create_dir_all(own)?;
    for same in r.linked() {
        link(&main.join(same), &own.join(same))?;
    }
    for cache in r.copied().iter().filter(|_| !busy) {
        seed(&main.join(cache), &own.join(cache))?;
    }
    if !busy {
        r.fill(main, own, k)?;
    }
    Ok(())
}

/// The same for a visitor in arcade mode, whose game gets nothing that is also the owner's: copies in place of links.
pub fn for_a_visitor(c: Console, k: &Known) -> std::io::Result<()> {
    APART.store(true, std::sync::atomic::Ordering::Relaxed);
    prepare(c, &c.dir().join("data"), &c.data(), k, false)
}

/// The same in a folder that is thrown away afterwards: where the game is there.
pub fn aside(c: Console, k: &Known, data: &Path) -> std::io::Result<Known> {
    prepare(c, &c.data(), data, k, false)?;
    Ok(inside(c, k, data))
}

/// Set in a process whose data folders share no file with the first one's.
static APART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn apart() -> bool {
    APART.load(std::sync::atomic::Ordering::Relaxed)
}

/// Throw away what another player's console wrote for the time it ran, which the games make again.
fn clear(c: Console, main: &Path, own: &Path) {
    // (never the first one's, should a folder be a link to it)
    if own.canonicalize().ok().is_none_or(|o| main.canonicalize().is_ok_and(|m| m == o)) {
        return;
    }
    for f in c.runner().passing().iter().map(|f| own.join(f)).filter(|f| f.symlink_metadata().is_ok_and(|m| m.is_dir())) {
        let _ = std::fs::remove_dir_all(f);
    }
}

/// `own` is `main`: one folder for both. One that has something of its own in it stays.
fn link(main: &Path, own: &Path) -> std::io::Result<()> {
    if apart() {
        return if main.is_dir() { whole(main, own) } else { Ok(()) };
    }
    std::fs::create_dir_all(main)?;
    match own.symlink_metadata() {
        Ok(m) if m.is_symlink() => {
            if std::fs::read_link(own)? == main {
                return Ok(());
            }
            std::fs::remove_file(own)?;
        }
        Ok(_) if std::fs::remove_dir(own).is_err() => return Ok(()),
        _ => {}
    }
    std::fs::create_dir_all(own.parent().unwrap_or(own))?;
    std::os::unix::fs::symlink(main, own)
}

/// `own` begins as a copy of `main`, a cache, unless that is too large.
fn seed(main: &Path, own: &Path) -> std::io::Result<()> {
    if own.symlink_metadata().is_ok() || !main.is_dir() || size_of([main.to_path_buf()]) > SEED {
        return Ok(());
    }
    let new = own.with_extension(format!("new.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(own.parent().unwrap_or(own))?;
    let done = copy(main, &new).and_then(|_| std::fs::rename(&new, own));
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    done
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for f in std::fs::read_dir(from)?.flatten() {
        let (kind, to) = (f.file_type()?, to.join(f.file_name()));
        if kind.is_dir() {
            copy(&f.path(), &to)?;
        } else if kind.is_file() {
            std::fs::copy(f.path(), to)?;
        }
    }
    Ok(())
}

/// Where something is made before it takes its place.
fn beside(p: &Path) -> PathBuf {
    let mut new = p.as_os_str().to_owned();
    new.push(".new");
    new.into()
}

/// `to` is `from`, whole or not at all: the same file on the disk with `same`, where that can be, and else a copy.
fn put(from: &Path, to: &Path, same: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to.parent().unwrap_or(to))?;
    let new = beside(to);
    let _ = std::fs::remove_file(&new);
    if !same || apart() || std::fs::hard_link(from, &new).is_err() {
        std::fs::copy(from, &new)?;
    }
    std::fs::rename(&new, to)
}

fn one_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

/// `own` gets what `main` has that is missing there or older. `same`: files that are never written again once they are
/// there, only replaced, and so can be one file for both.
pub fn renew(main: &Path, own: &Path, same: fn(&str) -> bool) -> std::io::Result<()> {
    for f in std::fs::read_dir(main).into_iter().flatten().flatten() {
        let (from, to, m) = (f.path(), own.join(f.file_name()), f.metadata()?);
        if m.is_dir() {
            renew(&from, &to, same)?;
        } else if m.is_file() && !to.metadata().is_ok_and(|t| one_file(&t, &m) || t.modified().ok() >= m.modified().ok()) {
            put(&from, &to, same(&f.file_name().to_string_lossy()))?;
        }
    }
    Ok(())
}

/// A file as it was installed: its size, and when it was written.
type Stamp = (u64, i64, i64);
/// The files that were installed, for each folder: a game writes files of its own beside them.
pub type Packages = BTreeMap<String, BTreeMap<PathBuf, Stamp>>;

fn stamp(m: &std::fs::Metadata) -> Stamp {
    (m.len(), m.mtime(), m.mtime_nsec())
}

/// The files in a folder that were put there since `since` (seconds).
pub fn put_since(dir: &Path, since: i64) -> BTreeMap<PathBuf, Stamp> {
    fn look(dir: &Path, top: &Path, since: i64, all: &mut BTreeMap<PathBuf, Stamp>) {
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(m) = f.metadata() else { continue };
            if m.is_dir() {
                look(&f.path(), top, since, all);
            } else if m.is_file() && m.ctime() >= since {
                all.insert(f.path().strip_prefix(top).unwrap_or(&f.path()).to_path_buf(), stamp(&m));
            }
        }
    }
    let mut all = BTreeMap::new();
    look(dir, dir, since, &mut all);
    all
}

/// `own` has the files that were installed into `main`: small ones as copies, and large ones, which take the room only
/// once, as the same file, unless a game changed it: then it isn't shared any more. `again`: another version was installed,
/// whose files replace those that are there. What a game wrote beside them stays its own console's.
pub fn installed(main: &Path, own: &Path, files: &BTreeMap<PathBuf, Stamp>, again: bool) -> std::io::Result<()> {
    let mut room = SMALL_ALL;
    for (name, was) in files {
        let (from, to) = (main.join(name), own.join(name));
        let Ok(m) = from.metadata() else { continue };
        let small = m.len() <= SMALL && m.len() <= room;
        if small {
            room -= m.len();
        }
        let changed = stamp(&m) != *was;
        let right = to.metadata().is_ok_and(|t| if one_file(&t, &m) { !changed } else { !again });
        if !right {
            put(&from, &to, !small && !changed)?;
        }
    }
    Ok(())
}

/// `own` is a copy of the folder `main`, made once.
pub fn whole(main: &Path, own: &Path) -> std::io::Result<()> {
    if own.exists() {
        return Ok(());
    }
    room_for(size_of([main.to_path_buf()]), own).map_err(std::io::Error::other)?;
    let new = beside(own);
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(own.parent().unwrap_or(own))?;
    copy(main, &new).and_then(|_| std::fs::rename(&new, own)).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&new);
    })
}

/// An error where the disk hasn't this much room.
pub(crate) fn room_for(size: u64, folder: &Path) -> Result<(), String> {
    match crate::downloads::free_space(folder) {
        Some(free) if free < size => Err(t!("up to {size} is needed and {folder} has {free} free", size = util::human_size(size), folder = folder.display(), free = util::human_size(free))),
        _ => Ok(()),
    }
}

/// How much room folders take together. One file in several of them counts once, and what they link to doesn't.
pub fn size_of(dirs: impl IntoIterator<Item = PathBuf>) -> u64 {
    fn look(dir: &Path, seen: &mut HashSet<(u64, u64)>) -> u64 {
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| match f.metadata() {
            Ok(m) if m.is_dir() => look(&f.path(), seen),
            Ok(m) if m.is_file() && (m.nlink() < 2 || seen.insert((m.dev(), m.ino()))) => m.len(),
            _ => 0,
        }).sum()
    }
    let mut seen = HashSet::new();
    dirs.into_iter().map(|d| look(&d, &mut seen)).sum()
}

// --------------------------------------------------------------------------------------------------------- who plays

/// What was chosen for a game: how many play, and what each of them has, where it was chosen.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Seats {
    pub count: usize,
    pub devices: Vec<Option<String>>,
}

impl Default for Seats {
    fn default() -> Self {
        Seats { count: 2, devices: Vec::new() }
    }
}

impl Seats {
    fn file(c: Console) -> PathBuf {
        c.dir().join("instances.json")
    }
    fn all(c: Console) -> BTreeMap<String, Seats> {
        read_json(&Self::file(c))
    }
    pub fn load(c: Console, id: &str) -> Seats {
        let mut s = Self::all(c).remove(id).unwrap_or_default();
        s.count = s.count.clamp(2, c.runner().most_instances().max(2));
        s
    }
    pub fn save(&self, c: Console, id: &str) -> Result<(), String> {
        let mut all = Self::all(c);
        all.insert(id.to_string(), self.clone());
        write_json(&Self::file(c), &all)
    }
    pub fn forget(c: Console, id: &str) {
        let mut all = Self::all(c);
        if all.remove(id).is_some() {
            let _ = write_json(&Self::file(c), &all);
        }
    }

    /// What each player has now: what was chosen, if it is plugged in, and else the next controller nobody has, then the
    /// keyboard. None: there is nothing left for them.
    pub fn who(&self, plugged: &[Controller]) -> Vec<Option<String>> {
        let there = |d: &String| d == KEYBOARD || plugged.iter().any(|p| p.id == *d);
        let mut who: Vec<Option<String>> = Vec::new();
        for i in 0..self.count {
            let chosen = self.devices.get(i).cloned().flatten().filter(|d| there(d) && !who.contains(&Some(d.clone())));
            who.push(chosen);
        }
        for i in 0..self.count {
            if who[i].is_none() {
                who[i] = plugged.iter().map(|p| p.id.as_str()).chain([KEYBOARD]).find(|d| who.iter().flatten().all(|w| w != d)).map(str::to_string);
            }
        }
        who
    }

    /// The first player whose own choice isn't plugged in.
    fn missing(&self, plugged: &[Controller]) -> Option<usize> {
        self.devices.iter().take(self.count).position(|d| d.as_ref().is_some_and(|d| d != KEYBOARD && plugged.iter().all(|p| p.id != *d)))
    }

    /// What each player has is their own choice from now on.
    pub fn settle(&mut self, who: Vec<Option<String>>) {
        self.devices.resize(self.devices.len().max(who.len()), None);
        self.devices.splice(..who.len(), who);
    }

    /// Give a player something else. Who had it gets what this player had.
    pub fn choose(&mut self, player: usize, device: &str, plugged: &[Controller]) {
        let mut who = self.who(plugged);
        if player >= who.len() {
            return;
        }
        let before = who[player].take();
        self.devices.resize(self.devices.len().max(who.len()), None);
        if let Some(other) = who.iter().position(|w| w.as_deref() == Some(device)) {
            self.devices[other] = before;
        }
        self.devices[player] = Some(device.to_string());
    }
}

// ------------------------------------------------------------------------------------------------- screens and pictures

#[derive(Clone, Debug, PartialEq)]
struct Screen {
    name: String,
    at: (i32, i32),
    size: (u32, u32),
}

/// The screens there are, the primary one first (none, where X11 can't be asked).
fn screens() -> Vec<Screen> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt as _;
    use x11rb::protocol::xproto::ConnectionExt as _;
    let ask = || -> Result<Vec<Screen>, Box<dyn std::error::Error>> {
        let (conn, n) = x11rb::connect(None)?;
        let mut all = conn.randr_get_monitors(conn.setup().roots[n].root, true)?.reply()?.monitors;
        all.retain(|m| m.width > 0 && m.height > 0);
        all.sort_by_key(|m| !m.primary);
        let mut screens: Vec<Screen> = Vec::new();
        for m in all {
            let s = Screen { name: String::from_utf8_lossy(&conn.get_atom_name(m.name)?.reply()?.name).into(), at: (m.x.into(), m.y.into()), size: (m.width.into(), m.height.into()) };
            // (one that shows the same as another counts once)
            if screens.iter().all(|o| (o.at, o.size) != (s.at, s.size)) {
                screens.push(s);
            }
        }
        Ok(screens)
    };
    ask().unwrap_or_default()
}

/// The screen this point is on.
fn screen_at(all: &[Screen], at: (i32, i32)) -> Option<&Screen> {
    let on = |p: i32, from: i32, size: u32| p >= from && p < from + size as i32;
    all.iter().find(|s| on(at.0, s.at.0, s.size.0) && on(at.1, s.at.1, s.size.1))
}

/// The size of the part of a screen each player gets, None for a whole one: as share.rs lays them out, the first screens
/// having one more.
fn parts(count: usize, screens: &[(u32, u32)], spread: bool) -> Vec<Option<(u32, u32)>> {
    let used = if spread { screens.len() } else { screens.len().min(1) };
    (0..used).flat_map(|i| {
        let here = count / used + usize::from(i < count % used);
        let (w, h) = screens[i];
        vec![match here { 0 | 1 => None, 2 => Some((w / 2, h)), _ => Some((w / 2, h / 2)) }; here]
    }).collect()
}

/// How the console's own picture is, and the sizes a runner takes for it, as far as they are worth it by themselves.
struct Picture {
    size: (u32, u32),
    steps: &'static [(f32, &'static str)],
    /// The largest on a graphics card without much memory of its own.
    weak: f32,
}

fn picture(c: Console) -> Picture {
    const WHOLE: &[(f32, &str)] = &[(1.0, "1"), (2.0, "2"), (3.0, "3"), (4.0, "4"), (5.0, "5"), (6.0, "6")];
    match c {
        Console::Xbox360 => Picture { size: (1280, 720), steps: &WHOLE[..2], weak: 1.0 },
        Console::Xbox => Picture { size: (640, 480), steps: &WHOLE[..4], weak: 1.0 },
        Console::Psx => Picture { size: (320, 240), steps: WHOLE, weak: 6.0 },
        Console::Ps2 => Picture { size: (597, 448), steps: WHOLE, weak: 2.0 },
        Console::Ps3 => Picture { size: (1280, 720), steps: &[(1.0, "1"), (1.5, "1.5"), (2.0, "2"), (3.0, "3")], weak: 1.0 },
        Console::Nintendo | Console::Dreamcast => Picture { size: (640, 480), steps: WHOLE, weak: 2.0 },
        Console::Psp => Picture { size: (480, 272), steps: WHOLE, weak: 3.0 },
        Console::Nds => Picture { size: (256, 384), steps: WHOLE, weak: 3.0 },
        // (these are drawn as they were)
        Console::Cartridge | Console::Adventure | Console::Flash | Console::Linux => Picture { size: (640, 480), steps: &WHOLE[..1], weak: 1.0 },
    }
}

/// The picture's size for a part of a screen: the smallest that fills it.
fn fitting(c: Console, part: (u32, u32), strong: bool) -> &'static str {
    let p = picture(c);
    let need = (part.0 as f32 / p.size.0 as f32).min(part.1 as f32 / p.size.1 as f32);
    let can = || p.steps.iter().filter(|s| strong || s.0 <= p.weak);
    can().find(|s| s.0 >= need).or_else(|| can().last()).map_or("1", |s| s.1)
}

/// The options each player's console is started with: with a smaller picture for a part of a screen, unless the game has a
/// size of its own (`Console::in_force`).
fn for_part(c: Console, o: &Options, setting: &str, part: Option<(u32, u32)>, strong: bool) -> Options {
    let left = c.in_force(o, setting, None);
    // (Automatic of the heavier consoles is small enough for any part, and their runners know it best)
    let heavy = matches!(c, Console::Xbox | Console::Xbox360 | Console::Ps2 | Console::Ps3 | Console::Nintendo);
    if heavy && c.own_size(&left).is_none() {
        return left;
    }
    c.in_force(o, setting, part.map(|p| fitting(c, p, strong)))
}

/// A graphics card with memory enough of its own is in this computer.
fn strong_graphics() -> bool {
    std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().any(|d| {
        let device = d.path().join("device");
        let driver = std::fs::read_link(device.join("driver")).ok().and_then(|l| Some(l.file_name()?.to_string_lossy().to_string())).unwrap_or_default();
        let memory = std::fs::read_to_string(device.join("mem_info_vram_total")).ok().and_then(|m| m.trim().parse::<u64>().ok());
        matches!(driver.as_str(), "nvidia" | "nouveau") || memory.is_some_and(|m| m >= 3500 << 20)
    })
}

// ------------------------------------------------------------------------------------------------------------- playing

/// What `--share-screens` starts, and where (share.rs).
#[derive(Serialize)]
struct Spec {
    title: String,
    spread: bool,
    /// The screen that is filled first, or shared.
    screen: Option<String>,
    /// The seconds the instances have to end when they are asked to.
    wait: u64,
    instances: Vec<Instance>,
}

#[derive(Serialize)]
struct Instance {
    command: Vec<String>,
    env: BTreeMap<String, Option<String>>,
    stdout: Option<PathBuf>,
    stderr: Option<PathBuf>,
    keyboard: bool,
}

/// How one ended, as `--share-screens` tells it.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
struct End {
    instance: usize,
    code: Option<i32>,
    signal: Option<i32>,
}

impl End {
    fn is_bad(&self) -> bool {
        self.code != Some(0)
    }
}

/// Why this game can't be started for several players now, and whether an update of what it runs on helps.
pub fn not_yet(c: Console, id: &str) -> Option<(String, bool)> {
    if !c.installed() {
        return None; // (said when it is started)
    }
    if !knows(c, ONLY_PLAYERS) {
        return Some((t!("What {console} games run on has to be updated first: this version can't keep the players' controllers apart.", console = c.name()), true));
    }
    (c == Console::Ps3 && crate::ps3::first_start(c, id).is_some())
        .then(|| (t!("Start this game with Play once first, until its picture is there: it is made ready for this computer, which would take several times as long for several players.").into(), false))
}

/// Whether `--run` was asked to start the game for several players, with where the library's window is.
pub fn asked_for() -> Option<Option<(i32, i32)>> {
    let at = std::env::var(SEVERAL_VAR).ok()?;
    Some(at.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))))
}

/// The game as another player's console has it: one installed on the console's hard disk is on this one's too.
fn inside(c: Console, k: &Known, data: &Path) -> Known {
    let path = k.path.strip_prefix(c.data()).map_or_else(|_| k.path.clone(), |p| data.join(p));
    Known { path, ..k.clone() }
}

/// Another player's console for a game that runs in a window of its own: where its data is, and the game in it.
pub fn for_player(c: Console, key: &str, id: &str, k: &Known, player: usize) -> Result<(PathBuf, Known), String> {
    if let Some((why, _)) = not_yet(c, id) {
        return Err(why);
    }
    let data = c.data_of(player);
    let ours = format!("{}:", c.source().key());
    let busy = play::all_running().iter().any(|o| o != key && o.starts_with(&ours));
    prepare(c, &c.data(), &data, k, busy).map_err(|e| format!("{}: {e}", data.display()))?;
    Ok((data.clone(), inside(c, k, &data)))
}

/// Play a game with the players chosen for it. `more`: what every one of them is started with.
pub fn run(c: Console, key: &str, id: &str, k: &Known, o: &Options, more: &[OsString], at: Option<(i32, i32)>, session: play::Session) -> play::Outcome {
    let settings = crate::settings::Settings::load();
    let seats = Seats::load(c, id);
    if seats.count > c.most_instances(&settings) {
        return session.failed(1, t!("several players with {console} games are turned off in the settings, under Advanced", console = c.name()), None);
    }
    if let Some((why, _)) = not_yet(c, id) {
        return session.failed(1, why, None);
    }
    // (asked for now: two of a kind are numbered as they are plugged in)
    let plugged = c.controllers();
    if let Some(i) = seats.missing(&plugged) {
        return session.failed(1, t!("player {n}'s controller isn't plugged in", n = i + 1), None);
    }
    let who: Option<Vec<String>> = seats.who(&plugged).into_iter().collect();
    let Some(who) = who else {
        return session.failed(1, t!("there aren't enough controllers for {count} players", count = seats.count), None);
    };
    let all = screens();
    let first = at.and_then(|p| screen_at(&all, p)).or(all.first()).cloned();
    let mut order = all.clone();
    order.sort_by_key(|s| (Some(&s.name) != first.as_ref().map(|f| &f.name), s.at));
    let parts = parts(who.len(), &order.iter().map(|s| s.size).collect::<Vec<_>>(), settings.spread_instances);
    let strong = strong_graphics() && !(settings.playstation_saves_power && (matches!(c, Console::Psx | Console::Ps2 | Console::Ps3) || crate::standard::of(c).is_some_and(|s| s.takes_a_card())));

    let busy = || play::all_running().iter().any(|o| o != key && o.starts_with(&format!("{}:", c.source().key())));
    let others: Vec<PathBuf> = (2..=who.len()).map(|n| c.data_of(n)).collect();
    let clear_all = || if !busy() { others.iter().for_each(|own| clear(c, &c.data(), own)) };
    if !c.runner().passing().is_empty() {
        clear_all();
        let before = size_of(c.runner().passing().iter().map(|f| c.data().join(f).join(k.title_id.to_uppercase())));
        if let Err(e) = room_for(before.max(PASSING) * others.len() as u64, &c.data_of(2)) {
            return session.failed(1, e, None);
        }
    }
    let mut instances = Vec::new();
    let mut logs = Vec::new();
    for (i, device) in who.iter().enumerate() {
        let data = c.data_of(i + 1);
        if i > 0 {
            if let Err(e) = prepare(c, &c.data(), &data, k, busy()) {
                return session.failed(1, format!("{}: {e}", data.display()), None);
            }
        }
        let k = inside(c, k, &data);
        let players = Players::only(device);
        let mut cmd = c.command();
        cmd.env(c.runner().data_var(), &data).env_remove(SEVERAL_VAR);
        if let Some(name) = controllers::start_of(i + 1) {
            cmd.env(controllers::START_VAR, name);
        }
        cmd.args(launch_args(c, &k, &for_part(c, o, c.setting_size(&settings), parts.get(i).copied().flatten(), strong), &players, true)).args(more).arg(ONLY_PLAYERS);
        if let Some(name) = name_set(c, i + 1) {
            cmd.args(["--set", &name]);
        }
        for (name, value) in overlay_env(c, id, &k) {
            match name {
                "POGUE_OVERLAY_GAMERTAG" if i > 0 => cmd.env(name, t!("Player {n}", n = i + 1)),
                "POGUE_OVERLAY_GAMERPIC" if i > 0 => &mut cmd,
                _ => cmd.env(name, value),
            };
        }
        let (log, _) = play::new_log(&if i == 0 { key.to_string() } else { format!("{key}+{}", i + 1) });
        instances.push(instance(&cmd, &log, device == KEYBOARD));
        logs.push(log);
    }
    let spec = Spec { title: k.name.clone(), spread: settings.spread_instances, screen: first.map(|s| s.name), wait: STOP_WAIT.as_secs(), instances };

    let program = std::env::var_os(TEST_SHARE_VAR).map(PathBuf::from).or_else(crate::selfinstall::exe_path).unwrap_or_default();
    let mut cmd = Command::new(&program);
    cmd.args(["--share-screens", "-"]).env_remove(SEVERAL_VAR).stdin(Stdio::piped()).stdout(Stdio::piped()).process_group(0);
    let (share_log, file) = play::new_log(&format!("{key}+0"));
    cmd.stderr(file.map_or_else(Stdio::null, Stdio::from));
    // (what they start is limited with this one)
    let (net, _) = netlimit::for_console(c, o.net, &settings);
    let since = std::time::SystemTime::now();
    let mut child = match netlimit::spawn(cmd, net) {
        Ok(c) => c,
        Err(e) => return session.failed(127, netlimit::why(net, &e, || t!("couldn't start {command}: {error}", command = program.display(), error = e)), None),
    };
    let pgid = child.id() as i32;
    session.started(pgid, None, None);
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(&serde_json::to_vec(&spec).unwrap_or_default());
    }
    let from = child.stdout.take();
    let ends = std::thread::spawn(move || -> Vec<(End, Instant)> {
        from.into_iter().flat_map(|f| std::io::BufReader::new(f).lines().map_while(Result::ok)).filter_map(|l| Some((serde_json::from_str(&l).ok()?, Instant::now()))).collect()
    });
    let wait = STOP_WAIT;
    let mut stopping: Option<Instant> = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code().or(s.signal().map(|n| 128 + n)).unwrap_or(-1),
            Err(_) => break -1,
            Ok(None) => {}
        }
        match stopping {
            None if play::stop_requested() => {
                stopping = Some(Instant::now());
                unsafe { libc::kill(pgid, libc::SIGTERM) };
            }
            // (it ends those that don't by themselves)
            Some(t) if t.elapsed() > wait + Duration::from_secs(1) => unsafe { libc::kill(-pgid, libc::SIGKILL); },
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    // should it have ended before them, they were asked to end too: their saves are waited for
    let until = Instant::now() + wait;
    while unsafe { libc::kill(-pgid, 0) } == 0 {
        if Instant::now() > until {
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for (i, log) in logs.iter().enumerate() {
        play::keep_runner_log(&c.data_of(i + 1), log, since);
    }
    clear_all();
    session.game_exited();
    c.keep_saves(key, k, who.len());
    let ends = ends.join().unwrap_or_default();
    let said = |i: usize| logs.get(i).and_then(|l| std::fs::read(l).ok()).map(|l| String::from_utf8_lossy(&l).to_string()).unwrap_or_default();
    c.runner().played(c, id, &said(0));
    // (how they end once they were asked to is no trouble)
    let bad: Vec<&End> = ends.iter().filter(|(e, at)| e.is_bad() && e.instance < logs.len() && stopping.is_none_or(|t| *at < t)).map(|(e, _)| e).collect();
    let why = |e: &End| c.why_it_ended(&said(e.instance), e.signal.is_some());
    // (its own trouble, before or while they played: the last line it wrote says more)
    if stopping.is_none() && ends.len() < who.len() {
        let e = play::read_log(&share_log).unwrap_or_default().lines().last().unwrap_or_default().to_string();
        return session.failed(status.max(1), if e.is_empty() { t!("the windows of the players couldn't be opened").into() } else { t!("the windows of the players couldn't be opened: {e}", e) }, Some(share_log));
    }
    if stopping.is_none() && bad.len() == who.len() {
        let first = bad[0];
        return session.failed(first.code.unwrap_or(-1), why(first), Some(logs.swap_remove(first.instance)));
    }
    if !bad.is_empty() {
        session.note(bad.iter().map(|e| t!("player {n}'s game ended by itself: {why}", n = e.instance + 1, why = why(e))).collect::<Vec<_>>().join("\n"));
    }
    session.finish(0, stopping.is_some(), Some(logs.swap_remove(0)), None, None)
}

/// A runner's command as `--share-screens` takes it.
fn instance(cmd: &Command, log: &Path, keyboard: bool) -> Instance {
    let text = |s: &OsStr| s.to_string_lossy().to_string();
    Instance {
        command: std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(text).collect(),
        env: cmd.get_envs().map(|(k, v)| (text(k), v.map(text))).collect(),
        stdout: Some(log.to_path_buf()),
        stderr: Some(log.to_path_buf()),
        keyboard,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pogue-instances-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn write(f: PathBuf, size: usize) {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, vec![b'x'; size]).unwrap();
    }

    #[test]
    fn computers_typed_in() {
        assert_eq!(peers("  "), Ok("".into()));
        assert_eq!(peers("192.168.1.20، my-pc，box.local、other"), Ok("192.168.1.20,my-pc,box.local,other".into()));
        assert_eq!(peers("192.168.1.20 , my-pc:3074,, my-pc:3074,box.local"), Ok("192.168.1.20,my-pc:3074,box.local".into()));
        for (typed, says) in [("10.0.0.1 10.0.0.2", "comma"), ("fe80::1", "IPv4"), ("pc:0", "port"), ("pc:70000", "port"), ("pc:", "port"), ("pc:+5", "port"),
                              ("192.168.1", "whole address"), ("192.168.1.256", "whole address"), (":80", "isn't an address"), ("a/b", "isn't an address"), ("-x", "isn't an address")] {
            assert!(peers(typed).unwrap_err().contains(says), "{typed}: {:?}", peers(typed));
        }
    }

    #[test]
    fn who_has_what() {
        let one = [Controller { id: "a".into(), name: String::new() }];
        let mut s = Seats { count: 2, devices: vec![None, Some("a#2".into())] };
        assert_eq!(s.missing(&one), Some(1));
        s.settle(s.who(&one));
        assert_eq!((s.devices.clone(), s.missing(&one)), (vec![Some("a".into()), Some(KEYBOARD.into())], None));
        assert_eq!(s.missing(&[]), Some(0));

        let pads: Vec<Controller> = ["a", "a#2", "b"].map(|i| Controller { id: i.into(), name: "Pad".into() }).into();
        let who = |s: &Seats, n: usize| s.who(&pads[..n]).into_iter().map(|w| w.unwrap_or("-".into())).collect::<Vec<_>>().join(" ");
        let mut s = Seats { count: 3, devices: Vec::new() };
        assert_eq!((who(&s, 3).as_str(), who(&s, 2).as_str(), who(&s, 1).as_str(), who(&s, 0).as_str()), ("a a#2 b", "a a#2 keyboard", "a keyboard -", "keyboard - -"));
        // the first takes the keyboard: the third, who had it, gets the first's
        s.choose(0, KEYBOARD, &pads[..2]);
        assert_eq!(who(&s, 2), "keyboard a#2 a");
        // what was chosen comes back with its controller, and nobody has the same twice
        s.choose(1, "b", &pads);
        assert_eq!((who(&s, 3).as_str(), who(&s, 2).as_str()), ("keyboard b a", "keyboard a#2 a"));
        s.count = 2;
        assert_eq!(who(&s, 3), "keyboard b");
        s.choose(1, KEYBOARD, &pads);
        assert_eq!(who(&s, 3), "b keyboard");
    }

    #[test]
    fn parts_of_the_screens() {
        let (hd, uhd) = ((1920, 1080), (3840, 2160));
        assert_eq!(parts(2, &[hd], true), [Some((960, 1080)); 2]);
        assert_eq!(parts(3, &[hd, uhd], true), [Some((960, 1080)), Some((960, 1080)), None]);
        assert_eq!(parts(4, &[uhd, hd], false), [Some((1920, 1080)); 4]);
        assert!(parts(2, &[], true).is_empty());
        // the picture just fills its part
        assert_eq!((fitting(Console::Xbox360, (960, 1080), true), fitting(Console::Xbox, (960, 1080), true), fitting(Console::Psx, (960, 1080), true)), ("1", "2", "3"));
        assert_eq!((fitting(Console::Ps3, (1920, 1080), true), fitting(Console::Ps3, (1920, 1080), false), fitting(Console::Ps2, (1920, 2160), false)), ("1.5", "1", "2"));
        // not what the player chose, nor on a whole screen
        let part = Some((960, 540));
        let mut o = Options::default();
        assert_eq!(for_part(Console::Xbox, &o, "auto", None, true), o);
        assert_eq!((for_part(Console::Xbox, &o, "auto", part, true).resolution, for_part(Console::Psx, &o, "auto", part, true).set["resolution"].as_str()), (0, "3"));
        // the console's setting is never made larger for a part of a screen, and may be made smaller
        assert_eq!((for_part(Console::Xbox, &o, "1", part, true).resolution, for_part(Console::Xbox, &o, "4", part, true).resolution), (1, 2));
        assert_eq!(for_part(Console::Xbox, &o, "4", None, true).resolution, 4);
        assert_eq!(for_part(Console::Ps3, &o, "3", Some((1920, 1080)), true).set["resolution"], "1.5");
        o.resolution = 4;
        assert_eq!(for_part(Console::Xbox, &o, "1", part, true).resolution, 4);
        // Automatic for this game is Automatic in a part too, whatever the console's setting
        o.resolution = crate::consoles::AUTOMATIC;
        assert_eq!((for_part(Console::Xbox, &o, "1", part, true).resolution, for_part(Console::Xbox, &o, "1", None, true).resolution), (0, 0));
        let screens = [("A", (0, 0)), ("B", (1920, 0))].map(|(n, at)| Screen { name: n.into(), at, size: hd });
        assert_eq!((screen_at(&screens, (1920, 5)).unwrap().name.as_str(), screen_at(&screens, (0, 1080))), ("B", None));
    }

    #[test]
    fn links_and_copies() {
        let d = temp("links");
        let (main, own) = (d.join("data"), d.join("data-2"));
        // one folder for both, made if it isn't there; an empty one or a link to elsewhere is replaced, a full one stays
        std::fs::create_dir_all(own.join("patches")).unwrap();
        for _ in 0..2 {
            link(&main.join("patches"), &own.join("patches")).unwrap();
            assert_eq!(std::fs::read_link(own.join("patches")).unwrap(), main.join("patches"));
        }
        std::fs::remove_file(own.join("patches")).unwrap();
        std::os::unix::fs::symlink("/nowhere", own.join("patches")).unwrap();
        link(&main.join("patches"), &own.join("patches")).unwrap();
        assert!(own.join("patches").is_dir());
        write(own.join("full/a"), 1);
        link(&main.join("full"), &own.join("full")).unwrap();
        assert!(own.join("full/a").is_file() && !own.join("full").is_symlink());
        // a cache is copied once
        write(main.join("core/x/y"), 10);
        seed(&main.join("core"), &own.join("core")).unwrap();
        write(main.join("core/later"), 10);
        seed(&main.join("core"), &own.join("core")).unwrap();
        assert!(own.join("core/x/y").is_file() && !own.join("core/later").exists());
        assert_eq!(std::fs::read_dir(&own).unwrap().count(), 3);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn options_it_knows() {
        for name in ["--only-players", "only_players"] {
            let said = format!(r#"[{{"name":"lan_peers","about":"x"}},{{"name":"{name}"}}]"#);
            assert!(lists(said.as_bytes(), ONLY_PLAYERS) && lists(said.as_bytes(), "lan_peers"));
        }
        // (named elsewhere isn't known; an older one prints its usage)
        assert!(!lists(br#"[{"name":"x","about":"see --only-players"}]"#, ONLY_PLAYERS) && !lists(b"usage: --only-players", ONLY_PLAYERS));
    }

    #[test]
    fn names_of_players() {
        for (typed, got) in [("Kiri", "Kiri"), ("Tāne Māhuta", "Tane Mahuta"), ("Ærø Straße", "Aero Strasse"), ("Łukasz", "Lukasz"), ("İpek", "Ipek"),
                             ("Даниил", ""), ("さくら 7", ""), ("Zoë 9", "Zoe 9")] {
            assert_eq!(plain(typed), got, "{typed}");
        }
        assert_eq!(numbered("Kiri", 1).as_deref(), Some("Kiri"));
        assert_eq!(numbered("Kiri", 3).as_deref(), Some("Kiri 3"));
        assert_eq!(numbered("Abcdefghijkl nop", 2).as_deref(), Some("Abcdefghijkl 2"));
        assert_eq!(numbered("Abcdefghijklmno", 4).as_deref(), Some("Abcdefghijklm 4"));
        assert_eq!(numbered("", 2), None);
    }

    #[test]
    fn an_installed_game() {
        let d = temp("installed");
        let (main, own) = (d.join("data/game/BLES00001"), d.join("data-2/game/BLES00001"));
        let is_one = |f: &str| one_file(&main.join(f).metadata().unwrap(), &own.join(f).metadata().unwrap());
        let size = |f: &str| own.join(f).metadata().unwrap().len();
        write(main.join("PARAM.SFO"), 100);
        write(main.join("USRDIR/big"), 1 << 20);
        let files = put_since(&main, 0);
        assert!(files.len() == 2 && put_since(&main, util::now() as i64 + 60).is_empty());
        // what the game wrote there isn't the other console's
        write(main.join("USRDIR/store"), 1 << 20);
        installed(&main, &own, &files, true).unwrap();
        assert!(is_one("USRDIR/big") && !is_one("PARAM.SFO") && !own.join("USRDIR/store").exists());
        assert_eq!(size_of([main.clone(), own.clone()]), (2 << 20) + 200);
        // what it changed itself stays until another version is installed
        write(own.join("PARAM.SFO"), 5);
        installed(&main, &own, &files, false).unwrap();
        assert_eq!(size("PARAM.SFO"), 5);
        installed(&main, &own, &files, true).unwrap();
        assert_eq!(size("PARAM.SFO"), 100);
        // ps3-pogue gives a shared file a copy of its own before a game writes to it: the first one's isn't changed, and the
        // copy stays
        write(main.join("USRDIR/other"), 1 << 20);
        let with = put_since(&main, 0);
        installed(&main, &own, &with, true).unwrap();
        assert!(is_one("USRDIR/other"));
        std::fs::copy(own.join("USRDIR/other"), own.join("own")).unwrap();
        std::fs::rename(own.join("own"), own.join("USRDIR/other")).unwrap();
        write(own.join("USRDIR/other"), 9);
        installed(&main, &own, &with, false).unwrap();
        assert_eq!((size("USRDIR/other"), main.join("USRDIR/other").metadata().unwrap().len()), (9, 1 << 20));
        // and without that a file that was written to is shared no longer
        std::fs::OpenOptions::new().append(true).open(own.join("USRDIR/big")).unwrap().write_all(b"more").unwrap();
        installed(&main, &own, &files, false).unwrap();
        assert!(!is_one("USRDIR/big"));
        write(main.join("USRDIR/big"), 7);
        installed(&main, &own, &files, false).unwrap();
        assert_eq!(size("USRDIR/big"), (1 << 20) + 4);
        // removing it leaves the first one's files
        std::fs::remove_dir_all(&own).unwrap();
        assert!(main.join("USRDIR/big").is_file());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn caches_and_passing_files() {
        let d = temp("caches");
        let (main, own) = (d.join("data"), d.join("data-2"));
        write(main.join("a/x.obj.gz"), 9);
        write(main.join("a/shader"), 9);
        let same = |f: &str| f.ends_with(".gz");
        renew(&main, &own, same).unwrap();
        let ino = |p: PathBuf| p.metadata().unwrap().ino();
        assert_eq!(ino(main.join("a/x.obj.gz")), ino(own.join("a/x.obj.gz")));
        assert_ne!(ino(main.join("a/shader")), ino(own.join("a/shader")));
        // newer ones of its own stay
        write(own.join("a/shader"), 3);
        renew(&main, &own, same).unwrap();
        assert_eq!(own.join("a/shader").metadata().unwrap().len(), 3);

        // only the other players' passing files go
        write(main.join("cache/G/big"), 9);
        write(own.join("cache/G/big"), 9);
        write(own.join("content/save"), 9);
        clear(Console::Xbox360, &main, &own);
        assert!(!own.join("cache").exists() && own.join("content/save").exists() && main.join("cache/G/big").exists());
        std::os::unix::fs::symlink(&main, d.join("data-3")).unwrap();
        clear(Console::Xbox360, &main, &d.join("data-3"));
        assert!(main.join("cache/G/big").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_each_console_has_of_its_own() {
        let d = temp("own");
        let k = Known { title_id: "BLES00001".into(), ..Default::default() };
        for c in Console::ALL {
            let (main, own) = (d.join(c.name()).join("data"), d.join(c.name()).join("data-2"));
            for f in ["hdd/eeprom.bin", "content/E/profile", "cards/x/1.mcr", "console-id", "rpcs3/dev_hdd0/home/00000001/savedata/BLES00001A/x", "rpcs3/dev_hdd0/game/BLES00001/PARAM.SFO", "rpcs3/dev_hdd0/game/BLES00001_USER/x", "lock"] {
                write(main.join(f), 10);
            }
            let game = put_since(&main.join("rpcs3/dev_hdd0/game/BLES00001"), 0);
            write_json(&d.join(c.name()).join("packages.json"), &Packages::from([("BLES00001".into(), game)])).unwrap();
            prepare(c, &main, &own, &k, false).unwrap();
            for f in ["hdd/eeprom.bin", "content", "cards", "console-id", "rpcs3/dev_hdd0/home/00000001/savedata", "rpcs3/dev_hdd0/game/BLES00001_USER", "lock"] {
                assert!(!own.join(f).exists(), "{}: {f}", c.name());
            }
            assert_eq!(own.join("rpcs3/dev_hdd0/game/BLES00001/PARAM.SFO").is_file(), c == Console::Ps3);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn how_they_end() {
        let e: End = serde_json::from_str(r#"{"instance":1,"code":null,"signal":11}"#).unwrap();
        assert!(e.is_bad() && !End { instance: 0, code: Some(0), signal: None }.is_bad());
        let mut cmd = Command::new("/x/xbox-pogue");
        cmd.args(["launch", "/g"]).env("A", "1").env_remove("B");
        let i = instance(&cmd, Path::new("/l/run.log"), true);
        assert_eq!((i.command.len(), i.env["A"].as_deref(), i.env["B"].as_deref(), i.keyboard), (3, Some("1"), None, true));
        let s = crate::settings::Settings::default();
        assert_eq!(Console::ALL.map(|c| c.most_instances(&s)), [1, 4, 2, 4, 1, 4, 4, 4, 4, 4, 1, 1, 1]);
    }
}
