//! The signed list: what Pogue itself and everything that games run on should be, by SHA-256, for a computer that can't ask the
//! internet. One Pogue hands it to the next, and it counts for the signature on it alone, never for who gave it.
//!
//! It is a text: a first line that says what it is, a line for each signature, an empty line, and a JSON body. A signature is
//! Ed25519 over CONTEXT and the body's bytes. The body has a number that only grows (nothing older than what is known here is
//! taken), when it was made, the files with their names, versions and the kind of computer each is for, and the lists of
//! downloads whole. scripts/sign-list.py writes it.
//!
//! With the internet it counts as well: Pogue's own releases, wine-pogue's and every list of downloads are taken as the newest
//! one says they are, fetched from GitHub. What GitHub has beside it only says where the files are.
//!
//! It is published in two places. The second is asked when the first can't be reached, answers with an error, or sends what
//! isn't a signed list, and everything it sends is checked as what the first sends is. Where neither gives one, the one that is
//! kept here counts for lists of downloads and for installing; a look for something newer then says that it couldn't look.
use crate::arch::Arch;
use crate::{github, paths, util};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The public halves of the keys that sign it, 64 hex digits each: the one in use, and the next one, so that a key can be
/// replaced. Were both None there would be no such list, and without the internet nothing would be taken without a code.
pub const PUBLIC_KEYS: [Option<&str>; 2] =
    [Some("1f70c508d0e87ffb744df37ac8182f16de3388d2a42ab447326e86aeeb5f70cd"), Some("83b247bf334045e64d8156fb48e6a9b3a5422c9d952c3d7d0b44224804f5a69b")];

const HEAD: &str = "pogue-signed-list 1";
const CONTEXT: &[u8] = b"pogue signed list 1\n";
const FORMAT: u32 = 1;
pub const MOST: u64 = 16 << 20;
const URL: &str = "https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/signed.txt";
/// The second place.
const SECOND: &str = "https://raw.githubusercontent.com/geoffwoollams/pogue/main/backup/signed.txt";
/// What the list of the known games is called in it.
pub const KNOWN: &str = "knownapps.json";
/// In `arch`, for what every computer can use.
const ANY: &str = "any";
/// How long one that was fetched counts as what is online.
const FRESH: Duration = Duration::from_secs(300);
/// How long it counts that neither place gave one: each question may take until it times out.
const AGAIN: Duration = Duration::from_secs(30);

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct File {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub sha256: String,
    pub size: u64,
    /// The checksum of what is in it, for one that is packed (an .xz): only with it can a delta make that. Empty: nobody says.
    pub contents: String,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct List {
    pub format: u32,
    pub number: u64,
    /// Seconds since 1970.
    pub made: u64,
    pub files: Vec<File>,
    /// Each list of downloads by its file's name.
    pub lists: BTreeMap<String, String>,
}

impl List {
    /// Whether it says of a file with this checksum what it is. (A list's comments are about what is in files, not about files.)
    pub fn names(&self, sha256: &str) -> bool {
        !sha256.is_empty() && (self.files.iter().any(|f| f.sha256 == sha256) || self.lists.values().flat_map(|l| l.lines()).filter(|l| !l.starts_with('#')).any(|l| l.split_whitespace().any(|w| w == sha256)))
    }

    /// What it has of this version of a file ("pogue", "wine-pogue"), for this kind of computer.
    pub fn file(&self, name: &str, version: &str) -> Option<&File> {
        self.file_for(name, version, Arch::HERE)
    }
    fn file_for(&self, name: &str, version: &str, arch: Arch) -> Option<&File> {
        self.files.iter().find(|f| f.name == name && f.version == version && f.is_for(arch))
    }

    /// The list of downloads that is at this address, by the file's name there.
    pub fn list(&self, url: &str) -> Option<&str> {
        self.lists.get(name_of(url)).map(String::as_str)
    }

    /// The tags of the releases of a file that it names for this kind of computer and that are older than this one, the newest first.
    fn before(&self, name: &str, tag: &str, arch: Arch) -> Vec<String> {
        let newer = |a: &str, b: &str| if name == "wine-pogue" { github::runtime_newer(a, b) } else { github::newer(a, b) };
        let mut all: Vec<&str> = self.files.iter().filter(|f| f.name == name && f.is_for(arch) && newer(tag, &f.version)).map(|f| f.version.as_str()).collect();
        all.sort_by(|a, b| if newer(a, b) { std::cmp::Ordering::Less } else if newer(b, a) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal });
        all.dedup();
        all.into_iter().map(|v| tag_of(name, v)).collect()
    }
}

/// What a file at an address is called: the last part of it.
fn name_of(url: &str) -> &str {
    let url = url.split(['?', '#']).next().unwrap_or(url);
    url.rsplit('/').next().unwrap_or(url)
}

/// The version a release is in the list with, by its tag: Pogue's tags have a "v" before it, wine-pogue's are the version.
pub fn version_of<'a>(name: &str, tag: &'a str) -> &'a str {
    if name == "wine-pogue" { tag } else { tag.strip_prefix('v').unwrap_or(tag) }
}
fn tag_of(name: &str, version: &str) -> String {
    if name == "wine-pogue" { version.into() } else { format!("v{version}") }
}

impl File {
    /// Whether it is for this kind of computer.
    pub fn is_for_here(&self) -> bool {
        self.is_for(Arch::HERE)
    }
    fn is_for(&self, arch: Arch) -> bool {
        self.arch == arch.name() || self.arch == ANY
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len() % 2 == 0 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect())
}

fn keys() -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = PUBLIC_KEYS.into_iter().flatten().filter_map(unhex).collect();
    // for testing (debug builds): a key made for the test
    #[cfg(debug_assertions)]
    all.extend(std::env::var("POGUE_TEST_SIGN_KEY").ok().and_then(|k| unhex(&k)));
    all.retain(|k| k.len() == 32);
    all
}

/// Whether there is a key to compare a list with.
pub fn is_on() -> bool {
    !keys().is_empty()
}

/// Whether what comes from the internet goes by the list too. (A test with a GitHub of its own has a list only when it names one.)
pub fn rules() -> bool {
    #[cfg(debug_assertions)]
    if std::env::var_os("POGUE_TEST_GITHUB").is_some() && std::env::var_os("POGUE_TEST_SIGNED_LIST").is_none() {
        return false;
    }
    is_on()
}

/// The list in this text, if one of these keys signed it.
fn read(text: &[u8], keys: &[Vec<u8>]) -> Result<List, String> {
    let bad = |why: &str| format!("the signed list {why}"); // not translated: for the log
    if text.len() as u64 > MOST {
        return Err(bad("is too large"));
    }
    let split = text.windows(2).take(8 << 10).position(|w| w == b"\n\n").ok_or_else(|| bad("has no head"))?; // not translated: for the log
    let (head, body) = (std::str::from_utf8(&text[..split]).map_err(|_| bad("can't be read"))?, &text[split + 2..]);
    let mut lines = head.lines();
    if lines.next() != Some(HEAD) {
        return Err(bad("is of another kind"));
    }
    let signed = [CONTEXT, body].concat();
    let mut signatures = lines.filter_map(|l| l.strip_prefix("signature ")).filter_map(unhex).take(8);
    let good = signatures.any(|s| keys.iter().any(|k| ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, k).verify(&signed, &s).is_ok()));
    if !good {
        return Err(bad("isn't signed by a key Pogue knows"));
    }
    // (nothing of it is looked at before that)
    let mut l: List = serde_json::from_slice(body).map_err(|e| bad(&format!("can't be read: {e}")))?;
    if l.format != FORMAT || l.number == 0 {
        return Err(bad("is of a kind this Pogue doesn't know"));
    }
    let known = |a: &str| a == ANY || Arch::ALL.iter().any(|x| x.name() == a);
    let is_sum = |s: &str| github::parse_sha256(s).as_deref() == Some(s);
    l.files.retain(|f| known(&f.arch) && !f.name.is_empty() && is_sum(&f.sha256));
    l.files.iter_mut().filter(|f| !is_sum(&f.contents)).for_each(|f| f.contents.clear());
    Ok(l)
}

fn file() -> PathBuf {
    paths::gui_data().join("signed.txt")
}

/// The one that is here, checked again as it is read.
pub fn here() -> Option<Arc<List>> {
    use std::os::unix::fs::MetadataExt;
    type Stamp = (PathBuf, u64, u64, i64, i64);
    static LAST: Mutex<Option<(Stamp, Option<Arc<List>>)>> = Mutex::new(None);
    let f = file();
    let stamp = std::fs::metadata(&f).ok().map(|m| (f.clone(), m.ino(), m.len(), m.ctime(), m.ctime_nsec()))?;
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, l)) = last.as_ref().filter(|l| l.0 == stamp) {
        return l.clone();
    }
    let l = std::fs::read(&f).ok().and_then(|t| read(&t, &keys()).ok()).map(Arc::new);
    *last = Some((stamp, l.clone()));
    l
}

/// Its text as it came, for others.
pub fn text() -> Option<Vec<u8>> {
    here()?;
    std::fs::read(file()).ok()
}

/// Why a list isn't taken over this one, or in a Pogue of this version.
fn too_old(new: &List, here: Option<&List>, pogue: &str) -> Option<String> {
    if here.is_some_and(|h| h.number > new.number) {
        return Some("a newer one is here".into()); // not translated: for the log
    }
    // (every release is in the lists after it)
    let newest = new.files.iter().filter(|f| f.name == "pogue").map(|f| f.version.as_str()).reduce(|a, b| if github::newer(b, a) { b } else { a });
    newest.is_none_or(|v| github::newer(pogue, v)).then(|| "it is older than this Pogue".into()) // not translated: for the log
}

/// Keep a list that came, from wherever, if it is one and isn't older than what is known here. Whether it is another one.
pub fn take(text: &[u8]) -> Result<bool, String> {
    let new = read(text, &keys())?;
    let _one = util::alone("signed");
    if let Some(why) = too_old(&new, here().as_deref(), crate::selfinstall::version()) {
        return Err(why);
    }
    util::write_if_changed(&file(), text).map_err(|e| e.to_string())
}

/// Fetch it from the internet.
pub fn fetch() -> Result<bool, String> {
    if !is_on() {
        return Ok(false);
    }
    let text = first_good(&urls(), |url| {
        let text = github::fetch_text_up_to(url, MOST + 1)?;
        read(text.as_bytes(), &keys()).map_err(|e| format!("{url}: {e}"))?; // not translated: only the address and the error
        Ok(text)
    })?;
    take(text.as_bytes())
}

/// Where it is asked for, in order.
fn urls() -> Vec<String> {
    // (a test's have no other places than it names)
    #[cfg(debug_assertions)]
    if let Ok(u) = std::env::var("POGUE_TEST_SIGNED_LIST") {
        return std::iter::once(u).chain(std::env::var("POGUE_TEST_SIGNED_SECOND").ok()).collect();
    }
    vec![URL.into(), SECOND.into()]
}

/// What the first of these places that gives something good gives; else why the first gave nothing.
fn first_good<T>(urls: &[String], ask: impl Fn(&str) -> Result<T, String>) -> Result<T, String> {
    let mut why = None;
    for url in urls {
        match ask(url) {
            Ok(t) => return Ok(t),
            Err(e) => {
                eprintln!("pogue: {e}"); // not translated: an address and the error
                why.get_or_insert(e);
            }
        }
    }
    Err(why.unwrap_or_else(|| "nowhere to ask".into())) // not translated: there is always somewhere
}

/// Which list counts once one came from the internet.
#[derive(Debug, PartialEq)]
enum Counts {
    /// The one that came: it is kept.
    New,
    /// The one that is here: it is the same, or newer.
    Here,
    /// The one that came, but only while this Pogue runs: it is from before this Pogue, which no release is yet, and nothing
    /// without the internet is to go by it.
    ForNow,
}

fn counts(new: &List, here: Option<&List>, pogue: &str) -> Counts {
    if here.is_some_and(|h| h.number >= new.number) {
        Counts::Here
    } else if too_old(new, here, pogue).is_some() {
        Counts::ForNow
    } else {
        Counts::New
    }
}

/// The text that is online; None: the one that is here still.
fn online(url: &str) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    let mut req = github::agent(url).get(url);
    // (GitHub's ETag for a file is its SHA-256: of the one that is here already it sends nothing)
    if let Some(sum) = here().and_then(|_| github::sha256_file(&file()).ok()) {
        req = req.set("If-None-Match", &format!("\"{sum}\""));
    }
    let r = req.call().map_err(|e| format!("{url}: {e}"))?; // not translated: only the address and the error
    if r.status() == 304 {
        return Ok(None);
    }
    let mut text = Vec::new();
    r.into_reader().take(MOST + 1).read_to_end(&mut text).map_err(|e| format!("{url}: {e}"))?; // not translated: only the address and the error
    Ok(Some(text))
}

/// The list that counts, with the internet: the newest there is, fetched when the last time is some minutes ago (`now`: whatever
/// it is). One that is older than the one here leaves the one here as it is. Where neither place gives a signed list, the one
/// here counts; without one that is an error.
pub fn fresh(now: bool) -> Result<Arc<List>, String> {
    counted(now).map(|c| c.0)
}

/// The same, and why neither place gave one where it is only the one that was kept here.
fn counted(now: bool) -> Result<(Arc<List>, Option<String>), String> {
    // (one asks at a time: the others get what came)
    type Last = (Instant, Arc<List>, Option<String>);
    static LAST: Mutex<Option<Last>> = Mutex::new(None);
    crate::arcade::files::online()?;
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, l, why)) = last.as_ref().filter(|l| !now && l.0.elapsed() < if l.2.is_none() { FRESH } else { AGAIN }) {
        return Ok((l.clone(), why.clone()));
    }
    let got = first_good(&urls(), |url| match online(url)? {
        Some(text) => came(&text).map_err(|e| format!("{url}: {e}")), // not translated: only the address and the error
        None => here().ok_or_else(|| format!("{url}: it is gone from here")), // not translated: only the address and the error
    });
    let (l, why) = match got {
        Ok(l) => (l, None),
        Err(why) => (here().ok_or_else(|| why.clone())?, Some(why)),
    };
    *last = Some((Instant::now(), l.clone(), why.clone()));
    Ok((l, why))
}

/// The list that counts now that this text came from the internet. An error for one that isn't signed or can't be read.
fn came(text: &[u8]) -> Result<Arc<List>, String> {
    let new = read(text, &keys())?;
    let _one = util::alone("signed");
    let here = here();
    match counts(&new, here.as_deref(), crate::selfinstall::version()) {
        Counts::Here => Ok(here.unwrap_or_else(|| Arc::new(new))),
        Counts::New => {
            if let Err(e) = util::write_if_changed(&file(), text) {
                eprintln!("pogue: {}: {e}", file().display()); // not translated: for the log
            }
            Ok(Arc::new(new))
        }
        Counts::ForNow => {
            eprintln!("pogue: the signed list is older than this Pogue: it isn't kept"); // not translated: for the log
            Ok(Arc::new(new))
        }
    }
}

/// A list of downloads as it is online: the signed list's where that counts, else the file at this address. None: there is none.
pub fn list(url: &str) -> Result<Option<String>, String> {
    if !rules() {
        return github::fetch_text_if_there(url);
    }
    let (l, unasked) = counted(false)?;
    // (what was got since the kept one was made, from another computer or by the offline installer, isn't written over)
    if let Some(text) = unasked.and_then(|_| got_since(name_of(url), l.made)) {
        return Ok(Some(text));
    }
    let text = l.list(url).map(str::to_string);
    if text.is_none() {
        eprintln!("pogue: {}: the signed list has no such list", name_of(url)); // not translated: for the log
    }
    Ok(text)
}

/// Fails where neither place gave a list: a look for updates says that it couldn't look, as a kept list says nothing of what is
/// out now. (An arcade's desk leaves the lists itself.)
pub fn asked() -> Result<(), String> {
    // (a test's lists are its own, unless it names where the signed one is)
    #[cfg(debug_assertions)]
    if std::env::var_os("POGUE_TEST_SIGNED_LIST").is_none() {
        return Ok(());
    }
    if !rules() || crate::arcade::files::from() {
        return Ok(());
    }
    counted(false)?.1.map_or(Ok(()), Err)
}

/// The list of this name that is in place here, if it was got after `made`.
fn got_since(name: &str, made: u64) -> Option<String> {
    let at = if name == KNOWN { crate::knownapps::file() } else { crate::arcade::files::list_at(name)? };
    if is_behind(&at, made) {
        return None;
    }
    std::fs::read_to_string(at).ok()
}

/// What the list says of a release's file for this computer.
pub enum Named {
    /// No list counts: the release's own word is taken.
    NoList,
    /// It isn't in it (the log says so): it is no release yet.
    No,
    /// The checksum it has to have, and that of what is in it (empty: nobody says).
    Is { sha256: String, contents: String },
}

impl Named {
    pub fn of(name: &str, tag: &str) -> Result<Named, String> {
        if !rules() {
            return Ok(Named::NoList);
        }
        Ok(match fresh(false)?.file(name, version_of(name, tag)) {
            Some(f) => Named::Is { sha256: f.sha256.clone(), contents: f.contents.clone() },
            None => {
                eprintln!("pogue: {name} {tag}: the signed list doesn't name it"); // not translated: for the log
                Named::No
            }
        })
    }
}

/// A repository's newest release that counts. `r`: the newest that GitHub has. With a list that is `r` once the list names its
/// file for this computer; until then the newest one before it that the list names and GitHub has, and no pre-release for those
/// who didn't ask for them. None: there is none. Where neither place gave a list and the kept one names nothing newer than
/// what is here, that is an error: it couldn't be looked up.
pub fn release(repo: &str, name: &str, r: github::Release) -> Result<Option<github::Release>, String> {
    if !rules() {
        return Ok(Some(r));
    }
    let (l, unasked) = counted(false)?;
    let wanted = |o: &github::Release| match name {
        "wine-pogue" => crate::runtime::outdated(o),
        _ => github::newer(&o.tag_name, crate::selfinstall::version()),
    };
    let found = named_release(&l, repo, name, r)?;
    match unasked {
        Some(why) if !found.as_ref().is_some_and(wanted) => Err(why),
        _ => Ok(found),
    }
}

fn named_release(l: &List, repo: &str, name: &str, r: github::Release) -> Result<Option<github::Release>, String> {
    if l.file(name, version_of(name, &r.tag_name)).is_some() {
        return Ok(Some(r));
    }
    eprintln!("pogue: {name} {}: the signed list doesn't name it yet", r.tag_name); // not translated: for the log
    let pre = crate::settings::Settings::load().prereleases;
    for tag in l.before(name, &r.tag_name, Arch::HERE) {
        if let Some(older) = github::release(repo, &tag)?.filter(|o| !o.draft && (pre || !o.prerelease)) {
            return Ok(Some(older));
        }
    }
    Ok(None)
}

/// The lists of downloads in it put where Pogue looks for each: those that aren't here, or were got before it was made.
pub fn lay_lists(l: &List) {
    for (name, text) in &l.lists {
        let known = name == KNOWN;
        let Some(at) = (if known { Some(crate::knownapps::file()) } else { crate::arcade::files::list_at(name) }) else { continue };
        if !is_behind(&at, l.made) {
            continue;
        }
        let done = if known {
            crate::knownapps::take(text.as_bytes()).map(|_| ())
        } else {
            std::fs::create_dir_all(at.parent().unwrap_or(Path::new("/"))).and_then(|()| util::write_atomic(&at, text.as_bytes())).map_err(|e| e.to_string())
        };
        if let Err(e) = done {
            eprintln!("pogue: {name}: {e}"); // not translated: for the log
        }
    }
    crate::arcade::files::look_again();
}

fn is_behind(at: &Path, made: u64) -> bool {
    let got = at.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    got.is_none_or(|t| t.as_secs() < made)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    pub fn key() -> Ed25519KeyPair {
        let made = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(made.as_ref()).unwrap()
    }
    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }
    fn sign(keys: &[&Ed25519KeyPair], body: &str) -> Vec<u8> {
        let signed = [CONTEXT, body.as_bytes()].concat();
        let lines: String = keys.iter().map(|k| format!("signature {}\n", hex(k.sign(&signed).as_ref()))).collect();
        format!("{HEAD}\n{lines}\n{body}").into_bytes()
    }
    fn body(number: u64, pogue: &str) -> String {
        let f = |name: &str, version: &str, arch: &str, c: &str| serde_json::json!({"name": name, "version": version, "arch": arch, "sha256": c.repeat(64), "size": 1});
        serde_json::json!({"format": 1, "number": number, "made": 1000, "lists": {"downloads.txt": "x"}, "files": [
            f("pogue", pogue, "x86_64", "a"), f("pogue", "0.1.0", "x86_64", "b"), f("pogue", "99.0", "aarch64", "c"), f("pogue", "98.0", "vax", "d"),
            f("font", "1", "any", "e"), {"name": "x", "version": "1", "arch": "any", "sha256": "../../x"}]}).to_string()
    }

    /// (one with a wrong letter would be left out without a word)
    #[test]
    fn both_keys_can_be_read() {
        let all: Vec<_> = PUBLIC_KEYS.into_iter().flatten().filter_map(unhex).filter(|k| k.len() == 32).collect();
        assert!(all.len() == PUBLIC_KEYS.len() && all[0] != all[1]);
    }

    #[test]
    fn only_what_is_signed_counts() {
        let (one, next, other) = (key(), key(), key());
        let known = vec![one.public_key().as_ref().to_vec(), next.public_key().as_ref().to_vec()];
        let b = body(5, "1.0.0");
        // by either key, also beside a signature nobody here knows
        assert_eq!(read(&sign(&[&one], &b), &known).unwrap().number, 5);
        assert!(read(&sign(&[&next], &b), &known).is_ok() && read(&sign(&[&other, &one], &b), &known).is_ok());
        assert!(read(&sign(&[&other], &b), &known).is_err() && read(&sign(&[], &b), &known).is_err() && read(&sign(&[&one], &b), &[]).is_err());
        // not one byte may change, in the body or in the signature, and nothing may be added
        let good = sign(&[&one], &b);
        let start = good.windows(2).position(|w| w == b"\n\n").unwrap();
        for i in (start + 2..good.len()).step_by(7).chain((HEAD.len() + 11..start).step_by(5)) {
            let mut t = good.clone();
            t[i] ^= 1;
            assert!(read(&t, &known).is_err(), "byte {i}");
        }
        assert!(read(&[&good[..], b" "].concat(), &known).is_err());
        // (nor is a signature over the body alone one, as something else might be signed with the same key)
        let bare = format!("{HEAD}\nsignature {}\n\n{b}", hex(one.sign(b.as_bytes()).as_ref()));
        assert!(read(bare.as_bytes(), &known).is_err());
        for junk in [&b""[..], b"\n\n", b"pogue-signed-list 1\n\n{}", b"pogue-signed-list 1\nsignature zz\n\n{}", &[0xff; 64]] {
            assert!(read(junk, &known).is_err());
        }
        // signed, but of a later kind
        assert!(read(&sign(&[&one], r#"{"format":2,"number":1}"#), &known).is_err());
    }

    /// What a list says is in a file (`#contents`) is signed with the rest, and is no file of its own.
    #[test]
    fn what_is_in_the_files_is_signed_too() {
        let k = key();
        let known = [k.public_key().as_ref().to_vec()];
        let [a, b, c] = ["a", "b", "c"].map(|x| x.repeat(64));
        let list = format!("#contents {a} {b}\nruntime v1 {a} 0 https://x/1\n");
        let body = serde_json::json!({"format": 1, "number": 1, "lists": {"downloads_x.txt": list}}).to_string();
        let good = String::from_utf8(sign(&[&k], &body)).unwrap();
        let l = read(good.as_bytes(), &known).unwrap();
        assert_eq!(l.lists["downloads_x.txt"], list);
        let e = &crate::downloads::parse(&l.lists["downloads_x.txt"], "0.9.0", false)[0];
        assert_eq!((e.sha256.as_str(), &e.inside), (a.as_str(), &crate::downloads::Inside::Listed(b.clone())));
        assert!(l.names(&a) && !l.names(&b) && !l.names("#contents"));
        // changed, taken out or added afterwards
        for (from, to) in [(b.as_str(), c.as_str()), (&format!("#contents {a} {b}\\n"), ""), ("runtime v1", &format!("#contents {a} {c}\\nruntime v1"))] {
            let bad = good.replacen(from, to, 1);
            assert!(bad != good && read(bad.as_bytes(), &known).is_err(), "{to}");
        }
    }

    /// What scripts/sign-list.py writes is read here, with either of two keys, and its numbers only grow.
    #[test]
    fn the_script_and_pogue_agree() {
        let d = std::env::temp_dir().join(format!("pogue-sign-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let run = |c: &str, args: &[&str]| {
            let o = std::process::Command::new(c).args(args).current_dir(&d).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/sign-list.py");
        for k in ["one.pem", "two.pem"] {
            run("openssl", &["genpkey", "-algorithm", "ed25519", "-out", k]);
        }
        std::fs::write(d.join("pogue"), "a program").unwrap();
        std::fs::write(d.join("downloads_x.txt"), "runtime v1 ā 0\n").unwrap();
        std::fs::write(d.join("wine.tar"), "a runner").unwrap();
        run("xz", &["-k", "wine.tar"]);
        run(script, &["one.pem", "first", "--file", "pogue", "1.0.0", "x86_64", "pogue", "--file", "wine-pogue", "12.0-pogue1", "x86_64", "wine.tar.xz", "--list", "downloads_x.txt"]);
        run(script, &["one.pem", "second", "--key2", "two.pem", "--before", "first", "--file", "pogue", "1.0.1", "x86_64", "pogue"]);
        let public = |k: &str| vec![unhex(&run(script, &["--public", k])).unwrap()];
        let of = |f: &str, k: &str| read(&std::fs::read(d.join(f)).unwrap(), &public(k));
        let first = of("first", "one.pem").unwrap();
        let [wine, pogue] = &first.files[..] else { panic!("{:?}", first.files) };
        assert!(pogue.size == 9 && pogue.contents.is_empty() && first.lists["downloads_x.txt"] == "runtime v1 ā 0\n" && of("first", "two.pem").is_err());
        // (of a packed file it says what is in it, and goes on saying so)
        assert!(wine.sha256 == github::sha256_file(&d.join("wine.tar.xz")).unwrap() && wine.contents == github::sha256_of(b"a runner"));
        for k in ["one.pem", "two.pem"] {
            let second = of("second", k).unwrap();
            assert!(second.number > first.number && second.files.iter().map(|f| f.version.as_str()).eq(["12.0-pogue1", "1.0.1", "1.0.0"]));
            assert_eq!(second.files[0], *wine);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A line of a list can name the second place's file too: it is taken when the first address gives none, or another one.
    #[test]
    fn a_second_address_is_tried() {
        let d = std::env::temp_dir().join(format!("pogue-addresses-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("changed"), "something newer").unwrap();
        std::fs::write(d.join("copy"), "the patches").unwrap();
        for first in ["gone", "changed"] {
            let line = format!("patches v1 {} 0 {} {}", github::sha256_of(b"the patches"), d.join(first).display(), d.join("copy").display());
            let e = &crate::downloads::parse(&line, "1.0.0", true)[0];
            let got = crate::downloads::fetch_until(&|| false, &|_| {}, e, &d.join(format!("cache-{first}")), true, &mut |_| {}).unwrap();
            assert_eq!(std::fs::read(got).unwrap(), b"the patches", "{first}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// scripts/backup.py fills the second place's folder with the files as they are, and says when they aren't.
    #[test]
    fn the_second_copy_is_the_same_and_signed() {
        let d = std::env::temp_dir().join(format!("pogue-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (data, to) = (d.join("data"), d.join("copy"));
        std::fs::create_dir_all(data.join("patches")).unwrap();
        std::fs::create_dir_all(data.join("art")).unwrap();
        let (k, other) = (key(), key());
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/backup.py");
        let run = |key: &Ed25519KeyPair, check: bool| {
            let o = std::process::Command::new(script).arg(&data).arg("--into").arg(&to).args(["--key", &hex(key.public_key().as_ref())])
                .args(check.then_some("--check")).output().unwrap();
            (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
        };
        let names = ["knownapps.json", "downloads.txt", "downloads_runners.txt", "downloads_patches.txt", "downloads_waydroid.txt", "patches/xbox360.tar.gz", "art/picture.png"];
        for n in names {
            std::fs::write(data.join(n), n).unwrap();
        }
        // nothing without a list, nor with one that somebody else signed
        assert!(!run(&k, false).0);
        std::fs::write(data.join("signed.txt"), sign(&[&other], &body(1, "1.0.0"))).unwrap();
        assert!(!run(&k, false).0 && !to.exists());
        std::fs::write(data.join("signed.txt"), sign(&[&k], &body(1, "1.0.0"))).unwrap();
        assert!(run(&k, false).0);
        assert!(!to.join("art").exists() && std::fs::read(to.join("patches/xbox360.tar.gz")).unwrap() == b"patches/xbox360.tar.gz");
        assert!(run(&k, true).0);
        let (same, said) = run(&other, true);
        assert!(!same && said.contains("not signed"), "{said}");
        std::fs::write(to.join("downloads.txt"), "other").unwrap();
        std::fs::write(to.join("more"), "x").unwrap();
        std::fs::remove_file(to.join("knownapps.json")).unwrap();
        let (same, said) = run(&k, true);
        assert!(!same && ["downloads.txt: not the same", "knownapps.json: not in the copy", "more: doesn't belong"].iter().all(|w| said.contains(w)), "{said}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A list of downloads is the one of that name in it, wherever its address is; one that isn't in it is none.
    #[test]
    fn a_list_of_downloads_out_of_it() {
        let k = key();
        let body = serde_json::json!({"format": 1, "number": 1, "lists": {"downloads.txt": "wine", "downloads_psp.txt": "psp", KNOWN: "{}"}}).to_string();
        let l = read(&sign(&[&k], &body), &[k.public_key().as_ref().to_vec()]).unwrap();
        assert_eq!(l.list("https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/downloads.txt"), Some("wine"));
        assert_eq!(l.list("https://raw.githubusercontent.com/geoffwoollams/wine-pogue/main/downloads.txt"), Some("wine"));
        assert_eq!(l.list("https://raw.githubusercontent.com/geoffwoollams/ppsspp-pogue/main/downloads_psp.txt?h=1"), Some("psp"));
        assert_eq!(l.list(crate::knownapps::URL), Some("{}"));
        assert_eq!(l.list("https://raw.githubusercontent.com/geoffwoollams/ps2-pogue/main/downloads_ps2.txt"), None);
        assert!(l.list("").is_none() && l.list("downloads_psp.txt/").is_none());
    }

    /// A release counts by its tag: the version it names, for this kind of computer, with the checksum it says.
    #[test]
    fn a_release_is_what_it_names() {
        let k = key();
        let f = |name: &str, version: &str, arch: &str, c: &str| serde_json::json!({"name": name, "version": version, "arch": arch, "sha256": c.repeat(64), "size": 1});
        let mut packed = f("wine-pogue", "12.0-pogue3", "x86_64", "a");
        packed["contents"] = "b".repeat(64).into();
        let mut odd = f("wine-pogue", "12.0-pogue2", "x86_64", "c");
        odd["contents"] = "../x".into();
        let body = serde_json::json!({"format": 1, "number": 1, "files": [packed, odd, f("wine-pogue", "12.0-rc1-pogue1", "x86_64", "d"), f("wine-pogue", "12.0-pogue4", "aarch64", "e"),
            f("pogue", "1.0.0", "x86_64", "f"), f("pogue", "1.0.0-rc2", "x86_64", "0"), f("pogue", "0.9.9", "x86_64", "1"), f("pogue", "1.0.1", "aarch64", "2")]}).to_string();
        let l = read(&sign(&[&k], &body), &[k.public_key().as_ref().to_vec()]).unwrap();
        let of = |name: &str, tag: &str, arch| l.file_for(name, version_of(name, tag), arch).map(|f| (f.sha256[..1].to_string(), f.contents.clone()));
        // named, with what is in it, or with nobody's word on that
        assert_eq!(of("wine-pogue", "12.0-pogue3", Arch::X86_64), Some(("a".into(), "b".repeat(64))));
        assert_eq!(of("wine-pogue", "12.0-pogue2", Arch::X86_64), Some(("c".into(), String::new())));
        assert_eq!(of("pogue", "v1.0.0", Arch::X86_64), Some(("f".into(), String::new())));
        // not named: another version, another computer's, a tag that only looks like it
        for (name, tag, arch) in [("wine-pogue", "12.0-pogue4", Arch::X86_64), ("wine-pogue", "12.0-pogue5", Arch::X86_64), ("wine-pogue", "v12.0-pogue3", Arch::X86_64),
                                  ("pogue", "v1.0.1", Arch::X86_64), ("pogue", "12.0-pogue3", Arch::X86_64), ("wine-pogue", "12.0-pogue3", Arch::Aarch64), ("pogue-manager", "v1.0.0", Arch::X86_64)] {
            assert_eq!(of(name, tag, arch), None, "{name} {tag}");
        }
        // named with another checksum than the file that came has
        assert_ne!(of("pogue", "v1.0.0", Arch::X86_64).unwrap().0, github::sha256_of(b"another Pogue")[..1]);
        // until the newest is in it, the newest before it that is: by tag, and never one after it
        assert_eq!(l.before("wine-pogue", "12.0-pogue4", Arch::X86_64), ["12.0-pogue3", "12.0-pogue2", "12.0-rc1-pogue1"]);
        assert_eq!(l.before("wine-pogue", "12.0-pogue3", Arch::X86_64), ["12.0-pogue2", "12.0-rc1-pogue1"]);
        assert_eq!(l.before("pogue", "v1.0.1", Arch::X86_64), ["v1.0.0", "v1.0.0-rc2", "v0.9.9"]);
        assert_eq!(l.before("pogue", "v1.0.0-rc2", Arch::X86_64), ["v0.9.9"]);
        assert!(l.before("pogue", "v0.9.9", Arch::X86_64).is_empty() && l.before("wine-pogue", "12.0-pogue9", Arch::Aarch64) == ["12.0-pogue4"]);
    }

    /// With the internet too, an older list doesn't take the place of a newer one that is here.
    #[test]
    fn online_the_newest_counts() {
        let k = key();
        let of = |n, v: &str| read(&sign(&[&k], &body(n, v)), &[k.public_key().as_ref().to_vec()]).unwrap();
        let (old, new) = (of(5, "1.0.0"), of(6, "1.0.0"));
        assert_eq!(counts(&old, Some(&new), "1.0.0"), Counts::Here);
        assert_eq!(counts(&new, Some(&new), "1.0.0"), Counts::Here);
        assert_eq!(counts(&new, Some(&old), "1.0.0"), Counts::New);
        assert_eq!(counts(&old, None, "1.0.0"), Counts::New);
        // from before this Pogue (the newest in it is the ARM one, 99): it says what is online, and is kept by nobody
        assert_eq!(counts(&new, None, "99.1"), Counts::ForNow);
        assert_eq!(counts(&new, Some(&old), "99.1"), Counts::ForNow);
        assert_eq!(counts(&old, Some(&new), "99.1"), Counts::Here);
    }

    #[test]
    fn each_file_is_for_its_own_computer() {
        let k = key();
        let l = read(&sign(&[&k], &body(1, "1.0.0")), &[k.public_key().as_ref().to_vec()]).unwrap();
        let of = |a: Arch| l.files.iter().filter(|f| f.is_for(a)).map(|f| format!("{} {}", f.name, f.version)).collect::<Vec<_>>();
        assert_eq!(of(Arch::X86_64), ["pogue 1.0.0", "pogue 0.1.0", "font 1"]);
        assert_eq!(of(Arch::Aarch64), ["pogue 99.0", "font 1"]);
        // (one with no checksum, or for a computer nobody here knows, isn't there at all)
        assert_eq!(l.files.len(), 4);
    }

    #[test]
    fn nothing_older_is_taken() {
        let k = key();
        let of = |n, v: &str| read(&sign(&[&k], &body(n, v)), &[k.public_key().as_ref().to_vec()]).unwrap();
        let (old, new) = (of(5, "1.0.0"), of(6, "1.0.0"));
        assert!(too_old(&old, Some(&new), "1.0.0").is_some() && too_old(&new, Some(&old), "1.0.0").is_none() && too_old(&new, Some(&new), "1.0.0").is_none());
        // a computer that knows none yet knows at least how old it is itself: the newest Pogue in it is the ARM one, 99
        assert!(too_old(&old, None, "1.0.0").is_none() && too_old(&old, None, "99.1").is_some());
    }

    /// What `second_place_child` finds, with its own folders and a GitHub of its own. `first`, `second`: what each place answers
    /// (None: nothing is there). `closed`: there is no server. `kept`: the list that is here.
    struct Places<'a> {
        first: Option<(u16, &'a [u8])>,
        second: Option<(u16, &'a [u8])>,
        closed: bool,
        kept: Option<&'a [u8]>,
    }

    fn places(k: &Ed25519KeyPair, p: Places) -> (std::collections::HashMap<String, String>, Vec<String>) {
        use std::io::{BufRead, Write};
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let home = std::env::temp_dir().join(format!("pogue-places-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("data/pogue")).unwrap();
        if let Some(t) = p.kept {
            std::fs::write(home.join("data/pogue/signed.txt"), t).unwrap();
        }
        let answers: Vec<(&str, Option<(u16, Vec<u8>)>)> = vec![("/first", p.first.map(|a| (a.0, a.1.to_vec()))), ("/second", p.second.map(|a| (a.0, a.1.to_vec())))];
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", server.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                let mut line = String::new();
                let mut r = std::io::BufReader::new(s.try_clone().unwrap());
                r.read_line(&mut line).unwrap();
                while let mut head = String::new() {
                    if r.read_line(&mut head).unwrap() <= 2 {
                        break;
                    }
                }
                let path = line.split(' ').nth(1).unwrap_or_default().to_string();
                seen.lock().unwrap().push(path.clone());
                let (status, body) = answers.iter().find(|a| a.0 == path).and_then(|a| a.1.clone()).unwrap_or_else(|| {
                    // (GitHub's releases before the newest, each by its tag)
                    match path.rsplit_once("/releases/tags/") {
                        Some((_, tag)) => (200, format!(r#"{{"tag_name":"{tag}","assets":[{{"name":"wine-pogue-x86_64.tar.xz","browser_download_url":"https://x/y"}}]}}"#).into_bytes()),
                        None => (404, Vec::new()),
                    }
                });
                let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).and_then(|()| s.write_all(&body));
            }
        });
        let closed = "http://127.0.0.1:1";
        let from = if p.closed { closed } else { &at };
        let o = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "net::signed::tests::second_place_child", "--nocapture", "--test-threads=1"])
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("POGUE_TEST_PLACES", "1")
            .env("POGUE_TEST_SIGN_KEY", hex(k.public_key().as_ref()))
            .env("POGUE_TEST_SIGNED_LIST", format!("{from}/first"))
            .env("POGUE_TEST_SIGNED_SECOND", format!("{from}/second"))
            .env("POGUE_TEST_GITHUB", from)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        assert!(o.status.success(), "{out}{}", String::from_utf8_lossy(&o.stderr));
        let found = out.lines().filter_map(|l| l.split_once("found ")?.1.split_once('=')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let _ = std::fs::remove_dir_all(&home);
        let asked = asked.lock().unwrap().clone();
        (found, asked)
    }

    /// Only does something as `places` starts it.
    #[test]
    fn second_place_child() {
        if std::env::var_os("POGUE_TEST_PLACES").is_none() {
            return;
        }
        let say = |what: &str, is: String| println!("found {what}={}", is.replace('\n', " "));
        say("list", match counted(false) {
            Ok((l, why)) => format!("{} {}", l.number, if why.is_none() { "asked" } else { "kept" }),
            Err(_) => "none".into(),
        });
        say("downloads", match list("https://x/downloads.txt") {
            Ok(t) => t.unwrap_or_default(),
            Err(_) => "error".into(),
        });
        say("named", match Named::of("wine-pogue", "12.0-pogue2") {
            Ok(Named::Is { sha256, .. }) => sha256[..1].into(),
            Ok(_) => "no".into(),
            Err(_) => "error".into(),
        });
        let r = |tag: &str| github::Release { tag_name: tag.into(), assets: vec![github::Asset { name: "wine-pogue-x86_64.tar.xz".into(), ..Default::default() }], ..Default::default() };
        for (what, tag) in [("newer", "12.0-pogue9"), ("same", "12.0-pogue2")] {
            say(what, match release("geoffwoollams/wine-pogue", "wine-pogue", r(tag)) {
                Ok(o) => o.map_or("none".into(), |o| o.tag_name),
                Err(_) => "couldn't".into(),
            });
        }
        say("pogue", match release("geoffwoollams/pogue", "pogue", r("v999.0")) {
            Ok(o) => o.map_or("none".into(), |o| o.tag_name),
            Err(_) => "couldn't".into(),
        });
        let check = |r: Result<bool, String>| r.map_or("couldn't", |new| if new { "newer" } else { "nothing" }).to_string();
        say("console", check(crate::consoles::Console::Psp.outdated()));
        say("android", check(crate::android::outdated()));
        say("known", match crate::knownapps::fetch() {
            Ok(_) => std::fs::read_to_string(crate::knownapps::file()).unwrap_or_default(),
            Err(_) => "error".into(),
        });
        say("fetch", match fetch() {
            Ok(_) => "ok".into(),
            Err(_) => "error".into(),
        });
        say("here", here().map_or("none".into(), |l| l.number.to_string()));
    }

    #[test]
    fn the_second_place_is_asked_when_the_first_gives_nothing() {
        let (k, other) = (key(), key());
        let list = |k: &Ed25519KeyPair, number: u64| {
            let f = |name: &str, version: &str, c: &str| serde_json::json!({"name": name, "version": version, "arch": "any", "sha256": c.repeat(64), "size": 1});
            let body = serde_json::json!({"format": 1, "number": number, "made": 1,
                "lists": {"downloads.txt": format!("list {number}"), KNOWN: r#"{"format":1,"apps":[]}"#,
                    "downloads_psp.txt": format!("runtime v2 {} 0 https://x/psp\n", "c".repeat(64)),
                    "downloads_waydroid.txt": format!("runtime v2 {} 0 https://x/android\n", "d".repeat(64))},
                "files": [f("pogue", crate::selfinstall::version(), "a"), f("wine-pogue", "12.0-pogue2", "b")]});
            sign(&[k], &body.to_string())
        };
        let (good, newer, stranger) = (list(&k, 5), list(&k, 7), list(&other, 9));
        let run = |first, second, closed, kept| places(&k, Places { first, second, closed, kept });
        let is = |found: &std::collections::HashMap<String, String>, want: &[(&str, &str)]| {
            for (what, is) in want {
                assert_eq!(found.get(*what).map(String::as_str), Some(*is), "{what}: {found:?}");
            }
        };

        // the first answers: the second is never asked
        let (found, asked) = run(Some((200, &good[..])), Some((200, &newer[..])), false, None);
        is(&found, &[("list", "5 asked"), ("downloads", "list 5"), ("named", "b"), ("newer", "12.0-pogue2"), ("same", "12.0-pogue2"), ("console", "newer"), ("android", "newer"), ("fetch", "ok"), ("here", "5")]);
        assert!(!asked.iter().any(|a| a == "/second"), "{asked:?}");

        // the first is gone, sends rubbish, or something signed by somebody else
        for first in [None, Some((404, &b"gone"[..])), Some((451, &b""[..])), Some((500, &good[..])), Some((200, &b"<html>"[..])), Some((200, &stranger[..]))] {
            let (found, asked) = run(first, Some((200, &good[..])), false, None);
            is(&found, &[("list", "5 asked"), ("downloads", "list 5"), ("named", "b"), ("newer", "12.0-pogue2"), ("known", r#"{"format":1,"apps":[]}"#), ("fetch", "ok"), ("here", "5")]);
            assert!(asked.iter().any(|a| a == "/second"), "{asked:?}");
        }

        // the second has an older list than the one here: that one counts
        let (found, _) = run(None, Some((200, &good[..])), false, Some(&newer[..]));
        is(&found, &[("list", "7 asked"), ("downloads", "list 7"), ("here", "7")]);

        // neither gives one: the kept one counts, and what it can't say is not "nothing new"
        for (first, second) in [(None, None), (Some((200, &b"<html>"[..])), Some((200, &stranger[..])))] {
            let (found, _) = run(first, second, false, Some(&good[..]));
            is(&found, &[("list", "5 kept"), ("downloads", "list 5"), ("named", "b"), ("newer", "12.0-pogue2"), ("same", "12.0-pogue2"), ("pogue", "couldn't"), ("console", "couldn't"), ("android", "couldn't"), ("known", r#"{"format":1,"apps":[]}"#), ("fetch", "error"), ("here", "5")]);
        }

        // neither, and none kept
        let (found, _) = run(None, None, false, None);
        is(&found, &[("list", "none"), ("downloads", "error"), ("named", "error"), ("newer", "couldn't"), ("pogue", "couldn't"), ("known", "error"), ("fetch", "error"), ("here", "none")]);

        // no network at all
        let (found, asked) = run(None, None, true, Some(&good[..]));
        is(&found, &[("list", "5 kept"), ("downloads", "list 5"), ("newer", "couldn't"), ("pogue", "couldn't"), ("fetch", "error")]);
        assert!(asked.is_empty());
        let (found, _) = run(None, None, true, None);
        is(&found, &[("list", "none"), ("newer", "couldn't"), ("fetch", "error")]);
    }
}
