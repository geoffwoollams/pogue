//! Takers and givers in one process, each giver at an address of its own on the loopback network, and some of them up to no good.
use super::giving::{self, tests::have};
use super::taking::{Else, Not, Round};
use super::*;
use crate::github::sha256_of;
use crate::net::proto::{self, Hello, Msg};
use crate::net::wire::{Channel, Frame, NOISE};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

pub static ON: AtomicBool = AtomicBool::new(false);

/// Those that count how many are served at once go one after the other.
static ONE: Mutex<()> = Mutex::new(());
pub fn one() -> MutexGuard<'static, ()> {
    held(&ONE)
}

const SECS: Duration = Duration::from_secs(5);

fn identity() -> Identity {
    let kp = snow::Builder::new(NOISE.parse().unwrap()).generate_keypair().unwrap();
    let mut i = Identity { private: [0; 32], public: [0; 32] };
    i.private.copy_from_slice(&kp.private);
    i.public.copy_from_slice(&kp.public);
    i
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("pogue-source-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let f = self.0.join(name);
        std::fs::write(&f, data).unwrap();
        f
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Bytes that are nowhere else.
fn data(seed: u8, len: usize) -> Vec<u8> {
    let mut x = seed as u32 + 1;
    (0..len).map(|_| {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        (x >> 24) as u8
    }).collect()
}

/// A listener at 127.0.0.`n` that does this with each connection, once it is greeted.
fn at(n: u8, work: impl Fn(Channel) + Send + Sync + 'static) -> (Near, Arc<AtomicUsize>) {
    let id = identity();
    let l = TcpListener::bind((std::net::Ipv4Addr::new(127, 0, 0, n), 0)).unwrap();
    let near = Near { id: id.fingerprint(), addrs: vec![l.local_addr().unwrap()] };
    let (work, times) = (Arc::new(work), Arc::new(AtomicUsize::new(0)));
    let count = times.clone();
    std::thread::spawn(move || for s in l.incoming().flatten() {
        count.fetch_add(1, Ordering::SeqCst);
        let (id, work) = (id.clone(), work.clone());
        std::thread::spawn(move || {
            let Ok(mut ch) = Channel::accept(s, &id, SECS) else { return };
            let Ok(Msg::Hello(_)) = ch.recv_json(proto::HELLO_LIMIT) else { return };
            let _ = ch.send_json(&Msg::Hello(Hello { proto: 1, min_proto: 1, caps: vec![proto::SOURCE.into()], ..Default::default() }));
            work(ch);
        });
    });
    (near, times)
}

/// As Pogue does it.
fn honest(n: u8) -> (Near, Arc<AtomicUsize>) {
    ON.store(true, Ordering::SeqCst);
    at(n, |mut ch| if let Ok(m) = ch.recv_json(proto::SMALL_LIMIT) {
        let _ = giving::answer(ch, m);
    })
}

/// One that says it has everything, so large, and answers a question for a file with this.
fn crooked(n: u8, size: u64, work: impl Fn(&mut Channel, u64) + Send + Sync + 'static) -> (Near, Arc<AtomicUsize>) {
    at(n, move |mut ch| while let Ok(m) = ch.recv_json(proto::SMALL_LIMIT) {
        match m {
            Msg::Has { sums } => {
                let _ = ch.send_json(&Msg::Held { held: (0..sums.len() as u32).map(|i| (i, size)).collect() });
            }
            Msg::Hand { from, .. } => work(&mut ch, from),
            _ => return,
        }
    })
}

fn sends(ch: &mut Channel, bytes: &[u8]) {
    for c in bytes.chunks(50_000) {
        if ch.send_data(c, false).is_err() {
            return;
        }
    }
}

fn round(near: &[&Near], sum: &str) -> Round {
    Round::ask_as(identity(), near.iter().map(|n| (*n).clone()).collect(), &[sum.to_string()], false)
}

fn get(r: &mut Round, sum: &str, part: &Path) -> Result<(), Not> {
    r.get(sum, part, Else::Internet, &|| false, &mut |_| {})
}

#[test]
fn a_file_comes_and_carries_on() {
    let _one = one();
    let d = Dir::new("whole");
    let all = data(1, 3_000_000);
    let sum = sha256_of(&all);
    have(&sum, &d.file("here", &all));
    let (a, times) = honest(10);
    let part = d.0.join("part");
    let mut r = round(&[&a], &sum);
    assert!(r.has(&sum) && r.size(&sum) == Some(3_000_000));
    let mut seen = Vec::new();
    assert_eq!(r.get(&sum, &part, Else::Internet, &|| false, &mut |n| seen.push(n)), Ok(()));
    assert!(std::fs::read(&part).unwrap() == all && seen.last() == Some(&3_000_000) && seen.windows(2).all(|w| w[0] <= w[1]));
    // the same connection again; cut at any point, it goes on from there, and with too much it begins again
    for have in [0, 1, 59_999, 60 << 10, 1_234_567, 2_999_999, 3_000_000] {
        std::fs::write(&part, &all[..have]).unwrap();
        let mut first = None;
        assert_eq!(r.get(&sum, &part, Else::Internet, &|| false, &mut |n| { first.get_or_insert(n); }), Ok(()), "{have}");
        assert!(first == Some(have as u64) && std::fs::read(&part).unwrap() == all);
    }
    // (a while later: it is looked at and put in place between two of them)
    std::thread::sleep(Duration::from_millis(1500));
    std::fs::write(&part, data(2, 3_100_000)).unwrap();
    assert!(r.get(&sum, &part, Else::Nothing, &|| false, &mut |_| {}) == Ok(()) && std::fs::read(&part).unwrap() == all);
    // something else lay there: it is seen at the end, and not held against the one who sent the rest
    std::fs::write(&part, data(2, 1_000_000)).unwrap();
    assert!(get(&mut r, &sum, &part) == Ok(()) && std::fs::read(&part).unwrap() == all && r.has(&sum));
    assert_eq!(times.load(Ordering::SeqCst), 1);
    // stopped
    std::fs::write(&part, b"").unwrap();
    assert_eq!(r.get(&sum, &part, Else::Internet, &|| true, &mut |_| {}), Err(Not::Stopped));
    // nobody has this
    let none = sha256_of(b"nobody has this");
    assert!(!round(&[&a], &none).has(&none));
}

#[test]
fn who_sends_something_else_is_left_alone() {
    let _one = one();
    let d = Dir::new("liar");
    let all = data(3, 1_000_000);
    let sum = sha256_of(&all);
    have(&sum, &d.file("here", &all));
    let (liar, asked) = crooked(20, 1_000_000, |ch, from| {
        let _ = ch.send_json(&Msg::Comes { size: 1_000_000 });
        sends(ch, &data(4, 1_000_000)[from as usize..]);
    });
    let (good, _) = honest(21);
    let part = d.0.join("part");
    let mut r = round(&[&liar, &good], &sum);
    assert!(get(&mut r, &sum, &part) == Ok(()) && std::fs::read(&part).unwrap() == all);
    // (if it was asked at all, then never again: not under another name either)
    let mut r = round(&[&liar], &sum);
    if r.has(&sum) {
        std::fs::remove_file(&part).unwrap();
        assert_eq!(get(&mut r, &sum, &part), Err(Not::Here));
        assert_eq!(std::fs::metadata(&part).unwrap().len(), 0);
    }
    let before = asked.load(Ordering::SeqCst);
    let renamed = Near { id: "f".repeat(32), ..liar.clone() };
    assert!(!round(&[&liar], &sum).has(&sum) && !round(&[&renamed], &sum).has(&sum));
    assert_eq!(asked.load(Ordering::SeqCst), before);
}

/// It was slow, so the internet was to go on with it, but that hasn't got it either: then the slow one is asked again. Not one that
/// sent something wrong.
#[test]
fn a_slow_one_is_better_than_nothing() {
    let _one = one();
    let d = Dir::new("slow");
    let all = data(7, 300_000);
    let sum = sha256_of(&all);
    let part = d.0.join("part");
    let text = all.clone();
    let (slow, _) = crooked(60, 300_000, move |ch, from| {
        let _ = ch.send_json(&Msg::Comes { size: 300_000 });
        for c in text[from as usize..].chunks(2_000) {
            if ch.send_data(c, false).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    assert_eq!(get(&mut round(&[&slow], &sum), &sum, &part), Err(Not::Here));
    let some = std::fs::metadata(&part).unwrap().len();
    assert!(some > 0 && !round(&[&slow], &sum).has(&sum));
    let last = |n: &Near, sum: &str| Round::ask_as(identity(), vec![n.clone()], &[sum.to_string()], true);
    let mut first = None;
    assert_eq!(last(&slow, &sum).get(&sum, &part, Else::Nothing, &|| false, &mut |n| { first.get_or_insert(n); }), Ok(()));
    assert!(first == Some(some) && std::fs::read(&part).unwrap() == all);
    let (liar, _) = crooked(61, 1000, |ch, from| {
        let _ = ch.send_json(&Msg::Comes { size: 1000 });
        sends(ch, &[1; 1000][from as usize..]);
    });
    std::fs::remove_file(&part).unwrap();
    assert_eq!(get(&mut round(&[&liar], &sum), &sum, &part), Err(Not::Here));
    assert!(!last(&liar, &sum).has(&sum));
}

/// What is in a published file, packed by the Pogue that has it: whoever takes it compares that with what the release says.
#[test]
fn what_a_delta_made_is_handed_on() {
    use crate::downloads::newer::{tests::Releases, Update};
    use crate::{delta, given};
    let _one = one();
    let r = Releases::new("near", "near-x86_64.tar.xz", 2);
    let (d, e) = (Dir::new("made"), r.entry(1));
    let (cache, to, contents) = (d.0.join("cache"), d.0.join("given"), sha256_of(&r.contents[1]));
    let packed = |name: &str, what: &[u8]| {
        let (from, to) = (d.file("plain", what), d.0.join(name));
        delta::pack(&std::fs::File::open(from).unwrap(), &to, &|| false).unwrap();
        to
    };
    let take = |near: &[&Near]| {
        let _ = std::fs::remove_dir_all(&cache);
        let mut u = Update::look_in(to.clone(), |_| Some(100 << 30), &|| false, "x", &e, &cache, r.files[1].len() as u64, Vec::new());
        assert_eq!(u.know_contents(&|| false), Some(contents.clone()));
        let mut round = Round::ask_as(identity(), near.iter().map(|n| (*n).clone()).collect(), &[e.sha256.clone(), contents.clone()], false);
        let got = u.from_these(&mut round, Some(contents.clone()), &|| false, &mut |_, _| {}).unwrap();
        assert!(got.is_some() || std::fs::read_dir(&to).into_iter().flatten().flatten().all(|f| !f.file_name().to_string_lossy().starts_with('.')));
        got
    };
    // one that has neither, as a Pogue that knows nothing of this
    let (none, _) = honest(90);
    assert!(take(&[&none]).is_none());
    // another program, rubbish, and one that gets far too large: each alone, and with somebody honest too
    let other = std::fs::read(packed("other", &data(9, 400_000))).unwrap();
    let bomb = std::fs::read(packed("bomb", &vec![0; 80 << 20])).unwrap();
    let good = packed("good", &r.contents[1]);
    let liars: Vec<Near> = [other, data(10, 100_000), bomb].into_iter().enumerate().map(|(i, what)| crooked(91 + i as u8, what.len() as u64, move |ch, from| {
        let _ = ch.send_json(&Msg::Comes { size: what.len() as u64 });
        sends(ch, &what[from as usize..]);
    }).0).collect();
    for liar in &liars {
        assert!(take(&[liar]).is_none());
    }
    have(&contents, &good);
    let (a, _) = honest(95);
    let got = take(&[&liars[0], &liars[1], &liars[2], &a]).unwrap();
    assert!(got.is_contents() && std::fs::read(&got.file).unwrap() == r.contents[1]);
    got.keep_in(&to, "x", &e);
    let (k, at) = given::here(&to, "x").unwrap();
    assert_eq!((k.sha256.as_str(), k.contents.as_str(), sha256_of(&std::fs::read(at).unwrap())), (e.sha256.as_str(), contents.as_str(), sha256_of(&std::fs::read(&good).unwrap())));
    // the published file is taken where somebody has it
    have(&e.sha256, &d.file("published", &r.files[1]));
    let got = take(&[&a]).unwrap();
    assert!(!got.is_contents() && std::fs::read(&got.file).unwrap() == r.files[1]);
}

/// Half of it is wrong and from one that goes away: the next one's half is good, but the whole is not. It isn't to blame.
#[test]
fn a_wrong_half_costs_only_time() {
    let _one = one();
    let d = Dir::new("half");
    let all = data(5, 1_000_000);
    let sum = sha256_of(&all);
    have(&sum, &d.file("here", &all));
    let part = d.0.join("part");
    let (gone, _) = crooked(30, 1_000_000, |ch, _| {
        let _ = ch.send_json(&Msg::Comes { size: 1_000_000 });
        sends(ch, &data(6, 500_000));
        ch.all_within(Some(Duration::ZERO)); // (and nothing more is said)
    });
    assert_eq!(get(&mut round(&[&gone], &sum), &sum, &part), Err(Not::Here));
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 500_000);
    let (good, _) = honest(31);
    let mut r = round(&[&good], &sum);
    assert!(get(&mut r, &sum, &part) == Ok(()) && std::fs::read(&part).unwrap() == all);
    assert!(round(&[&good], &sum).has(&sum));
}

#[test]
fn nonsense_ends_the_talk() {
    let _one = one();
    let d = Dir::new("nonsense");
    let sum = sha256_of(b"what is wanted");
    type Work = fn(&mut Channel, u64);
    let kinds: [(&str, Work); 9] = [
        ("more than it said", |ch, _| { let _ = ch.send_json(&Msg::Comes { size: 100 }); sends(ch, &[1; 200]); }),
        ("another size", |ch, _| { let _ = ch.send_json(&Msg::Comes { size: 1 << 40 }); sends(ch, &[1; 200]); }),
        ("data first", |ch, _| sends(ch, &[1; 100])),
        ("nothing in it", |ch, _| { let _ = ch.send_json(&Msg::Comes { size: 100 }); for _ in 0..1000 { let _ = ch.send_data(&[], false); } }),
        ("packed", |ch, _| { let _ = ch.send_json(&Msg::Comes { size: 100 }); let _ = ch.send_data(&[1; 100], true); }),
        ("words in the middle", |ch, _| { let _ = ch.send_json(&Msg::Comes { size: 100 }); sends(ch, &[1; 50]); let _ = ch.send_json(&Msg::Done); }),
        ("something large", |ch, _| { let _ = ch.send_json(&Msg::Cancel { reason: "x".repeat(1 << 20) }); }),
        ("silence", |_, _| std::thread::sleep(Duration::from_secs(4))),
        ("a trickle", |ch, _| { let _ = ch.send_json(&Msg::Comes { size: 100 }); for _ in 0..100 { sends(ch, &[1]); std::thread::sleep(Duration::from_millis(100)); } }),
    ];
    for (i, (what, work)) in kinds.into_iter().enumerate() {
        let (a, _) = crooked(40 + i as u8, 100, work);
        let part = d.0.join(format!("part{i}"));
        let start = Instant::now();
        assert_eq!(get(&mut round(&[&a], &sum), &sum, &part), Err(Not::Here), "{what}");
        assert!(std::fs::metadata(&part).map_or(0, |m| m.len()) <= 100 && start.elapsed() < Duration::from_secs(6), "{what}: {:?}", start.elapsed());
    }
    // one frame that never becomes whole
    let l = TcpListener::bind("127.0.0.59:0").unwrap();
    let id = identity();
    let slow = Near { id: id.fingerprint(), addrs: vec![l.local_addr().unwrap()] };
    std::thread::spawn(move || for s in l.incoming().flatten() {
        let mut raw = s.try_clone().unwrap();
        let Ok(mut ch) = Channel::accept(s, &id, SECS) else { continue };
        let _ = ch.recv_json::<Msg>(proto::HELLO_LIMIT);
        let _ = ch.send_json(&Msg::Hello(Hello { proto: 1, min_proto: 1, caps: vec![proto::SOURCE.into()], ..Default::default() }));
        std::thread::spawn(move || {
            while let Ok(Msg::Has { sums }) = ch.recv_json(proto::SMALL_LIMIT) {
                let _ = ch.send_json(&Msg::Held { held: (0..sums.len() as u32).map(|i| (i, 100)).collect() });
            }
            use std::io::Write;
            let _ = raw.write_all(&[0xff, 0xff]);
            while raw.write_all(&[0]).is_ok() {
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    });
    let start = Instant::now();
    assert_eq!(get(&mut round(&[&slow], &sum), &sum, &d.0.join("slow")), Err(Not::Here));
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    // a size that can't be right
    let mut r = round(&[&crooked(58, 1 << 30, |_, _| {}).0], &sum);
    assert!(r.has(&sum));
    r.sized(&sum, 1..=100);
    assert!(!r.has(&sum) && get(&mut r, &sum, &d.0.join("large")) == Err(Not::Here) && !d.0.join("large").exists());
    // what is here stays when somebody says that all of it is less
    let less = crooked(57, 10, |ch, _| {
        let _ = ch.send_json(&Msg::Comes { size: 10 });
        sends(ch, &[0; 10]);
    });
    let part = d.file("good", &[7; 100]);
    assert!(get(&mut round(&[&less.0], &sum), &sum, &part) == Err(Not::Here) && std::fs::read(&part).unwrap() == [7; 100]);
    // files no list would have
    for (i, size) in [0, u64::MAX, 3 << 30].into_iter().enumerate() {
        assert!(!round(&[&crooked(60 + i as u8, size, |_, _| {}).0], &sum).has(&sum));
    }
}

#[test]
fn nobody_is_waited_for() {
    let sum = sha256_of(b"x");
    // one that is there and says nothing at all, one that refuses, and one that isn't who it was announced as
    let mute = TcpListener::bind("127.0.0.70:0").unwrap();
    let silent = Near { id: "a".repeat(32), addrs: vec![mute.local_addr().unwrap()] };
    let closed = Near { id: "b".repeat(32), addrs: vec!["127.0.0.71:9".parse().unwrap()] };
    let (real, _) = crooked(72, 1, |_, _| {});
    let other = Near { id: "c".repeat(32), ..real.clone() };
    let far = Near { id: "d".repeat(32), addrs: vec!["192.0.2.1:47624".parse().unwrap()] };
    let start = Instant::now();
    assert!(!round(&[&silent, &closed, &other, &far], &sum).has(&sum));
    assert!(start.elapsed() < Duration::from_millis(3500), "{:?}", start.elapsed());
    // and the next time not at all
    let start = Instant::now();
    assert!(!round(&[&silent, &closed, &other, &far], &sum).has(&sum) && start.elapsed() < Duration::from_millis(900));
    assert!(round(&[&real], &sum).has(&sum));
}

/// A connection as a stranger's program makes it.
fn stranger(to: &Near) -> Channel {
    let mut ch = Channel::connect(to.addrs[0], &identity(), SECS).unwrap();
    ch.send_json(&Msg::Hello(Hello { proto: 1, min_proto: 1, caps: vec![proto::SOURCE.into()], ..Default::default() })).unwrap();
    assert!(matches!(ch.recv_json(proto::HELLO_LIMIT), Ok(Msg::Hello(_))));
    ch
}

#[test]
fn a_giver_answers_only_what_it_should() {
    let _one = one();
    let d = Dir::new("asked");
    let all = data(7, 400_000);
    let sum = sha256_of(&all);
    let file = d.file("here", &all);
    have(&sum, &file);
    let (a, _) = honest(80);
    let mut ch = stranger(&a);
    let lacks = |ch: &mut Channel, sha256: &str, from: u64| {
        ch.send_json(&Msg::Hand { sha256: sha256.into(), from }).unwrap();
        matches!(ch.recv_json(1000), Ok(Msg::Lacks { later: false }))
    };
    // no path, no name, no other place in the file
    for s in ["", "../here", "/etc/passwd", &sum.to_uppercase(), &format!("{sum} "), &sha256_of(b"not here")] {
        assert!(lacks(&mut ch, s, 0), "{s}");
    }
    assert!(lacks(&mut ch, &sum, 400_001) && lacks(&mut ch, &sum, u64::MAX));
    ch.send_json(&serde_json::json!({"t": "of a later pogue"})).unwrap();
    assert!(matches!(ch.recv_json(1000), Ok(Msg::Lacks { .. })));
    ch.send_json(&Msg::Has { sums: vec!["x".into(), sum.clone(), "../..".into()] }).unwrap();
    assert!(matches!(ch.recv_json(1000), Ok(Msg::Held { held, .. }) if held == [(1, 400_000)]));
    // too much, something else, and no message at all end it
    let ends = |f: &dyn Fn(&mut Channel)| {
        let mut ch = stranger(&a);
        f(&mut ch);
        ch.set_timeout(SECS);
        assert!(ch.recv(100_000).is_err());
    };
    ends(&|ch| ch.send_json(&Msg::Has { sums: vec!["x".into(); giving::MOST_SUMS + 1] }).unwrap());
    ends(&|ch| ch.send_json(&Msg::Signed { after: 0 }).and_then(|()| ch.recv(1000).map(|_| ())).and_then(|()| ch.send_json(&Msg::Library { seen: String::new() })).unwrap());
    ends(&|ch| ch.send_json(&Msg::Signed { after: 0 }).and_then(|()| ch.recv(1000).map(|_| ())).and_then(|()| ch.send_data(b"x", false)).unwrap());
    // the file was replaced after it was written down, by one that isn't in any list
    std::fs::remove_file(&file).unwrap();
    std::fs::write(d.0.join("new"), data(8, 400_000)).unwrap();
    std::fs::rename(d.0.join("new"), &file).unwrap();
    assert!(lacks(&mut ch, &sum, 0));
}

/// One that asks for a file and then takes nothing of it doesn't hold its place for long.
#[test]
fn who_takes_nothing_goes() {
    let _one = one();
    let d = Dir::new("stuck");
    let all = data(9, 16 << 20);
    let sum = sha256_of(&all);
    have(&sum, &d.file("here", &all));
    let (a, _) = honest(90);
    let mut held: Vec<Channel> = (0..2).map(|_| {
        let mut ch = stranger(&a);
        ch.send_json(&Msg::Hand { sha256: sum.clone(), from: 0 }).unwrap();
        assert!(matches!(ch.recv_json(1000), Ok(Msg::Comes { .. })));
        ch
    }).collect();
    // (the others from there are told that it is there, only later)
    let mut ch = stranger(&a);
    ch.send_json(&Msg::Hand { sha256: sum.clone(), from: 0 }).unwrap();
    assert!(matches!(ch.recv_json(1000), Ok(Msg::Lacks { later: true })));
    let part = d.0.join("part");
    let start = Instant::now();
    // (until it begins to come: all of it takes as long as this computer needs)
    let mut waited = None;
    assert_eq!(round(&[&a], &sum).get(&sum, &part, Else::Nothing, &|| false, &mut |_| { waited.get_or_insert_with(|| start.elapsed()); }), Ok(()));
    assert!(waited.is_some_and(|w| w < Duration::from_secs(20)), "{waited:?}");
    let last = held.iter_mut().map(|ch| loop {
        match ch.recv(proto::SMALL_LIMIT) {
            Ok(Frame::Data { .. }) => {}
            Ok(_) => break true,
            Err(_) => break false,
        }
    }).any(|x| x);
    assert!(!last);
}

fn around_now() -> Vec<Near> {
    held(&AROUND).list.iter().map(Heard::near).collect()
}

/// One computer that announces itself under many names doesn't keep the others from being heard.
#[test]
fn many_names_at_one_address() {
    listens(true);
    let at = |n: u8, port: u16| vec![SocketAddr::from(([10, 1, 1, n], port))];
    for i in 0..500u16 {
        heard(&format!("{i:032x}"), &at(9, i + 1), false);
    }
    heard(&"a".repeat(32), &at(10, 47624), false);
    let l: Vec<Near> = held(&AROUND).list.iter().map(|h| h.near.clone()).collect();
    assert!(l.len() == MOST_AT_ONE + 1 && l.last().unwrap().addrs == at(10, 47624));
    // another one's false addresses under a known name: the one where it answered stays first
    is_at(&"a".repeat(32), at(10, 47624)[0]);
    for i in 20..200u8 {
        heard(&"a".repeat(32), &at(i, 1), false);
    }
    let l = around_now();
    let a = l.iter().find(|n| n.id == "a".repeat(32)).unwrap();
    assert!(a.addrs[0] == at(10, 47624)[0] && a.addrs.len() <= 9);
    // many names at many addresses: somebody new is still heard
    for i in 0..300u32 {
        heard(&format!("{i:031x}b"), &[SocketAddr::from(([10, 2, (i >> 8) as u8, i as u8], 1))], true);
    }
    heard(&"c".repeat(32), &at(11, 47624), false);
    let l = around_now();
    assert!(l.len() <= MOST && l.iter().any(|n| n.id == "a".repeat(32)) && l.iter().any(|n| n.id == "c".repeat(32)));
    end();
    assert!(held(&AROUND).list.is_empty());
    // nobody has announced itself yet: Pogue's other processes aren't told that nobody is there
    listens(true);
    note();
    assert!(!file().exists());
    heard(&"c".repeat(32), &at(11, 47624), true);
    note();
    assert!(std::fs::read_to_string(file()).unwrap().contains(&"c".repeat(32)));
    // one whose broadcasts are heard is gone once they stop
    heard(&"c".repeat(32), &at(11, 47624), false);
    assert!(!held(&AROUND).list[0].mdns);
    end();
    assert!(!file().exists());
}

/// Not in arcade mode, and not where it was turned off.
#[test]
fn one_switch_for_both() {
    let mut s = Settings::default();
    assert!(may_be(&s, false) && !may_be(&s, true));
    s.network_pass_on = false;
    assert!(!may_be(&s, false));
    // (settings from before there was one)
    assert!(serde_json::from_str::<Settings>("{}").unwrap().network_pass_on);
    // (who wasn't to be found before there was one isn't to be found now)
    let hidden: Settings = serde_json::from_str(r#"{"network_visible":false}"#).unwrap();
    assert!(hidden.network_pass_on && may_be_found(&Settings::default()) && !may_be_found(&hidden));
}
