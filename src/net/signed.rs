//! The signed list: what Pogue itself and everything that games run on should be, by SHA-256, for a computer that can't ask the
//! internet. One Pogue hands it to the next, and it counts for the signature on it alone, never for who gave it.
//!
//! It is a text: a first line that says what it is, a line for each signature, an empty line, and a JSON body. A signature is
//! Ed25519 over CONTEXT and the body's bytes. The body has a number that only grows (nothing older than what is known here is
//! taken), when it was made, the files with their names, versions and the kind of computer each is for, and the lists of
//! downloads whole. scripts/sign-list.py writes it.
use crate::arch::Arch;
use crate::{github, paths, util};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The public halves of the keys that sign it, 64 hex digits each: the one in use, and the next one, so that a key can be
/// replaced. Were both None there would be no such list, and without the internet nothing would be taken without a code.
pub const PUBLIC_KEYS: [Option<&str>; 2] =
    [Some("1f70c508d0e87ffb744df37ac8182f16de3388d2a42ab447326e86aeeb5f70cd"), Some("83b247bf334045e64d8156fb48e6a9b3a5422c9d952c3d7d0b44224804f5a69b")];

const HEAD: &str = "pogue-signed-list 1";
const CONTEXT: &[u8] = b"pogue signed list 1\n";
const FORMAT: u32 = 1;
pub const MOST: u64 = 16 << 20;
const URL: &str = "https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/signed.txt";
/// What the list of the known games is called in it.
pub const KNOWN: &str = "knownapps.json";
/// In `arch`, for what every computer can use.
const ANY: &str = "any";

#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct File {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub sha256: String,
    pub size: u64,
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
    l.files.retain(|f| known(&f.arch) && !f.name.is_empty() && github::parse_sha256(&f.sha256).as_deref() == Some(f.sha256.as_str()));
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
    let text = github::fetch_text_up_to(&url(), MOST + 1)?;
    take(text.as_bytes())
}

fn url() -> String {
    #[cfg(debug_assertions)]
    if let Ok(u) = std::env::var("POGUE_TEST_SIGNED_LIST") {
        return u;
    }
    URL.into()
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
        run(script, &["one.pem", "first", "--file", "pogue", "1.0.0", "x86_64", "pogue", "--list", "downloads_x.txt"]);
        run(script, &["one.pem", "second", "--key2", "two.pem", "--before", "first", "--file", "pogue", "1.0.1", "x86_64", "pogue"]);
        let public = |k: &str| vec![unhex(&run(script, &["--public", k])).unwrap()];
        let of = |f: &str, k: &str| read(&std::fs::read(d.join(f)).unwrap(), &public(k));
        let first = of("first", "one.pem").unwrap();
        assert!(first.files[0].size == 9 && first.lists["downloads_x.txt"] == "runtime v1 ā 0\n" && of("first", "two.pem").is_err());
        for k in ["one.pem", "two.pem"] {
            let second = of("second", k).unwrap();
            assert!(second.number > first.number && second.files.iter().map(|f| f.version.as_str()).eq(["1.0.1", "1.0.0"]));
        }
        std::fs::remove_dir_all(&d).unwrap();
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
}
