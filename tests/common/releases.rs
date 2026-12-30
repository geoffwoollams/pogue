//! Made-up releases of Pogue's own repositories, served from here (POGUE_TEST_GITHUB), with the small files that make one from
//! the one before.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub fn sum(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// Bytes that don't get smaller.
pub fn noise(seed: u32, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2654435761) | 1;
    (0..len).map(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 11) as u8
    }).collect()
}

/// What both begin and end with is taken from the old one, the rest is new.
pub fn delta(tags: (&str, &str), old: &[u8], new: &[u8]) -> Vec<u8> {
    const PIECE: usize = 32 << 20;
    let first = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let last = old[first..].iter().rev().zip(new[first..].iter().rev()).take_while(|(a, b)| a == b).count();
    let mut table = String::new();
    let mut same = |from: usize, len: usize| for at in (0..len).step_by(PIECE) {
        table += &format!("c {} {} -\n", PIECE.min(len - at), from + at);
    };
    same(0, first);
    let middle = &new[first..new.len() - last];
    let data = zstd::bulk::compress(middle, 3).unwrap();
    let mut tail = String::new();
    std::mem::swap(&mut tail, &mut table);
    if !middle.is_empty() {
        tail += &format!("d {} {}\n", middle.len(), data.len());
    }
    for at in (0..last).step_by(PIECE) {
        tail += &format!("c {} {} -\n", PIECE.min(last - at), old.len() - last + at);
    }
    let packed = zstd::bulk::compress(tail.as_bytes(), 3).unwrap();
    let mut out = format!("pogue-delta 1\nfrom {}\nto {}\nold {} {}\nnew {} {}\ntable {} {}\n\n", tags.0, tags.1, old.len(), sum(old), new.len(), sum(new), tail.len(), packed.len()).into_bytes();
    out.extend(packed);
    if !middle.is_empty() {
        out.extend(data);
    }
    out
}

pub fn unxz(file: &[u8]) -> Vec<u8> {
    let mut c = std::process::Command::new("xz").arg("-dc").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let (mut to, file) = (c.stdin.take().unwrap(), file.to_vec());
    let feed = std::thread::spawn(move || to.write_all(&file));
    let mut out = Vec::new();
    c.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    feed.join().unwrap().unwrap();
    out
}

/// What a list of downloads says is in a file, as a comment.
pub fn inside(file: &[u8]) -> String {
    format!("#contents {} {}\n", sum(file), sum(&unxz(file)))
}

type Files = HashMap<String, Vec<u8>>;

pub struct Releases {
    /// For POGUE_TEST_GITHUB.
    pub base: String,
    files: Arc<Mutex<Files>>,
    /// Each as "GET repository TAG/FILE".
    asked: Arc<Mutex<Vec<String>>>,
    /// Questions about deltas get no answer, for as long as anybody waits.
    pub silent: Arc<AtomicBool>,
    /// Deltas stop in the middle, and never go on.
    pub stuck: Arc<AtomicBool>,
}

impl Releases {
    pub fn new() -> Releases {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let (files, asked) = (Arc::new(Mutex::new(Files::new())), Arc::new(Mutex::new(Vec::new())));
        let (f, a) = (files.clone(), asked.clone());
        let silent = Arc::new(AtomicBool::new(false));
        let stuck = Arc::new(AtomicBool::new(false));
        let (quiet, half) = (silent.clone(), stuck.clone());
        std::thread::spawn(move || for mut s in l.incoming().flatten() {
            let (f, a, quiet, half) = (f.clone(), a.clone(), quiet.clone(), half.clone());
            std::thread::spawn(move || {
                let (mut r, mut head) = (BufReader::new(s.try_clone().unwrap()), String::new());
                while r.read_line(&mut head).is_ok_and(|n| n > 2) {}
                let mut words = head.split_whitespace();
                let (how, at) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
                a.lock().unwrap().push(format!("{how} {}", at.trim_start_matches("/geoffwoollams/").replace("/releases/download/", " ")));
                if quiet.load(Ordering::Relaxed) && (how == "HEAD" || at.ends_with("SHA256SUMS")) {
                    std::thread::sleep(std::time::Duration::from_secs(120));
                    return;
                }
                let from: usize = head.lines().find_map(|l| l.strip_prefix("Range: bytes=")?.trim_end_matches('-').parse().ok()).unwrap_or(0);
                let Some(body) = f.lock().unwrap().get(&at).cloned() else {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                };
                let body = &body[from.min(body.len())..];
                let _ = write!(s, "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", if from > 0 { "206 Partial Content" } else { "200 OK" }, body.len());
                if half.load(Ordering::Relaxed) && how != "HEAD" && at.ends_with(".delta") {
                    let _ = s.write_all(&body[..body.len() / 2]);
                    std::thread::sleep(std::time::Duration::from_secs(120));
                } else if how != "HEAD" {
                    let _ = s.write_all(body);
                }
            });
        });
        Releases { base, files, asked, silent, stuck }
    }

    /// Another file of a release, and its address.
    pub fn put(&self, repository: &str, tag: &str, name: &str, data: &[u8]) -> String {
        let at = format!("/geoffwoollams/{repository}/releases/download/{tag}/{name}");
        let url = format!("{}{at}", self.base);
        self.files.lock().unwrap().insert(at, data.into());
        url
    }

    /// A file of a release, in its list, with a delta from the one of the release `before`. Its address and checksum.
    pub fn publish(&self, repository: &str, tag: &str, name: &str, data: &[u8], before: Option<(&str, &[u8])>) -> (String, String) {
        let inside = |d: &[u8]| if name.ends_with(".xz") { unxz(d) } else { d.to_vec() };
        let new = inside(data);
        let mut sums = format!("{}  {name}\n", sum(data));
        if name.ends_with(".xz") {
            sums += &self::inside(data);
        }
        if let Some((from, old)) = before {
            let d = delta((from, tag), &inside(old), &new);
            let name = format!("{}.from-{from}.delta", name.trim_end_matches(".xz").trim_end_matches(".tar"));
            sums += &format!("{}  {name}\n", sum(&d));
            self.put(repository, tag, &name, &d);
        }
        let list = format!("/geoffwoollams/{repository}/releases/download/{tag}/SHA256SUMS");
        self.files.lock().unwrap().entry(list).or_default().extend(sums.as_bytes());
        (self.put(repository, tag, name, data), sum(data))
    }

    /// What was got since the last time.
    pub fn got(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap()).iter().filter_map(|a| a.strip_prefix("GET ").map(String::from)).filter(|a| !a.ends_with("SHA256SUMS")).collect()
    }
}
