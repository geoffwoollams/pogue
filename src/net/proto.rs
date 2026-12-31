//! What two Pogues say to each other, once the connection is encrypted (wire.rs): JSON messages, each with its kind
//! in "t". A kind a Pogue doesn't know is read as Unknown, and each side tells the other its protocol version and what
//! it can do (Hello's `caps`): a newer Pogue uses only what both can, so it still sends to and receives from older ones.
//!
//! Sending, the sender (S) and receiver (R):
//!
//! ```text
//! S: Hello            R: Hello              each other's version, name and what they can do; R: whether it trusts S
//! S: Offer                                  the games: names, kinds, sizes, small pictures; nothing else until accepted
//!                     R: Wait ...           while the player there decides (every few seconds)
//!                     R: Decision           declined, or accepted: which games, whether pairing is needed
//! S: Pake             R: Pake               pairing (pair.rs), when R doesn't trust S: up to three tries
//! S: Proof            R: Paired             ...R's proof back, and whether each now trusts the other
//!                     R: Ready
//! S: Files                                  the bundle's manifest and every file: path, size, mode, time
//!                     R: Have               files already there from an earlier try (resuming), and how far in
//! S: File, data, End  (each file)           its contents, in frames of data, and its SHA-256 at the end
//! S: Done             R: Verify             files that didn't arrive right: sent again, once
//! S: Done             R: Verify (none)      all there: R sets the games up
//! ```
//!
//! Either side may send Cancel at any point it is listening. A transfer cut off is taken up again: S connects again
//! with the same transfer ID, and R, which kept what arrived, accepts it without asking (the same sender, proven by its
//! key).
use serde::{Deserialize, Serialize};

/// This protocol's version, and the oldest this Pogue still talks to.
pub const PROTOCOL: u32 = 1;
pub const MIN_PROTOCOL: u32 = 1;

/// What this Pogue can do: whole prefixes, saves, saves on their own, resuming, compressed data, runners and DOSBox-X
/// sent along.
pub const CAPS: &[&str] = &["games", "store", "prefix", "saves", "saves-only", "resume", "zstd", "runner", "dosbox", "lobby", PARTS, RUNNERS, LIBRARY, SOURCE, CONSOLE_SAVES];

/// Consoles' games, and what games run on as its makers publish it (parts.rs). Two that both can don't send runners and
/// DOSBox-X as they lie unpacked in their folders ("runner" and "dosbox"), which nobody can check.
pub const PARTS: &str = "parts";

/// Among those parts, the other runners (runners.rs): one that doesn't say so takes them for something else.
pub const RUNNERS: &str = "runners";

/// Consoles' games' saves and saved states.
pub const CONSOLE_SAVES: &str = "console-saves";

/// Shared libraries (family.rs). It says what this Pogue could do, never whether it is connected with any other.
pub const LIBRARY: &str = "library";

/// What games run on, as its makers publish it, handed to any Pogue on the network that asks for it by its checksum (source.rs).
pub const SOURCE: &str = "source";

/// Said by a computer in arcade mode: those play together among themselves.
pub const ARCADE: &str = "arcade";

/// Limits for what the other side sends: a stranger's offer is small; a file list only comes once a transfer was accepted.
pub const HELLO_LIMIT: usize = 16 << 10;
pub const OFFER_LIMIT: usize = 4 << 20;
pub const SMALL_LIMIT: usize = 64 << 10;
pub const FILES_LIMIT: usize = 512 << 20;
pub const MAX_GAMES: usize = 100;
/// The largest file of what a game runs on, where its size wasn't known.
pub const LARGEST_PART: u64 = 1 << 30;
pub const MAX_FILES: usize = 4_000_000;
/// A game's picture in an offer: a PNG of at most this many bytes and pixels a side.
pub const ICON_BYTES: usize = 192 << 10;
pub const ICON_SIDE: u32 = 512;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Hello {
    pub proto: u32,
    pub min_proto: u32,
    /// "0.10.0"
    pub pogue: String,
    /// The computer's name, as its player set it (or its host name).
    pub name: String,
    pub caps: Vec<String>,
    /// The receiver: whether it trusts the sender already (no pairing code).
    pub trusted: bool,
    /// The receiver: the runner types it has, and whether it has wine-pogue's DOSBox-X.
    pub runners: Vec<String>,
    pub dosbox: bool,
    /// The kind of computer it is for (arch.rs): a runner and DOSBox-X are only sent between two of the same. Empty from a
    /// Pogue from before there was one for ARM64.
    pub arch: String,
}

impl Hello {
    /// A runner or DOSBox-X from the one works on the other.
    pub fn same_kind(&self, arch: crate::arch::Arch) -> bool {
        crate::arch::Arch::of_peer(&self.arch) == Some(arch)
    }
    pub fn can(&self, cap: &str) -> bool {
        self.caps.iter().any(|c| c == cap)
    }
}

/// A game offered.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct OfferGame {
    /// Its id in the sender's library (a Store app's package name).
    pub id: String,
    /// windows, win3x, dos, store or console.
    pub kind: String,
    /// A console's game: whose, and what it is known by there (as in lobby::Game).
    pub console: Option<String>,
    pub key: String,
    pub edition: Option<u32>,
    pub title: String,
    /// Bytes of the game (its saves not counted).
    pub size: u64,
    /// Bytes of its saves (0: none found, or none sent), and their newest file's time (seconds since 1970).
    pub saves: u64,
    pub saves_newest: u64,
    /// Why its saves aren't sent, though they were asked for (bundle::why_saves_stay). Empty: they are, or weren't.
    pub saves_stay: String,
    /// A small PNG, in hex.
    pub icon: String,
    /// A Store app's package name and version.
    pub package: Option<String>,
    pub version: Option<String>,
    /// A Windows game's program's file name and SHA-256 (when known), to know it when it is here already.
    pub exe: Option<String>,
    pub exe_sha256: Option<String>,
    /// The runner type it plays on, and whether it needs DOSBox-X.
    pub runner: Option<String>,
    pub dosbox: bool,
}

/// Something that can be sent along: a runner type or DOSBox-X.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Extra {
    pub kind: String,
    pub version: String,
    pub size: u64,
}

/// A file that games run on, as its makers publish it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Part {
    pub name: String,
    pub version: String,
    pub sha256: String,
    /// About how large it is; 0: not known.
    pub size: u64,
    /// The kind of computer it is from.
    pub arch: String,
    /// Which BIOS it is.
    pub title: String,
    /// Packed again from what is installed, as its maker's own file wasn't kept: no list has its checksum.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub packed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Offer {
    /// 32 hex digits: the same when a cut-off transfer is taken up again.
    pub transfer: String,
    /// "games", or "saves": only the saves, for games the receiver has.
    pub what: String,
    pub games: Vec<OfferGame>,
    /// Runners and DOSBox-X the sender can send along, should the receiver need them.
    pub runners: Vec<Extra>,
    pub dosbox: Option<Extra>,
    pub parts: Vec<Part>,
}

/// What the receiver wants of a game offered.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Want {
    /// The game, with its saves if they're sent.
    #[default]
    All,
    /// Its saves only: it's here already.
    Saves,
    None,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Decision {
    pub accept: bool,
    /// Why not, in the receiver's words (shown to the sender).
    pub reason: String,
    /// The sender must pair first.
    pub pair: bool,
    /// By the game's id.
    pub games: Vec<(String, Want)>,
    /// Runner types and DOSBox-X to send along.
    pub runners: Vec<String>,
    pub dosbox: bool,
    /// What else is wanted, by its SHA-256.
    pub parts: Vec<String>,
}

/// A file (or empty folder) in a transfer.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct FileEntry {
    /// Its path in the bundle.
    pub p: String,
    /// Size, permissions (the low 9 bits) and time (seconds since 1970).
    pub s: u64,
    pub m: u32,
    pub t: i64,
    /// An empty folder.
    pub d: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    Hello(Hello),
    Offer(Offer),
    Wait,
    Decision(Decision),
    /// A pairing message (hex).
    Pake { msg: String },
    /// The sender's pairing proof (hex).
    Proof { mac: String },
    /// The receiver's answer: whether the code was right (and its proof, hex), tries left, and whether it now trusts the
    /// sender for good.
    Paired { ok: bool, mac: String, tries: u32, trust: bool },
    Ready,
    Files { manifest: Box<crate::bundle::Manifest>, files: Vec<FileEntry> },
    /// Files already there (by index), and files partly there with how much of them.
    Have { done: Vec<u32>, partial: Vec<(u32, u64)> },
    /// A file's contents follow, from this far in.
    File { i: u32, from: u64 },
    /// A file's end: its SHA-256 (hex).
    End { i: u32, sha256: String },
    Done,
    /// Files that didn't arrive right.
    Verify { bad: Vec<u32> },
    Cancel { reason: String },
    /// Playing together (lobby.rs). Who plays there, with their picture or without: answered with a Card.
    Who { picture: bool },
    Card(super::lobby::Card),
    /// An invite: answered with Got, whatever becomes of it. No: it is declined, or taken back by who sent it.
    Invite(super::lobby::InviteSay),
    Got,
    No { room: String, key: String },
    /// A guest at a lobby, again and again on the same connection: answered with how things are there.
    Seat(super::lobby::SeatSay),
    Room(super::lobby::RoomSay),
    /// Somebody invited wants the game's files: Ready follows, and it goes on as after a Decision.
    Fetch {
        room: String,
        key: String,
        /// With what it runs on, by its SHA-256.
        #[serde(default)]
        parts: Vec<String>,
    },
    /// Shared libraries (family.rs). To be connected with this computer: answered as an Offer is, with Wait and a Decision,
    /// then the code; Got from each side once it has written the other down.
    Connect,
    /// The rest is only for computers that are connected; all others get Shut, whoever they are. What is there: answered with
    /// a Shelf. `seen`: the one the other side has already.
    Library { seen: String },
    Shelf(super::family::Shelf),
    /// Games' small pictures, by their ids there: answered with Pictured (PNGs, in hex).
    Pictures { ids: Vec<String> },
    Pictured { pictures: Vec<(String, String)> },
    /// A game, by its id there: answered with About; Parts is the answer to that, and it goes on as after a Decision.
    /// `has`: what of all that games run on is there already, by name.
    Take {
        id: String,
        #[serde(default)]
        has: Vec<String>,
    },
    /// What there is that games run on: answered with a Stock. Some of it, by name, goes as a game does.
    Things,
    Stock { things: Vec<super::parts::Thing> },
    TakeThings { names: Vec<String> },
    About(super::family::About),
    /// What it runs on that is wanted too, by its SHA-256.
    Parts { wanted: Vec<String> },
    Shut { why: super::family::Shut },
    /// The two aren't connected any more: answered with Got.
    Disconnect,
    /// What games run on (source.rs), several times on one connection. Which files with these SHA-256s are there: answered with
    /// Held, those that are by their place in the list, and how large each is.
    Has { sums: Vec<String> },
    Held { held: Vec<(u32, u64)> },
    /// One of them, from this far in: Comes with how large it is, and the rest of it in frames of data, or Lacks (`later`: it is
    /// there, but others are being served).
    Hand { sha256: String, from: u64 },
    Comes { size: u64 },
    Lacks {
        #[serde(default)]
        later: bool,
    },
    /// The signed list (signed.rs), if it is a newer one than this: Comes and its text in frames of data, or Lacks.
    Signed { after: u64 },
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_kinds_are_read() {
        let m: Msg = serde_json::from_str(r#"{"t":"something_new","x":1}"#).unwrap();
        assert!(matches!(m, Msg::Unknown));
        let m: Msg = serde_json::from_str(r#"{"t":"hello","proto":7,"name":"Desk","future":true}"#).unwrap();
        assert!(matches!(m, Msg::Hello(h) if h.proto == 7 && h.name == "Desk"));
        let d = Msg::Decision(Decision { accept: true, games: vec![("a".into(), Want::Saves)], ..Default::default() });
        let s = serde_json::to_string(&d).unwrap();
        assert!(s.contains("\"saves\""));
    }
}
