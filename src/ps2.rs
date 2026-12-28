//! PlayStation 2 games (disc images), run by ps2-pogue. What the PlayStations have in common is in playstation.rs, what is
//! the same for every console in consoles.rs.
//!
//! They need the BIOS of a console, which only the player can bring: dropped on Pogue, or found beside the game or in the
//! Downloads folder when the first game is added. Pogue keeps a copy of its own (`bios/`), and never downloads one, links to
//! one or says where to look.
//!
//! `downloads_ps2.txt` lists the program and `patches`: PCSX2's game patches, from their own repository.
use crate::consoles::{chosen, detect, read_json, write_json, Choice, Console, Known, Options, Part, Runner, When, OFF, ON, RUNTIME};
use crate::jobs::{Ctx, UiEvent};
use crate::paths;
use crate::playstation::{self as ps, FAST_LOADING, MEMORY_CARDS, RUMBLE, SECOND_CARD, SHOW_FPS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub struct Ps2Pogue;

const CHOICES: &[Choice] = &[
    Choice { set: "resolution", name: n!("Resolution"), about: ps::RESOLUTION, values: ps::SIZES, when: When::Always },
    Choice { set: "widescreen", name: n!("Widescreen"), about: n!("3D scenes fill a wide screen. Films may be stretched."), values: OFF, when: When::Offered },
    Choice { set: "no_interlacing", name: n!("Whole pictures"), about: n!("Draws whole pictures where the console drew every other line, which takes away flicker and blur"), values: ON, when: When::Offered },
    Choice { set: "picture_shape", name: n!("Picture shape"), about: n!("16:9 is for games with a widescreen option of their own: turn it on in the game too."),
             values: &[("auto", n!("Automatic")), ("4:3", "4:3"), ("16:9", "16:9"), ("stretch", n!("Stretched"))], when: When::Always },
    Choice { set: "texture_filter", name: n!("Textures"), about: n!("How textures look close up"),
             values: &[("game", n!("As the game")), ("smooth", n!("Smooth")), ("sharp", n!("Sharp"))], when: When::Always },
    Choice { set: "accuracy", name: n!("Accuracy"), about: n!("How exactly light and see-through things are drawn. Higher needs a faster graphics card."),
             values: &[("normal", n!("Normal")), ("fast", n!("Fast")), ("high", n!("High")), ("full", n!("Full"))], when: When::Always },
    FAST_LOADING,
    MEMORY_CARDS,
    SHOW_FPS,
    RUMBLE,
    Choice { set: "fast_boot", name: n!("Skip the console's start"), about: n!("Straight to the game, without the console's own start"), values: ON, when: When::More },
    Choice { set: "screen", name: n!("Picture"), about: n!("How the picture is made larger"), values: &[("smooth", n!("Smooth")), ("sharp", n!("Sharp")), ("pixels", n!("Pixels"))], when: When::More },
    SECOND_CARD,
];

impl Runner for Ps2Pogue {
    fn program(&self) -> &'static str {
        "ps2-pogue"
    }
    fn data_var(&self) -> &'static str {
        "PS2_POGUE_DATA"
    }
    fn list_url(&self) -> &'static str {
        "https://raw.githubusercontent.com/geoffwoollams/ps2-pogue/main/downloads_ps2.txt"
    }
    fn list_var(&self) -> &'static str {
        "POGUE_TEST_PS2_LIST"
    }
    fn parts(&self) -> &'static [Part] {
        const PARTS: [Part; 2] = [
            Part { name: RUNTIME, size: 8_000_000, into: "runtime", only: None, optional: false, given: None },
            Part { name: "patches", size: 850_000, into: "data/patches", only: Some(("*/patches/*.pnach", 2)), optional: true, given: None },
        ];
        &PARTS
    }
    fn may_not_be_out(&self) -> bool {
        true
    }
    fn why(&self, said: &str) -> String {
        ps::why(Console::Ps2, said)
    }
    fn keep(&self, all: &mut BTreeMap<String, Known>, k: Known) -> String {
        ps::keep(all, k)
    }
    fn settings(&self, o: &Options) -> Vec<String> {
        chosen(CHOICES, o)
    }
    fn choices(&self) -> &'static [Choice] {
        CHOICES
    }
    fn for_every_game(&self, s: &crate::settings::Settings) -> Vec<String> {
        ps::graphics_card(s)
    }
    fn players(&self) -> u8 {
        8
    }
    fn has_icons(&self) -> bool {
        false
    }
    fn patches_of(&self, k: &Known) -> Option<Vec<OsString>> {
        Some(vec![k.path.clone().into()])
    }
    fn has_fixes(&self) -> bool {
        true
    }
    fn strict_patches(&self) -> bool {
        true
    }
    /// (the BIOS is given to each: `start_with`)
    fn linked(&self) -> &'static [&'static str] {
        &["patches"]
    }
    fn copied(&self) -> &'static [&'static str] {
        &["core/cache"]
    }
    fn names_folders(&self, k: &Known) -> bool {
        ps::names_folders(k)
    }
    fn kept(&self, _: Console, data: &Path, k: &Known) -> Vec<String> {
        ps::card_files(data, k)
    }
    fn shared(&self) -> &'static [&'static str] {
        &["cards/shared"]
    }
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        ps::cards_and_states(data, k)
    }
    fn notes(&self, _: Console, _id: &str, k: &Known) -> Vec<String> {
        ps::missing_discs(k).into_iter().collect()
    }

    fn take(&self, _: &Ctx, _: Console, place: &Path) -> Option<Result<String, String>> {
        (detect::look(place) == detect::Seen::Bios).then(|| take_bios(place).map(|all| names_of(&all)).map(|names| t!("The PlayStation 2 BIOS is in place ({names})", names)))
    }

    /// The first game was added, and there is no BIOS: one beside it or in the Downloads folder is taken, and the player
    /// told so; else they are asked for one.
    fn after_adding(&self, ctx: &Ctx, _: Console, places: &[PathBuf]) -> Option<String> {
        if !all_bios().is_empty() {
            return None;
        }
        ctx.step(t!("Looking for a PlayStation 2 BIOS"));
        let found = find_bios(places);
        if found.is_none() {
            ctx.ui(UiEvent::NeedsBios);
        }
        found
    }

    fn start_with(&self, _: Console, _: &Known, _: &Options) -> Result<Vec<OsString>, String> {
        // (the runner chooses among several by the game's region)
        if all_bios().is_empty() { Err(ps::no_bios().into()) } else { Ok(vec!["--bios".into(), bios_dir().into()]) }
    }
}

// -------------------------------------------------------------------------------------------------------------- the BIOS

/// One that was copied into Pogue's own folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Bios {
    pub id: String,
    /// "America 1.60"
    pub name: String,
    pub file: String,
}

/// As ps2-pogue describes one.
#[derive(Deserialize, Default)]
#[serde(default)]
struct FoundBios {
    path: PathBuf,
    name: String,
    id: String,
    usable: bool,
    files: Vec<PathBuf>,
}

fn bios_dir() -> PathBuf {
    Console::Ps2.dir().join("bios")
}
fn bios_list() -> PathBuf {
    Console::Ps2.dir().join("bios.json")
}

/// Those that are here.
pub fn all_bios() -> Vec<Bios> {
    let mut all: Vec<Bios> = read_json(&bios_list());
    all.retain(|b| !b.id.is_empty() && !b.file.is_empty() && bios_dir().join(&b.id).join(&b.file).is_file());
    all
}

/// The largest file that is copied: the DVD player's software beside a BIOS is a few MB.
const LARGEST: u64 = 16 << 20;

/// "America 1.60, Europe 1.60"
fn names_of(all: &[Bios]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for b in all {
        if !names.contains(&b.name.as_str()) {
            names.push(&b.name);
        }
    }
    names.join(", ")
}

/// Where Pogue's copy of one is.
pub fn bios_file(b: &Bios) -> PathBuf {
    bios_dir().join(&b.id).join(&b.file)
}

/// Copy every usable BIOS at a place, with the files that belong to it, and say which they are. The player's own stay as
/// they are, and so do those that are here already.
pub fn take_bios(place: &Path) -> Result<Vec<Bios>, String> {
    let found: Vec<FoundBios> = Console::Ps2.ask(Console::Ps2.command().arg("bios").arg(place))?;
    let mut all = all_bios();
    let mut taken = Vec::new();
    for b in found.iter().filter(|b| b.usable && !b.id.is_empty() && b.id.len() <= 64 && b.id.chars().all(|c| c.is_ascii_alphanumeric())) {
        if let Some(a) = all.iter().find(|a| a.id == b.id) {
            taken.push(a.clone());
            continue;
        }
        let Some(file) = b.path.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
        let (to, new) = (bios_dir().join(&b.id), bios_dir().join(format!(".{}.new.{}", b.id, std::process::id())));
        let copied = (|| {
            let _ = std::fs::remove_dir_all(&new);
            std::fs::create_dir_all(&new)?;
            for f in std::iter::once(&b.path).chain(b.files.iter().take(8)) {
                if let Some(name) = f.file_name().filter(|_| f.metadata().is_ok_and(|m| m.is_file() && m.len() <= LARGEST)) {
                    std::fs::write(new.join(name), std::fs::read(f)?)?;
                    // (no game has any business writing there)
                    std::fs::set_permissions(new.join(name), std::fs::Permissions::from_mode(0o444))?;
                }
            }
            let _ = std::fs::remove_dir_all(&to);
            std::fs::rename(&new, &to)
        })();
        if let Err(e) = copied {
            let _ = std::fs::remove_dir_all(&new);
            return Err(format!("{}: {e}", to.display())); // not translated: a path and the system's error
        }
        taken.push(Bios { id: b.id.clone(), name: b.name.clone(), file });
        all.extend(taken.last().cloned());
        write_json(&bios_list(), &all)?;
    }
    if taken.is_empty() { Err(t!("this BIOS is damaged or incomplete").into()) } else { Ok(taken) }
}

/// Forget one of Pogue's copies.
pub fn remove_bios(id: &str) -> Result<(), String> {
    let mut all = all_bios();
    if let Some(i) = all.iter().position(|b| b.id == id) {
        let b = all.remove(i);
        write_json(&bios_list(), &all)?;
        std::fs::remove_dir_all(bios_dir().join(b.id)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Where the offline installer leaves the owner's own files.
pub fn brought() -> PathBuf {
    paths::gui_cache().join("ps2/own")
}

/// Take a BIOS from beside these places, the Downloads folder, or what the offline installer brought: what to tell the player when there was one.
pub fn find_bios(places: &[PathBuf]) -> Option<String> {
    let (downloads, brought) = (paths::downloads(), brought());
    // (a game's own folder, unless that is all of the player's files)
    let beside = places.iter().filter_map(|p| if p.is_dir() { Some(p.as_path()) } else { p.parent() }).filter(|p| !paths::home().starts_with(p));
    let found = beside.chain([downloads.as_path(), brought.as_path()]).find_map(|p| {
        let names = names_of(&take_bios(p).ok()?);
        Some(t!("Pogue found a PlayStation 2 BIOS in {folder} and made a copy of its own ({names})", folder = p.display(), names))
    });
    found
}
