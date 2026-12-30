//! The runners that all speak alike: Nintendo's and Sega's consoles, the PlayStation's handheld, classic adventures, Flash
//! and Linux games. What each has is a table here; what is the same for every console is in consoles.rs, and what a file
//! was made for in consoles/system.rs.
use crate::consoles::{chosen, error_code, extras, Choice, Console, Extra, Known, Options, Part, Runner, When, OFF, ON, RUNTIME};
use crate::playstation::{self as ps, MEMORY_CARDS, RESOLUTION, RUMBLE, SHOW_FPS, SIZES, FAST_LOADING};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct Standard {
    pub console: Console,
    program: &'static str,
    data_var: &'static str,
    list_url: &'static str,
    list_var: &'static str,
    parts: [Part; 1],
    choices: &'static [Choice],
    /// The controllers of one console.
    players: u8,
    /// The consoles that can play together at one computer.
    together: usize,
    shared: &'static [&'static str],
    /// It can give a game's picture.
    icons: bool,
}

const fn runtime(size: u64) -> [Part; 1] {
    [Part { name: RUNTIME, size, into: "runtime", only: None, optional: false, given: None }]
}

const PICTURE: &str = n!("How the picture is made larger");
const SMOOTH_FIRST: &[(&str, &str)] = &[("smooth", n!("Smooth")), ("sharp", n!("Sharp"))];
const EXPERTS_ONLY: When = When::More;

const LAN: &str = n!("Copies of the game on other computers in your network are found by themselves, for games that can be played together that way");

pub static NINTENDO: Standard = Standard {
    console: Console::Nintendo,
    program: "dolphin-pogue",
    data_var: "DOLPHIN_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/dolphin-pogue/main/downloads_gamecube.txt",
    list_var: "POGUE_TEST_GAMECUBE_LIST",
    parts: runtime(12_000_000),
    choices: &[
        Choice { set: "resolution", name: n!("Resolution"), about: RESOLUTION, values: SIZES, when: When::Always },
        Choice { set: "wii_controller", name: n!("Wii controller"), about: n!("What your controller is to the game. Automatic goes by the game; the menu changes it while you play."),
                 values: &[("auto", n!("Automatic")), ("remote", n!("Wii Remote")), ("sideways", n!("Wii Remote, on its side")), ("nunchuk", n!("Wii Remote and Nunchuk")),
                           ("classic", n!("Classic Controller")), ("gamecube", n!("GameCube controller"))], when: When::System("wii") },
        Choice { set: "motion", name: n!("Motion controls"), about: n!("A controller that feels how it is moved points and swings the Wii Remote"), values: ON, when: When::System("wii") },
        Choice { set: "wii_remotes", name: n!("Real Wii Remotes"), about: n!("They are looked for over Bluetooth: press 1 and 2 on them once the game has started."), values: OFF, when: When::System("wii") },
        Choice { set: "widescreen", name: n!("Widescreen"), about: n!("The console says that the television is wide, and games that know it fill the picture."), values: ON, when: When::System("wii") },
        Choice { set: "stretch_3d", name: n!("Widescreen"), about: n!("3D is drawn wide though the game doesn't know it. Some things at the edges may be missing."), values: OFF, when: When::System("gamecube") },
        Choice { set: "smooth_edges", name: n!("Smooth edges"), about: n!("Softens the edges of 3D"), values: OFF, when: When::Always },
        Choice { set: "picture", name: n!("Picture"), about: PICTURE, values: SMOOTH_FIRST, when: When::Always },
        Choice { set: "sixty_hz", name: n!("60 Hz"), about: n!("European games that can run at 60 Hz do."), values: ON, when: EXPERTS_ONLY },
        Choice { set: "surround", name: n!("Surround sound"), about: n!("5.1 sound, in games that have it"), values: OFF, when: EXPERTS_ONLY },
        Choice { set: "memory_card", when: When::System("gamecube"), ..MEMORY_CARDS },
        Choice { set: "lan", name: n!("Network play"), about: LAN, values: ON, when: EXPERTS_ONLY },
        SHOW_FPS,
        RUMBLE,
    ],
    players: 4,
    together: 4,
    shared: &["cards/shared"],
    icons: true,
};

pub static PSP: Standard = Standard {
    console: Console::Psp,
    program: "ppsspp-pogue",
    data_var: "PPSSPP_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/ppsspp-pogue/main/downloads_psp.txt",
    list_var: "POGUE_TEST_PSP_LIST",
    parts: runtime(12_000_000),
    choices: &[
        Choice { set: "resolution", name: n!("Resolution"), about: RESOLUTION, when: When::Always,
                 values: &[("auto", n!("Automatic")), ("1", n!("Console's own (fastest)")), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x"), ("9", "9x"), ("10", "10x")] },
        Choice { set: "right_stick", name: n!("Right stick"), about: n!("The console has only one stick. The right one can press buttons, to turn the camera for example."),
                 values: &[("off", n!("Off")), ("buttons", n!("The four buttons")), ("direction_pad", n!("The D-pad")), ("shoulders", n!("L and R"))], when: When::Always },
        Choice { set: "texture_filter", name: n!("Textures"), about: n!("How textures look close up"),
                 values: &[("auto", n!("Automatic")), ("best", n!("Best")), ("smooth", n!("Smooth")), ("sharp", n!("Sharp"))], when: When::Always },
        Choice { set: "picture", name: n!("Picture"), about: PICTURE, values: SMOOTH_FIRST, when: When::Always },
        Choice { set: "stretch", name: n!("Fill the screen"), about: n!("The picture fills the screen, whatever its shape."), values: OFF, when: EXPERTS_ONLY },
        Choice { set: "ad_hoc", name: n!("Network play"), about: LAN, values: ON, when: EXPERTS_ONLY },
        SHOW_FPS,
    ],
    players: 1,
    together: 4,
    shared: &[],
    icons: true,
};

pub static DREAMCAST: Standard = Standard {
    console: Console::Dreamcast,
    program: "flycast-pogue",
    data_var: "FLYCAST_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/flycast-pogue/main/downloads_dreamcast.txt",
    list_var: "POGUE_TEST_DREAMCAST_LIST",
    parts: runtime(8_000_000),
    choices: &[
        Choice { set: "resolution", name: n!("Resolution"), about: RESOLUTION, values: SIZES, when: When::Always },
        Choice { set: "widescreen", name: n!("Widescreen"), about: n!("3D fills a wide picture; menus and flat pictures are stretched."), values: OFF, when: When::Always },
        Choice { set: "texture_filter", name: n!("Textures"), about: n!("How textures look close up"),
                 values: &[("off", n!("As the game has it")), ("sharp", n!("Sharp")), ("smooth", n!("Smooth")), ("xbrz", n!("Redrawn"))], when: When::Always },
        Choice { set: "screen", name: n!("Picture"), about: n!("How the picture is made larger. Scanlines look like an old television."),
                 values: &[("smooth", n!("Smooth")), ("sharp", n!("Sharp")), ("scanlines", n!("Scanlines"))], when: When::Always },
        FAST_LOADING,
        MEMORY_CARDS,
        Choice { set: "vmu_screen", name: n!("The memory unit's screen"), about: n!("In a corner of the picture, in games that use the memory unit's screen"), values: ON, when: When::Always },
        Choice { set: "keyboard_mouse", name: n!("Keyboard and mouse"), about: n!("The console has a keyboard and a mouse too, and yours are those. Automatic: in games that are played with them."),
                 values: &[("auto", n!("Automatic")), ("on", n!("On")), ("off", n!("Off"))], when: EXPERTS_ONLY },
        Choice { set: "transparency", name: n!("Transparency"), about: n!("How see-through things are drawn. Exact is right everywhere, and needs a fast graphics card."),
                 values: &[("auto", n!("Automatic")), ("fast", n!("Fast")), ("exact", n!("Exact"))], when: EXPERTS_ONLY },
        Choice { set: "network", name: n!("Network play"), about: LAN, values: &[("auto", n!("On")), ("off", n!("Off"))], when: EXPERTS_ONLY },
        SHOW_FPS,
        RUMBLE,
    ],
    players: 4,
    together: 4,
    shared: &["cards/shared"],
    icons: false,
};

pub static NDS: Standard = Standard {
    console: Console::Nds,
    program: "melonds-pogue",
    data_var: "MELONDS_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/melonds-pogue/main/downloads_nds.txt",
    list_var: "POGUE_TEST_NDS_LIST",
    parts: runtime(5_000_000),
    choices: &[
        // (what was chosen in the game's menu counts until one of these is)
        Choice { set: "screens", name: n!("Screens"), about: n!("How the console's two screens are shown. The game's menu changes it too."),
                 values: &[("", n!("As in the game's menu")), ("above", n!("One above the other")), ("beside", n!("Side by side")), ("large", n!("One large")), ("windows", n!("A window on each monitor"))], when: When::Always },
        Choice { set: "main_screen", name: n!("Main screen"), about: n!("The one that is large, on the left, or on the main monitor"),
                 values: &[("", n!("As in the game's menu")), ("top", n!("Upper")), ("bottom", n!("Lower"))], when: When::Always },
        Choice { set: "resolution", name: n!("Resolution"), about: RESOLUTION, values: SIZES, when: When::Always },
        Choice { set: "screen", name: n!("Picture"), about: PICTURE, values: SMOOTH_FIRST, when: When::Always },
        Choice { set: "microphone", name: n!("Microphone"), about: n!("Games hear the computer's microphone. A button blows into it either way."), values: OFF, when: When::Always },
        Choice { set: "wireless", name: n!("Network play"), about: LAN, values: ON, when: EXPERTS_ONLY },
        SHOW_FPS,
        RUMBLE,
    ],
    players: 1,
    together: 4,
    shared: &[],
    icons: true,
};

pub static CARTRIDGE: Standard = Standard {
    console: Console::Cartridge,
    program: "retro-pogue",
    data_var: "RETRO_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/retro-pogue/main/downloads_retro.txt",
    list_var: "POGUE_TEST_CARTRIDGE_LIST",
    parts: runtime(5_000_000),
    choices: &[
        Choice { set: "screen", name: n!("Picture"), about: n!("How the picture is made larger. Scanlines look like an old television, and Handheld like a handheld console's screen."),
                 values: &[("sharp", n!("Sharp")), ("smooth", n!("Smooth")), ("scanlines", n!("Scanlines")), ("handheld", n!("Handheld"))], when: When::Always },
        Choice { set: "size", name: n!("Size"), about: n!("Even dots: each of the console's dots is equally large. Fill: as large as fits. Automatic takes even dots where that isn't much smaller."),
                 values: &[("auto", n!("Automatic")), ("whole", n!("Even dots")), ("fill", n!("Fill"))], when: When::Always },
        Choice { set: "game_boy_colors", name: n!("Colours"), about: n!("In the colours a Game Boy Color gives this game, in gray, or in green"),
                 values: &[("color", n!("Colour")), ("gray", n!("Gray")), ("green", n!("Green"))], when: When::System("gb") },
        Choice { set: "play_together", name: n!("Play one console together"), about: n!("Players at other computers have a controller of this one console. Choose this in the game's menu, or let it start with the game."),
                 values: &[("menu", n!("From the game's menu")), ("on", n!("From the start")), ("off", n!("Off"))], when: When::MoreOf(&["nes", "snes", "n64", "megadrive", "mastersystem"]) },
        Choice { set: "link_cable", name: n!("Link cable"), about: LAN, values: ON, when: When::MoreOf(&["gb", "gbc", "gba"]) },
        SHOW_FPS,
        RUMBLE,
    ],
    players: 5,
    together: 4,
    shared: &[],
    icons: false,
};

pub static ADVENTURE: Standard = Standard {
    console: Console::Adventure,
    program: "scummvm-pogue",
    data_var: "SCUMMVM_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/scummvm-pogue/main/downloads_scummvm.txt",
    list_var: "POGUE_TEST_ADVENTURE_LIST",
    parts: runtime(60_000_000),
    choices: &[
        Choice { set: "screen", name: n!("Picture"), about: n!("How the picture is made larger. Scanlines look like an old television."),
                 values: &[("sharp", n!("Sharp")), ("smooth", n!("Smooth")), ("scanlines", n!("Scanlines"))], when: When::Always },
        Choice { set: "correct_shape", name: n!("Original shape"), about: n!("Pictures made for old monitors are as tall as they were there."), values: ON, when: When::Always },
        Choice { set: "speech", name: n!("Speech"), about: n!("For games with voices"),
                 values: &[("game", n!("As the game has it")), ("voice", n!("Voices")), ("text", n!("Text")), ("both", n!("Voices and text"))], when: When::Always },
        Choice { set: "music", name: n!("Music"), about: n!("What plays the music of games that can use several sound cards"),
                 values: &[("adlib", "AdLib"), ("general_midi", "General MIDI")], when: When::Always },
        Choice { set: "autosave", name: n!("Save by itself"), about: n!("Every five minutes and when it is closed, if the game can be saved then, apart from your own saves"), values: ON, when: When::Always },
        Choice { set: "resume", name: n!("Continue where you left off"), about: n!("Starts from what was saved by itself last"), values: OFF, when: When::Always },
        Choice { set: "smooth_edges", name: n!("Smooth edges"), about: n!("Softens the edges of 3D"), values: &[("off", n!("Off")), ("2", "2x"), ("4", "4x"), ("8", "8x")], when: EXPERTS_ONLY },
        Choice { set: "pointer_speed", name: n!("Pointer speed"), about: n!("How fast a stick moves the pointer"),
                 values: &[("4", n!("Normal")), ("2", n!("Slow")), ("7", n!("Fast"))], when: EXPERTS_ONLY },
        Choice { set: "lan_play", name: n!("Network play"), about: LAN, values: ON, when: EXPERTS_ONLY },
    ],
    players: 1,
    together: 1,
    shared: &[],
    icons: false,
};

const STICK: &[(&str, &str)] = &[("arrows", n!("Arrow keys")), ("wasd", "W A S D"), ("pointer", n!("Mouse pointer")), ("off", n!("Nothing"))];
const STICK_2: &[(&str, &str)] = &[("pointer", n!("Mouse pointer")), ("arrows", n!("Arrow keys")), ("wasd", "W A S D"), ("off", n!("Nothing"))];

pub static FLASH: Standard = Standard {
    console: Console::Flash,
    program: "ruffle-pogue",
    data_var: "RUFFLE_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/ruffle-pogue/main/downloads_ruffle.txt",
    list_var: "POGUE_TEST_FLASH_LIST",
    parts: runtime(15_000_000),
    choices: &[
        Choice { set: "scale", name: n!("Size"), about: n!("How large the game is in its window"),
                 values: &[("fit", n!("As large as fits")), ("exact", n!("As it was made")), ("stretch", n!("Stretched"))], when: When::Always },
        Choice { set: "quality", name: n!("Quality"), about: n!("How smooth edges are"),
                 values: &[("best", n!("Best")), ("high", n!("High")), ("medium", n!("Medium")), ("low", n!("Low")), ("game", n!("As the game has it"))], when: When::Always },
        Choice { set: "left_stick", name: n!("Left stick"), about: n!("What a controller's left stick is to the game"), values: STICK, when: When::Always },
        Choice { set: "right_stick", name: n!("Right stick"), about: n!("What a controller's right stick is to the game"), values: STICK_2, when: When::Always },
        Choice { set: "pointer_speed", name: n!("Pointer speed"), about: n!("How fast a stick moves the pointer"),
                 values: &[("normal", n!("Normal")), ("slow", n!("Slow")), ("fast", n!("Fast"))], when: EXPERTS_ONLY },
        Choice { set: "address", name: n!("The game's address"), about: n!("Some games only play at the right web address, and others only without one. Change it if this one says that it can't be played here, or waits forever."),
                 values: &[("web", n!("A web page")), ("file", n!("A file"))], when: EXPERTS_ONLY },
        SHOW_FPS,
    ],
    players: 2,
    together: 1,
    shared: &[],
    icons: false,
};

pub static LINUX: Standard = Standard {
    console: Console::Linux,
    program: "linux-pogue",
    data_var: "LINUX_POGUE_DATA",
    list_url: "https://raw.githubusercontent.com/geoffwoollams/linux-pogue/main/downloads_linux.txt",
    list_var: "POGUE_TEST_LINUX_LIST",
    parts: runtime(3_000_000),
    choices: &[
        Choice { set: "window", name: n!("Window"), about: n!("As the game has it, or always one of the two"),
                 values: &[("game", n!("As the game has it")), ("full_screen", n!("Full screen")), ("window", n!("In a window"))], when: When::Always },
        Choice { set: "home", name: n!("Saves"), about: n!("A home folder of its own keeps the game's saves and settings apart from your files, and Pogue can keep copies of them. Saves it made before stay where they were."),
                 values: &[("player", n!("In your home folder")), ("own", n!("In a folder of its own"))], when: When::Always },
    ],
    players: 1,
    together: 1,
    shared: &[],
    icons: true,
};

/// What `saves PATH` answers.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Saves {
    saves: Vec<String>,
    /// Where they are, when that isn't the data folder itself.
    folder: Option<PathBuf>,
    /// They are every game's.
    shared: bool,
}

impl Standard {
    /// It can be told which of two graphics cards to use.
    pub fn takes_a_card(&self) -> bool {
        !matches!(self.console, Console::Nintendo | Console::Linux)
    }

    /// Its games have updates or extra content in files of their own.
    fn has_extras(&self) -> bool {
        matches!(self.console, Console::Nintendo | Console::Psp)
    }

    /// What a Linux game saves in its own folder, `top`, whatever home it has.
    pub fn beside(&self, k: &Known, top: &Path) -> Vec<PathBuf> {
        let mut cmd = self.console.command();
        cmd.arg("saves").arg(&k.path);
        let said: Saves = if self.console.installed() { self.console.ask(&mut cmd).unwrap_or_default() } else { Saves::default() };
        let from = said.folder.unwrap_or_default();
        // (Ren'Py's are there always, and a runner names only the newest)
        said.saves.iter().map(|s| from.join(s)).filter(|p| p.starts_with(top) && p != top).chain([top.join("game/saves")]).collect()
    }

    /// Where a game's own saves are in this data folder, as the runner knows.
    fn ask_saves(&self, data: &Path, k: &Known) -> Vec<String> {
        if !self.console.installed() || !k.path.exists() {
            return Vec::new();
        }
        let mut cmd = self.console.command();
        cmd.env(self.data_var, data).arg("saves").arg(&k.path);
        if self.console == Console::Adventure {
            cmd.arg("--game").arg(&k.title_id);
        }
        if self.console == Console::Linux {
            // (those in the player's home folder aren't Pogue's to copy or delete)
            cmd.args(["--set", "home=own"]);
        }
        let said: Saves = self.console.ask(&mut cmd).unwrap_or_default();
        let within = match &said.folder {
            None => Some(Path::new("")),
            Some(f) => f.strip_prefix(data).ok(),
        };
        let Some(within) = within.filter(|_| !said.shared) else { return Vec::new() };
        said.saves.into_iter().map(|s| within.join(s.trim_end_matches('/')).to_string_lossy().to_string()).filter(|s| crate::history::is_inside(s)).collect()
    }

    /// Where they are, kept from the last time: the runner may be gone, or the game's files.
    fn known_saves(&self, data: &Path, k: &Known) -> Vec<String> {
        let file = self.console.dir().join("saves.json");
        let mut all: BTreeMap<String, Vec<String>> = crate::consoles::read_json(&file);
        let said = self.ask_saves(data, k);
        if said.is_empty() {
            return all.remove(&k.title_id).unwrap_or_default().into_iter().filter(|s| crate::history::is_inside(s)).collect();
        }
        if all.get(&k.title_id) != Some(&said) {
            all.insert(k.title_id.clone(), said.clone());
            let _ = crate::consoles::write_json(&file, &all);
        }
        said
    }
}

impl Runner for Standard {
    fn program(&self) -> &'static str {
        self.program
    }
    fn data_var(&self) -> &'static str {
        self.data_var
    }
    fn list_url(&self) -> &'static str {
        self.list_url
    }
    fn list_var(&self) -> &'static str {
        self.list_var
    }
    fn parts(&self) -> &'static [Part] {
        // (each is a `static`: they are there as long as Pogue is)
        of(self.console).map_or(&[], |s| &s.parts)
    }
    fn may_not_be_out(&self) -> bool {
        true
    }
    fn why(&self, said: &str) -> String {
        let console = self.console.name();
        match error_code(said).as_deref().unwrap_or("") {
            "not-a-game" | "no-game" | "not-psp" | "psx-game" | "not-ds" | "not-dreamcast" | "not-a-movie" | "not-a-program" => t!("no {console} game was found in it", console),
            "dsi-only" => t!("it was made for the Nintendo DSi alone, whose games can't be played").into(),
            "unsupported-game" => t!("this game can't be played yet").into(),
            "needs-bios" => t!("this game needs the console's own BIOS").into(),
            "needs-chip" => t!("this game needs the program of a chip that was in its cartridge").into(),
            "missing-data" => t!("a file is missing that this game needs: its log says which").into(),
            "wrong-cpu" => t!("it was made for another kind of processor than this computer's").into(),
            "missing-loader" => t!("it is a 32-bit game, and this Linux doesn't have what those need: install its 32-bit libraries").into(),
            "missing-library" => t!("it needs a library that isn't on this computer: its log says which").into(),
            "windows-program" => t!("it is a Windows program: drop it on Pogue to add it as one").into(),
            "not-executable" => t!("its program isn't allowed to run yet: start it from Pogue's library, which asks you").into(),
            "cannot-allow" => t!("its file can't be marked as a program where it is: move the game to another disk or folder").into(),
            "cannot-unpack" => t!("it couldn't be unpacked: is the disk full?").into(),
            "no-permission" => t!("its files can't be read").into(),
            "not-confined" => t!("this computer's Linux is too old to keep such games away from your files, so it isn't started").into(),
            "no-file" => t!("its files aren't where they were").into(),
            "incomplete" => t!("its files are damaged or incomplete").into(),
            "cant-start" | "failed" => t!("the game couldn't be started, or stopped by itself: its log says more").into(),
            "no-vulkan" => t!("the graphics card or its driver is too old for {console} games", console),
            "out-of-memory" => t!("the game wanted more memory than it may have").into(),
            "no-wii" => t!("Wii games can't be played yet").into(),
            "save-unreadable" => t!("its save is there but can't be read, so it isn't started").into(),
            "save-not-written" | "save-failed" => t!("its save couldn't be written: is the disk full?").into(),
            "game-stopped" => t!("the game can't go on: its log says why").into(),
            _ => ps::why(self.console, said),
        }
    }
    fn keep(&self, all: &mut BTreeMap<String, Known>, k: Known) -> String {
        ps::keep_as(all, k, |k| if self.names_folders(k) { crate::util::slug(&k.title_id) } else { crate::util::slug(&k.name) })
    }
    fn settings(&self, o: &Options) -> Vec<String> {
        chosen(self.choices, o)
    }
    fn choices(&self) -> &'static [Choice] {
        self.choices
    }
    fn for_every_game(&self, s: &crate::settings::Settings) -> Vec<String> {
        if self.takes_a_card() { ps::graphics_card(s) } else { Vec::new() }
    }
    fn players(&self) -> u8 {
        self.players
    }
    fn stop_wait(&self) -> std::time::Duration {
        // (a Linux game is asked twice, and gets 13 seconds in all)
        std::time::Duration::from_secs(if self.console == Console::Linux { 20 } else { 15 })
    }
    fn has_icons(&self) -> bool {
        self.icons
    }
    fn patches_of(&self, _: &Known) -> Option<Vec<OsString>> {
        None
    }
    fn most_instances(&self) -> usize {
        self.together
    }
    fn names_folders(&self, k: &Known) -> bool {
        let id = &k.title_id;
        (1..=120).contains(&id.len()) && id.starts_with(|c: char| c.is_ascii_alphanumeric()) && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    }
    fn kept(&self, _: Console, data: &Path, k: &Known) -> Vec<String> {
        self.known_saves(data, k)
    }
    fn extras(&self, c: Console, place: &Path) -> Result<Vec<Extra>, String> {
        if self.has_extras() { extras::anywhere(c, place) } else { Ok(Vec::new()) }
    }
    fn takes_update(&self, c: Console, k: &Known, e: &Extra) -> Option<extras::Takes> {
        extras::fits(c, k, e)
    }
    fn start_with(&self, c: Console, k: &Known, _: &Options) -> Result<Vec<OsString>, String> {
        Ok(extras::given(c, k))
    }
    fn takes_in(&self, place: &Path) -> bool {
        self.has_extras() && extras::is_dlc(place)
    }
    fn is_place_of(&self, place: &Path, id: &str) -> bool {
        extras::is_dlc_of(place, id)
    }
    fn take_in(&self, c: Console, from: &Path, files: &[PathBuf], data: &Path) -> Result<(), String> {
        extras::take_in(c, from, files, data)
    }
    fn installed(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        extras::came_with(data, k)
    }
    fn shared(&self) -> &'static [&'static str] {
        self.shared
    }
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        let states = data.join("states").join(&k.title_id);
        self.known_saves(data, k).into_iter().map(|s| data.join(s)).chain(states.is_dir().then_some(states)).collect()
    }
    fn prepare(&self, _: &crate::jobs::Ctx, _: Console, mut k: Known) -> Result<Option<Known>, String> {
        if k.support == "unsupported" {
            return Err(t!("this game can't be played yet").into());
        }
        let code = crate::i18n::current().code;
        if let Some(n) = [code, code.split('-').next().unwrap_or(code)].iter().find_map(|l| k.names.get(*l)).filter(|n| !n.trim().is_empty()) {
            k.name = n.clone();
        }
        Ok(Some(k))
    }
    fn notes(&self, _: Console, _id: &str, k: &Known) -> Vec<String> {
        ps::missing_discs(k).into_iter().collect()
    }
}

pub fn of(c: Console) -> Option<&'static Standard> {
    static ALL: [&Standard; 8] = [&NINTENDO, &PSP, &DREAMCAST, &NDS, &CARTRIDGE, &ADVENTURE, &FLASH, &LINUX];
    ALL.iter().copied().find(|s| s.console == c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_games_id_names_its_folder() {
        let id = |id: &str| NDS.names_folders(&Known { title_id: id.into(), ..Default::default() });
        assert!(id("TSTE") && id("GXXE01") && id("a-game-1.2") && !id("") && !id("..") && !id("a/b") && !id(".x") && !id(&"x".repeat(121)));
        let mut all = BTreeMap::new();
        assert_eq!(NDS.keep(&mut all, Known { title_id: "TSTE".into(), name: "A".into(), ..Default::default() }), "tste");
        assert_eq!(LINUX.keep(&mut all, Known { name: "A Game".into(), ..Default::default() }), "a-game");
    }

    #[test]
    fn every_console_has_its_runner() {
        for c in Console::ALL {
            if let Some(s) = of(c) {
                assert!(s.console == c && s.program.ends_with("-pogue") && s.list_url.contains(s.program) && c.runner().program() == s.program);
                // (what isn't chosen isn't said: the first is what the runner has by itself)
                assert!(s.settings(&Options::default()).is_empty());
            }
        }
    }

    /// With POGUE_TEST_RUNNERS (a folder with the runners' programs, or folders with them in it): what the options change is what they take.
    #[test]
    #[ignore = "needs the runners"]
    fn the_runners_take_what_is_chosen() {
        let all = PathBuf::from(std::env::var("POGUE_TEST_RUNNERS").unwrap());
        let mut asked = 0;
        for s in Console::ALL.into_iter().filter_map(of) {
            let Some(p) = [all.join(s.program), all.join(s.program).join("dist").join(s.program)].into_iter().find(|p| p.is_file()) else { continue };
            let out = std::process::Command::new(&p).arg("settings").env(s.data_var, std::env::temp_dir().join("pogue-test-settings")).output().unwrap();
            let takes: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
            for c in s.choices {
                assert!(!s.takes_a_card() || takes.iter().any(|t| t["name"] == "graphics_card" && t["values"].as_array().unwrap().iter().any(|v| v == "saving")), "{}", s.program);
                let t = takes.iter().find(|t| t["name"] == c.set).unwrap_or_else(|| panic!("{} has no {}", s.program, c.set));
                if let (Some(least), Some(most)) = (t["least"].as_i64(), t["most"].as_i64()) {
                    assert!(t["default"].to_string().trim_matches('"') == c.values[0].0 && c.values.iter().all(|v| (least..=most).contains(&v.0.parse().unwrap())), "{} {}", s.program, c.set);
                    continue;
                }
                let values: Vec<&str> = t["values"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
                assert!(c.values[0].0.is_empty() || t["default"] == c.values[0].0, "{} {}: {}", s.program, c.set, t["default"]);
                assert!(c.values.iter().all(|v| v.0.is_empty() || values.contains(&v.0)), "{} {}: {values:?}", s.program, c.set);
            }
            // (one that doesn't know the option says how it is called, not that there is no such file)
            let mut look = std::process::Command::new(&p);
            look.args(["info", "/nonexistent"]).env(s.data_var, std::env::temp_dir().join("pogue-test-settings"));
            if s.icons {
                look.arg("--icons").arg(std::env::temp_dir().join("pogue-test-settings/icons"));
            }
            let said = look.output().unwrap();
            assert!(serde_json::from_slice::<serde_json::Value>(&said.stdout).is_ok_and(|v| v["error"]["code"].is_string()), "{}: {}", s.program, String::from_utf8_lossy(&said.stderr));
            println!("{}: {} settings", s.program, takes.len());
            asked += 1;
        }
        assert!(asked > 0);
    }
}
