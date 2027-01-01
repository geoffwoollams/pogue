//! What an entry of Pogue's list of known games (knownapps.json, knownapps.rs) may set, as plain data: shared by Pogue
//! and the list's editor (tools/known-editor, which includes this file), so an option added here can be set there.
//! No dependencies: the editor builds it on its own.
//!
//! When a game gets a new option Pogue should take from the list, add it to FIELDS (with the Pogue version that first
//! reads it as `since`): knownapps.rs takes the list's value for it, and the editor shows it.

/// Which games a field is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// Windows games (not Windows 3.x or DOS ones).
    Windows,
    Win3x,
    Dos,
    /// Store (UWP) apps.
    Store,
    /// Consoles' games, classic adventures, Flash and Linux games.
    Console,
}

/// How a field's value is written in the list, and edited.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// true or false.
    Bool,
    /// true, false, or null for Pogue's or wine-pogue's choice.
    OptBool,
    /// One line of text.
    Text,
    /// NAME=value lines (the unsafe names in UNSAFE_ENV are never taken from the list).
    Env,
    /// One of these values: (value, label).
    Choice(&'static [(&'static str, &'static str)]),
    /// Text, with presets: a list of (.., .., what it's like) whose `value` and `label` columns are those.
    Preset { list: &'static [(&'static str, &'static str, &'static str)], value: usize, label: usize },
    /// A number from `min` to `max` in steps of `step`, or null.
    Number { min: f32, max: f32, step: f32 },
    /// A controller layout: input -> action (PAD_INPUTS, PAD_KEYS, PAD_STICKS).
    Controls,
    /// A console game's patches: name -> true (on), false (off), or on with { value's name: value }.
    Patches,
}

pub struct Field {
    /// Its key in an entry's `options`: "dos.cycles" is `"dos": { "cycles": ... }`.
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    pub games: &'static [For],
    /// The first Pogue that reads it from the list (an entry using it gets this as its min_pogue).
    pub since: &'static str,
}

impl Field {
    /// Whether it is for Store apps, or else for Windows, Windows 3.x or DOS games.
    pub fn is_for(&self, store: bool) -> bool {
        self.games.iter().any(|g| if store { *g == For::Store } else { !matches!(g, For::Store | For::Console) })
    }
}

/// The first Pogue with the list.
pub const FIRST_VERSION: &str = "0.7.0";

const WIN: &[For] = &[For::Windows, For::Win3x, For::Dos];
const RETRO: &[For] = &[For::Win3x, For::Dos];
const STORE: &[For] = &[For::Store];
const CONSOLE: &[For] = &[For::Console];

pub const FIELDS: &[Field] = &[
    // Windows, Windows 3.x and DOS games (wingames::WinGame's fields)
    Field { key: "args", label: "Arguments", help: "What the program is started with", kind: Kind::Text, games: WIN, since: FIRST_VERSION },
    Field { key: "env", label: "Environment variables", help: "NAME=value, one per line", kind: Kind::Env, games: WIN, since: FIRST_VERSION },
    Field { key: "runner", label: "Run it with", help: "wine-pogue's Wine, or Proton through umu-run",
            kind: Kind::Choice(&[("WinePogue", "wine-pogue's Wine"), ("Umu", "Proton (umu-run)")]), games: &[For::Windows], since: FIRST_VERSION },
    Field { key: "runner_family", label: "Another runner", help: "One the player downloads in Settings; until then, and in an older Pogue, the one above (null: the one above)",
            kind: Kind::Choice(&[("wine-pogue", "wine-pogue, whatever the player's default is"), ("wine", "Wine"), ("ge-proton", "GE-Proton")]), games: &[For::Windows], since: "0.9.2" },
    Field { key: "dxvk_hud", label: "Show the frame rate (DXVK)", help: "", kind: Kind::Bool, games: &[For::Windows], since: FIRST_VERSION },
    Field { key: "mangohud", label: "MangoHud overlay", help: "Only where MangoHud is installed", kind: Kind::Bool, games: WIN, since: FIRST_VERSION },
    Field { key: "gamemode", label: "GameMode", help: "Only where GameMode is installed", kind: Kind::Bool, games: WIN, since: FIRST_VERSION },
    Field { key: "keep_size", label: "Keep its original size when enlarged", help: "Scale the whole game up rather than letting it maximise",
            kind: Kind::OptBool, games: &[For::Win3x], since: FIRST_VERSION },
    Field { key: "zoom", label: "Scale in full screen", help: "How big a resizable game is drawn in full screen (null: Auto)",
            kind: Kind::Number { min: 0.25, max: 5.0, step: 0.25 }, games: &[For::Win3x], since: FIRST_VERSION },
    Field { key: "dos.cycles", label: "PC speed", help: "DOSBox's cycles setting: a preset or your own", kind: Kind::Preset { list: DOS_SPEEDS, value: 1, label: 0 }, games: &[For::Dos], since: FIRST_VERSION },
    Field { key: "dos.shader", label: "Picture", help: "DOSBox-X's shader: a CRT look, or sharp pixels", kind: Kind::Preset { list: DOS_SHADERS, value: 0, label: 1 }, games: &[For::Dos], since: FIRST_VERSION },
    Field { key: "windowed", label: "Start in a window", help: "Rather than full screen", kind: Kind::Bool, games: &[For::Win3x], since: FIRST_VERSION },
    Field { key: "dos.windowed", label: "Start in a window", help: "Rather than full screen", kind: Kind::Bool, games: &[For::Dos], since: FIRST_VERSION },
    Field { key: "dos.system_frame", label: "Use DOSBox's own window", help: "", kind: Kind::Bool, games: &[For::Dos], since: FIRST_VERSION },
    Field { key: "dos.keys_only", label: "Controller as keys only", help: "The game sees no joystick: for games that read it while played with the keyboard", kind: Kind::Bool, games: &[For::Dos], since: FIRST_VERSION },
    Field { key: "dos.no_vsync", label: "Don't sync to the display", help: "", kind: Kind::Bool, games: &[For::Dos], since: FIRST_VERSION },
    Field { key: "pointer", label: "Mouse pointer", help: "Over the game: hidden until the mouse moves (the default), always shown, or never",
            kind: Kind::Choice(POINTER), games: &[For::Windows, For::Win3x], since: FIRST_VERSION },
    Field { key: "title_bar", label: "Title bar", help: "Where the game has wine-pogue's title bar: in a window, over the full screen game at the top edge, both or neither",
            kind: Kind::Choice(TITLE_BAR), games: &[For::Windows], since: "0.8.0" },
    Field { key: "winver", label: "Windows version", help: "The Windows the game is told it runs on (null: Windows 10): Windows 95 for games that refuse an NT version",
            kind: Kind::Choice(WINVER), games: &[For::Windows], since: FIRST_VERSION },
    Field { key: "colors256", label: "256-colour screen", help: "A palette display, for games that draw through their own 256-colour palette; full screen, scaled as Windows 3.x games",
            kind: Kind::Bool, games: &[For::Windows], since: FIRST_VERSION },
    Field { key: "directx", label: "DirectX 2010 DLLs", help: "Microsoft's DirectX June 2010 DLLs the game needs, as native ones, separated by commas (d3dx9_43,xactengine3_7): only these are put in",
            kind: Kind::Text, games: &[For::Windows], since: FIRST_VERSION },
    Field { key: "controls", label: "Controller", help: "What each button and stick does (only what differs from wine-pogue's layout)",
            kind: Kind::Controls, games: RETRO, since: FIRST_VERSION },
    // Store apps (apps::AppOptions)
    Field { key: "windowed", label: "Start in a window", help: "Rather than full screen", kind: Kind::Bool, games: STORE, since: FIRST_VERSION },
    Field { key: "phone", label: "Phone mode", help: "A phone-sized window, the app told it runs on a phone (null: wine-pogue decides)",
            kind: Kind::OptBool, games: STORE, since: FIRST_VERSION },
    Field { key: "offline", label: "Tell it there's no internet", help: "", kind: Kind::Bool, games: STORE, since: FIRST_VERSION },
    Field { key: "block_net", label: "Block the network", help: "", kind: Kind::Bool, games: STORE, since: FIRST_VERSION },
    Field { key: "block_ads", label: "Block ads", help: "", kind: Kind::Bool, games: STORE, since: FIRST_VERSION },
    Field { key: "dxvk_hud", label: "Show the frame rate (DXVK)", help: "", kind: Kind::Bool, games: STORE, since: FIRST_VERSION },
    Field { key: "mangohud", label: "MangoHud overlay", help: "", kind: Kind::Bool, games: STORE, since: FIRST_VERSION },
    Field { key: "gamemode", label: "GameMode", help: "", kind: Kind::Bool, games: STORE, since: FIRST_VERSION },
    Field { key: "pointer", label: "Mouse pointer", help: "Over the app: hidden until the mouse moves (the default), always shown, or never",
            kind: Kind::Choice(POINTER), games: STORE, since: FIRST_VERSION },
    Field { key: "exe", label: "Program to start", help: "A program inside the package, as Windows writes it (Bin\\Game.exe)", kind: Kind::Text, games: STORE, since: FIRST_VERSION },
    Field { key: "env", label: "Environment variables", help: "NAME=value, one per line", kind: Kind::Env, games: STORE, since: FIRST_VERSION },
    // consoles' games (consoles::Options)
    Field { key: "windowed", label: "Start in a window", help: "Rather than full screen", kind: Kind::Bool, games: CONSOLE, since: "0.8.0" },
    Field { key: "resolution", label: "Resolution", help: "Times the console's own (null: as the console's setting)",
            kind: Kind::Number { min: 1.0, max: 8.0, step: 1.0 }, games: CONSOLE, since: "0.8.0" },
    Field { key: "set", label: "Options", help: "NAME=value, one per line, as the program that plays it calls them (the names after --set)",
            kind: Kind::Env, games: CONSOLE, since: "0.8.0" },
    Field { key: "net", label: "Network", help: "The most the game may reach. It never reaches more than the player's Settings allow.",
            kind: Kind::Choice(LISTED_NET), games: CONSOLE, since: "1.0.0" },
    Field { key: "frame_rate", label: "Show the frame rate", help: "", kind: Kind::Bool, games: CONSOLE, since: "1.0.0" },
    Field { key: "vibration", label: "Controller vibration", help: "On unless turned off", kind: Kind::Bool, games: CONSOLE, since: "1.0.0" },
    Field { key: "sharp", label: "Sharper textures", help: "", kind: Kind::Bool, games: CONSOLE, since: "1.0.0" },
    Field { key: "full_games", label: "Unlock full arcade games", help: "On unless turned off", kind: Kind::Bool, games: CONSOLE, since: "1.0.0" },
    Field { key: "widescreen", label: "Widescreen", help: "The game is told the television is wide", kind: Kind::Bool, games: CONSOLE, since: "1.0.0" },
    Field { key: "fast_loading", label: "Faster loading", help: "", kind: Kind::Bool, games: CONSOLE, since: "1.0.0" },
    Field { key: "no_advice", label: "Without the settings made for this game", help: "On: the runner's own settings for the game are left out", kind: Kind::Bool, games: CONSOLE, since: "1.0.0" },
    Field { key: "patches", label: "Patches", help: "Patches by the name the runner gives them: on, off, or on with its values. A name the player's runner doesn't have is ignored.",
            kind: Kind::Patches, games: CONSOLE, since: "1.0.0" },
];

/// The network levels the list may name for a console game: only ones that limit it.
pub const LISTED_NET: &[(&str, &str)] = &[("remote", "Internet only, no local"), ("lan", "Local network only"), ("none", "No network")];

/// The fields of CONSOLE that only some consoles offer, as true or false (`Offers::switches`).
pub const SWITCHES: &[&str] = &["frame_rate", "vibration", "sharp", "full_games", "widescreen", "fast_loading", "no_advice"];

/// What one console's games offer, as its runner has it (a test in knownapps.rs compares them).
pub struct Offers {
    /// What comes before the ":" in a game's name ("psp:ulus10160").
    pub key: &'static str,
    pub name: &'static str,
    /// Which of SWITCHES.
    pub switches: &'static [&'static str],
    /// The `resolution` field's numbers; empty where the size is one of `set`'s choices.
    pub resolutions: &'static [(u8, &'static str)],
    pub patches: bool,
    /// What `set` can say.
    pub choices: &'static [Set],
}

/// A NAME of `set`, and its values with what they are called (no names: on and off).
pub struct Set {
    pub set: &'static str,
    pub label: &'static str,
    pub values: &'static [(&'static str, &'static str)],
}

#[rustfmt::skip]
pub const CONSOLES: &[Offers] = &[
    Offers { key: "xbox360", name: "Xbox 360", switches: &["frame_rate", "vibration", "sharp", "full_games"], patches: true,
        resolutions: &[(0, "Automatic"), (1, "Console's own, 720p (fastest)"), (2, "2x (1440p)"), (3, "3x (2160p)")],
        choices: &[
        ] },
    Offers { key: "xbox", name: "Xbox", switches: &["frame_rate", "vibration", "widescreen", "fast_loading"], patches: true,
        resolutions: &[(0, "Automatic"), (1, "Console's own, 480p (fastest)"), (2, "2x (960p)"), (3, "3x (1440p)"), (4, "4x (1920p)"), (5, "5x (2400p)")],
        choices: &[
        ] },
    Offers { key: "psx", name: "PlayStation", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "resolution", label: "Resolution", values: &[("auto", "Automatic"), ("1", "Console's own (fastest)"), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x")] },
            Set { set: "widescreen", label: "Widescreen", values: &[("off", ""), ("on", "")] },
            Set { set: "steady_3d", label: "Steady 3D", values: &[("on", ""), ("off", "")] },
            Set { set: "texture_filter", label: "Smooth textures", values: &[("off", "Off"), ("bilinear", "Soft"), ("jinc2", "Softer"), ("xbr", "Drawn")] },
            Set { set: "screen", label: "Picture", values: &[("smooth", "Smooth"), ("sharp", "Sharp"), ("scanlines", "Scanlines")] },
            Set { set: "true_color", label: "True colours", values: &[("on", ""), ("off", "")] },
            Set { set: "sixty_hz", label: "60 Hz", values: &[("off", ""), ("on", "")] },
            Set { set: "fast_loading", label: "Faster loading", values: &[("off", ""), ("on", "")] },
            Set { set: "memory_cards", label: "Memory card", values: &[("game", "This game's own"), ("shared", "Shared")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
            Set { set: "rumble", label: "Controller vibration", values: &[("on", ""), ("off", "")] },
            Set { set: "controller", label: "Controller type", values: &[("auto", "Automatic"), ("analog", "Sticks always on"), ("digital", "Without sticks")] },
            Set { set: "second_card", label: "Second memory card", values: &[("off", ""), ("on", "")] },
        ] },
    Offers { key: "ps2", name: "PlayStation 2", switches: &[], patches: true,
        resolutions: &[],
        choices: &[
            Set { set: "resolution", label: "Resolution", values: &[("auto", "Automatic"), ("1", "Console's own (fastest)"), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x")] },
            Set { set: "widescreen", label: "Widescreen", values: &[("off", ""), ("on", "")] },
            Set { set: "no_interlacing", label: "Whole pictures", values: &[("on", ""), ("off", "")] },
            Set { set: "picture_shape", label: "Picture shape", values: &[("auto", "Automatic"), ("4:3", "4:3"), ("16:9", "16:9"), ("stretch", "Stretched")] },
            Set { set: "texture_filter", label: "Textures", values: &[("game", "As the game"), ("smooth", "Smooth"), ("sharp", "Sharp")] },
            Set { set: "accuracy", label: "Accuracy", values: &[("normal", "Normal"), ("fast", "Fast"), ("high", "High"), ("full", "Full")] },
            Set { set: "fast_loading", label: "Faster loading", values: &[("off", ""), ("on", "")] },
            Set { set: "memory_cards", label: "Memory card", values: &[("game", "This game's own"), ("shared", "Shared")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
            Set { set: "rumble", label: "Controller vibration", values: &[("on", ""), ("off", "")] },
            Set { set: "fast_boot", label: "Skip the console's start", values: &[("on", ""), ("off", "")] },
            Set { set: "screen", label: "Picture", values: &[("smooth", "Smooth"), ("sharp", "Sharp"), ("pixels", "Pixels")] },
            Set { set: "second_card", label: "Second memory card", values: &[("off", ""), ("on", "")] },
        ] },
    Offers { key: "ps3", name: "PlayStation 3", switches: &["no_advice"], patches: true,
        resolutions: &[],
        choices: &[
            Set { set: "resolution", label: "Resolution", values: &[("auto", "Automatic"), ("1", "Console's own, 720p (fastest)"), ("1.5", "1.5x (1080p)"), ("2", "2x (1440p)"), ("3", "3x (2160p)"), ("4", "4x (2880p)")] },
            Set { set: "frame_limit", label: "Frame rate limit", values: &[("auto", "As the game"), ("30", "30"), ("60", "60"), ("off", "No limit")] },
            Set { set: "shaders", label: "New graphics", values: &[("background", "Appear late"), ("wait", "Pause the game briefly")] },
            Set { set: "processor", label: "Processor", values: &[("safe", "Safe"), ("fast", "Fast"), ("fastest", "Fastest")] },
            Set { set: "smooth_edges", label: "Smooth edges", values: &[("on", ""), ("off", "")] },
            Set { set: "screen", label: "Picture", values: &[("smooth", "Smooth"), ("sharp", "Sharp")] },
            Set { set: "sound", label: "Sound", values: &[("stereo", "Stereo"), ("surround", "Surround")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
            Set { set: "rumble", label: "Controller vibration", values: &[("on", ""), ("off", "")] },
            Set { set: "motion", label: "Motion sensors", values: &[("on", ""), ("off", "")] },
            Set { set: "vsync", label: "No torn pictures", values: &[("off", ""), ("on", "")] },
            Set { set: "frame_skip", label: "Leave pictures out", values: &[("off", ""), ("on", "")] },
            Set { set: "picture_shape", label: "Stretch the picture", values: &[("game", ""), ("stretch", "")] },
        ] },
    Offers { key: "gamecube", name: "GameCube and Wii", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "resolution", label: "Resolution", values: &[("auto", "Automatic"), ("1", "Console's own (fastest)"), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x")] },
            Set { set: "wii_controller", label: "Wii controller", values: &[("auto", "Automatic"), ("remote", "Wii Remote"), ("sideways", "Wii Remote, on its side"), ("nunchuk", "Wii Remote and Nunchuk"), ("classic", "Classic Controller"), ("gamecube", "GameCube controller")] },
            Set { set: "motion", label: "Motion controls", values: &[("on", ""), ("off", "")] },
            Set { set: "wii_remotes", label: "Real Wii Remotes", values: &[("off", ""), ("on", "")] },
            Set { set: "widescreen", label: "Widescreen", values: &[("on", ""), ("off", "")] },
            Set { set: "stretch_3d", label: "Widescreen", values: &[("off", ""), ("on", "")] },
            Set { set: "smooth_edges", label: "Smooth edges", values: &[("off", ""), ("on", "")] },
            Set { set: "picture", label: "Picture", values: &[("smooth", "Smooth"), ("sharp", "Sharp")] },
            Set { set: "sixty_hz", label: "60 Hz", values: &[("on", ""), ("off", "")] },
            Set { set: "surround", label: "Surround sound", values: &[("off", ""), ("on", "")] },
            Set { set: "memory_card", label: "Memory card", values: &[("game", "This game's own"), ("shared", "Shared")] },
            Set { set: "lan", label: "Network play", values: &[("on", ""), ("off", "")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
            Set { set: "rumble", label: "Controller vibration", values: &[("on", ""), ("off", "")] },
        ] },
    Offers { key: "psp", name: "PSP", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "resolution", label: "Resolution", values: &[("auto", "Automatic"), ("1", "Console's own (fastest)"), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x"), ("9", "9x"), ("10", "10x")] },
            Set { set: "right_stick", label: "Right stick", values: &[("off", "Off"), ("buttons", "The four buttons"), ("direction_pad", "The D-pad"), ("shoulders", "L and R")] },
            Set { set: "texture_filter", label: "Textures", values: &[("auto", "Automatic"), ("best", "Best"), ("smooth", "Smooth"), ("sharp", "Sharp")] },
            Set { set: "picture", label: "Picture", values: &[("smooth", "Smooth"), ("sharp", "Sharp")] },
            Set { set: "stretch", label: "Fill the screen", values: &[("off", ""), ("on", "")] },
            Set { set: "ad_hoc", label: "Network play", values: &[("on", ""), ("off", "")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
        ] },
    Offers { key: "dreamcast", name: "Dreamcast", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "resolution", label: "Resolution", values: &[("auto", "Automatic"), ("1", "Console's own (fastest)"), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x")] },
            Set { set: "widescreen", label: "Widescreen", values: &[("off", ""), ("on", "")] },
            Set { set: "texture_filter", label: "Textures", values: &[("off", "As the game has it"), ("sharp", "Sharp"), ("smooth", "Smooth"), ("xbrz", "Redrawn")] },
            Set { set: "screen", label: "Picture", values: &[("smooth", "Smooth"), ("sharp", "Sharp"), ("scanlines", "Scanlines")] },
            Set { set: "fast_loading", label: "Faster loading", values: &[("off", ""), ("on", "")] },
            Set { set: "memory_cards", label: "Memory card", values: &[("game", "This game's own"), ("shared", "Shared")] },
            Set { set: "vmu_screen", label: "The memory unit's screen", values: &[("on", ""), ("off", "")] },
            Set { set: "keyboard_mouse", label: "Keyboard and mouse", values: &[("auto", "Automatic"), ("on", "On"), ("off", "Off")] },
            Set { set: "transparency", label: "Transparency", values: &[("auto", "Automatic"), ("fast", "Fast"), ("exact", "Exact")] },
            Set { set: "network", label: "Network play", values: &[("auto", "On"), ("off", "Off")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
            Set { set: "rumble", label: "Controller vibration", values: &[("on", ""), ("off", "")] },
        ] },
    Offers { key: "nds", name: "Nintendo DS", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "screens", label: "Screens", values: &[("", "As in the game's menu"), ("above", "One above the other"), ("beside", "Side by side"), ("large", "One large"), ("windows", "A window on each monitor")] },
            Set { set: "main_screen", label: "Main screen", values: &[("", "As in the game's menu"), ("top", "Upper"), ("bottom", "Lower")] },
            Set { set: "resolution", label: "Resolution", values: &[("auto", "Automatic"), ("1", "Console's own (fastest)"), ("2", "2x"), ("3", "3x"), ("4", "4x"), ("5", "5x"), ("6", "6x"), ("7", "7x"), ("8", "8x")] },
            Set { set: "screen", label: "Picture", values: &[("smooth", "Smooth"), ("sharp", "Sharp")] },
            Set { set: "microphone", label: "Microphone", values: &[("off", ""), ("on", "")] },
            Set { set: "wireless", label: "Network play", values: &[("on", ""), ("off", "")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
            Set { set: "rumble", label: "Controller vibration", values: &[("on", ""), ("off", "")] },
        ] },
    Offers { key: "cartridge", name: "Nintendo or Sega", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "screen", label: "Picture", values: &[("sharp", "Sharp"), ("smooth", "Smooth"), ("scanlines", "Scanlines"), ("handheld", "Handheld")] },
            Set { set: "size", label: "Size", values: &[("auto", "Automatic"), ("whole", "Even dots"), ("fill", "Fill")] },
            Set { set: "game_boy_colors", label: "Colours", values: &[("color", "Colour"), ("gray", "Gray"), ("green", "Green")] },
            Set { set: "play_together", label: "Play one console together", values: &[("menu", "From the game's menu"), ("on", "From the start"), ("off", "Off")] },
            Set { set: "link_cable", label: "Link cable", values: &[("on", ""), ("off", "")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
            Set { set: "rumble", label: "Controller vibration", values: &[("on", ""), ("off", "")] },
        ] },
    Offers { key: "adventure", name: "Classic adventure", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "screen", label: "Picture", values: &[("sharp", "Sharp"), ("smooth", "Smooth"), ("scanlines", "Scanlines")] },
            Set { set: "correct_shape", label: "Original shape", values: &[("on", ""), ("off", "")] },
            Set { set: "speech", label: "Speech", values: &[("game", "As the game has it"), ("voice", "Voices"), ("text", "Text"), ("both", "Voices and text")] },
            Set { set: "music", label: "Music", values: &[("adlib", "AdLib"), ("general_midi", "General MIDI")] },
            Set { set: "autosave", label: "Save by itself", values: &[("on", ""), ("off", "")] },
            Set { set: "resume", label: "Continue where you left off", values: &[("off", ""), ("on", "")] },
            Set { set: "smooth_edges", label: "Smooth edges", values: &[("off", "Off"), ("2", "2x"), ("4", "4x"), ("8", "8x")] },
            Set { set: "pointer_speed", label: "Pointer speed", values: &[("4", "Normal"), ("2", "Slow"), ("7", "Fast")] },
            Set { set: "lan_play", label: "Network play", values: &[("on", ""), ("off", "")] },
        ] },
    Offers { key: "flash", name: "Flash", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "scale", label: "Size", values: &[("fit", "As large as fits"), ("exact", "As it was made"), ("stretch", "Stretched")] },
            Set { set: "quality", label: "Quality", values: &[("best", "Best"), ("high", "High"), ("medium", "Medium"), ("low", "Low"), ("game", "As the game has it")] },
            Set { set: "left_stick", label: "Left stick", values: &[("arrows", "Arrow keys"), ("wasd", "W A S D"), ("pointer", "Mouse pointer"), ("off", "Nothing")] },
            Set { set: "right_stick", label: "Right stick", values: &[("pointer", "Mouse pointer"), ("arrows", "Arrow keys"), ("wasd", "W A S D"), ("off", "Nothing")] },
            Set { set: "pointer_speed", label: "Pointer speed", values: &[("normal", "Normal"), ("slow", "Slow"), ("fast", "Fast")] },
            Set { set: "address", label: "The game's address", values: &[("web", "A web page"), ("file", "A file")] },
            Set { set: "show_fps", label: "Show the frame rate", values: &[("off", ""), ("on", "")] },
        ] },
    Offers { key: "linux", name: "Linux", switches: &[], patches: false,
        resolutions: &[],
        choices: &[
            Set { set: "window", label: "Window", values: &[("game", "As the game has it"), ("full_screen", "Full screen"), ("window", "In a window")] },
            Set { set: "home", label: "Saves", values: &[("player", "In your home folder"), ("own", "In a folder of its own")] },
        ] },
];

pub fn offers(key: &str) -> Option<&'static Offers> {
    CONSOLES.iter().find(|c| c.key.eq_ignore_ascii_case(key))
}


/// The Windows versions a Windows game can be told it runs on (WinGame::winver, wine-pogue's WINE_WINVER).
pub const WINVER: &[(&str, &str)] = &[("win95", "Windows 95"), ("win98", "Windows 98"), ("winme", "Windows ME"), ("win2k", "Windows 2000"),
    ("winxp", "Windows XP"), ("vista", "Windows Vista"), ("win7", "Windows 7"), ("win8", "Windows 8"), ("win81", "Windows 8.1"),
    ("win10", "Windows 10"), ("win11", "Windows 11")];

/// The mouse pointer's choices (apps::Pointer, WINE_POINTER).
pub const POINTER: &[(&str, &str)] = &[("idle", n!("Hidden until the mouse moves")), ("shown", n!("Shown")), ("hidden", n!("Always hidden"))];

/// The title bar's choices (apps::TitleBar, WINE_OVERLAY_BAR).
pub const TITLE_BAR: &[(&str, &str)] = &[("everywhere", n!("Everywhere")), ("window", n!("Only in windows")), ("fullscreen", n!("Only over full screen games")), ("off", n!("Off"))];

/// The top-level option keys an entry may set for these games ("dos" for "dos.cycles"): Store apps, or Windows ones.
pub fn option_keys(store: bool) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for f in FIELDS.iter().filter(|f| f.is_for(store)) {
        let top = f.key.split('.').next().unwrap_or(f.key);
        if !out.contains(&top) {
            out.push(top);
        }
    }
    out
}

/// Speed presets for a DOS game: the label, DOSBox's cycles setting, and what it's like.
pub const DOS_SPEEDS: &[(&str, &str, &str)] = &[
    (n!("8088 PC (4.77 MHz)"), "fixed 300", n!("The first IBM PC and XT: for games from before 1986")),
    (n!("286 (8 to 12 MHz)"), "auto 1500 limit 80000", n!("An IBM AT: for games from 1986 to 1988")),
    (n!("386 (16 to 33 MHz)"), "auto 4000 limit 80000", n!("For games from 1989 to 1991")),
    (n!("486 (66 MHz)"), "auto 20000 limit 80000", n!("For games from 1992 on, and most DOS/4GW games")),
    (n!("Pentium (as fast as it goes)"), "max", n!("As fast as this computer can emulate: for late DOS games (Quake, Duke Nukem 3D)")),
];

/// Shaders DOSBox-X ships, for a DOS game's look: the name, its label, and what it looks like.
pub const DOS_SHADERS: &[(&str, &str, &str)] = &[
    ("crt-lottes-flat", n!("CRT monitor (flat)"), n!("Scanlines, shadow mask and glow, on a flat screen: wine-pogue's default")),
    ("none", n!("Sharp pixels"), n!("No CRT effects: every pixel square and sharp")),
    ("crt-geom", n!("CRT monitor (curved)"), n!("A curved CRT screen, as it bulged on the desk")),
    ("crt-lottes", n!("CRT monitor (curved, Lottes)"), n!("The flat look's original, with a curved screen")),
    ("crt-easymode", n!("CRT (easy mode)"), n!("A lighter CRT look, with soft scanlines")),
    ("crt-aperture", n!("CRT (aperture grille)"), n!("A Trinitron-like monitor's vertical stripes")),
    ("crt-hyllian", n!("CRT (Hyllian)"), n!("Sharp CRT scanlines")),
    ("zfast_crt", n!("CRT (fast)"), n!("A simple, quick CRT look for slower graphics chips")),
    ("tv2x", n!("Television"), n!("A TV's softer picture")),
    ("pixel_perfect", n!("Pixel perfect"), n!("Sharp pixels in whole-number sizes only, with borders")),
    ("pixel_perfect-scanlines", n!("Pixel perfect with scanlines"), n!("Sharp whole-number pixels with dark lines between rows")),
    ("sharp", n!("Sharp, smoothed edges"), n!("Sharp pixels, their edges smoothed when the size isn't a whole number")),
    ("xbr-lv2", n!("Smoothed (xBR)"), n!("Pixel art smoothed into curves")),
    ("advmame2x", n!("Smoothed (AdvMAME2x)"), n!("A light smoothing of edges")),
];

/// A controller's inputs a DOS or Windows 3.x game's layout can change: WINE_PAD_MAP's name, the label, and whether it
/// is a stick or the D-pad (which take a set of four keys) rather than one button.
pub const PAD_INPUTS: &[(&str, &str, bool)] = &[
    ("a", n!("A (cross)"), false),
    ("b", n!("B (circle)"), false),
    ("x", n!("X (square)"), false),
    ("y", n!("Y (triangle)"), false),
    ("start", n!("Start (options)"), false),
    ("back", n!("Back (share)"), false),
    ("lb", "LB (L1)", false),
    ("rb", "RB (R1)", false),
    ("lt", "LT (L2)", false),
    ("rt", "RT (R2)", false),
    ("ls", n!("Left stick click (L3)"), false),
    ("rs", n!("Right stick click (R3)"), false),
    ("dpad", n!("D-pad"), true),
    ("lstick", n!("Left stick"), true),
    ("rstick", n!("Right stick"), true),
];

/// The most keys one button presses together (WINE_PAD_MAP's "ctrl+alt"; winevdm's PAD_CHORD).
pub const PAD_CHORD: usize = 4;

/// What a button can do: WINE_PAD_MAP's name and the label. Mouse buttons only in Windows 3.x games. Several joined
/// by "+" are pressed together.
pub const PAD_KEYS: &[(&str, &str)] = &[
    ("none", n!("Nothing")),
    ("enter", n!("Enter")), ("esc", n!("Esc")), ("space", n!("Space")), ("tab", n!("Tab")), ("backspace", n!("Backspace")),
    ("alt", n!("Alt")), ("ctrl", n!("Ctrl")), ("shift", n!("Shift")),
    ("lalt", n!("Left Alt")), ("ralt", n!("Right Alt")), ("lctrl", n!("Left Ctrl")), ("rctrl", n!("Right Ctrl")),
    ("lshift", n!("Left Shift")), ("rshift", n!("Right Shift")),
    ("up", n!("Up")), ("down", n!("Down")), ("left", n!("Left")), ("right", n!("Right")),
    ("pgup", n!("Page Up")), ("pgdn", n!("Page Down")), ("home", n!("Home")), ("end", n!("End")), ("ins", n!("Insert")), ("del", n!("Delete")),
    ("f1", "F1"), ("f2", "F2"), ("f3", "F3"), ("f4", "F4"), ("f5", "F5"), ("f6", "F6"), ("f7", "F7"), ("f8", "F8"),
    ("f9", "F9"), ("f10", "F10"), ("f11", "F11"), ("f12", "F12"),
    ("a", "A"), ("b", "B"), ("c", "C"), ("d", "D"), ("e", "E"), ("f", "F"), ("g", "G"), ("h", "H"), ("i", "I"),
    ("j", "J"), ("k", "K"), ("l", "L"), ("m", "M"), ("n", "N"), ("o", "O"), ("p", "P"), ("q", "Q"), ("r", "R"),
    ("s", "S"), ("t", "T"), ("u", "U"), ("v", "V"), ("w", "W"), ("x", "X"), ("y", "Y"), ("z", "Z"),
    ("0", "0"), ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6"), ("7", "7"), ("8", "8"), ("9", "9"),
    ("minus", "-"), ("equals", "="), ("comma", ","), ("period", "."), ("slash", "/"), ("semicolon", ";"), ("quote", "'"),
    ("lbracket", "["), ("rbracket", "]"), ("backslash", "\\"), ("grave", "`"), ("capslock", n!("Caps Lock")), ("numlock", n!("Num Lock")),
    ("scrolllock", n!("Scroll Lock")), ("pause", n!("Pause")),
    ("kp0", n!("Keypad 0")), ("kp1", n!("Keypad 1")), ("kp2", n!("Keypad 2")), ("kp3", n!("Keypad 3")), ("kp4", n!("Keypad 4")),
    ("kp5", n!("Keypad 5")), ("kp6", n!("Keypad 6")), ("kp7", n!("Keypad 7")), ("kp8", n!("Keypad 8")), ("kp9", n!("Keypad 9")),
    ("kpplus", n!("Keypad +")), ("kpminus", n!("Keypad -")), ("kpstar", n!("Keypad *")), ("kpslash", n!("Keypad /")),
    ("kpperiod", n!("Keypad .")),
    ("lmouse", n!("Left mouse button")), ("rmouse", n!("Right mouse button")), ("mmouse", n!("Middle mouse button")),
];

/// What a stick or the D-pad can do. The mouse only in Windows 3.x games, and not the D-pad.
pub const PAD_STICKS: &[(&str, &str)] = &[("arrows", n!("Arrow keys")), ("wasd", "W A S D"), ("mouse", n!("Mouse")), ("none", n!("Nothing"))];

/// wine-pogue's own layout for an input: what WINE_PAD_MAP starts from.
pub fn pad_default(input: &str, dos: bool) -> &'static str {
    match input {
        "a" => "enter",
        "b" => "alt",
        "x" => "space",
        "y" => "ctrl",
        "start" => "esc",
        "back" => "tab",
        "lb" => "shift",
        "rb" => "f1",
        "ls" => "y",
        "rs" => "n",
        "lt" => if dos { "pgup" } else { "rmouse" },
        "rt" => if dos { "pgdn" } else { "lmouse" },
        "dpad" | "lstick" => "arrows",
        "rstick" => if dos { "none" } else { "mouse" },
        _ => "none",
    }
}

/// Environment variables the list may never set: they make Linux, the shell, or a library load code or programs
/// from a path (LD_PRELOAD loads any library into the game; PATH decides which programs run; gamemoderun starts
/// what GAMEMODERUNEXEC says, umu-run what is in UMU_FOLDERS_PATH, SDL loads SDL_DYNAMIC_API), choose the program
/// that is started (UWP_EXE), or move the user's own folders. Players can still set any of them in a game's options; only the list's are dropped. Everything a game
/// genuinely needs (WINEDLLOVERRIDES, DXVK_*, VKD3D_*, MESA_*, __GL_*, SDL_*, PROTON_* ...) is left alone.
pub const UNSAFE_ENV: &[&str] = &[
    "PATH", "HOME", "SHELL", "ENV", "BASH_ENV", "BASHOPTS", "SHELLOPTS", "PROMPT_COMMAND", "IFS", "PS4", "CDPATH",
    "GCONV_PATH", "PERLLIB", "RUBYOPT", "RUBYLIB", "NODE_OPTIONS", "GTK_PATH", "GTK_MODULES", "GIO_EXTRA_MODULES",
    "QT_PLUGIN_PATH", "LIBGL_DRIVERS_PATH", "VK_LAYER_PATH", "VK_ADD_LAYER_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES",
    "VK_ADD_DRIVER_FILES", "WINELOADER", "WINESERVER", "WINEDLLPATH", "WINEPREFIX", "WINE", "UWP_WRAPPER", "UWP_DATA_DIR",
    "UWP_EXE", "GAMEMODERUNEXEC", "SDL_DYNAMIC_API", "UMU_FOLDERS_PATH",
    "PROTONPATH", "STEAM_COMPAT_DATA_PATH", "STEAM_COMPAT_CLIENT_INSTALL_PATH", "STEAM_COMPAT_TOOL_PATHS",
];
/// And any beginning with these.
pub const UNSAFE_ENV_PREFIX: &[&str] = &["LD_", "PYTHON", "PERL5", "XDG_", "GST_PLUGIN", "__EGL_VENDOR_LIBRARY", "DYLD_"];

/// Whether the list may set a variable of this name.
pub fn env_name_safe(name: &str) -> bool {
    let n = name.trim().trim_start_matches("export ").trim().to_ascii_uppercase();
    !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !UNSAFE_ENV.contains(&n.as_str()) && !UNSAFE_ENV_PREFIX.iter().any(|p| n.starts_with(p))
}

/// The shape each picture is made (width:height): the icon square (the library's cards), the cover 2:3 (Steam's
/// library grid, for games added to Steam), the banner (wide) the sidebar's picture place, Steam's header shape (460 by
/// 215; also blurred behind the library, and Steam's header). None: as it is.
pub fn art_aspect(what: &str) -> Option<(u32, u32)> {
    match what {
        "icon" => Some((1, 1)),
        "cover" => Some((2, 3)),
        "wide" => Some((460, 215)),
        _ => None,
    }
}

/// Where a picture can sit in its shape.
pub const ALIGNS: &[(&str, &str)] = &[
    ("", "Centre"), ("top", "Top"), ("bottom", "Bottom"), ("left", "Left"), ("right", "Right"),
    ("top left", "Top left"), ("top right", "Top right"), ("bottom left", "Bottom left"), ("bottom right", "Bottom right"),
];

#[cfg(test)]
mod env_tests {
    use super::env_name_safe;

    #[test]
    fn what_runs_or_loads_code_is_not_the_lists_to_set() {
        for name in ["GAMEMODERUNEXEC", "export SDL_DYNAMIC_API", "uwp_exe", "UMU_FOLDERS_PATH", "LD_PRELOAD"] {
            assert!(!env_name_safe(name), "{name}");
        }
        assert!(env_name_safe("SDL_GAMECONTROLLERCONFIG") && env_name_safe("VK_INSTANCE_LAYERS") && env_name_safe("WINEDLLOVERRIDES"));
    }
}
