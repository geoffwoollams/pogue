//! Games of the first PlayStation (CD images), run by psx-pogue, which needs no BIOS. What the PlayStations have in common
//! is in playstation.rs, what is the same for every console in consoles.rs.
use crate::consoles::{chosen, Choice, Console, Known, Options, Part, Runner, When, OFF, ON, RUNTIME};
use crate::playstation::{self as ps, FAST_LOADING, MEMORY_CARDS, RUMBLE, SECOND_CARD, SHOW_FPS};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct PsxPogue;

const CHOICES: &[Choice] = &[
    Choice { set: "resolution", name: n!("Resolution"), about: ps::RESOLUTION, values: ps::SIZES, when: When::Always },
    Choice { set: "widescreen", name: n!("Widescreen"), about: n!("3D scenes fill a wide screen. Menus and flat pictures are stretched."), values: OFF, when: When::Always },
    Choice { set: "steady_3d", name: n!("Steady 3D"), about: n!("Takes away the wobble the console's 3D had. If something looks wrong in a game, try it without."), values: ON, when: When::Always },
    Choice { set: "texture_filter", name: n!("Smooth textures"), about: n!("How textures look close up"),
             values: &[("off", n!("Off")), ("bilinear", n!("Soft")), ("jinc2", n!("Softer")), ("xbr", n!("Drawn"))], when: When::Always },
    Choice { set: "screen", name: n!("Picture"), about: n!("How the picture is made larger. Scanlines look like an old television."),
             values: &[("smooth", n!("Smooth")), ("sharp", n!("Sharp")), ("scanlines", n!("Scanlines"))], when: When::Always },
    Choice { set: "true_color", name: n!("True colours"), about: n!("Smooth shades of colour in place of the console's dotted ones"), values: ON, when: When::Always },
    Choice { set: "sixty_hz", name: n!("60 Hz"), about: n!("Runs this European game a fifth faster: most were slowed down for Europe. A few have trouble with it."), values: OFF, when: When::Europe },
    FAST_LOADING,
    MEMORY_CARDS,
    SHOW_FPS,
    RUMBLE,
    Choice { set: "controller", name: n!("Controller type"), about: n!("Automatic suits nearly every game. A few of the first ones only know a controller without sticks."),
             values: &[("auto", n!("Automatic")), ("analog", n!("Sticks always on")), ("digital", n!("Without sticks"))], when: When::More },
    SECOND_CARD,
];

impl Runner for PsxPogue {
    fn program(&self) -> &'static str {
        "psx-pogue"
    }
    fn data_var(&self) -> &'static str {
        "PSX_POGUE_DATA"
    }
    fn list_url(&self) -> &'static str {
        "https://raw.githubusercontent.com/geoffwoollams/psx-pogue/main/downloads_psx.txt"
    }
    fn list_var(&self) -> &'static str {
        "POGUE_TEST_PSX_LIST"
    }
    fn parts(&self) -> &'static [Part] {
        const PARTS: [Part; 1] = [Part { name: RUNTIME, size: 3_300_000, into: "runtime", only: None, optional: false, given: None }];
        &PARTS
    }
    fn may_not_be_out(&self) -> bool {
        true
    }
    fn why(&self, said: &str) -> String {
        ps::why(Console::Psx, said)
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
        5
    }
    fn has_icons(&self) -> bool {
        false
    }
    fn patches_of(&self, _: &Known) -> Option<Vec<OsString>> {
        None
    }
    fn most_instances(&self) -> usize {
        2
    }
    fn copied(&self) -> &'static [&'static str] {
        &["core/swanstation"]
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
        let protected = k.needs_sbi.then(|| t!("This game is copy-protected and may stop or go black: it needs a small .sbi file with the same name as its .cue file, beside it.").to_string());
        ps::missing_discs(k).into_iter().chain(protected).collect()
    }
}
