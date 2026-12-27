//! What the runners of the three PlayStations (psx.rs, ps2.rs, ps3.rs) have in common. What is the same for every console
//! is in consoles.rs.
use crate::consoles::{error_code, last_line, Choice, Console, Known, When, OFF, ON};
use crate::util;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What went wrong, for the player, by the code in what the runner printed; its own message for one Pogue doesn't know.
pub fn why(c: Console, said: &str) -> String {
    let console = c.name();
    match error_code(said).as_deref().unwrap_or("") {
        "missing" => t!("its files aren't where they were").into(),
        "not-playstation" | "ps1-disc" | "ps2-disc" => t!("no {console} game was found in it", console),
        "damaged" => t!("its files are damaged or incomplete").into(),
        "unsupported-image" => t!("this kind of disc image can't be used for {console} games", console),
        "several-games" => t!("there is more than one game in it").into(),
        "already-running" => t!("another {console} game is running: close it first", console),
        "data-folder" => t!("the folder for its saves can't be written to").into(),
        "no-window" => t!("it couldn't open a window").into(),
        "no-graphics" => t!("the graphics card or its driver is too old for {console} games", console),
        "old-processor" => t!("this computer's processor can't run {console} games", console),
        "controllers-failed" => t!("the controllers can't be read").into(),
        "core-failed" => t!("the game couldn't be started, or stopped by itself: its log says more").into(),
        "crashed" | "game-crashed" => t!("the game crashed").into(),
        "card-failed" | "card-not-saved" => t!("the memory card couldn't be saved: is the disk full?").into(),
        "no-bios" => no_bios().into(),
        "bad-bios" => t!("this BIOS is damaged or incomplete").into(),
        "not-a-bios" => t!("there is no PlayStation 2 BIOS in it").into(),
        "no-firmware" => t!("the {console}'s own software isn't installed: open Pogue to set it up", console),
        "old-firmware" => t!("this game needs newer software of the {console}'s", console),
        "bad-firmware" | "not-firmware" => t!("this isn't the {console}'s own software, or it is damaged", console),
        "no-key" => no_key().into(),
        "bad-key" => bad_key().into(),
        "no-licence" => t!("it was bought in the console's shop, and its licence file isn't beside it").into(),
        "not-installed" => t!("it has to be installed first: drop its .pkg file on Pogue").into(),
        "not-package" => t!("this package is damaged, or isn't for the {console}", console),
        "wrong-version" => t!("this update is for another version of the game").into(),
        "install-failed" => t!("it couldn't be installed: it may be damaged, or the disk full").into(),
        "disk-full" => t!("there isn't enough room on the disk").into(),
        _ => last_line(c.runner().program(), said).to_string(),
    }
}

pub fn no_bios() -> &'static str {
    t!("PlayStation 2 games need the BIOS of a PlayStation 2: open Pogue and drop yours on it")
}
pub fn no_key() -> &'static str {
    t!("this disc image is encrypted, and its key isn't beside it (a file with the same name that ends in .dkey or .key)")
}
pub fn bad_key() -> &'static str {
    t!("this disc image is encrypted, and the key beside it belongs to another disc")
}

/// What a game is called here: its serial, or the number its runner made from what is on the disc.
pub fn key(k: &Known) -> String {
    if names_folders(k) { k.title_id.to_lowercase() } else { util::slug(&k.name) }
}

/// A number that is safe to look for among the runner's files.
pub fn names_folders(k: &Known) -> bool {
    k.title_id.len() >= 8 && k.title_id.len() <= 40 && k.title_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && k.title_id.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// Keep a game. The discs of one game, dropped one by one, are one game: they all have its first disc's number.
pub fn keep(all: &mut BTreeMap<String, Known>, k: Known) -> String {
    keep_as(all, k, key)
}

pub fn keep_as(all: &mut BTreeMap<String, Known>, mut k: Known, key: impl Fn(&Known) -> String) -> String {
    let id = key(&k);
    if let Some(before) = all.get(&id).filter(|_| k.disc_count > 1) {
        if k.discs.is_empty() {
            k.discs.push(k.path.clone());
        }
        // (a game with one disc here has it as its path alone)
        for d in before.discs.iter().chain([&before.path]).filter(|d| d.is_file()) {
            if !k.discs.contains(d) {
                k.discs.push(d.clone());
            }
        }
    }
    if k.disc_count > 1 && k.discs.len() > 1 {
        // ("Disc 1" before "Disc 2", whatever folders they are in)
        k.discs.sort_by_key(|d| d.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        k.path = k.discs[0].clone();
    }
    if k.discs.len() < 2 {
        k.discs.clear();
    }
    all.insert(id.clone(), k);
    id
}

/// Discs of the game that aren't here.
pub fn missing_discs(k: &Known) -> Option<String> {
    let here = k.discs.len().max(1) as u32;
    (k.disc_count > here).then(|| t!("This game has {count} discs, and only {here} is in the library: drop the others on Pogue too.", count = k.disc_count, here))
}

/// A game's own memory cards and saved states. (A card that is shared by every game stays.)
pub fn cards_and_states(data: &Path, k: &Known) -> Vec<PathBuf> {
    ["cards", "states"].iter().map(|d| data.join(d).join(&k.title_id)).filter(|d| d.is_dir()).collect()
}

/// The files of a game's own memory cards (not the copy the second one's runner makes of a card before it changes it).
pub fn card_files(data: &Path, k: &Known) -> Vec<String> {
    let cards = std::fs::read_dir(data.join("cards").join(&k.title_id)).into_iter().flatten().flatten();
    let mut all: Vec<PathBuf> = cards.map(|f| f.path()).filter(|p| p.extension().is_none_or(|e| e != "before")).collect();
    all.sort();
    crate::consoles::within(data, all)
}

pub const RESOLUTION: &str = n!("Higher is sharper, and more work for the graphics card. Automatic goes by the display and the graphics card. If a game is slow, try the console's own resolution.");
/// Times the console's own resolution (the first one's and the second's).
pub const SIZES: &[(&str, &str)] = &[("auto", n!("Automatic")), ("1", n!("Console's own (fastest)")), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x")];

pub const FAST_LOADING: Choice = Choice { set: "fast_loading", name: n!("Faster loading"), about: n!("Reads the disc faster than the console could. A few games have trouble with it."), values: OFF, when: When::Always };
pub const SHOW_FPS: Choice = Choice { set: "show_fps", name: n!("Show the frame rate"), about: n!("In a corner of the game's picture"), values: OFF, when: When::Always };
pub const RUMBLE: Choice = Choice { set: "rumble", name: n!("Controller vibration"), about: n!("Off, no controller shakes in this game"), values: ON, when: When::Always };
pub const MEMORY_CARDS: Choice = Choice { set: "memory_cards", name: n!("Memory card"),
    about: n!("A game sees the saves on its own card, or on the one all games share: some read another game's saves. Changing this later seems to lose the saves; they come back when it is changed back."),
    values: &[("game", n!("This game's own")), ("shared", n!("Shared"))], when: When::Always };
pub const SECOND_CARD: Choice = Choice { set: "second_card", name: n!("Second memory card"), about: n!("A card in the console's second slot too"), values: OFF, when: When::More };

/// The graphics card for every PlayStation game, on a computer with two.
pub fn graphics_card(s: &crate::settings::Settings) -> Vec<String> {
    if s.playstation_saves_power { vec!["graphics_card=saving".into()] } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_a_game_did_not_start() {
        let said = |code: &str| format!("a driver's {{ noise\nps2-pogue: in English\n{{\"error\": {{\"code\": \"{code}\", \"message\": \"in English\"}}}}\n");
        assert_eq!(why(Console::Ps2, &said("no-window")), "it couldn't open a window");
        assert!(why(Console::Ps2, &said("no-bios")).contains("BIOS"));
        assert_eq!(why(Console::Ps3, &said("game-crashed")), "the game crashed");
        // one this Pogue doesn't know, and nothing at all
        assert_eq!((why(Console::Ps2, &said("new-one")).as_str(), why(Console::Psx, "").as_str()), ("in English", ""));
    }

    #[test]
    fn discs_dropped_one_by_one() {
        let d = std::env::temp_dir().join(format!("pogue-ps-discs-{}", std::process::id()));
        let disc = |n: u32| {
            let p = d.join(format!("Folder {}/Game (Disc {n}).cue", 9 - n));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
            Known { path: p.clone(), name: "Game".into(), title_id: "SLES-00530".into(), discs: vec![p], disc_count: 2, ..Default::default() }
        };
        let mut all = BTreeMap::new();
        assert_eq!(keep(&mut all, disc(2)), "sles-00530");
        assert!(missing_discs(&all["sles-00530"]).unwrap().contains("2 discs"));
        keep(&mut all, disc(1));
        keep(&mut all, disc(1));
        let k = &all["sles-00530"];
        assert_eq!((all.len(), k.discs.len(), missing_discs(k)), (1, 2, None));
        assert!(k.path.ends_with("Game (Disc 1).cue") && k.discs[1].ends_with("Game (Disc 2).cue"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_a_number_names_folders() {
        let of = |id: &str| names_folders(&Known { title_id: id.into(), ..Default::default() });
        assert!(of("SLES-00530") && of("BCUS98362") && of("DISC-0011223344556677"));
        for bad in ["", ".", "..", "../../..", "BCUS*", "a/b/c/d/e/f", "SHORT", "--------"] {
            assert!(!of(bad), "{bad}");
        }
    }

    #[test]
    fn every_choice_is_one_the_runner_takes() {
        for c in [Console::Psx, Console::Ps2, Console::Ps3] {
            let choices = c.runner().choices();
            let mut o = crate::consoles::Options::default();
            assert!(crate::consoles::chosen(choices, &o).is_empty());
            for x in choices {
                assert!(x.values.len() > 1 && !x.name.is_empty());
                x.choose(&mut o, x.values[1].0);
            }
            assert_eq!(crate::consoles::chosen(choices, &o).len(), choices.len());
            // one that isn't there any more is as the runner has it
            o.set.insert(choices[0].set.into(), "gone".into());
            assert_eq!(crate::consoles::chosen(choices, &o).len(), choices.len() - 1);
        }
    }
}
