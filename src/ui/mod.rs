//! The library window.
mod activity;
#[cfg(feature = "dev")]
mod dev;
mod android;
mod account;
mod arcade;
mod ready;
mod removal;
pub mod bringin;
mod consoles;
mod cover;
mod controllers;
mod runners;
mod folders;
mod history;
mod bundle;
pub(crate) mod fonts;
mod backdrop;
mod dialogs;
mod library;
mod markdown;
pub(crate) mod mirror;
mod pictures;
pub(crate) mod theme;
mod sidebar;
mod tint;
mod game_menu;
mod nearby;
mod family;
mod nav;
mod tutorial;
mod visitor;
mod welcome;
mod windows;
mod shade;
mod tile;
mod location;
mod network;
mod notes;
mod scroll;
mod details;

use crate::apps::{self, App, AppOptions};
use crate::consoles::Console;
use crate::settings::GameFilter;

pub use fonts::plain as plain_fonts;
pub use fonts::{cjk_download, CJK_SHA256};

type Asked = Arc<Mutex<Vec<(PathBuf, Option<Console>)>>>;
use crate::github::Release;
use crate::install::{self, SameName};
use crate::jobs::{JobState, Jobs, UiEvent};
use notes::About;
pub(crate) use account::time_left;
use crate::runtime::{self, Runtime};
use crate::settings::{Settings, State};
use crate::sizes::Sizes;
use crate::{deps, ipc, iso, paths, play, playable, selfinstall, steam, util};
use dialogs::Dialog;
use fonts::Weight;
pub(crate) use theme::{check, Check, Dim, Listed, Roomy};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// What the file picker offers as disc images (lower and upper case: the picker matches case on Linux).
const DISC_EXTENSIONS: &[&str] = &["iso", "ISO", "cue", "CUE", "bin", "BIN", "img", "IMG", "mdf", "MDF", "mds", "MDS", "ccd", "CCD",
                                   "nrg", "NRG", "udf", "UDF"];

pub fn icon_data() -> egui::IconData {
    egui::IconData { rgba: crate::icon::rgba(), width: crate::icon::SIZE, height: crate::icon::SIZE }
}

/// The window was closed, and Pogue goes on without it (background.rs).
pub static STAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The library window: `files` offered for install, `select` (an app id) selected, `fresh` when Pogue was just installed.
pub fn run(files: Vec<PathBuf>, select: Option<String>, fresh: bool) -> eframe::Result<()> {
    // markers left by games whose --run process is gone (a crash, a reboot) would show them as running
    play::clear_stale_markers();
    std::thread::spawn(|| {
        crate::android::stop_leftover();
        crate::android::icons_at_start();
    });
    let settings = Settings::load();
    let size = settings.window_size.filter(|s| s[0] >= 760.0 && s[1] >= 480.0 && s[0] <= 10000.0 && s[1] <= 10000.0).unwrap_or([1200.0, 780.0]);
    let mut viewport = egui::ViewportBuilder::default();
    // where it was, as long as that is still on a screen (a monitor since unplugged would hide it)
    if let Some(pos) = settings.window_pos.filter(|p| on_screen(*p, size, settings.window_ppp.unwrap_or(1.0))) {
        viewport = viewport.with_position(pos);
    }
    let opts = eframe::NativeOptions {
        viewport: viewport
            .with_title(paths::NAME)
            .with_app_id(selfinstall::APP_ID)
            .with_inner_size(size)
            .with_min_inner_size([760.0, 480.0])
            // its own title bar: the top bar moves the window, and its edges resize it (window_edges)
            .with_decorations(false)
            .with_resizable(true)
            .with_maximized(settings.maximized)
            .with_fullscreen(settings.fullscreen)
            .with_drag_and_drop(true)
            .with_icon(Arc::new(icon_data())),
        ..Default::default()
    };
    eframe::run_native(paths::NAME, opts, Box::new(move |cc| Ok(Box::new(Gui::new(cc, files, select, fresh)))))
}

/// Whether a window at `pos` (points) of `size` would show enough of itself on one of the X screen's monitors to be
/// grabbed: its top bar's middle part. Without xrandr to ask, it is trusted.
fn on_screen(pos: [f32; 2], size: [f32; 2], ppp: f32) -> bool {
    if !pos.iter().all(|v| v.is_finite() && v.abs() < 100_000.0) {
        return false;
    }
    let Ok(o) = std::process::Command::new("xrandr").arg("--listmonitors")
        .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output() else { return true };
    let monitors = monitor_rects(&String::from_utf8_lossy(&o.stdout));
    if !o.status.success() || monitors.is_empty() {
        return true;
    }
    let ppp = if ppp.is_finite() && ppp > 0.1 { ppp } else { 1.0 };
    // the top bar, less its ends: at least 120 pixels of it, 8 pixels down
    let (x0, x1) = ((pos[0] + size[0] * 0.25) * ppp, (pos[0] + size[0] * 0.75) * ppp);
    let y = pos[1] * ppp + 8.0;
    monitors.iter().any(|&[mx, my, mw, mh]| {
        let overlap = x1.min(mx + mw) - x0.max(mx);
        overlap >= 120.0_f32.min(x1 - x0) && y >= my && y < my + mh
    })
}

/// The monitors' rectangles (pixels: x, y, width, height) in `xrandr --listmonitors`'s output, lines such as
/// ` 0: +*eDP-1 1920/344x1080/194+0+0  eDP-1`.
fn monitor_rects(text: &str) -> Vec<[f32; 4]> {
    text.lines().filter_map(|l| {
        let geo = l.split_whitespace().nth(2)?;
        let (w, rest) = geo.split_once('/')?;
        let (_, rest) = rest.split_once('x')?;
        let (h, rest) = rest.split_once('/')?;
        let i = rest.find(['+', '-'])?;
        let off = &rest[i..];
        let j = off[1..].find(['+', '-'])? + 1;
        Some([off[..j].parse().ok()?, off[j..].parse().ok()?, w.parse().ok()?, h.parse().ok()?])
    }).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Error,
    /// Green: something finished (a game installed).
    Success,
}

#[derive(Clone)]
pub enum BannerAction {
    OpenLog(PathBuf),
    OpenCrash(PathBuf),
    /// Send the crash report on the app's run with this log (crash_report.rs): once, quietly.
    SubmitReport(Box<App>, PathBuf),
    /// Bring all that games run on up to date.
    UpdateAll,
    RetryChecks,
    OpenFolder(PathBuf),
    /// A job's output, in a window of its own.
    ShowOutput(usize),
    /// Ask a job to stop.
    CancelJob(usize),
    /// Open "Playing nearby".
    Nearby,
    /// Open "Shared libraries".
    Family,
    /// "Not now" to the invite to this lobby.
    Decline(String),
}

#[derive(Clone)]
pub struct Banner {
    about: About,
    pub level: Level,
    pub text: String,
    pub actions: Vec<(String, BannerAction)>,
    /// Seconds shown while the window had the focus: info and warnings close by themselves after BANNER_SECONDS.
    shown: f32,
    /// When it started sliding away (egui time), once closed.
    closing: Option<f64>,
    /// Its height (with the space after it) as last drawn, for the slide.
    height: f32,
    /// The job it tells of, and what it says once that job has finished well (empty: what the job says): it stays
    /// while the job runs, showing its step and progress, then turns green with that text (or goes, when the job
    /// failed: its error has a banner of its own).
    job: Option<(usize, String)>,
    /// The job whose output its Output button shows.
    output: Option<usize>,
    /// It waits for the player: it is there until one of its buttons is pressed.
    stays: bool,
}

const BANNER_SECONDS: f32 = 10.0;
const BANNER_SLIDE: f64 = 0.25;

impl Banner {
    fn new(about: About, level: Level, text: String, actions: Vec<(String, BannerAction)>) -> Self {
        Banner { about, level, text, actions, shown: 0.0, closing: None, height: 0.0, job: None, output: None, stays: false }
    }
}

/// What a file picker was opened for.
#[derive(Clone, Debug)]
pub enum Pick {
    Package,
    Folder,
    Iso,
    /// A folder whose games are in the library by themselves.
    LibraryFolder,
    /// Where new games go.
    GamesFolder,
    /// An Android game (or several).
    Android,
    /// A console's game: a disc image, or its folder.
    ConsoleFile,
    ConsoleFolder,
    AddVersionFile,
    AddVersionFolder,
    FrameworkFile(String),
    FrameworkFolder(String),
    /// A picture for the Xbox Live gamer picture.
    Gamerpic,
    /// A Minecraft skin.
    McSkin,
    InstalledFolder(iso::Installed),
    /// Where to export an app (version), by its id, with the choices made in the export dialog.
    ExportFolder { id: String, saves: bool, net: Option<crate::netlimit::Net>, appimage: bool },
    /// Where to save an app (version) packed as an .appx, and whether its frameworks go in it.
    ExportAppx { id: String, frameworks: bool, file_name: String },
    /// A Windows installer (.exe, .msi) to run, a Windows game's program, a folder a Windows game is installed in.
    WinInstaller,
    WinProgram,
    WinFolder,
    /// The game's program, among what a Windows installer installed.
    WinProgramIn(crate::wingames::Installed),
    /// Another program for a Windows game set up here, by its id.
    WinChangeExe(String),
    /// A CD image (or several, one per disc) for a DOS or Windows 3.x game, by its id.
    WinCdImage(String),
    /// A picture for a Windows game's icon, by its id.
    WinIcon(String),
    /// The MS-DOS boot floppy a Windows/386 starts its 386 mode on, by its id (dosboot.rs).
    OsDosDisk(String),
    /// Where to save a .pogue bundle of these games (by id).
    SaveBundle { ids: Vec<String>, file_name: String },
    /// Where the games offered in this transfer (by its id) go.
    NetDest(String),
    /// A whole Windows: its setup media or an installed one, a folder or an image (guestos.rs, guestsetup.rs).
    OsFolder,
    OsFile,
}

/// What a check for updates asked from Settings is still waiting for, and what it found so far.
#[derive(Default)]
pub struct AskedCheck {
    runtime: bool,
    gui: bool,
    pogue: Option<Release>,
    wine: Option<Release>,
    failed: Vec<String>,
}

/// What the last check asked from Settings found, shown under its button.
#[derive(Clone)]
pub struct CheckResult {
    pub text: String,
    pub error: bool,
    /// Newer releases not installed by themselves (automatic updates off): Settings offers them.
    pub pogue: Option<Release>,
    pub wine: Option<Release>,
}

/// Set for the new Pogue when the player had asked for every update: it goes on with the others.
const UPDATE_ALL: &str = "POGUE_UPDATE_ALL";

#[derive(Default)]
struct Checks {
    runtime: Option<Result<Release, String>>,
    gui: Option<Result<Option<Release>, String>>,
    /// Something newer for Android games is out (looked for once they are used).
    android: bool,
    /// And for these consoles' games.
    consoles: Vec<Console>,
    /// And of the other runners for Windows games.
    runners: Vec<crate::runners::Family>,
    /// A new Pogue is looked for, and `gui` says what was found.
    looks_for_pogue: bool,
    /// They were begun, and all of them are in.
    began: bool,
    over: bool,
}

pub struct Gui {
    settings: Settings,
    window_size: Option<[f32; 2]>,
    /// Its top-left corner (points) and scale, while neither maximised nor fullscreen.
    window_pos: Option<([f32; 2], f32)>,
    /// Whether the window is fullscreen now.
    fullscreen: bool,
    /// Whether the window is maximised now.
    maximized: bool,
    /// When the window opened: its maximised and fullscreen states are asked for again just after (a window manager
    /// can ignore them at creation), and only recorded once they've settled.
    opened: Instant,
    window_state_asked: bool,
    state: State,
    rt: Runtime,
    /// Every game in the library: the UWP apps and the games from elsewhere (others.rs), merged by rebuild_apps.
    apps: Vec<App>,
    uwp_apps: Vec<App>,
    other_apps: Vec<App>,
    others_scans: Scans,
    last_others_scan: Instant,
    others_tx: Sender<Vec<App>>,
    others_rx: Receiver<Vec<App>>,
    /// knownapps.json was fetched and matched against the Windows games: whether any changed.
    /// Games the known games' list changed (ids; empty: the list itself changed).
    known_tx: std::sync::mpsc::Sender<Vec<String>>,
    known_rx: Receiver<Vec<String>>,
    /// Pogue's list of known games as last fetched: the sidebar shows their notes.
    pub known: Arc<crate::knownapps::Db>,
    apps_loading: bool,
    /// The Store apps have been read, and not only from what was kept.
    uwp_read: bool,
    /// A job changed the apps (an install, a version switch): their images are read again even when the list is the same.
    apps_changed: bool,
    /// A game to select once the library has it (a pogue://show link).
    pending_select: Option<String>,
    apps_error: Option<String>,
    apps_tx: Sender<Result<Vec<App>, String>>,
    apps_rx: Receiver<Result<Vec<App>, String>>,
    select_after_load: Option<String>,
    selected: Option<String>,
    /// Games picked with Ctrl+click (their ids), for a .pogue bundle of them.
    picked: Vec<String>,
    /// The network side (net.rs): other Pogues found, transfers offered; started once.
    net: Option<crate::net::Service>,
    net_tried: bool,
    /// Other computers here were asked for what a first start needs, as the internet couldn't be.
    asked_others: bool,
    net_offers: Vec<network::OfferView>,
    net_codes: Vec<network::CodeAsk>,
    /// Settings' network name or switch changed: the network side starts again once the typing stops.
    net_dirty: Option<Instant>,
    /// What games run on that is here, as Settings lists it, and when that was looked up.
    net_runners: Option<(Instant, Vec<crate::netlimit::On>)>,
    migration_tried: HashSet<String>,
    handled: std::collections::BTreeMap<String, crate::assoc::Handled>,
    known_types: Option<std::sync::Arc<crate::assoc::Known>>,
    assoc_sig: String,
    pending_conflicts: Vec<crate::assoc::Conflict>,
    search: String,
    jobs: Jobs,
    sizes: Sizes,
    records: play::Records,
    /// Counts the changes to `apps`, for what is worked out from them.
    apps_rev: u64,
    order: std::cell::RefCell<Option<Order>>,
    pictures: pictures::Pictures,
    /// The game whose menu was open in the last frame: it is drawn also when scrolled off the screen.
    menu_open: Option<String>,
    running: HashSet<String>,
    /// Those that began to run and weren't looked at yet for a controller they wait for.
    untold: HashSet<String>,
    /// Games running or still shutting their prefix down: one that leaves it has its session recorded.
    alive: HashSet<String>,
    starting: HashMap<String, Instant>,
    /// The disc a game was last started from, when it wasn't the first (`start_disc`): it may have to be started again.
    from_disc: HashMap<String, u32>,
    /// The running games of which it was said that some of their extra content is missing.
    without: HashSet<String>,
    last_poll: Instant,
    dialog: Option<Dialog>,
    /// Questions waiting for the one open to close (several things dropped at once): asked one after another.
    asks: std::collections::VecDeque<Dialog>,
    ready: ready::Ready,
    android: android::AndroidUi,
    consoles: [consoles::ConsoleUi; Console::ALL.len()],
    pads: controllers::Pads,
    /// What was opened, and which console knows it (consoles.rs).
    asked: Asked,
    /// Arcade mode while it is on, and what its screens hold (arcade.rs).
    arcade: Option<crate::arcade::Mode>,
    arcade_ui: arcade::ArcadeUi,
    banners: Vec<Banner>,
    /// The job whose output is shown in a window.
    output_job: Option<usize>,
    /// Its window's two buttons, while it's open, and how many lines the keys scroll it by.
    output_keys: Option<[egui::Id; 2]>,
    output_scroll: f32,
    /// Whether the keys have left its newest line.
    output_stays: bool,
    /// Jobs that have had a notice (one closed by hand doesn't come back).
    noticed_jobs: HashSet<usize>,
    missing_deps: Vec<deps::Missing>,
    checks: Arc<Mutex<Checks>>,
    checks_handled: (bool, bool),
    /// A wine-pogue checkout is to be looked at for a newer build.
    dev_due: bool,
    #[cfg(feature = "dev")]
    dev_page: dev::Page,
    /// Settings' Check for updates button started the checks: what they found is reported, "up to date" too.
    asked_check: Option<AskedCheck>,
    pub(super) check_result: Option<CheckResult>,
    nearby: nearby::Nearby,
    family: family::Family,
    /// Playing together (net/lobby.rs, nearby.rs).
    hub: Arc<crate::net::lobby::Hub>,
    picks_tx: Sender<(Pick, PathBuf)>,
    /// The Minecraft skin's preview, and the arms it was drawn with (dialogs.rs).
    skin_texture: Option<(crate::skin::Model, Option<egui::TextureHandle>)>,
    picks_rx: Receiver<(Pick, PathBuf)>,
    ipc_rx: Receiver<ipc::Message>,
    options: Option<(PathBuf, AppOptions, AppOptions)>,
    /// The Windows game whose options the sidebar edits: its id and settings.
    win_edit: Option<(String, crate::wingames::WinGame)>,
    runners: runners::RunnersUi,
    in_steam: HashMap<String, bool>,
    /// Games that couldn't be played and are to be: their disks are asked again, and then they start (also for several).
    asking: HashSet<String>,
    asked_tx: Sender<(App, bool, Option<playable::Why>)>,
    asked_rx: Receiver<(App, bool, Option<playable::Why>)>,
    /// Each package's add-ons from the Store's catalogue (dlc.rs), fetched in the background.
    pub(super) dlc: crate::dlc::Store,
    /// What each UWP app's manifest says it may do, for its sidebar's Permissions: by its folder.
    pub(super) permissions: HashMap<PathBuf, Vec<crate::manifest::Permission>>,
    runtime_job: Option<(usize, String)>,
    /// A wine-pogue update downloading while Pogue stays usable; put in place once no game or other job is running.
    bg_runtime_job: Option<usize>,
    self_update_job: Option<usize>,
    restart_pending: bool,
    iso_job_started: bool,
    frames: u64,
    rt_version: Option<String>,
    /// The package names the library has several versions of.
    names_twice: HashSet<String>,
    logo: egui::TextureHandle,
    /// The gradient buttons are shaded with (shade.rs).
    /// Each app's colour, from its logo, and the one the window is shaded with now (eased toward the selected app's).
    tints: tint::Tints,
    /// The selected game's blurred artwork behind the sidebar.
    art: backdrop::Art,
    /// The game menu window was just opened: its first entry takes the keyboard focus.
    menu_focus_first: bool,
    /// Controllers: what they send, the direction held (and when it repeats next), the menu and view buttons pressed.
    pad_rx: Receiver<crate::gamepad::PadEvent>,
    pad_held: Option<(crate::gamepad::Dir, Instant)>,
    /// The controller's last press or direction change: Steam's desktop layout (the Steam Deck's desktop mode) types
    /// keys for the same input then, which are dropped.
    pad_last: Option<Instant>,
    pad_menu: bool,
    pad_view: bool,
    /// Steps of zoom the controller's shoulder buttons asked for since the last frame.
    pad_zoom: i32,
    /// Sections to move by in the settings window: a controller's shoulder buttons, Ctrl+Tab.
    pub(super) settings_step: i32,
    /// The grid's columns as last drawn, for moving up and down.
    grid_cols: usize,
    /// The top bar as last drawn: Down from a control in it goes back to the games.
    top_rect: egui::Rect,
    /// Where the button that closes Pogue is.
    close_rect: egui::Rect,
    /// What can be pressed first in a library that shows no games, how high its page is, and how high the notices over its foot are.
    empty_first: Option<egui::Id>,
    to_empty: Option<egui::Id>,
    empty_high: f32,
    notices_high: f32,
    /// The app the sidebar shows, and when it started showing it: its content fades in.
    sidebar_for: Option<String>,
    sidebar_since: f64,
    top_items: Vec<egui::Id>,
    /// The Install menu's and the sort box's buttons: opened while focused, the focus goes into them.
    install_id: Option<egui::Id>,
    sort_id: Option<egui::Id>,
    filter_id: Option<egui::Id>,
    /// The top bar's room, measured as it was last laid out: the width of what always shows, and of the controls hidden
    /// in turn as the window narrows (List/Grid, the sort, the zoom, reading the library again). The window can't be narrower than the first, less
    /// the 40 points the search can give up.
    bar_base: f32,
    bar_widths: [f32; 4],
    /// The minimum window width last asked for.
    bar_min_sent: f32,
    /// Where the library is scrolled to.
    scroll: scroll::Scroll,
    /// Whether the window had the focus at the last frame (release_lost_buttons).
    had_focus: bool,
    /// The game the last click in the library was on: a double-click plays a game only when both clicks were on it.
    first_click: Option<String>,
    /// The window was minimised for a game started from it.
    minimized_for_game: bool,
    /// A game started here is running: the window comes to the front when the last game closes.
    played_from_here: bool,
    /// The focused widget in the last frame.
    last_focus: Option<egui::Id>,
    shade: [f32; 3],
    /// The apps' live tiles (tiles.rs), how each card's is moving (tile.rs), and in how many seconds one next moves.
    tiles: crate::tiles::Tiles,
    tile_anim: HashMap<String, tile::Anim>,
    tile_wake: f64,
    /// The Location settings' lookups (location.rs).
    location: location::LocationUi,
    folders: folders::Folders,
    bringing: bringin::Bringing,
    /// Chosen in the list of what the folders have to install: opened once that is closed.
    folder_install: Option<PathBuf>,
    /// What was seen in the folders that are being opened.
    looked: Vec<(PathBuf, crate::consoles::detect::Seen)>,
    ctx: egui::Context,
}

/// The library's order, and what it was worked out from.
struct Order {
    apps: u64,
    records: u64,
    playable: u64,
    search: String,
    renamed: std::collections::BTreeMap<String, String>,
    hidden: Vec<String>,
    show_hidden: bool,
    filter: crate::settings::GameFilter,
    filter_only: Option<String>,
    sort: crate::settings::SortBy,
    shown: Arc<[usize]>,
    /// One more each time it is worked out again.
    rev: u64,
}

/// Those that can't be played come after all others, whatever the order, but for what is only away for a while.
fn unplayable_last(all: &mut [(usize, &App)], why: &dyn Fn(&App) -> Option<playable::Why>) {
    all.sort_by_cached_key(|(_, a)| why(a).is_some_and(|w| !w.keeps_its_place()));
}

/// The newest version of each game, by its name (the last of equal ones).
fn newest_of(apps: &[App]) -> HashMap<&str, (Vec<u64>, &App)> {
    let mut newest: HashMap<&str, (Vec<u64>, &App)> = HashMap::new();
    for o in apps {
        let k = crate::assoc::version_key(o.version.as_deref().unwrap_or(""));
        if newest.get(o.name.as_str()).is_none_or(|n| k >= n.0) {
            newest.insert(&o.name, (k, o));
        }
    }
    newest
}

impl Gui {
    fn new(cc: &eframe::CreationContext, files: Vec<PathBuf>, select: Option<String>, fresh: bool) -> Self {
        let ctx = cc.egui_ctx.clone();
        let pictures = pictures::Pictures::default();
        ctx.add_texture_loader(Arc::new(pictures.clone()));
        theme::setup(&ctx, Settings::load().theme);
        // Ctrl with - and + size the grid's cards (nav.rs), not the whole window
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        fonts::language_changed(&ctx);
        let wake = {
            let c = ctx.clone();
            Arc::new(move || c.request_repaint()) as Arc<dyn Fn() + Send + Sync>
        };
        let settings = Settings::load();
        crate::net::source::together::tidy_now_and_then();
        let mut state = State::load();
        // mounts left behind by a copy of Pogue that died while installing from a disc
        for m in std::mem::take(&mut state.mounts) {
            iso::unmount_record(&m);
        }
        state.save();
        let rt = Runtime::current(&settings);
        let (apps_tx, apps_rx) = channel();
        let (others_tx, others_rx) = channel();
        let (known_tx, known_rx) = channel();
        let (picks_tx, picks_rx) = channel();
        let (asked_tx, asked_rx) = channel();
        let (ipc_tx, ipc_rx) = channel();
        {
            let c = ctx.clone();
            ipc::listen(ipc_tx, move || c.request_repaint());
        }
        let w2 = wake.clone();
        let (pad_tx, pad_rx) = channel();
        {
            let w = wake.clone();
            crate::gamepad::watch(pad_tx, move || w());
        }
        let mut gui = Gui {
            settings,
            window_size: None,
            window_pos: None,
            fullscreen: false,
            maximized: false,
            opened: Instant::now(),
            window_state_asked: false,
            state,
            rt,
            apps: Vec::new(),
            uwp_apps: Vec::new(),
            other_apps: Vec::new(),
            others_scans: Default::default(),
            last_others_scan: Instant::now(),
            others_tx,
            others_rx,
            known_tx,
            known_rx,
            known: crate::knownapps::load(),
            apps_loading: false,
            uwp_read: false,
            apps_changed: false,
            pending_select: select,
            apps_error: None,
            apps_tx,
            apps_rx,
            select_after_load: None,
            selected: None,
            picked: Vec::new(),
            net: None,
            net_tried: false,
            asked_others: false,
            net_offers: Vec::new(),
            net_codes: Vec::new(),
            net_dirty: None,
            net_runners: None,
            migration_tried: HashSet::new(),
            handled: Default::default(),
            known_types: None,
            assoc_sig: String::new(),
            pending_conflicts: Vec::new(),
            search: String::new(),
            jobs: Jobs::new(wake.clone()),
            sizes: Sizes::new(move || w2()),
            records: Default::default(),
            apps_rev: 0,
            order: Default::default(),
            pictures,
            menu_open: None,
            running: HashSet::new(),
            untold: HashSet::new(),
            alive: HashSet::new(),
            starting: HashMap::new(),
            from_disc: HashMap::new(),
            without: HashSet::new(),
            last_poll: Instant::now() - Duration::from_secs(10),
            dialog: None,
            asks: Default::default(),
            ready: Default::default(),
            android: Default::default(),
            consoles: Default::default(),
            pads: Default::default(),
            asked: Default::default(),
            arcade: None,
            arcade_ui: Default::default(),
            banners: Vec::new(),
            output_job: None,
            output_keys: None,
            output_scroll: 0.0,
            output_stays: false,
            noticed_jobs: HashSet::new(),
            missing_deps: deps::check(),
            checks: Arc::default(),
            checks_handled: (false, false),
            dev_due: false,
            #[cfg(feature = "dev")]
            dev_page: Default::default(),
            asked_check: None,
            check_result: None,
            nearby: Default::default(),
            family: Default::default(),
            hub: crate::net::lobby::Hub::new(),
            picks_tx,
            skin_texture: None,
            picks_rx,
            ipc_rx,
            options: None,
            win_edit: None,
            runners: Default::default(),
            in_steam: HashMap::new(),
            asking: HashSet::new(),
            asked_tx,
            asked_rx,
            dlc: Default::default(),
            permissions: HashMap::new(),
            runtime_job: None,
            bg_runtime_job: None,
            self_update_job: None,
            restart_pending: false,
            iso_job_started: false,
            frames: 0,
            rt_version: None,
            names_twice: HashSet::new(),
            logo: ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([crate::icon::SIZE as usize; 2], &crate::icon::rgba()), Default::default()),
            tints: tint::Tints::default(),
            art: backdrop::Art::default(),
            menu_focus_first: false,
            pad_rx,
            pad_held: None,
            pad_last: None,
            pad_menu: false,
            pad_view: false,
            pad_zoom: 0,
            settings_step: 0,
            grid_cols: 1,
            top_rect: egui::Rect::NOTHING,
            close_rect: egui::Rect::NOTHING,
            empty_first: None,
            to_empty: None,
            empty_high: 0.0,
            notices_high: 0.0,
            sidebar_for: None,
            sidebar_since: 0.0,
            top_items: Vec::new(),
            install_id: None,
            sort_id: None,
            filter_id: None,
            bar_base: 0.0,
            bar_widths: [100.0, 130.0, 160.0, 44.0],
            bar_min_sent: 0.0,
            scroll: {
                let mut s = scroll::Scroll::default();
                s.reveal(scroll::Reveal::Start);
                s
            },
            had_focus: true,
            first_click: None,
            minimized_for_game: false,
            played_from_here: false,
            last_focus: None,
            shade: [128.0; 3],
            tiles: crate::tiles::Tiles::new(wake.clone()),
            tile_anim: HashMap::new(),
            tile_wake: f64::MAX,
            location: Default::default(),
            folders: Default::default(),
            bringing: Default::default(),
            folder_install: None,
            looked: Vec::new(),
            ctx,
        };
        playable::start(gui.wake());
        gui.arcade_at_start();
        gui.location_at_start();
        gui.games_folder_at_start();
        gui.folders_follow();
        // the installed copy keeps its menu entry current (a self-update may change it)
        if selfinstall::running_installed_copy() {
            let _ = selfinstall::write_menu_entry(&paths::installed_exe());
            // and games' launchers and Steam shortcuts that start another copy of Pogue start this one
            std::thread::spawn(selfinstall::repoint_launchers);
        }
        // the first start: Pogue just installed itself; what to show and how to run is chosen
        // (after the tutorial, the first time: the downloads below start meanwhile)
        // (POGUE_TEST_TUTORIAL=<page> shows it for a test's screenshot)
        let test_page = std::env::var("POGUE_TEST_TUTORIAL").ok().and_then(|v| v.parse::<usize>().ok());
        if (!gui.state.tutorial_done && std::env::var_os("POGUE_TEST_SCREENSHOT").is_none()) || test_page.is_some() {
            let mut form = tutorial::TutorialForm::new(fresh);
            form.page = test_page.unwrap_or(0);
            gui.dialog = Some(Dialog::Tutorial(Box::new(form)));
        } else if fresh {
            gui.dialog = Some(Dialog::Welcome(Box::new(welcome::WelcomeForm::new(&gui.settings, gui.wake()))));
        }
        // wine-pogue's entry for Windows programs names this binary: kept current
        if gui.settings.wine_default {
            selfinstall::set_wine_default(true);
        }
        gui.rt_version = gui.rt.wine_version();
        // the wine-uwp copy Pogue kept before the runners: gone once a runner is here (a new user's first runner
        // download removes it too)
        if paths::managed_runtime().exists() && !runtime::installed_kinds().is_empty() {
            gui.jobs.queue(t!("Removing the old wine-uwp copy").to_string(), runtime::remove_old_managed);
        }
        // the runners of older releases, once every game is on the one runner there is today
        if runtime::has_superseded(&gui.settings) {
            gui.jobs.spawn(t!("Removing the old wine-pogue").to_string(), runtime::remove_superseded);
        }
        gui.select_after_load = gui.settings.last_selected.clone();
        // the library as it was last time, at once; both halves are read again below and replace it when they differ
        let cached = apps::Cached::load();
        if gui.rt.installed() {
            gui.uwp_apps = cached.uwp;
        }
        gui.other_apps = cached.others;
        if !gui.uwp_apps.is_empty() || !gui.other_apps.is_empty() {
            gui.rebuild_apps();
        }
        // (not when the window comes back from the process that stayed: that went on looking)
        if std::env::var_os(UPDATE_ALL).is_some() {
            std::env::remove_var(UPDATE_ALL);
            gui.nearby.update_all = true;
            gui.start_checks(true);
        } else if !gui.updates_from_background() {
            gui.start_checks(false);
        }
        gui.quiet_news();
        crate::analytics::send_if_on();
        gui.get_ready();
        gui.reload_apps(None);
        // the known games' list, fetched quietly each time the library opens, and the games matched against it
        if std::env::var_os("POGUE_TEST_SCREENSHOT").is_none() {
            gui.match_known();
        }
        gui.open_paths(files);
        if std::env::var_os(crate::background::INVITES).is_some() {
            std::env::remove_var(crate::background::INVITES);
            gui.open_nearby(None);
        }
        // for testing: the first start's install offer (POGUE_TEST_SELFINSTALL=1)
        if std::env::var_os("POGUE_TEST_SELFINSTALL").is_some() {
            gui.dialog = Some(Dialog::Welcome(Box::new(welcome::WelcomeForm::new(&gui.settings, gui.wake()))));
        }
        // wine-pogue draws through X11: without an X display (Xwayland on a Wayland desktop) no game can open a window
        if !crate::diag::x11_display().0 {
            gui.banner(About::Topic("display"), Level::Warning, t!("There's no X11 display, so games can't open their windows: install Xwayland \
                (the xwayland or xorg-xwayland package), or turn it on in your desktop's settings, then restart Pogue."));
        }
        // for testing: open Settings at a section (POGUE_TEST_SETTINGS=0..8)
        if let Some(section) = std::env::var("POGUE_TEST_SETTINGS").ok().and_then(|v| v.parse::<usize>().ok()) {
            gui.dialog = Some(Dialog::Settings { section: section.min(dialogs::SECTIONS.len() - 1) });
        }
        gui
    }

    /// The games matched against the list of known games, in the background.
    fn match_known(&self) {
        let (w, tx, rt) = (self.wake(), self.known_tx.clone(), self.rt.clone());
        std::thread::spawn(move || {
            // each game as it changes, then the list itself (a changed list may change what the library shows)
            let w = std::sync::Mutex::new(w);
            let tx = std::sync::Mutex::new(tx);
            crate::knownapps::refresh(&rt, |ids| {
                let _ = tx.lock().unwrap().send(ids);
                (w.lock().unwrap())();
            });
        });
    }

    /// What an arcade's desk sent is in place: read again what the library knows of it.
    pub(super) fn updated_from_desk(&mut self) {
        self.rt = Runtime::current(&self.settings);
        self.rt_version = self.rt.wine_version();
        self.known = crate::knownapps::load();
        self.match_known();
        self.reload_apps(None);
        self.ready.look_again();
    }

    fn wake(&self) -> impl Fn() + Send + 'static {
        let c = self.ctx.clone();
        move || c.request_repaint()
    }

    pub fn banner(&mut self, about: About, level: Level, text: impl Into<String>) {
        self.banner_with(about, level, text, Vec::new());
    }

    fn banner_with(&mut self, about: About, level: Level, text: impl Into<String>, actions: Vec<(String, BannerAction)>) {
        notes::put(&mut self.banners, Banner::new(about, level, text.into(), actions));
    }

    /// What was said about this isn't true any more.
    fn withdraw(&mut self, about: &About) {
        notes::withdraw(&mut self.banners, about);
    }

    /// Whether what there is to update is in sight: on the card over the library's foot, or in Settings.
    fn updates_in_sight(&self) -> bool {
        self.updates_card() || matches!(self.dialog, Some(Dialog::Settings { section }) if dialogs::SECTIONS[section].1 == "Updates")
    }

    /// Updates of what games run on wait for the player: one notice for all of them, unless they are in sight.
    fn updates_wait(&mut self) {
        let names = self.updates_waiting();
        if names.is_empty() {
            return self.withdraw(&About::update(notes::GAMES_RUN_ON));
        }
        let text = t!("Updates are available for what games run on: {names}", names = names.join(", "));
        let mut new = Banner::new(About::update(notes::GAMES_RUN_ON), Level::Info, text, vec![(t!("Update").into(), BannerAction::UpdateAll)]);
        new.stays = true;
        let in_sight = self.updates_in_sight();
        notes::offer(&mut self.banners, in_sight, new);
    }

    /// A job's notice says this from now on, green, with buttons.
    fn job_says(&mut self, job: usize, text: String, actions: Vec<(String, BannerAction)>) {
        let about = About::Job(self.jobs.list.iter().find(|j| j.id == job).map(|j| j.title.clone()).unwrap_or_default());
        self.noticed_jobs.insert(job);
        self.banners.retain(|b| b.job.as_ref().is_none_or(|(id, _)| *id != job));
        let mut b = Banner::new(about, Level::Success, text, actions);
        b.output = Some(job);
        notes::put(&mut self.banners, b);
    }

    /// An install job's notice, turning green ("… is installed.") when it finishes.
    pub fn install_banner(&mut self, job: usize, title: &str, version: &str) {
        let (text, done) = if version.is_empty() {
            (t!("Installing {title}", title), t!("{title} is installed.", title))
        } else {
            (t!("Installing {title} {version}", title, version), t!("{title} {version} is installed.", title, version))
        };
        self.job_notice(job, text, done);
    }

    fn job_notice(&mut self, job: usize, text: String, done: String) {
        if !self.noticed_jobs.insert(job) {
            return;
        }
        let title = self.jobs.list.iter().find(|j| j.id == job).map(|j| j.title.clone()).unwrap_or_default();
        let mut b = Banner::new(About::Job(title), Level::Info, text, Vec::new());
        b.job = Some((job, done));
        b.output = Some(job);
        notes::put(&mut self.banners, b);
    }

    /// Every job (but the updates the Updating popup shows) gets a notice, showing its step and progress as it runs.
    fn job_notices(&mut self) {
        let mut hidden = self.overlay_jobs();
        hidden.extend(self.ready_jobs());
        // (what ended before it was seen here says how it ended all the same, unless that is told elsewhere)
        let ended: Vec<usize> = self.jobs.list.iter().filter(|j| matches!(j.state, JobState::Failed(_)) || matches!(j.state, JobState::Done(_)) && hidden.contains(&j.id)).map(|j| j.id).collect();
        self.noticed_jobs.extend(ended);
        let going: Vec<(usize, String)> = self.jobs.list.iter().filter(|j| matches!(j.state, JobState::Queued | JobState::Running) || !self.noticed_jobs.contains(&j.id))
            .map(|j| (j.id, j.title.clone())).collect();
        for (id, title) in notes::hold_back(&mut self.banners, &hidden, going) {
            if self.noticed_jobs.contains(&id) {
                continue;
            }
            // (a title kept in a constant, like setup.rs's JOB_TITLE, is English in the job list: translated here)
            self.job_notice(id, crate::i18n::tr(&title).to_string(), String::new());
        }
    }

    /// Banners whose jobs have finished: green when they went well, gone when they failed.
    fn finish_job_banners(&mut self) {
        let now = self.ctx.input(|i| i.time);
        // a package whose manifest names it only through its resources (ms-resource:) was announced by its package
        // name: once it is set up, by the name the library shows
        let titles: Vec<(String, String)> = self.apps.iter().map(|a| (a.name.clone(), self.title_of(a)))
            .filter(|(n, t)| n != t && !t.is_empty()).collect();
        for b in self.banners.iter_mut() {
            let Some((id, done)) = &b.job else { continue };
            match self.jobs.list.iter().find(|j| j.id == *id).map(|j| (&j.state, &j.title)) {
                Some((JobState::Done(said), title)) => {
                    b.level = Level::Success;
                    b.text = match (done.is_empty(), said.trim().is_empty()) {
                        (false, _) => done.clone(),
                        (true, false) => said.trim().to_string(),
                        (true, true) => t!("{title}: done", title = crate::i18n::tr(title)),
                    };
                    if let Some((n, t)) = titles.iter().find(|(n, _)| b.text.contains(n.as_str())) {
                        b.text = b.text.replace(n.as_str(), t);
                    }
                    b.shown = 0.0;
                    // (which archives can go isn't said again: the next ones that are unpacked don't take its place)
                    if *title == t!("Unpacking") {
                        b.about = About::Of("unpacked", id.to_string());
                    }
                    b.job = None;
                }
                Some((JobState::Failed(_), _)) | None => {
                    b.job = None;
                    b.closing.get_or_insert(now);
                }
                _ => {}
            }
        }
    }

    /// Once wine-pogue is here: Pogue's prefixes made and every runtime and framework downloaded, in the background
    /// (setup.rs), until that has gone through once for this wine-pogue version (a new one may download more).
    fn first_setup(&mut self) {
        if self.setup_done() && !self.state.encoder_later || !self.rt.installed() || self.runtime_job.is_some()
            || self.jobs.list.iter().any(|j| j.title == crate::setup::JOB_TITLE && matches!(j.state, JobState::Queued | JobState::Running)) {
            return;
        }
        let rt = self.rt.clone();
        let job = self.jobs.spawn(crate::setup::JOB_TITLE, move |ctx| crate::setup::fetch_frameworks(ctx, &rt));
        self.ready_setup(job);
    }

    /// Settings' Check for updates: the checks run now, and say what they found even when nothing is new.
    pub fn check_for_updates(&mut self) {
        if self.asked_check.is_some() {
            return;
        }
        self.start_checks(true);
        self.check_result = None;
        self.asked_check = Some(AskedCheck {
            runtime: runtime::custom_dir(&self.settings).is_none(),
            gui: selfinstall::can_self_update(),
            ..Default::default()
        });
        self.report_asked_check();
    }

    pub fn checking_for_updates(&self) -> bool {
        self.asked_check.is_some()
    }

    /// Once both checks of an asked check are in: say so when nothing was new, or what went wrong.
    fn report_asked_check(&mut self) {
        let Some(a) = &self.asked_check else { return };
        if a.runtime || a.gui {
            return; // still waiting
        }
        let a = self.asked_check.take().unwrap();
        let mut parts = Vec::new();
        match &a.pogue {
            Some(r) if self.settings.auto_update_self => parts.push(t!("Pogue {version} is being installed", version = r.tag_name)),
            Some(r) => parts.push(t!("Pogue {version} is available", version = r.tag_name)),
            None if selfinstall::can_self_update() && !a.failed.iter().any(|f| f.starts_with("Pogue")) =>
                parts.push(t!("Pogue {version} is the newest", version = selfinstall::version())),
            None if !selfinstall::can_self_update() => parts.push(t!("this Pogue can't update itself (a build of your own, or a folder it can't write to)").into()),
            None => {}
        }
        match &a.wine {
            Some(r) if self.settings.auto_update_runtime => parts.push(t!("wine-{version} is being installed", version = r.tag_name)),
            Some(r) => parts.push(t!("wine-{version} is available", version = r.tag_name)),
            None if runtime::custom_dir(&self.settings).is_some() => parts.push(t!("your own wine-pogue folder is in use").into()),
            None if !a.failed.iter().any(|f| f.starts_with("wine-pogue")) =>
                parts.push(t!("{version} is the newest", version = self.rt.wine_version().unwrap_or_else(|| "wine-pogue".into()))),
            None => {}
        }
        parts.extend(a.failed.iter().map(|f| t!("couldn't check {what}", what = f)));
        let mut text = parts.join("; ");
        // a capital letter first (by character: a translation may start with one of several bytes), and a full stop
        if let Some(c) = text.chars().next() {
            text = c.to_uppercase().collect::<String>() + &text[c.len_utf8()..] + ".";
        }
        self.check_result = Some(CheckResult {
            text,
            error: !a.failed.is_empty(),
            pogue: a.pogue.filter(|_| !self.settings.auto_update_self),
            wine: a.wine.filter(|_| !self.settings.auto_update_runtime),
        });
    }

    /// The latest wine-pogue and Pogue releases, in the background.
    /// `asked`: by somebody. In arcade mode nothing else looks for updates: they come from the owner's desk.
    fn start_checks(&mut self, asked: bool) {
        // (a station that has nothing yet gets ready by itself until there is a desk)
        let first = !self.rt.installed() && !crate::arcade::updates::from_desk();
        if crate::arcade::is_on() && !asked && !first {
            return;
        }
        if first && !crate::arcade::is_on() && !self.state.ask_for_the_rest {
            self.state.ask_for_the_rest = true;
            self.state.save();
        }
        self.dev_due = true;
        self.withdraw(&About::update("wine-pogue"));
        self.withdraw(&About::update(notes::GAMES_RUN_ON));
        self.checks_handled = (false, false);
        #[cfg(feature = "dev")]
        if !self.dev_checks(asked) {
            return;
        }
        let checks = self.checks.clone();
        let managed = runtime::custom_dir(&self.settings).is_none();
        let gui = selfinstall::can_self_update();
        // (the first setup, until it is done, fetches it itself)
        let electron = self.settings.auto_update_runtime && self.setup_done();
        let rt = self.rt.clone();
        let wake = self.wake();
        self.ready.available = Default::default();
        *checks.lock().unwrap() = Checks { looks_for_pogue: gui, began: true, ..Default::default() };
        std::thread::spawn(move || {
            // (whoever asks gets the signed list as it is now)
            if asked && crate::net::signed::rules() {
                let _ = crate::net::signed::fresh(true);
            }
            // (first: nothing else is updated before a new Pogue is in place)
            if gui {
                let r = selfinstall::check_update();
                checks.lock().unwrap().gui = Some(r);
                wake();
            }
            if managed {
                let r = runtime::newest_release();
                checks.lock().unwrap().runtime = Some(r);
                wake();
            }
            if crate::android::installed() && crate::android::outdated().unwrap_or(false) {
                checks.lock().unwrap().android = true;
                wake();
            }
            for c in Console::ALL.into_iter().filter(|c| c.installed() && c.outdated().unwrap_or(false)) {
                checks.lock().unwrap().consoles.push(c);
                wake();
            }
            for f in crate::runners::outdated().unwrap_or_default() {
                checks.lock().unwrap().runners.push(f);
                wake();
            }
            checks.lock().unwrap().over = true;
            wake();
            if electron {
                crate::setup::update_electron(&rt);
            }
        });
    }

    /// Whether what games run on has to wait: a new Pogue comes first, as it may handle that in another way. It is still being
    /// looked for, asked about or downloaded, or Pogue is about to restart into it.
    pub(super) fn pogue_comes_first(&self) -> bool {
        let c = self.checks.lock().unwrap();
        let open = match &c.gui {
            None => c.looks_for_pogue,
            Some(r) => matches!(r, Ok(Some(_))) && !self.checks_handled.1,
        };
        open || self.self_update_job.is_some() || self.restart_pending
            || self.dialog.iter().chain(&self.asks).any(|d| matches!(d, Dialog::SelfUpdate(_)))
    }

    /// How far looking for updates is: not begun, under way or over.
    pub(super) fn looked_for_updates(&self) -> Option<bool> {
        let c = self.checks.lock().unwrap();
        c.began.then_some(c.over)
    }

    /// A wine-pogue checkout built again since its runner was made: made again in the background, games starting on the one
    /// there meanwhile, and put in place once nothing is running (games' prefixes with it if Settings asks).
    fn stage_dev_build(&mut self) {
        if self.runtime_job.is_none() && self.bg_runtime_job.is_none() && self.rt.dev_stale() {
            let rt = self.rt.clone();
            let id = self.jobs.spawn(t!("Updating wine-pogue from your build").to_string(), move |ctx| {
                rt.stage_dev_in_background(ctx)?;
                Ok(t!("wine-pogue is up to date with your build: games start on it from now on").into())
            });
            self.bg_runtime_job = Some(id);
            self.show_update(|r| r.wine = Some(id));
        }
    }

    fn handle_checks(&mut self) {
        let gui_result = if self.checks_handled.1 { None } else { self.checks.lock().unwrap().gui.clone() };
        let asked = self.asked_check.is_some();
        if let (Some(a), Some(r)) = (self.asked_check.as_mut(), &gui_result) {
            a.gui = false;
            match r {
                Ok(Some(rel)) => a.pogue = Some(rel.clone()),
                Ok(None) => {}
                Err(e) => a.failed.push(format!("Pogue ({e})")),
            }
        }
        if let Some(Ok(Some(rel))) = gui_result {
            self.checks_handled.1 = true;
            if self.settings.auto_update_self || self.nearby.update_all {
                self.update_self(rel);
            } else if asked {
                // Settings, open, offers it under its Check for updates button
            } else if self.settings.skipped_self_version.as_deref() != Some(rel.tag_name.as_str()) && self.dialog.is_none() {
                self.dialog = Some(Dialog::SelfUpdate(rel));
            } else if self.dialog.is_some() {
                self.checks_handled.1 = false; // ask once the dialog showing now is closed
            }
        } else if gui_result.is_some() {
            self.checks_handled.1 = true;
        }
        // (what was found of the rest stays there until then)
        if self.pogue_comes_first() {
            return;
        }
        if std::mem::take(&mut self.dev_due) {
            self.stage_dev_build();
        }
        let rt_result = if self.checks_handled.0 { None } else { self.checks.lock().unwrap().runtime.clone() };
        let android = std::mem::take(&mut self.checks.lock().unwrap().android);
        if android && (self.settings.auto_update_runtime || self.nearby.update_all) {
            self.android_update();
        } else if android {
            self.ready.available.android = true;
            self.updates_wait();
        }
        let consoles = std::mem::take(&mut self.checks.lock().unwrap().consoles);
        for c in consoles {
            if self.settings.auto_update_runtime || self.nearby.update_all {
                self.console_set_up(c);
            } else {
                self.ready.available.consoles.push(c);
                self.updates_wait();
            }
        }
        let runners = std::mem::take(&mut self.checks.lock().unwrap().runners);
        for f in runners {
            if self.settings.auto_update_runtime || self.nearby.update_all || !f.installed() {
                self.runner_set_up(f);
            } else {
                self.runners.available.push(f);
                self.updates_wait();
            }
        }
        if let Some(r) = rt_result {
            self.checks_handled.0 = true;
            if let Some(a) = self.asked_check.as_mut() {
                a.runtime = false;
                match &r {
                    Ok(rel) if runtime::outdated(rel) => a.wine = Some(rel.clone()),
                    Ok(_) => {}
                    Err(e) => a.failed.push(format!("wine-pogue ({e})")),
                }
            }
            match r {
                Ok(rel) => {
                    let none = runtime::installed_kinds().is_empty();
                    let todo = runtime::outdated(&rel);
                    if none && !todo {
                        self.banner_with(About::update("wine-pogue"), Level::Error, t!("wine-{tag} has nothing Pogue can download", tag = rel.tag_name),
                                         vec![(t!("Try again").into(), BannerAction::RetryChecks)]);
                    } else if none {
                        self.install_runner(rel);
                    } else if todo {
                        if self.settings.auto_update_runtime || self.nearby.update_all {
                            self.update_runner_in_background(rel);
                        } else {
                            self.ready.available.wine = Some(rel);
                            self.updates_wait();
                        }
                    }
                }
                Err(e) => {
                    if !self.rt.installed() && self.runtime_job.is_none() && !std::mem::replace(&mut self.asked_others, true) && crate::net::source::is_on() {
                        self.first_from_others(e);
                    } else if !self.rt.installed() {
                        self.banner_with(About::update("wine-pogue"), Level::Error, t!("wine-pogue isn't installed yet, and {e}.", e),
                                         vec![(t!("Try again").into(), BannerAction::RetryChecks), (t!("Get it from another computer…").into(), BannerAction::Family)]);
                    }
                }
            }
        }
        self.report_asked_check();
    }

    /// A first start without the internet: what is needed may be on another computer here. (`e`: why the internet couldn't be asked.)
    fn first_from_others(&mut self, e: String) {
        let title = t!("Setting up").to_string();
        let id = self.jobs.spawn_cancellable(title.clone(), move |ctx| match crate::net::source::together::without_internet(ctx)? {
            Some(_) => Ok(String::new()),
            None => Err(e),
        });
        self.runtime_job = Some((id, title));
    }

    /// Once everything is ready on a new computer: what else others here have for it.
    fn ask_for_the_rest(&mut self) {
        self.show_rest();
        if !self.state.ask_for_the_rest || !self.setup_done() || self.updating() || self.jobs.list.iter().any(|j| matches!(j.state, JobState::Queued | JobState::Running)) {
            return;
        }
        self.state.ask_for_the_rest = false;
        self.state.save();
        if crate::net::source::is_on() {
            let id = self.jobs.spawn_cancellable(t!("Getting more from other computers here"), crate::net::source::together::the_rest);
            self.ready_rest(id);
        }
    }

    /// Download a new Pogue; it restarts into it once no job is running.
    pub fn update_self(&mut self, rel: crate::github::Release) {
        if self.self_update_job.is_some() || self.restart_pending {
            return;
        }
        let tag = rel.tag_name.clone();
        self.self_update_job = Some(self.jobs.spawn(t!("Updating Pogue to {tag}", tag), move |ctx| {
            ctx.step(t!("Downloading"));
            selfinstall::apply_update(&rel, |p| ctx.progress(p))?;
            Ok(t!("Updated: restarting").into())
        }));
    }

    /// The jobs the Updating popup shows (wine-pogue's download or update, Pogue's own update): only there.
    pub(super) fn overlay_jobs(&self) -> Vec<usize> {
        self.runtime_job.iter().map(|(id, _)| *id).chain(self.self_update_job).collect()
    }

    /// Updates are running (or a restart into a new version is waiting for jobs): the window takes no input.
    pub fn updating(&self) -> bool {
        self.runtime_job.is_some() || self.self_update_job.is_some() || self.restart_pending
    }

    /// Download a new user's runner, then remove the wine-uwp copy Pogue used before the runners.
    fn install_runner(&mut self, rel: Release) {
        if self.runtime_job.is_some() || self.bg_runtime_job.is_some() {
            return;
        }
        let title = t!("Installing wine-{version}", version = rel.tag_name);
        let id = self.jobs.queue(title.clone(), move |ctx| {
            let done = runtime::install(ctx, &rel)?;
            if crate::paths::managed_runtime().exists() {
                ctx.line(runtime::remove_old_managed(ctx)?);
            }
            ctx.ui(UiEvent::RefreshApps { select: None });
            Ok(done)
        });
        self.runtime_job = Some((id, title));
    }

    /// Bring the runner to a new release (or a player with a type of an older release to the one runner there is today) without
    /// the update overlay: games keep starting on the one there now while the new one downloads, and it is put in place once no game and no queued job is running. The bottom
    /// bar shows its progress, and that it's done.
    fn update_runner_in_background(&mut self, rel: Release) {
        if self.runtime_job.is_some() || self.bg_runtime_job.is_some() || !runtime::outdated(&rel) {
            return;
        }
        let tag = rel.tag_name.clone();
        self.ready.available.wine = None;
        self.ready.release = Some(rel.clone());
        let id = self.jobs.spawn(t!("Updating wine-pogue to {tag}", tag), move |ctx| {
            runtime::install_in_background(ctx, &rel)?;
            Ok(t!("wine-{tag} is installed: games start on it from now on", tag))
        });
        self.bg_runtime_job = Some(id);
        self.show_update(|r| r.wine = Some(id));
    }

    pub fn reload_apps(&mut self, select: Option<String>) {
        if select.is_some() {
            self.select_after_load = select;
        }
        self.scan_others();
        if self.apps_loading || !self.rt.installed() {
            return;
        }
        self.apps_loading = true;
        let rt = self.rt.clone();
        let tx = self.apps_tx.clone();
        let wake = self.wake();
        std::thread::spawn(move || {
            // with the names and pictures Pogue's list of known games gives them
            let list = apps::load(&rt).map(|mut l| {
                crate::knownapps::decorate(&crate::knownapps::load(), &mut l);
                l
            });
            let _ = tx.send(list);
            wake();
        });
    }

    /// What the known games' list changed: each Windows game's card takes its new name and pictures in place (only
    /// its own pictures are loaded again, nothing else in the library moves or reloads); a new list or changed Store
    /// apps read the library again.
    fn known_changed(&mut self, reports: Vec<Vec<String>>) {
        let list_changed = reports.iter().any(Vec::is_empty);
        let ids: Vec<String> = reports.into_iter().flatten().collect();
        let uwp = ids.iter().any(|i| i == crate::knownapps::UWP_CHANGED);
        if list_changed {
            self.known = crate::knownapps::load();
        }
        let mut resort = false;
        for id in ids.iter().filter(|i| i.as_str() != crate::knownapps::UWP_CHANGED) {
            let Some(g) = crate::wingames::load(id) else { continue };
            // the sidebar's copy of the selected game is read again
            if self.win_edit.as_ref().is_some_and(|(e, _)| e == id) {
                self.win_edit = None;
            }
            let app = crate::others::to_app(&crate::others::from_wingame(&g));
            for p in [&app.icon, &app.square_image, &app.cover, &app.wide_image].into_iter().flatten() {
                self.ctx.forget_image(&file_uri(p));
                self.tints.forget(p);
            }
            for a in self.other_apps.iter_mut().chain(self.apps.iter_mut()).filter(|a| a.name == app.name) {
                resort |= a.display_name != app.display_name;
                *a = app.clone();
            }
            self.apps_rev += 1;
        }
        if !ids.is_empty() {
            // a scan of the games running now may have read them before this change: it would put the old card back
            self.others_scans.outdated();
            self.tints.compute(&self.apps, self.wake());
            apps::Cached::save(&self.uwp_apps, &self.other_apps);
        }
        if resort {
            self.rebuild_apps();
        }
        if uwp {
            self.options = None;
            for a in &self.uwp_apps {
                for p in [&a.icon, &a.square_image, &a.cover, &a.wide_image].into_iter().flatten() {
                    self.ctx.forget_image(&file_uri(p));
                }
            }
        }
        if uwp || list_changed {
            self.apps_changed = true;
            self.reload_apps(None);
        }
    }

    /// What the player asks for: the library, and every folder with games, network ones too.
    pub(super) fn read_again(&mut self) {
        self.reload_apps(None);
        self.folders_look();
    }

    /// Read the games of the other launchers (and the Windows games set up here) again, in the background.
    pub fn scan_others(&mut self) {
        if !self.others_scans.begin() {
            return;
        }
        self.last_others_scan = Instant::now();
        let on = self.settings.sources_on.clone();
        let tx = self.others_tx.clone();
        let wake = self.wake();
        let known = self.known_tx.clone();
        std::thread::spawn(move || {
            let mut list: Vec<App> = crate::others::scan(&on).iter().map(crate::others::to_app).collect();
            crate::knownapps::decorate(&crate::knownapps::load(), &mut list);
            let _ = tx.send(list);
            wake();
            // (two games that an earlier Pogue had as one)
            if crate::xbox360::part_games() {
                let mut list: Vec<App> = crate::others::scan(&on).iter().map(crate::others::to_app).collect();
                crate::knownapps::decorate(&crate::knownapps::load(), &mut list);
                let _ = tx.send(list);
                wake();
            }
            // (those that have none yet, after the library is on the screen)
            let icons = crate::gameicon::fill();
            if !icons.is_empty() {
                let _ = known.send(icons);
                wake();
            }
        });
    }

    /// The library from the UWP apps and the other games. A game another launcher has in a prefix a UWP app was set up
    /// from (Lutris's entry for a game installed from its disc) is that app: it's shown once, as the app.
    fn rebuild_apps(&mut self) {
        // (by the links in the home alone: no other disk is waited for)
        let mut links = crate::reach::Links::now();
        let uwp_prefixes: Vec<PathBuf> = self.uwp_apps.iter()
            .flat_map(|a| a.source_prefix().into_iter().chain(a.own_prefix.then(|| a.prefix.clone())))
            .map(|p| links.lead(&p)).collect();
        let mut dup = |a: &App| {
            !a.other.as_ref().is_some_and(|g| g.is_own())
                && a.other.as_ref().and_then(|g| g.prefix.clone()).map(|p| uwp_prefixes.contains(&links.lead(&p))).unwrap_or(false)
        };
        let mut all: Vec<App> = self.uwp_apps.clone();
        all.extend(self.other_apps.iter().filter(|a| !dup(a)).cloned());
        crate::others::tell_apart(&mut all, |a| self.state.renamed.contains_key(&a.name));
        all.sort_by_key(|a| (self.title_of(a).to_lowercase(), a.version.clone().unwrap_or_default()));
        let mut seen = HashSet::new();
        self.names_twice = all.iter().filter(|a| !seen.insert(&a.name)).map(|a| a.name.clone()).collect();
        self.apps = all;
        self.apps_rev += 1;
        self.playable_follow();
        self.nearby.stale = true;
        // every game gets an ID for its pogue:// link, the first time it's seen
        let games: Vec<(String, String, Option<String>)> = self.apps.iter().map(|a| (a.id(), self.title_of(a), a.version.clone())).collect();
        if crate::links::assign(&mut self.state.game_ids, &games) {
            self.state.save();
        }
        fonts::for_names(&self.ctx, games.iter().map(|g| g.1.as_str()));
        // play records straight away, so a game never shows "Not played yet" until the next poll
        self.records.look();
        self.tints.compute(&self.apps, self.wake());
        let here = |id: &str| self.apps.iter().any(|a| a.id() == id);
        if self.select_after_load.as_deref().is_some_and(here) {
            self.selected = self.select_after_load.take();
        }
        // a link's game wins over the one selected last time
        if self.pending_select.is_some() {
            self.select_after_load = None;
            self.select_pending();
        }
        let settled = !self.apps_loading && self.others_scans.done;
        if !self.selected.as_ref().is_some_and(|s| self.apps.iter().any(|a| &a.id() == s))
            && (settled || self.select_after_load.is_none()) {
            self.select_after_load = None;
            self.selected = self.visible_apps().first().map(|a| a.id());
        }
    }

    fn poll(&mut self) {
        if let Ok(r) = self.apps_rx.try_recv() {
            self.apps_loading = false;
            match r {
                Ok(list) => {
                    self.apps_error = None;
                    self.uwp_read = true;
                    // the same list as shown (the cached one at start): nothing to redraw, so nothing flickers
                    if std::mem::take(&mut self.apps_changed) || !apps::same(&list, &self.uwp_apps) {
                        self.uwp_apps = list;
                        self.sizes.count_again();
                        self.in_steam.clear();
                        self.options = None;
                        // icons may have changed under the same path (a version switch)
                        self.ctx.forget_all_images();
                        apps::Cached::save(&self.uwp_apps, &self.other_apps);
                    }
                    self.rebuild_apps();
                    self.dlc.prefetch(&self.rt, &self.uwp_apps, &self.ctx);
                    self.migrate_old_versions();
                    self.update_file_types();
                }
                Err(e) => self.apps_error = Some(e),
            }
        }
        if let Ok(list) = self.others_rx.try_recv() {
            // a newer scan was asked for meanwhile (games changed while this one read them): only its list is shown,
            // never this older one, which would put old cards back for a moment
            let (stale, first) = self.others_scans.came();
            if stale {
                self.scan_others();
            }
            let list = if stale { self.other_apps.clone() } else { list };
            self.playable_follow();
            // the same as before (most rescans): nothing to do
            if !apps::same(&list, &self.other_apps) {
                self.other_apps = list;
                self.in_steam.retain(|k, _| crate::others::source_of(k).is_none());
                apps::Cached::save(&self.uwp_apps, &self.other_apps);
                self.rebuild_apps();
            } else if first {
                // settled now: a selection waiting for the first scans may fall back to the first game
                self.rebuild_apps();
            }
        }
        // names, options, notes or pictures changed under the same files: all reported since the last frame at once
        let known: Vec<Vec<String>> = self.known_rx.try_iter().collect();
        if !known.is_empty() {
            self.known_changed(known);
        }
        if !self.others_scans.loading && self.last_others_scan.elapsed() >= Duration::from_secs(30) {
            self.scan_others();
        }
        self.folders_poll();
        self.playable_poll();
        if let Some(p) = self.folder_install.take_if(|_| self.dialog.is_none()) {
            self.folder_open(p);
        }
        let (ui_events, finished) = self.jobs.poll();
        self.job_notices();
        for (job, e) in ui_events {
            match e {
                UiEvent::RefreshApps { select } => {
                    self.apps_loading = false;
                    self.apps_changed = true;
                    self.reload_apps(select)
                }
                UiEvent::IsoInspected(i) => {
                    self.state.mounts.push(i.mount.record());
                    self.state.save();
                    self.ask(dialogs::iso_choose(i, self.settings.own_prefixes));
                }
                UiEvent::IsoInstalled(i) => self.ask(Dialog::IsoPick { installed: i, choice: 0 }),
                UiEvent::FoundExisting(f) => {
                    if f.is_empty() {
                        self.banner(About::Topic("existing"), Level::Info, t!("No other UWP games found in ~/Games or Lutris's prefixes."));
                    } else {
                        let names: HashSet<String> = self.apps.iter().map(|a| a.name.clone()).collect();
                        self.dialog = Some(Dialog::Found { items: f.into_iter().map(|x| { let other = names.contains(&x.info.name); (x, !other) }).collect(), launcher: self.settings.install_launcher });
                    }
                }
                UiEvent::Incoming(archive) => self.take_archive(archive),
                UiEvent::Taken(archive) => self.archive_taken(archive),
                UiEvent::Archive { archive, size: Ok(Some(size)), free } => self.ask_to_unpack(archive, size, free),
                UiEvent::Archive { archive, size: Ok(None), .. } => {
                    let text = t!("{file} has no games in it.", file = archive.file_name().unwrap_or_default().to_string_lossy());
                    self.banner(About::File(archive), Level::Warning, text);
                }
                UiEvent::Archive { archive, size: Err(why), .. } => self.banner(About::File(archive), Level::Error, why),
                UiEvent::Looked { paths, seen } => {
                    self.looked = seen;
                    self.open_looked(paths);
                    self.looked.clear();
                }
                UiEvent::Start { id, several } => {
                    if let Some(a) = self.apps.iter().find(|a| a.id() == id).cloned() {
                        // (after a question about its start)
                        self.start_as_asked(&a, several);
                    }
                }
                UiEvent::Beside { more, asked } => self.beside_consoles(more, asked),
                UiEvent::BringPlanned { id, items } => self.bring_planned(id, items),
                UiEvent::Brought { id, brought } => self.brought(id, *brought),
                UiEvent::Unpacked { archive, dir } => self.unpacked(&archive, dir),
                UiEvent::Exported(p) => {
                    let (text, folder) = if p.is_file() {
                        (t!("Exported to {file}: run it to play. Its saves and options (game.conf) are kept in {data}, made when it first runs.",
                            file = p.display(), data = format!("{}.data", p.display())), p.parent().map(Path::to_path_buf).unwrap_or_default())
                    } else {
                        (t!("Exported to {folder}: start it with start.sh, options are in game.conf.", folder = p.display()), p)
                    };
                    self.job_says(job, text, vec![(t!("Open folder").into(), BannerAction::OpenFolder(folder))]);
                }
                UiEvent::Removed { id, name } => self.game_removed(&id, &name),
                UiEvent::Renamed { name, title } => {
                    self.state.renamed.insert(name, title);
                    self.state.save();
                    self.rebuild_apps();
                }
                UiEvent::ExportedAppx(p) => {
                    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
                    self.job_says(job, t!("Saved {file}.", file = p.display()), vec![(t!("Open folder").into(), BannerAction::OpenFolder(dir))]);
                }
                UiEvent::WinInstalled(i) => self.win_installed(i),
                UiEvent::NetAskCode { transfer, peer, tries, wrong, reply } => self.net_ask_code(transfer, peer, tries, wrong, reply),
                UiEvent::NetPaired { transfer, ok, tries } => self.net_paired(&transfer, ok, tries),
                UiEvent::NetReceived(r) => self.net_received(*r),
                UiEvent::NetTakenOver => self.banners.retain(|b| b.job.as_ref().is_none_or(|(id, _)| *id != job)),
                UiEvent::NetAskUnchecked { peer, what, reply, waits } => self.family_ask_unchecked(peer, what, reply, waits),
                UiEvent::ThingsCame => {
                    self.rt = Runtime::current(&self.settings);
                    self.rt_version = self.rt.wine_version();
                    if self.rt.installed() {
                        self.withdraw(&About::update("wine-pogue"));
                        self.banners.retain(|b| !b.actions.iter().any(|(_, a)| matches!(a, BannerAction::RetryChecks)));
                    }
                    self.reload_apps(None);
                    // (otherwise it begins by itself now)
                    if self.ready.was_tried() {
                        self.first_setup();
                    }
                }
                UiEvent::NewPogue => self.restart_pending = true,
                UiEvent::NeedsBios => self.ask_bios(None),
                UiEvent::RuntimeReady => {
                    self.rt = Runtime::current(&self.settings);
                    self.rt_version = self.rt.wine_version();
                }
            }
        }
        if !finished.is_empty() {
            look_again(&self.ctx);
            self.finish_job_banners();
        }
        for (title, r) in finished {
            if let Err(e) = &r {
                // with the job's output (the newest of that name that failed)
                let id = self.jobs.list.iter().rev().find(|j| j.title == title && matches!(j.state, JobState::Failed(_))).map(|j| j.id);
                // (what Pogue gets ready with is told by its card)
                // (nor one that is about to be tried again by itself)
                let wine = id.is_some() && self.runtime_job.as_ref().map(|(id, _)| *id) == id && !self.rt.installed() && self.rt.managed();
                let stopped = self.job(id).is_some_and(|j| j.stopped());
                if !id.is_some_and(|id| self.ready_jobs().contains(&id)) && !(wine && !stopped && self.wine_failed()) {
                    let mut more = if wine { vec![(t!("Try again").into(), BannerAction::RetryChecks)] } else { Vec::new() };
                    if wine && self.asked_others {
                        more.push((t!("Get it from another computer…").into(), BannerAction::Family));
                    }
                    // (whatever it was tried with, it is about the same)
                    let about = if wine { About::update("wine-pogue") } else { About::Job(title.clone()) };
                    let mut b = Banner::new(about, Level::Error, notes::failed(crate::i18n::tr(&title), e), more);
                    b.output = id;
                    notes::put(&mut self.banners, b);
                }
            }
            // the first setup records itself as done: kept, as this copy of the state is saved again later
            if title == crate::setup::JOB_TITLE {
                let saved = State::load();
                self.state.first_setup_done = saved.first_setup_done;
                self.state.first_setup_for = saved.first_setup_for;
                self.state.encoder_later = saved.encoder_later;
            }
            if let Some((id, _)) = &self.runtime_job {
                if !self.jobs.list.iter().any(|j| j.id == *id && matches!(j.state, JobState::Queued | JobState::Running)) {
                    self.runtime_job = None;
                    self.rt = Runtime::current(&self.settings);
                    self.rt_version = self.rt.wine_version();
                    self.reload_apps(None);
                    self.first_setup();
                }
            }
        }
        self.android_poll();
        self.consoles_poll();
        self.get_ready();
        self.ask_for_the_rest();
        if let Some(id) = self.bg_runtime_job {
            if !self.jobs.list.iter().any(|j| j.id == id && matches!(j.state, JobState::Queued | JobState::Running)) {
                self.bg_runtime_job = None;
                self.rt = Runtime::current(&self.settings);
                self.rt_version = self.rt.wine_version();
                self.reload_apps(None);
            }
        }
        if let Some(id) = self.self_update_job {
            if let Some(j) = self.jobs.list.iter().find(|j| j.id == id) {
                match &j.state {
                    JobState::Done(_) => {
                        self.self_update_job = None;
                        self.restart_pending = true;
                    }
                    JobState::Failed(_) => self.self_update_job = None,
                    _ => {}
                }
            }
        }
        if self.dialog.is_none() && !self.pending_conflicts.is_empty() {
            let conflicts = std::mem::take(&mut self.pending_conflicts).into_iter().map(|c| (c, false)).collect();
            self.dialog = Some(Dialog::FileTypes { conflicts });
        }
        let others_busy = self.jobs.list.iter().any(|j| matches!(j.state, JobState::Queued | JobState::Running) && Some(j.id) != self.bg_runtime_job);
        let swapping = crate::jobs::SWAPPING.load(std::sync::atomic::Ordering::SeqCst);
        // not while the first start's choices are being made: the restart would lose them
        let welcome = matches!(self.dialog, Some(Dialog::Welcome(_) | Dialog::Tutorial(_)));
        // (in arcade mode when nobody plays: the owner asked for the update)
        let nobody = self.arcade.as_ref().is_none_or(|m| m.now().session.is_none());
        if self.restart_pending && nobody && !others_busy && !swapping && !welcome && !self.hub.busy() {
            if let Some(sel) = &self.selected {
                self.settings.last_selected = Some(sel.clone());
                self.settings.save();
            }
            if let Some(exe) = selfinstall::exe_path() {
                self.hub.hand_over();
                crate::arcade::log::tell(crate::arcade::log::What::Stopped);
                // (the rest of what was to be updated is the new one's to do)
                if self.nearby.update_all {
                    std::env::set_var(UPDATE_ALL, "1");
                }
                selfinstall::restart(&exe);
            }
        }
        while let Ok((pick, path)) = self.picks_rx.try_recv() {
            self.picked(pick, path);
        }
        while let Ok((a, several, why)) = self.asked_rx.try_recv() {
            self.asking.remove(&a.play_key());
            self.starting.remove(&a.play_key());
            match why {
                Some(why) => self.refuse(&a, why),
                None => self.start_there(&a, several),
            }
        }
        while let Ok(m) = self.ipc_rx.try_recv() {
            match m {
                ipc::Message::Quit if self.for_visitors() => {}
                ipc::Message::Quit => {
                    self.nearby.quit = true;
                    STAY.store(false, std::sync::atomic::Ordering::SeqCst);
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                ipc::Message::Changed => {
                    self.settings.own_prefixes = Settings::load().own_prefixes;
                    self.updated_from_desk();
                }
                ipc::Message::Show => self.show_window(&self.ctx.clone()),
                ipc::Message::Open(_) | ipc::Message::Select(_) if self.for_visitors() => {}
                ipc::Message::Open(p) => self.open_paths(p),
                ipc::Message::Select(id) => {
                    self.pending_select = Some(id);
                    self.select_pending();
                }
            }
        }
        // running games and play records, once a second
        if self.last_poll.elapsed() >= Duration::from_secs(1) {
            self.last_poll = Instant::now();
            self.records.look();
            let now: HashSet<String> = self.records.running().into_iter().collect();
            // a game's session is recorded when its prefix has shut down, a few seconds after the card shows Play
            let alive: HashSet<String> = self.records.alive().into_iter().collect();
            for key in self.alive.difference(&alive).cloned().collect::<Vec<_>>() {
                self.withdraw(&About::Of("controller", key.clone()));
                self.withdraw(&About::Of("without", key.clone()));
                self.game_ended(&key);
            }
            // (and one that ended between two looks)
            let over: Vec<String> = self.starting.iter().filter(|(k, t)| !self.alive.contains(*k) && !alive.contains(*k) && self.records.is_over(k, SystemTime::now() - t.elapsed()))
                .map(|s| s.0.clone()).collect();
            for key in over {
                self.starting.remove(&key);
                self.game_ended(&key);
            }
            self.alive = alive;
            // (of a game that runs as the window opens, once the library is read: its name isn't known before)
            self.untold.extend(now.difference(&self.running).cloned());
            for key in std::mem::take(&mut self.untold).into_iter().filter(|k| now.contains(k)) {
                if !self.say_what_waits(&key) {
                    self.untold.insert(key);
                }
            }
            // a game started here is running: out of its way until every game has closed
            let started_here = now.difference(&self.running).any(|k| self.starting.contains_key(k));
            if started_here && self.arcade.is_none() && self.settings.minimize_while_playing && !self.minimized_for_game {
                self.minimized_for_game = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            // the last game started here closed: back to the front when fullscreen (from minimised, or from behind
            // whatever was switched to); a window is left where it is, so the focus stays with whatever has it
            if started_here {
                self.played_from_here = true;
            }
            if now.is_empty() && self.played_from_here {
                self.played_from_here = false;
                let minimized = std::mem::take(&mut self.minimized_for_game);
                if self.fullscreen {
                    if minimized {
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    }
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
            // (what is told of its last run)
            for key in now.iter().filter(|k| !self.running.contains(*k)).cloned().collect::<Vec<_>>() {
                self.withdraw(&About::Game(key));
            }
            self.starting.retain(|k, t| !now.contains(k) && (t.elapsed() < Duration::from_secs(8) || self.asking.contains(k)));
            self.running = now;
            self.say_whats_missing();
        }
    }

    fn game_ended(&mut self, key: &str) {
        look_again(&self.ctx);
        let r = play::record(key);
        let game = crate::controllers::game_of(key).0;
        let title = self.apps.iter().find(|a| a.play_key() == game).map(|a| self.title_of(a)).unwrap_or_else(|| key.to_string());
        if let Some(asks) = r.last_asks {
            if let Some(app) = self.apps.iter().find(|a| a.play_key() == game).cloned() {
                if !self.dialog.iter().chain(&self.asks).any(|d| matches!(d, Dialog::Without { app: a, .. } if a.id() == app.id())) {
                    self.ask(Dialog::Without { app, asks });
                    if std::mem::take(&mut self.minimized_for_game) {
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    }
                }
            }
            return;
        }
        let short = util::now().saturating_sub(r.last_played) < 25;
        if !r.last_stopped && (r.last_crash.is_some() || r.last_error.is_some() || (r.last_exit.unwrap_or(0) != 0 && short)) {
            self.failure_notice(key, &r, &title);
        } else if let Some(note) = r.last_note {
            self.banner(About::Game(key.to_string()), Level::Warning, t!("{name}: {message}", name = title, message = note));
        }
    }

    /// The red notice for a game's failed run (record `r`): its log and backtrace, and its report sent or offered.
    fn failure_notice(&mut self, key: &str, r: &play::Record, title: &str) {
        if self.for_visitors() {
            self.arcade_ui.failed = Some(title.to_string());
            return;
        }
        {
            let mut actions = Vec::new();
            if let Some(l) = &r.last_log {
                actions.push((t!("View log").to_string(), BannerAction::OpenLog(l.clone())));
            }
            if let Some(c) = &r.last_crash {
                actions.push((t!("View backtrace").to_string(), BannerAction::OpenCrash(c.clone())));
            }
            let mut text = if r.last_crash.is_some() { t!("{title} crashed.", title) }
                           else if let Some(e) = r.last_error.as_ref().filter(|_| r.last_seconds > 0 && crate::others::source_of(key) == Some(crate::others::Source::Android)) {
                               t!("{title} stopped: {e}.", title, e)
                           } else if let Some(e) = &r.last_error { t!("{title} didn't start: {e}.", title, e) }
                           else { t!("{title} stopped with exit status {status}.", title, status = r.last_exit.unwrap_or(-1)) };
            // any failed run with a log can be reported, not only one that left a backtrace: sent at once if
            // Settings says so, otherwise offered
            if let (Some(l), Some(a)) = (&r.last_log, self.apps.iter().find(|a| a.play_key() == crate::controllers::game_of(key).0)) {
                if crate::arcade::is_on() {
                    // (its `--run` process has kept it)
                    text += " ";
                    text += t!("Its crash report goes to Pogue Manager.");
                } else if self.settings.auto_submit_reports {
                    let wine = self.rt.wine_version().unwrap_or_else(|| "?".into());
                    crate::crash_report::submit(a, &wine, l);
                    text += " ";
                    text += t!("A crash report was sent to Pogue's developer.");
                } else {
                    actions.push((t!("Submit Crash Report").to_string(), BannerAction::SubmitReport(Box::new(a.clone()), l.clone())));
                }
            }
            self.banner_with(About::Game(key.to_string()), Level::Error, text, actions);
        }
    }

    /// A pogue://show link's game (its ID or app id) selected, once the library has it.
    fn select_pending(&mut self) {
        let Some(want) = self.pending_select.clone() else { return };
        let id = self.state.game_ids.iter().find(|(_, v)| v.eq_ignore_ascii_case(&want)).map(|(k, _)| k.clone()).unwrap_or(want);
        if self.apps.iter().any(|a| a.id() == id) {
            self.pending_select = None;
            self.selected = Some(id);
            self.scroll.reveal(scroll::Reveal::Glide);
        }
    }

    pub fn title_of(&self, a: &App) -> String {
        self.state.renamed.get(&a.name).cloned().unwrap_or_else(|| a.title().to_string())
    }

    /// Versions kept apart the old way (several slots of one app, switched between) become versions of their own, once each
    /// per run: a version that can't be moved stays as it is.
    fn migrate_old_versions(&mut self) {
        let mut todo: Vec<(String, String, PathBuf)> = Vec::new();
        for a in self.apps.iter().filter(|a| a.home.is_none() && a.versions.len() > 1) {
            for v in a.versions.iter().filter(|v| !v.active && v.available) {
                let id = format!("{}@{}", a.name, v.slot);
                if !self.migration_tried.contains(&id) && play::running(&id).is_none() {
                    todo.push((a.name.clone(), v.slot.clone(), v.source.clone()));
                }
            }
        }
        if todo.is_empty() {
            return;
        }
        for (n, s, _) in &todo {
            self.migration_tried.insert(format!("{n}@{s}"));
        }
        let rt = self.rt.clone();
        self.jobs.queue(t!("Setting up the other versions of your games").to_string(), move |ctx| {
            let mut failed = Vec::new();
            for (name, slot, src) in todo {
                ctx.step(t!("Moving {name} {slot} to a version of its own", name, slot));
                if let Err(e) = install::migrate_version(ctx, &rt, &name, &slot, &src) {
                    ctx.warning(t!("{name} {slot} stays as it was: {e}", name, slot, e));
                    failed.push(format!("{name} {slot}"));
                }
            }
            ctx.ui(UiEvent::RefreshApps { select: None });
            if failed.is_empty() { Ok(t!("Every version is ready to play").into()) } else { Err(t!("couldn't move {versions}", versions = failed.join(", "))) }
        });
    }

    /// An app (version) for people: its title, and its version when there are several.
    pub fn label_of(&self, a: &App) -> String {
        match self.version_label(a) {
            Some(v) => format!("{} {v}", self.title_of(a)),
            None => self.title_of(a),
        }
    }

    /// Work out which app opens each file type and link the apps declare, and tell the desktop. A file type a new app
    /// (version) also opens is asked about, never taken.
    fn update_file_types(&mut self) {
        let known = self.known_types.get_or_insert_with(|| std::sync::Arc::new(crate::assoc::Known::load())).clone();
        let handled = crate::assoc::collect(&self.uwp_apps, &|a| self.label_of(a));
        let ids: std::collections::BTreeSet<String> = self.uwp_apps.iter().filter(|a| !a.broken()).map(|a| a.id()).collect();
        let conflicts = crate::assoc::reconcile(&mut self.state, &handled, &ids, &known);
        self.state.save();
        self.handled = handled;
        self.pending_conflicts.extend(conflicts);
        self.apply_file_types();
    }

    pub fn apply_file_types(&mut self) {
        let enabled = self.settings.register_file_types;
        let sig = format!("{enabled}{:?}{:?}", self.state.file_owners, self.uwp_apps.iter().map(|a| (a.id(), &a.icon)).collect::<Vec<_>>());
        if sig == self.assoc_sig {
            return;
        }
        self.assoc_sig = sig;
        let (owners, apps, handled) = (self.state.file_owners.clone(), self.uwp_apps.clone(), self.handled.clone());
        std::thread::spawn(move || crate::assoc::apply(&owners, &apps, &handled, enabled));
    }

    /// The version to show beside the title, when there is more than one version of the game in the library.
    pub fn version_label(&self, a: &App) -> Option<String> {
        self.names_twice.contains(&a.name).then(|| a.version.clone().unwrap_or_else(|| "?".into()))
    }

    /// A button or touch that went down here and came up in another window (a game started by a double-click or tap
    /// takes the focus before the release) stays held as far as egui knows: the next touch dragged the library (it
    /// scrolled) and clicks landed on other games. When the window loses or gets back the focus, whatever egui still
    /// holds is released, and the pointer is gone until it moves again.
    fn release_lost_buttons(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if raw.focused == self.had_focus {
            return;
        }
        self.had_focus = raw.focused;
        let (pos, down) = ctx.input(|i| (i.pointer.latest_pos(), [egui::PointerButton::Primary, egui::PointerButton::Secondary,
                                                                    egui::PointerButton::Middle].map(|b| i.pointer.button_down(b))));
        let pos = pos.unwrap_or_default();
        for (b, d) in [egui::PointerButton::Primary, egui::PointerButton::Secondary, egui::PointerButton::Middle].into_iter().zip(down) {
            if d {
                raw.events.insert(0, egui::Event::PointerButton { pos, button: b, pressed: false, modifiers: Default::default() });
            }
        }
        raw.events.insert(down.iter().filter(|d| **d).count(), egui::Event::PointerGone);
    }

    pub fn visible_apps(&self) -> Vec<&App> {
        self.shown().iter().filter_map(|i| self.apps.get(*i)).collect()
    }

    /// The games the library shows, in its order (their places in `apps`): worked out again only when something it
    /// depends on changed.
    fn shown(&self) -> Arc<[usize]> {
        let s = &self.settings;
        let mut order = self.order.borrow_mut();
        if let Some(o) = order.as_ref().filter(|o| {
            o.apps == self.apps_rev && o.records == self.records.changes() && o.playable == playable::changes() && o.search == self.search && o.renamed == self.state.renamed && o.hidden == s.hidden
                && (o.show_hidden, o.filter, &o.filter_only, o.sort) == (s.show_hidden, s.filter, &s.filter_only, s.sort)
        }) {
            return o.shown.clone();
        }
        // (before the look at them: what changes meanwhile is another order)
        let playable = playable::changes();
        let shown: Arc<[usize]> = self.work_out_shown().into();
        let rev = order.as_ref().map_or(0, |o| o.rev) + 1;
        *order = Some(Order {
            rev,
            apps: self.apps_rev,
            records: self.records.changes(),
            playable,
            search: self.search.clone(),
            renamed: self.state.renamed.clone(),
            hidden: s.hidden.clone(),
            show_hidden: s.show_hidden,
            filter: s.filter,
            filter_only: s.filter_only.clone(),
            sort: s.sort,
            shown: shown.clone(),
        });
        shown
    }

    /// Changes whenever the library shows other games, or in another order.
    fn shown_rev(&self) -> u64 {
        self.order.borrow().as_ref().map_or(0, |o| o.rev)
    }

    fn work_out_shown(&self) -> Vec<usize> {
        let q = self.search.to_lowercase();
        let hidden: HashSet<&str> = self.settings.hidden.iter().map(|h| h.as_str()).collect();
        let mut v: Vec<(usize, &App)> = self.apps.iter().enumerate()
            .filter(|(_, a)| self.settings.show_hidden || !hidden.contains(a.id().as_str()))
            .filter(|(_, a)| self.settings.filter.shows(a) && self.settings.filter_only.as_ref().is_none_or(|o| GameFilter::made_for(a).is_some_and(|m| m.0 == o)))
            .filter(|(_, a)| q.is_empty() || self.title_of(a).to_lowercase().contains(&q) || a.name.to_lowercase().contains(&q)
                        || a.publisher.as_deref().unwrap_or("").to_lowercase().contains(&q))
            .collect();
        let rec = |a: &App, of: fn(&play::Record) -> u64| self.records.get(&a.play_key()).map(of).unwrap_or_default();
        match self.settings.sort {
            // the versions of one game together, newest first
            // (versions of a game can be titled differently: the group is named after its newest)
            crate::settings::SortBy::Name => {
                let newest = newest_of(&self.apps);
                v.sort_by_cached_key(|(_, a)| {
                    let title = newest.get(a.name.as_str()).map(|(_, o)| self.title_of(o).to_lowercase()).unwrap_or_default();
                    (title, a.name.clone(), std::cmp::Reverse(crate::assoc::version_key(a.version.as_deref().unwrap_or(""))))
                });
            }
            crate::settings::SortBy::LastPlayed => v.sort_by_cached_key(|(_, a)| std::cmp::Reverse(rec(a, |r| r.last_played))),
            crate::settings::SortBy::PlayTime => v.sort_by_cached_key(|(_, a)| std::cmp::Reverse(rec(a, |r| r.seconds))),
        }
        unplayable_last(&mut v, &playable::why);
        v.into_iter().map(|(i, _)| i).collect()
    }

    pub fn selected_app(&self) -> Option<&App> {
        let s = self.selected.as_ref()?;
        self.apps.iter().find(|a| a.is(s))
    }

    pub fn is_running(&self, a: &App) -> bool {
        self.running.contains(&a.play_key())
    }

    pub fn play(&mut self, a: &App) {
        self.start(a, false);
    }

    /// `several`: for the players chosen for it, each with a console of their own.
    pub(super) fn start(&mut self, a: &App, several: bool) {
        self.from_disc.remove(&a.play_key());
        self.start_as_asked(a, several);
    }

    /// Start a game from another of its discs.
    pub(super) fn start_disc(&mut self, a: &App, disc: u32) {
        self.from_disc.insert(a.play_key(), disc);
        self.start_as_asked(a, false);
    }

    fn start_as_asked(&mut self, a: &App, several: bool) {
        match playable::why(a) {
            Some(why @ playable::Why::Extras) => self.refuse(a, why),
            // (that may be over: it is asked now)
            Some(_) if self.asking.insert(a.play_key()) => {
                self.starting.insert(a.play_key(), Instant::now());
                let (tx, wake, a) = (self.asked_tx.clone(), self.wake(), a.clone());
                std::thread::spawn(move || {
                    let why = playable::ask_now(&a);
                    let _ = tx.send((a, several, why));
                    wake();
                });
            }
            Some(_) => {}
            None => self.start_there(a, several),
        }
    }

    /// One whose files are there.
    fn start_there(&mut self, a: &App, several: bool) {
        if self.is_running(a) || !self.may_start(a) {
            return;
        }
        let fullscreen = self.fullscreen && self.settings.fullscreen_games;
        // (the middle of this window, where the desktop tells where that is)
        let at = self.ctx.input(|i| i.viewport().outer_rect.map(|r| r.center() * i.viewport().native_pixels_per_point.unwrap_or(1.0)));
        // (looked at before it starts: from then on it has its runner)
        let waited_for = a.id().strip_prefix("win:").and_then(crate::wingames::load).and_then(|g| crate::runners::waited_for(&g));
        match play::start(a, fullscreen, several.then(|| at.map(|p| (p.x as i32, p.y as i32))), self.from_disc.get(&a.play_key()).copied()) {
            Ok(()) => {
                self.withdraw(&About::Game(a.play_key()));
                self.starting.insert(a.play_key(), Instant::now());
                if let Some(f) = waited_for {
                    self.default_runner_wanted(f);
                }
            }
            Err(e) => self.banner(About::Game(a.play_key()), Level::Error, e),
        }
    }

    /// Whether a game can be started now; if not, the player is told, or asked.
    fn may_start(&mut self, a: &App) -> bool {
        if a.other_source() == Some(crate::others::Source::Android) && !self.android_can_play(a) {
            return false;
        }
        if self.launcher_unlimited(a) && !self.settings.net_anyway.contains(&a.id()) {
            match &a.other {
                // (whoever plays at a station doesn't decide this)
                Some(g) if crate::arcade::is_on() => self.banner(About::Game(a.play_key()), Level::Error, crate::others::not_limited(g, self.settings.games_net)),
                _ => self.dialog = Some(dialogs::Dialog::NetAnyway { app: a.clone() }),
            }
            return false;
        }
        self.console_can_play(a)
    }

    pub fn pick(&self, what: Pick) {
        let tx = self.picks_tx.clone();
        let wake = self.wake();
        std::thread::spawn(move || {
            let packages = |d: rfd::FileDialog| d.add_filter(t!("UWP packages"), &install::PACKAGE_EXTENSIONS);
            let home = paths::home();
            let result = match &what {
                Pick::Package | Pick::AddVersionFile => packages(rfd::FileDialog::new().set_directory(&home)).set_title(t!("Choose a package file")).pick_file(),
                Pick::FrameworkFile(_) => rfd::FileDialog::new().add_filter(t!("Framework packages and DLLs"), &["appx", "msix", "dll"])
                    .set_title(t!("Choose a framework package or mrt100.dll")).set_directory(&home).pick_file(),
                Pick::LibraryFolder => rfd::FileDialog::new().set_title(t!("Choose a folder with games")).set_directory(&home).pick_folder(),
                Pick::GamesFolder => rfd::FileDialog::new().set_title(t!("Choose where the games go")).set_directory(&home).pick_folder(),
                Pick::Android => rfd::FileDialog::new().add_filter(t!("Android games"), &["apk", "APK", "xapk", "XAPK", "apks", "APKS", "apkm", "APKM"])
                    .set_title(t!("Choose an Android game")).set_directory(&home).pick_file(),
                Pick::ConsoleFile => rfd::FileDialog::new().set_title(t!("Choose a console game")).set_directory(&home).pick_file(),
                Pick::ConsoleFolder => rfd::FileDialog::new().set_title(t!("Choose a console game's folder, or a folder of them")).set_directory(&home).pick_folder(),
                Pick::Iso => rfd::FileDialog::new().add_filter(t!("Disc images"), DISC_EXTENSIONS).set_title(t!("Choose a disc image")).set_directory(&home).pick_file(),
                Pick::Folder | Pick::AddVersionFolder => rfd::FileDialog::new().set_title(t!("Choose the folder with AppxManifest.xml")).set_directory(&home).pick_folder(),
                Pick::FrameworkFolder(_) => rfd::FileDialog::new().set_title(t!("Choose a folder of framework packages")).set_directory(&home).pick_folder(),
                Pick::Gamerpic => rfd::FileDialog::new().add_filter(t!("Pictures"), &["png", "PNG", "jpg", "JPG", "jpeg", "JPEG", "bmp", "BMP"])
                    .set_title(t!("Choose your profile picture")).set_directory(home.join("Pictures")).pick_file(),
                Pick::McSkin => rfd::FileDialog::new().add_filter(t!("Pictures"), &["png", "PNG"])
                    .set_title(t!("Choose your Minecraft skin")).set_directory(&home).pick_file(),
                Pick::InstalledFolder(i) => rfd::FileDialog::new().set_title(t!("Choose the installed game's folder (with AppxManifest.xml)")).set_directory(i.prefix.join("drive_c")).pick_folder(),
                Pick::ExportAppx { file_name, .. } => rfd::FileDialog::new().add_filter(t!("App package"), &["appx"]).set_title(t!("Save the package as"))
                    .set_directory(&home).set_file_name(file_name).save_file(),
                Pick::NetDest(_) => rfd::FileDialog::new().set_title(t!("Choose where the games go")).set_directory(&home).pick_folder(),
                Pick::SaveBundle { file_name, .. } => rfd::FileDialog::new().add_filter(t!("Pogue bundle"), &[crate::bundle::EXTENSION])
                    .set_title(t!("Save the games as a .pogue bundle")).set_directory(&home).set_file_name(file_name).save_file(),
                Pick::ExportFolder { appimage, .. } => rfd::FileDialog::new().set_title(if *appimage {
                    t!("Choose where to put the AppImage")
                } else {
                    t!("Choose where to put the standalone copy (a folder named after the game is made in it)")
                }).set_directory(&home).pick_folder(),
                Pick::WinInstaller => rfd::FileDialog::new().add_filter(t!("Windows installers"), &["exe", "EXE", "msi", "MSI"])
                    .set_title(t!("Choose the game's installer")).set_directory(&home).pick_file(),
                Pick::WinProgram => rfd::FileDialog::new().add_filter(t!("Windows programs"), &["exe", "EXE", "bat"])
                    .set_title(t!("Choose the game's program")).set_directory(&home).pick_file(),
                Pick::WinFolder => rfd::FileDialog::new().set_title(t!("Choose the folder the game is installed in")).set_directory(&home).pick_folder(),
                Pick::OsFolder => rfd::FileDialog::new().set_title(t!("Choose Windows' setup disks, its CD's folder, or an installed Windows' C: folder"))
                    .set_directory(&home).pick_folder(),
                Pick::OsFile => rfd::FileDialog::new().add_filter(t!("Disc and disk images"), &["iso", "ISO", "cue", "CUE", "img", "IMG", "ima", "IMA", "vfd", "VFD", "vhd", "VHD"])
                    .set_title(t!("Choose Windows' CD image, its first setup floppy, or a hard disk image with Windows on it")).set_directory(&home).pick_file(),
                Pick::WinProgramIn(i) => rfd::FileDialog::new().add_filter(t!("Windows programs"), &["exe", "EXE", "bat"])
                    .set_title(t!("Choose the game's program")).set_directory(i.prefix.join("drive_c")).pick_file(),
                Pick::WinChangeExe(id) => {
                    let dir = crate::wingames::load(id).and_then(|g| g.exe.parent().map(Path::to_path_buf)).unwrap_or(home.clone());
                    rfd::FileDialog::new().add_filter(t!("Windows programs"), &["exe", "EXE", "bat"]).set_title(t!("Choose the game's program")).set_directory(dir).pick_file()
                }
                Pick::WinIcon(id) => {
                    let dir = crate::wingames::load(id).and_then(|g| g.exe.parent().map(Path::to_path_buf)).unwrap_or(home.clone());
                    rfd::FileDialog::new().add_filter(t!("Pictures"), &["png", "PNG", "jpg", "JPG", "jpeg", "ico", "ICO", "bmp", "BMP"])
                        .set_title(t!("Choose the game's icon")).set_directory(dir).pick_file()
                }
                Pick::OsDosDisk(_) => rfd::FileDialog::new().add_filter(t!("Floppy images"), &["img", "IMG", "ima", "IMA", "vfd", "VFD", "flp", "FLP"])
                    .set_title(t!("Choose an MS-DOS 3.1 to 4.01 boot floppy image")).set_directory(&home).pick_file(),
                Pick::WinCdImage(id) => {
                    let dir = crate::wingames::load(id).and_then(|g| g.exe.parent().map(Path::to_path_buf)).unwrap_or(home.clone());
                    // several for a game on more than one disc: joined, the first disc first
                    rfd::FileDialog::new().add_filter(t!("CD images"), &["cue", "CUE", "iso", "ISO"]).set_title(t!("Choose the game's CD image (one per disc)"))
                        .set_directory(dir).pick_files()
                        .map(|mut v| { v.sort(); PathBuf::from(v.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join(";")) })
                }
            };
            if let Some(p) = result {
                let _ = tx.send((what, p));
            }
            wake();
        });
    }

    fn picked(&mut self, pick: Pick, path: PathBuf) {
        match pick {
            Pick::Package | Pick::Folder | Pick::Iso | Pick::Android | Pick::ConsoleFile | Pick::ConsoleFolder => self.open_path(path),
            Pick::LibraryFolder => self.folder_chosen(path),
            Pick::GamesFolder => self.games_folder_chosen(Some(path)),
            Pick::OsFolder | Pick::OsFile => {
                let found = (path.is_dir() && crate::guestos::detect_folder(&path).is_some())
                    || (crate::guestos::maybe_disk_image(&path) && crate::guestos::detect_image(&path).is_some())
                    || crate::guestsetup::detect_media(&path).is_some();
                if found {
                    self.open_path(path);
                } else {
                    self.banner(About::File(path.clone()), Level::Warning, t!("There's no Windows 3.x, 95, 98 or ME in {path}, nor its setup disks or CD.", path = path.display()));
                }
            }
            Pick::AddVersionFile | Pick::AddVersionFolder => {
                self.open_path(path);
                if let Some(Dialog::Install { same, .. }) = &mut self.dialog {
                    *same = SameName::AddVersion;
                }
            }
            Pick::FrameworkFile(pkg) | Pick::FrameworkFolder(pkg) => self.import_frameworks(&pkg, path),
            Pick::Gamerpic => match crate::settings::import_gamerpic(&path) {
                Ok(p) => {
                    self.ctx.forget_image(&file_uri(&p));
                    self.settings.gamerpic = Some(p);
                    self.settings.save();
                }
                Err(e) => self.banner(About::Topic("gamerpic"), Level::Warning, e),
            },
            Pick::McSkin => match crate::skin::import(&path) {
                Ok(p) => {
                    self.skin_texture = None;
                    self.settings.mc_skin = Some(p);
                    self.settings.save();
                }
                Err(e) => self.banner(About::Topic("skin"), Level::Warning, e),
            },
            Pick::InstalledFolder(i) => match install::find_manifest_dir(&path).and_then(|d| install::inspect_folder(&d).map(|info| (d, info))) {
                Some((dir, info)) => {
                    let mut i = i;
                    i.candidates.insert(0, iso::Candidate { dir, info, how: t!("the folder you chose").into() });
                    self.dialog = Some(Dialog::IsoPick { installed: i, choice: 0 });
                }
                None => self.banner(About::File(path.clone()), Level::Warning, t!("There's no AppxManifest.xml in {folder}.", folder = path.display())),
            },
            Pick::ExportFolder { id, saves, net, appimage } => self.export(&id, path, saves, net, appimage),
            Pick::ExportAppx { id, frameworks, .. } => self.export_appx(&id, path, frameworks),
            Pick::SaveBundle { ids, .. } => self.export_bundle(&ids, path),
            Pick::NetDest(transfer) => self.net_dest(&transfer, path),
            Pick::WinInstaller => self.open_windows(path, Some(windows::WinKind::Installer)),
            Pick::WinProgram => self.open_windows(path, Some(windows::WinKind::Program)),
            Pick::WinFolder => {
                if !self.open_windows_folder(path.clone()) {
                    self.banner(About::File(path.clone()), Level::Warning, t!("There's no Windows program (.exe) in {folder}.", folder = path.display()));
                }
            }
            Pick::WinProgramIn(i) => self.win_program_chosen(i, path),
            Pick::WinCdImage(id) => {
                if let Some(mut g) = crate::wingames::load(&id) {
                    g.cd_image = path.to_string_lossy().to_string();
                    if let Err(e) = g.save() {
                        self.banner(About::Options(id.clone()), Level::Error, e);
                    }
                    self.win_edit = None;
                }
            }
            Pick::OsDosDisk(id) => {
                if let Some(mut g) = crate::wingames::load(&id) {
                    match crate::dosboot::choose(&id, &path) {
                        Ok(d) => {
                            let version = d.version.clone();
                            if let Some(os) = g.os.as_mut() {
                                os.dos = Some(d);
                            }
                            match g.save() {
                                Ok(()) => self.banner(About::Options(id.clone()), Level::Info, t!("{title} starts in 386 mode now, on MS-DOS {version}.", title = g.title, version)),
                                Err(e) => self.banner(About::Options(id.clone()), Level::Error, e),
                            }
                        }
                        Err(e) => self.banner(About::Options(id.clone()), Level::Warning, e),
                    }
                    self.win_edit = None;
                }
            }
            Pick::WinIcon(id) => {
                if let Some(mut g) = crate::wingames::load(&id) {
                    match crate::wingames::set_user_icon(&mut g, &path) {
                        Ok(()) => {
                            self.ctx.forget_all_images();
                            self.scan_others();
                        }
                        Err(e) => self.banner(About::Options(id.clone()), Level::Error, e),
                    }
                    self.win_edit = None;
                }
            }
            Pick::WinChangeExe(id) => {
                if let Some(mut g) = crate::wingames::load(&id) {
                    g.exe = path;
                    g.workdir = None;
                    g.kind = None;
                    // the new program's icon (or a known game's), unless the player chose one
                    if g.icon_from != Some(crate::knownapps::IconFrom::User) {
                        let _ = std::fs::remove_file(g.icon());
                        g.icon_from = None;
                        if let Some(k) = g.known.as_mut() {
                            k.art.clear();
                        }
                    }
                    self.win_edit = None;
                    self.queue_win_add(g, false);
                }
            }
        }
    }

    /// Offer whatever was opened (a file, a folder, an ISO) for install.
    pub fn open_path(&mut self, p: PathBuf) {
        self.open_one(p, false);
    }

    fn not_ours(&mut self, p: &Path) {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        self.banner(About::File(p.to_path_buf()), Level::Warning, t!("{name} isn't something Pogue installs: drop a package file (.appx, .msix, \
            .appxbundle, .msixbundle, a Windows Phone .xap), a Windows installer or program (.exe, .msi), a Windows 3.x or DOS game (.exe, .com), an Android game (.apk, .xapk, .apks, .apkm), a Linux game, a console game, a classic adventure, a Flash game, a game's folder, a .pogue bundle or a disc image (.iso, .cue/.bin, .mdf/.mds, .ccd/.img, .nrg).", name));
    }

    /// `asked`: what plays them was asked already, and doesn't know it.
    fn open_one(&mut self, p: PathBuf, asked: bool) {
        if crate::bundle::is_bundle(&p) {
            self.open_bundle(p);
            return;
        }
        if p.is_file() && crate::android::is_game_file(&p) {
            self.add_android(vec![p]);
            return;
        }
        let mut one = vec![p];
        self.take_console_games(&mut one);
        let Some(p) = one.pop() else { return };
        if !asked && crate::consoles::may_know(&p) {
            self.ask_consoles(p);
            return;
        }
        if p.is_file() && crate::archives::is_archive(&p) {
            let ctx = self.jobs.ctx();
            std::thread::spawn(move || {
                let size = crate::archives::size_with_game(&p);
                ctx.ui(if matches!(size, Ok(Some(_))) && crate::incoming::takes(&p) {
                    UiEvent::Incoming(p)
                } else {
                    UiEvent::Archive { size, free: p.parent().and_then(crate::bundle::free_space), archive: p }
                });
            });
            return;
        }
        // a whole Windows installation: a hard disk image of Windows 3.x, 95, 98 or ME, or Windows 3.x's C: folder
        if crate::guestos::maybe_disk_image(&p) {
            if let Some(found) = crate::guestos::detect_image(&p) {
                self.open_guest_os(found);
                return;
            }
        }
        if p.is_dir() {
            match crate::guestos::detect_folder(&p) {
                Some(crate::guestos::Detected::Found(found)) => {
                    self.open_guest_os(found);
                    return;
                }
                Some(crate::guestos::Detected::NeedsImage(version, dir)) => {
                    self.banner(About::File(p.clone()), Level::Warning, t!("{folder} holds the files of {version}, which boots from its whole hard disk \
                        as an image (a .img file, as DOSBox-X's IMGMAKE makes), not from a folder: add the disk image instead.",
                        folder = dir.display(), version = crate::i18n::tr(version.label())));
                    return;
                }
                None => {}
            }
        }
        // Windows' own setup disks or CD, to install it
        if let Some(media) = crate::guestsetup::detect_media(&p) {
            self.open_os_media(media);
            return;
        }
        if install::is_iso(&p) {
            let iso_path = p.clone();
            self.jobs.spawn(t!("Reading {file}", file = p.file_name().unwrap_or_default().to_string_lossy()), move |ctx| {
                let i = iso::inspect(ctx, &iso_path)?;
                ctx.ui(UiEvent::IsoInspected(i));
                Ok(t!("The disc was opened").into())
            });
            return;
        }
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        if p.is_file() && crate::wingames::is_windows_program(&p) {
            self.open_windows(p, None);
            return;
        }
        let (path, is_file, info) = if p.is_file() {
            if !install::is_package_file(&p) && !install::is_encrypted_package(&p) {
                self.not_ours(&p);
                return;
            }
            let info = install::inspect_package_file(&p);
            (p, true, info)
        } else if p.is_dir() {
            // a GDK game's folder as Windows installed it (C:\\XboxGames\\<game>): its Content folder
            let p = install::gdk_content_dir(&p).filter(|c| *c != p && install::is_bundle_folder(c)).unwrap_or(p);
            if install::is_gdk_folder(&p) && install::gdk_encrypted(&p) {
                self.banner(About::File(p.clone()), Level::Error, t!("{name}: {message}", name, message = crate::i18n::tr(install::GDK_ENCRYPTED_MESSAGE)));
                return;
            }
            if install::is_bundle_folder(&p) {
                let info = install::inspect_bundle_folder(&p).ok_or_else(|| if install::is_gdk_folder(&p) {
                    t!("its MicrosoftGame.config names no game").to_string()
                } else {
                    t!("its AppxBundleManifest.xml has no package identity").to_string()
                });
                (p, true, info)
            } else if p.join("AppxManifest.xml").is_file() {
                let info = install::inspect_folder(&p).ok_or_else(|| t!("its AppxManifest.xml has no package identity").to_string());
                (p, false, info)
            } else {
                // a folder holding package folders (~/Games/UWP, a Lutris prefix): each one not set up yet
                let mut dirs = Vec::new();
                install::find_manifests(&p, 4, &mut dirs);
                let any_package = !dirs.is_empty();
                let known: Vec<PathBuf> = self.apps.iter().flat_map(|a| a.source.iter().cloned().chain(a.versions.iter().map(|v| v.source.clone()))).collect();
                let canon = |x: &Path| std::fs::canonicalize(x).unwrap_or_else(|_| x.to_path_buf());
                let found: Vec<install::Found> = dirs.into_iter()
                    .filter(|d| !known.iter().any(|k| canon(k) == canon(d)))
                    .filter_map(|d| install::inspect_folder(&d).map(|info| install::Found { dir: d, info }))
                    .collect();
                match found.len() {
                    0 => {
                        // no UWP package: a regular Windows game's folder?
                        if !any_package && self.open_windows_folder(p.clone()) {
                            return;
                        }
                        // or a download holding package files (Game\*.appx for each architecture)
                        if !any_package {
                            if let Some(file) = install::package_file_in(&p) {
                                self.open_path(file);
                                return;
                            }
                        }
                        self.banner(About::File(p.clone()), Level::Warning, t!("There's no UWP package or Windows program in {name} that isn't set up already.", name));
                        return;
                    }
                    1 => {
                        let f = found.into_iter().next().unwrap();
                        (f.dir, false, Ok(f.info))
                    }
                    _ => {
                        let names: HashSet<String> = self.apps.iter().map(|a| a.name.clone()).collect();
                        self.ask(Dialog::Found { items: found.into_iter().map(|x| { let other = names.contains(&x.info.name); (x, !other) }).collect(),
                                                 launcher: self.settings.install_launcher });
                        return;
                    }
                }
            }
        } else {
            self.banner(About::File(p.clone()), Level::Warning, t!("{path} doesn't exist.", path = p.display()));
            return;
        };
        let existing: Vec<App> = info.as_ref().ok().map(|i| self.apps.iter().filter(|a| a.name == i.name).cloned().collect()).unwrap_or_default();
        // a manifest naming the app only through its resources (ms-resource:): by the name the library has for it
        let mut info = info;
        if let (Ok(i), Some(a)) = (&mut info, existing.first()) {
            if i.display_name == i.name {
                i.display_name = self.title_of(a);
            }
        }
        match (&info, &existing) {
            // nothing to decide: install it straight away (unpacking a package file first), as the menu would
            (Ok(i), _) if i.framework => {
                self.banner(About::File(path.clone()), Level::Info, t!("{name} is a framework package (a runtime apps depend on), not an app: importing it, \
                                                  so the apps that need it find it.", name = i.name));
                let launcher = false;
                self.queue_setup(path, i.name.clone(), None, None, launcher, None);
            }
            (Ok(i), e) if e.is_empty() => {
                let (launcher, i) = (self.settings.install_launcher, i.clone());
                // (an unpacked package's folder may go to the folder of games first. One that is converted is copied there anyway)
                let given = if is_file { Vec::new() } else { vec![(path.clone(), crate::bringin::Hint::Store)] };
                self.bring(given, move |gui, now| {
                    let Some(path) = now(&path) else { return };
                    let id = gui.queue_setup(path, i.name.clone(), None, None, launcher, None);
                    gui.install_banner(id, &i.display_name, &i.version);
                });
            }
            // set up already (replace it, or keep both?), or unreadable: ask
            _ => self.ask(Dialog::Install { path, is_file, info, existing, same: SameName::Replace(0), launcher: self.settings.install_launcher }),
        }
    }

    pub fn queue_setup(&mut self, path: PathBuf, name: String, slot: Option<String>, home: Option<PathBuf>, launcher: bool, frameworks: Option<PathBuf>) -> usize {
        let rt = self.rt.clone();
        let title = t!("Setting up {name}", name);
        let id = self.jobs.queue(title, move |ctx| install::setup(ctx, &rt, &path, &name, slot, home, launcher, frameworks));
        id
    }

    pub fn switch_version(&mut self, app: &App, slot: &str) {
        let rt = self.rt.clone();
        let name = app.name.clone();
        let slot = slot.to_string();
        let launcher = app.launcher.is_some();
        self.jobs.queue(t!("Switching {title} to {slot}", title = self.title_of(app), slot), move |ctx| {
            crate::uwp::switch(ctx, &rt, &crate::uwp::Data::main(), &name, &slot, launcher)?;
            ctx.ui(UiEvent::RefreshApps { select: Some(name.clone()) });
            Ok(t!("{name} is at version {slot}", name, slot))
        });
    }

    fn import_frameworks(&mut self, pkg: &str, from: PathBuf) {
        let Some(app) = self.apps.iter().find(|a| a.name == pkg).cloned() else { return };
        let Some(src) = app.source.clone() else { return };
        self.queue_setup(src, app.name.clone(), app.slot.clone().filter(|_| app.home.is_some()), app.home.clone(), app.launcher.is_some(), Some(from));
    }

    pub fn set_launcher(&mut self, app: &App, on: bool) {
        if !app.is_uwp() {
            let r = if on { crate::others::write_launcher(&app.id(), &self.title_of(app), app.icon.as_deref()) } else { crate::others::remove_launcher(&app.id()); Ok(()) };
            if let Err(e) = r {
                self.banner(About::Of("launcher", app.id()), Level::Warning, t!("Couldn't add the launcher: {e}", e));
            }
            self.scan_others();
            return;
        }
        let d = crate::uwp::Data::of(app.home.as_deref());
        if on {
            let (Some(src), Some(exe)) = (app.source.clone(), app.executable.clone()) else { return };
            if let Err(e) = crate::uwp::write_launcher(&self.rt, &d, &app.name, &src, &exe) {
                self.banner(About::Of("launcher", app.id()), Level::Warning, t!("Couldn't add the launcher: {e}", e));
            }
        } else {
            crate::uwp::remove_launcher(&d, &app.name);
        }
        self.reload_apps(None);
    }

    pub fn steam_state(&mut self, a: &App) -> bool {
        if let Some(v) = self.in_steam.get(&a.id()) {
            return *v;
        }
        let v = steam::has_shortcut(a);
        self.in_steam.insert(a.id(), v);
        v
    }

    /// Copy an app (version) into an AppImage or a folder of its own that runs without Pogue (see export.rs).
    pub(super) fn export(&mut self, id: &str, parent: PathBuf, include_saves: bool, net: Option<crate::netlimit::Net>, appimage: bool) {
        let Some(app) = self.apps.iter().find(|a| a.id() == id).cloned() else { return };
        let title = self.title_of(&app);
        let rt = self.rt.clone();
        if let Some(game) = app.id().strip_prefix("win:").and_then(crate::wingames::load) {
            let req = crate::export::GameRequest { game, title: title.clone(), parent, include_saves, net };
            self.jobs.queue(t!("Exporting {title}", title), move |ctx| {
                let dest = crate::export::run_game(ctx, &rt, req)?;
                ctx.ui(UiEvent::Exported(dest.clone()));
                Ok(t!("Exported to {folder}", folder = dest.display()))
            });
            return;
        }
        let other_sources = self.apps.iter().filter(|o| o.id() != app.id())
            .flat_map(|o| o.source.iter().cloned().chain(o.versions.iter().map(|v| v.source.clone())))
            .collect();
        let req = crate::export::Request { app, title: title.clone(), parent, other_sources, include_saves, net, appimage };
        self.jobs.queue(t!("Exporting {title}", title), move |ctx| {
            let dest = crate::export::run(ctx, &rt, req)?;
            ctx.ui(UiEvent::Exported(dest.clone()));
            Ok(t!("Exported to {folder}", folder = dest.display()))
        });
    }

    /// Pack an app (version) into an .appx file again (see appx.rs). It only reads, so it runs beside other jobs.
    pub(super) fn export_appx(&mut self, id: &str, dest: PathBuf, frameworks: bool) {
        let Some(app) = self.apps.iter().find(|a| a.id() == id).cloned() else { return };
        let title = self.title_of(&app);
        let dest = if dest.extension().is_none() { dest.with_extension("appx") } else { dest };
        let req = crate::appx::Request { app, title: title.clone(), dest, frameworks };
        self.jobs.spawn(t!("Packing {title} into an .appx", title), move |ctx| {
            let dest = crate::appx::run(ctx, req)?;
            ctx.ui(UiEvent::ExportedAppx(dest.clone()));
            Ok(t!("Saved {file}", file = dest.display()))
        });
    }

    pub fn toggle_steam(&mut self, a: &App) {
        let title = self.title_of(a);
        let r = if self.steam_state(a) { steam::remove(a).map(|_| t!("Removed from Steam.").to_string()) }
                else { steam::add(a).map(|n| if n > 1 {
                    tn!(n, "Added {title} to Steam for {n} Steam user: it shows in the library when Steam starts.",
                        "Added {title} to Steam for {n} Steam users: it shows in the library when Steam starts.", title)
                } else {
                    t!("Added {title} to Steam: it shows in the library when Steam starts.", title)
                }) };
        match r {
            Ok(m) => self.banner(About::Of("steam", a.id()), Level::Info, m),
            Err(e) => self.banner(About::Of("steam", a.id()), Level::Warning, e),
        }
        self.in_steam.remove(&a.id());
    }

    /// Framework packages an app depends on that the shared store lacks (the set-up downloads the public ones, so
    /// what's left needs importing from a Windows PC), and mrt100.dll for .NET Native apps when the Wine build
    /// doesn't have its own (before wine-uwp 11.23-uwp12).
    pub fn missing_frameworks(&self, a: &App) -> Vec<String> {
        lately(&self.ctx, ("frameworks", &a.settings_file), || self.find_missing_frameworks(a))
    }

    fn find_missing_frameworks(&self, a: &App) -> Vec<String> {
        if a.dependencies.is_empty() {
            return Vec::new();
        }
        let store = paths::uwp_data().join("frameworks");
        let have: Vec<String> = std::fs::read_dir(&store).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        let mut out: Vec<String> = a.dependencies.iter()
            .filter(|d| apps::framework_needed(d))
            // a Windows Phone 8.1 app's phone build of a framework (Microsoft.VCLibs.120.00.Phone) is the same
            // runtime as the PC's, which wine-pogue links instead (uwptool.py's framework_lookup)
            .filter(|d| { let d = d.strip_suffix(".Phone").unwrap_or(d);
                          !have.iter().any(|h| h.starts_with(&format!("{d}_")) && !h.ends_with(".tmp")) })
            .cloned().collect();
        if a.dependencies.iter().any(|d| d.starts_with("Microsoft.NET.Native.Runtime.")) && !store.join("system/mrt100.dll").exists()
            && !self.rt.has_builtin("mrt100.dll") {
            out.push("mrt100.dll".into());
        }
        out
    }

    pub fn latest_log(&self, a: &App) -> Option<(PathBuf, Option<PathBuf>)> {
        lately(&self.ctx, ("log", &a.settings_file), || apps::latest_log(&if a.is_uwp() { paths::uwp_logs() } else { play::own_logs() }, a))
    }

    pub fn options_for(&mut self, a: &App) -> &mut (PathBuf, AppOptions, AppOptions) {
        if self.options.as_ref().map(|(p, _, _)| p != &a.settings_file).unwrap_or(true) {
            let mut o = crate::export::app_options(&self.rt, a);
            // phone mode is wine-pogue's own choice for phone apps (twinapi.appcore reads their manifest)
            o.phone_default = a.kind.as_deref().is_some_and(|k| k.starts_with("Windows 10 Mobile") || k.starts_with("Windows Phone"));
            self.options = Some((a.settings_file.clone(), o.clone(), o));
        }
        self.options.as_mut().unwrap()
    }

    pub fn scan_existing(&mut self) {
        let mut known: Vec<PathBuf> = Vec::new();
        for a in &self.apps {
            known.extend(a.source.clone());
            known.extend(a.versions.iter().map(|v| v.source.clone()));
        }
        let set_up: Vec<String> = self.apps.iter().map(|a| a.name.clone()).collect();
        self.jobs.spawn(t!("Looking for games on this PC").to_string(), move |ctx| {
            ctx.step(t!("Looking in ~/Games and Lutris's prefixes"));
            let found = install::scan_existing(&known, &set_up);
            let n = found.len();
            ctx.ui(UiEvent::FoundExisting(found));
            Ok(tn!(n, "{n} found", "{n} found"))
        });
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        self.open_paths(dropped);
    }

    /// Several things opened at once (dropped, or given to Pogue together): each its own game. The Windows games' programs
    /// and folders are offered together in one window; packages are set up (or asked about) one after another.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>) {
        // (a folder can be large, or on a slow disk: it is looked through on the side)
        let folders: Vec<PathBuf> = paths.iter().filter(|p| p.is_dir()).cloned().collect();
        if folders.is_empty() {
            return self.open_looked(paths);
        }
        let ctx = self.jobs.ctx();
        std::thread::spawn(move || {
            let seen = folders.into_iter().map(|p| (p.clone(), std::panic::catch_unwind(|| crate::consoles::detect::look(&p)).unwrap_or(crate::consoles::detect::Seen::Other))).collect();
            ctx.ui(UiEvent::Looked { paths, seen });
        });
    }

    fn open_looked(&mut self, paths: Vec<PathBuf>) {
        if paths.len() < 2 {
            paths.into_iter().for_each(|p| self.open_path(p));
            return;
        }
        // Android games are installed in one go
        let (android, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_file() && crate::android::is_game_file(p));
        if !android.is_empty() {
            self.add_android(android);
        }
        let mut paths = paths;
        self.take_console_games(&mut paths);
        let mut rows = Vec::new();
        let mut rest = Vec::new();
        for p in paths {
            if crate::bundle::is_bundle(&p) {
                rest.push(p);
                continue;
            }
            // a whole Windows, asked about on its own
            let os = (p.is_dir() && crate::guestos::detect_folder(&p).is_some()) || (crate::guestos::maybe_disk_image(&p) && crate::guestos::detect_image(&p).is_some())
                || crate::guestsetup::detect_media(&p).is_some();
            let r = if os { Vec::new() } else { self.windows_rows(&p) };
            if r.is_empty() {
                rest.push(p);
            } else {
                rows.extend(r);
            }
        }
        match rows.len() {
            0 => {}
            1 => rest.insert(0, rows.remove(0).path),
            _ => self.ask(Dialog::AddMany { rows, launcher: self.settings.install_launcher }),
        }
        for p in rest {
            self.open_path(p);
        }
    }

    /// Show a question now, or once the one open (and those waiting before it) are answered.
    pub(super) fn ask(&mut self, d: Dialog) {
        if self.dialog.is_none() {
            self.dialog = Some(d);
        } else {
            self.asks.push_back(d);
        }
    }
}

impl eframe::App for Gui {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        mirror::input(ctx, raw);
        theme::letters(ctx, raw);
        let_go_of_the_pointer(ctx, raw);
        self.release_lost_buttons(ctx, raw);
        self.pad_input(ctx, raw);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        ipc::window_gone(&self.ipc_rx);
        // Android isn't left running for an install Pogue is closed in the middle of
        crate::android::stop_unfinished();
        // a test's screenshot leaves the player's window size alone
        if std::env::var_os("POGUE_TEST_SCREENSHOT").is_some() {
            return;
        }
        if let Some(s) = self.window_size {
            self.settings.window_size = Some(s);
        }
        if let Some((p, ppp)) = self.window_pos {
            self.settings.window_pos = Some(p);
            self.settings.window_ppp = Some(ppp);
        }
        self.settings.save();
        if STAY.load(std::sync::atomic::Ordering::SeqCst) {
            self.hub.hand_over();
            self.hand_over_updates();
        } else {
            self.hub.end();
        }
        if self.hub.visiting().is_some() {
            // (they are told)
            self.hub.leave();
            std::thread::sleep(Duration::from_millis(700));
        }
        // (its owner's desk is told)
        self.arcade = None;
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        touch_mode(ctx);
        fonts::waiting(ctx);
        // (what was just done may have changed what lately() keeps)
        let acted = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. } |
            egui::Event::PointerButton { pressed: false, .. } | egui::Event::WindowFocused(true))));
        if acted {
            look_again(ctx);
        }
        if self.frames == 2 {
            crate::focus::started();
        }
        if let Some(first) = self.to_empty.take() {
            ctx.memory_mut(|m| m.request_focus(first));
        }
        let (inner, outer, ppp, maximized, fullscreen) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.native_pixels_per_point, v.maximized.unwrap_or(false), v.fullscreen.unwrap_or(false))
        });
        if let (Some(r), false, false) = (inner, maximized, fullscreen) {
            self.window_size = Some([r.width().round(), r.height().round()]);
        }
        if let (Some(r), false, false) = (outer, maximized, fullscreen) {
            self.window_pos = Some(([r.min.x.round(), r.min.y.round()], ppp.unwrap_or(1.0)));
        }
        self.fullscreen = fullscreen;
        self.maximized = maximized;
        self.window_state(ctx, maximized, fullscreen);
        self.poll();
        self.nearby_poll(ctx);
        if self.arcade_frame(ctx) {
            self.pictures.tidy(ctx);
            self.frames += 1;
            self.test_shot(ctx);
            return;
        }
        // the focus moved since the last frame (Tab, the arrows, a click): scroll areas bring it into view (in_view)
        let focus = ctx.memory(|m| m.focused());
        let moved = focus.is_some() && focus != self.last_focus;
        self.last_focus = focus;
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(FOCUS_MOVED), moved));
        self.ease_shade(ctx);
        // (looking which pictures are there)
        let art = self.selected_app().filter(|_| self.settings.backdrop_art)
            .and_then(|a| lately(ctx, ("backdrop", &a.wide_image, &a.splash_image), || backdrop::source(a)));
        self.art.update(ctx, art, self.wake());
        self.nav_keys(ctx);
        self.handle_checks();
        self.handle_drops(ctx);
        self.top_bar(ctx);
        self.output_window(ctx);
        self.sidebar(ctx);
        self.location_poll();
        if self.settings.live_tiles {
            self.tiles.tick(&self.apps, self.settings.tile_web);
        }
        self.tile_wake = f64::MAX;
        let library_rect = ctx.available_rect();
        self.library(ctx);
        self.notices(ctx, library_rect);
        // live tiles move again (or a scheduled notification comes) in a while: slides draw every frame
        if self.settings.live_tiles {
            let next = self.tiles.next_change_in().map(|s| s.max(0) as f64 + 0.5).unwrap_or(f64::MAX).min(self.tile_wake).min(30.0);
            if next <= 0.0 {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(next));
            }
        }
        // a modal shown from the very first frames, while the window is still being sized, stays invisible
        self.frames += 1;
        // for testing: the notice a game's last failed run gives (POGUE_TEST_CRASH=<package name>), once the library is read
        if self.frames > 5 && !self.apps.is_empty() {
            if let Ok(key) = std::env::var("POGUE_TEST_CRASH") {
                std::env::remove_var("POGUE_TEST_CRASH");
                let r = play::record(&key);
                let title = self.apps.iter().find(|a| a.play_key() == key).map(|a| self.title_of(a)).unwrap_or_else(|| key.clone());
                self.failure_notice(&key, &r, &title);
            }
        }
        // for testing: a console's dialog (POGUE_TEST_DIALOG=bios, folders, or remove, several, earlier, export, play or details for the game selected)
        if self.frames > 10 && std::env::var_os("POGUE_TEST_SELECT").is_none() {
            if let Ok(which) = std::env::var("POGUE_TEST_DIALOG") {
                std::env::remove_var("POGUE_TEST_DIALOG");
                self.test_console_dialog(&which);
            }
        }
        self.test_shot(ctx);
        // the first start's choices stay on screen while wine-pogue downloads: they show its progress themselves
        let welcome = matches!(self.dialog, Some(Dialog::Welcome(_) | Dialog::Tutorial(_)));
        if self.frames > 5 && self.updating() && !welcome {
            self.update_overlay(ctx);
        } else if self.frames > 5 {
            self.dialogs(ctx);
        } else {
            ctx.request_repaint();
        }
        self.close_beside_dialog(ctx);
        if self.frames > 5 {
            self.net_poll(ctx);
            self.net_windows(ctx);
            self.family_windows(ctx);
            self.nearby_test(ctx);
        }
        self.focus_ring(ctx);
        self.pictures.tidy(ctx);
        // last, so its resize pointer wins over what the widgets under it asked for
        self.window_edges(ctx);
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            let screen = ctx.screen_rect();
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            p.rect_filled(screen, 0.0, egui::Color32::from_black_alpha(170));
            let mut job = egui::text::LayoutJob::simple(t!("Drop a package, a Windows, DOS, Linux, Android or console game or installer, a folder or a disc image to add it").into(),
                                                        egui::FontId::new(theme::HEADING, fonts::title_family()), egui::Color32::WHITE, screen.width() - 64.0);
            job.halign = egui::Align::Center;
            let text = p.layout_job(job);
            p.galley(screen.center() - egui::vec2(0.0, text.size().y / 2.0), text, egui::Color32::WHITE);
        }
        ctx.request_repaint_after(Duration::from_millis(if self.jobs.busy() || !self.starting.is_empty() { 250 } else { 1000 }));
    }
}

impl Gui {
    /// For testing: a screenshot of the window to a PNG file once the library has settled (POGUE_TEST_SCREENSHOT=<file>,
    /// with POGUE_TEST_SELECT=<game id> to select a game first, after POGUE_TEST_DELAY seconds, 5 unless told), then Pogue closes
    fn test_shot(&mut self, ctx: &egui::Context) {
        if let Ok(file) = std::env::var("POGUE_TEST_SCREENSHOT") {
            if let Ok(id) = std::env::var("POGUE_TEST_SELECT") {
                if self.apps.iter().any(|a| a.id() == id) {
                    self.selected = Some(id);
                    std::env::remove_var("POGUE_TEST_SELECT");
                }
            }
            let shot = ctx.input(|i| i.raw.events.iter().find_map(|e| match e { egui::Event::Screenshot { image, .. } => Some(image.clone()), _ => None }));
            if let Some(img) = shot {
                let _ = image::save_buffer(&file, img.as_raw(), img.width() as u32, img.height() as u32, image::ExtendedColorType::Rgba8);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.opened.elapsed() > Duration::from_secs(std::env::var("POGUE_TEST_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(5))
                && self.frames % 30 == 1 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            ctx.request_repaint();
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        // the controls along the top, left to right, for moving along them with the arrows (nav.rs)
        let mut items: Vec<(f32, egui::Id)> = Vec::new();
        let was_focused = ctx.memory(|m| m.focused());
        let dark = ctx.style().visuals.dark_mode;
        let fill = theme::colours(dark).bar;
        #[cfg(feature = "dev")]
        let fill = tint::mix(dev::bar(dark), fill, 0.15);
        let frame = egui::Frame::default().inner_margin(theme::BAR_PAD).fill(fill);
        let mut foot = None;
        let top = egui::TopBottomPanel::top("top").frame(frame).show_separator_line(false).show(ctx, |ui| {
            // a darker band along the bar's foot, under its controls, sized once they're laid out (below)
            foot = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
            // the bar as it was last frame: the part between its controls moves the window
            self.title_bar_drag(ui, self.top_rect);
            ui.spacing_mut().item_spacing.x = theme::BAR_GAP;
            ui.spacing_mut().button_padding.x = 12.0;
            // as the window narrows, List/Grid go first, then the sort, the zoom and the reload button (measured last time: below)
            let row = ui.available_width();
            let mut show = [true; 4];
            let mut need = self.bar_base + self.bar_widths.iter().sum::<f32>();
            for i in 0..4 {
                if need <= row {
                    break;
                }
                show[i] = false;
                need -= self.bar_widths[i];
            }
            // with all of them hidden, the search gives some of its room (the window can be 800 wide)
            // (PogueDev's sign needs room too: in a narrow window it is there instead of the name)
            let narrow = paths::DEV && row < 960.0;
            let most = if narrow { 130.0 } else { SEARCH_WIDTH };
            let search_w = if show[3] { most } else { (SEARCH_WIDTH + row - self.bar_base).clamp(SEARCH_WIDTH - SEARCH_GIVES, most) };
            let mut measured = [None::<f32>; 4];
            let (mut left_end, mut right_start, mut row_rect) = (0.0, 0.0, egui::Rect::NOTHING);
            ui.horizontal(|ui| {
                row_rect = ui.max_rect();
                // the logo is a little higher than the controls, without making the bar any higher
                let (slot, _) = ui.allocate_exact_size(egui::vec2(38.0, theme::HIGH), egui::Sense::hover());
                egui::Image::new(egui::load::SizedTexture::new(self.logo.id(), egui::Vec2::splat(42.0)))
                    .paint_at(ui, egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(42.0)));
                if !narrow {
                    ui.label(egui::RichText::new(paths::NAME).title().size(theme::TITLE));
                }
                #[cfg(feature = "dev")]
                dev::sign(ui);
                ui.add_space(8.0);
                let search = ui.add(egui::TextEdit::singleline(&mut self.search).id(egui::Id::new(SEARCH_ID)).hint_text(search_hint(ui, search_w))
                    .desired_width(search_w).roomy());
                text_nav_with(ui, &search, &self.search, true);
                items.push((search.rect.left(), search.id));
                if show[2] {
                    let x = ui.cursor().min.x;
                    self.zoom_control(ui, &mut items);
                    measured[2] = Some(ui.cursor().min.x - x);
                }
                self.filter_control(ui, &mut items, was_focused);
                left_end = ui.cursor().min.x;
                // Enter leaves the search for the results (a single-line field lets go of the focus on Enter by itself);
                // Down does too (nav.rs)
                if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.back_to_games();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut item = |r: &egui::Response| items.push((r.rect.left(), r.id));
                    // (none of them for the owner of a computer in arcade mode: it fills the screen, and `owner_bar` closes it)
                    if self.arcade.is_none() {
                        let r = close_button(ui, t!("Close Pogue"));
                        item(&r);
                        self.close_rect = r.rect;
                        if r.clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        // the window's own buttons, as a frame has them (maximising means nothing while fullscreen), and
                        // fullscreen apart to their left
                        let r = ui.add_enabled_ui(!self.fullscreen, |ui| maximise_button(ui, self.maximized)).inner;
                        item(&r);
                        if r.clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!self.maximized));
                        }
                        let r = minimise_button(ui);
                        item(&r);
                        if r.clicked() {
                            self.minimise(ui.ctx());
                        }
                        ui.add_space(6.0);
                        let r = fullscreen_button(ui, self.fullscreen);
                        item(&r);
                        if r.clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!self.fullscreen));
                        }
                    }
                    let r = sidebar_button(ui, !self.settings.sidebar_hidden);
                    item(&r);
                    if r.clicked() {
                        self.toggle_sidebar();
                    }
                    if self.arcade.is_none() {
                        let r = self.nearby_button(ui);
                        item(&r);
                        if r.clicked() {
                            self.open_nearby(None);
                        }
                    }
                    let r = settings_button(ui);
                    item(&r);
                    if r.clicked() {
                        self.dialog = Some(Dialog::Settings { section: 0 });
                    }
                    if show[3] {
                        let r = if self.folders_looking() {
                            shade::turning(ui, None).on_hover_text(t!("Looking for new games"))
                        } else {
                            let r = ui.button("⟳").on_hover_text(t!("Read the library again, and look for new games in your folders (F5)"));
                            measured[3] = Some(r.rect.width() + ui.spacing().item_spacing.x);
                            r
                        };
                        item(&r);
                        if r.clicked() {
                            self.read_again();
                        }
                    }
                    let can_install = self.rt.installed();
                    let install_id = self.install_id;
                    let r = ui.add_enabled_ui(can_install, |ui| {
                        ui.menu_button(t!("+ Install"), |ui| {
                            theme::menu(ui);
                            let first = ui.button(t!("From a package file (.appx, .msix, bundles)…"));
                            // opened from the keyboard or a controller: into the menu
                            if was_focused.is_some() && was_focused == install_id {
                                first.request_focus();
                            }
                            if first.clicked() {
                                self.pick(Pick::Package);
                                ui.close_menu();
                            }
                            if ui.button(t!("From a package folder…")).clicked() {
                                self.pick(Pick::Folder);
                                ui.close_menu();
                            }
                            if ui.button(t!("From a disc image (.iso, .cue/.bin, .mdf, .nrg…)…")).clicked() {
                                self.pick(Pick::Iso);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button(t!("A Windows game: run its installer (.exe, .msi)…")).clicked() {
                                self.pick(Pick::WinInstaller);
                                ui.close_menu();
                            }
                            if ui.button(t!("A Windows game: its installed folder…")).clicked() {
                                self.pick(Pick::WinFolder);
                                ui.close_menu();
                            }
                            if ui.button(t!("A Windows game: its program (.exe)…")).clicked() {
                                self.pick(Pick::WinProgram);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button(t!("An Android game (.apk, .xapk, .apks, .apkm)…")).clicked() {
                                self.pick(Pick::Android);
                                ui.close_menu();
                            }
                            if ui.button(t!("A console game: its file, disc image or package…")).clicked() {
                                self.pick(Pick::ConsoleFile);
                                ui.close_menu();
                            }
                            if ui.button(t!("Console games: a folder with one or more…")).clicked() {
                                self.pick(Pick::ConsoleFolder);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button(t!("Old Windows from a folder: setup disk files, a CD's files or an installed Windows…"))
                                .on_hover_text(t!("Pick a folder with Windows 3.x, 95, 98 or ME in it: its setup disks' files copied together, its CD's files, or the C: folder of an installed one.")).clicked() {
                                self.pick(Pick::OsFolder);
                                ui.close_menu();
                            }
                            if ui.button(t!("Old Windows from an image file: a CD (.iso), floppy (.img) or hard disk image…"))
                                .on_hover_text(t!("Pick one file: a CD image, the first setup floppy's image, or a hard disk image with Windows on it.")).clicked() {
                                self.pick(Pick::OsFile);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button(t!("Look for games already on this PC")).clicked() {
                                self.scan_existing();
                                ui.close_menu();
                            }
                            if self.arcade.is_none() && ui.button(t!("From another computer in your home…")).clicked() {
                                self.open_family();
                                ui.close_menu();
                            }
                        }).response
                    }).inner;
                    let r = r.on_disabled_hover_ui(|ui| { ui.label(self.why_no_install()); });
                    self.install_id = Some(r.id);
                    let mut item = |r: &egui::Response| items.push((r.rect.left(), r.id));
                    item(&r);
                    let mut v = self.settings.view;
                    let mut s = self.settings.sort;
                    if show[0] {
                        let x = ui.min_rect().left();
                        ui.separator();
                        item(&ui.selectable_value(&mut v, crate::settings::ViewMode::List, t!("List")));
                        item(&ui.selectable_value(&mut v, crate::settings::ViewMode::Grid, t!("Grid")));
                        measured[0] = Some(x - ui.min_rect().left());
                    }
                    if show[1] {
                        let x = ui.min_rect().left();
                        let sort_id = self.sort_id;
                        let r = egui::ComboBox::from_id_salt("sort").selected_text(match s {
                            crate::settings::SortBy::Name => t!("Name"),
                            crate::settings::SortBy::LastPlayed => t!("Last opened"),
                            crate::settings::SortBy::PlayTime => t!("Play time"),
                        }).width(118.0).list(ui, |ui| {
                            let choices = [(crate::settings::SortBy::Name, t!("Name")), (crate::settings::SortBy::LastPlayed, t!("Last opened")),
                                           (crate::settings::SortBy::PlayTime, t!("Play time"))];
                            let current = s;
                            for (v, text) in choices {
                                let r = ui.selectable_value(&mut s, v, text);
                                // opened from the keyboard or a controller: onto the current choice
                                if v == current && was_focused.is_some() && was_focused == sort_id {
                                    r.request_focus();
                                }
                            }
                        }).response;
                        self.sort_id = Some(r.id);
                        item(&r);
                        measured[1] = Some(x - ui.min_rect().left());
                    }
                    right_start = ui.min_rect().left();
                    if v != self.settings.view || s != self.settings.sort {
                        self.settings.view = v;
                        self.settings.sort = s;
                        self.settings.save();
                    }
                });
            });
            // what always shows: the row's controls less those that can hide, and a gap between the two sides
            for i in 0..4 {
                if let Some(w) = measured[i] {
                    self.bar_widths[i] = w;
                }
            }
            let gap = ui.spacing().item_spacing.x * 2.0;
            let used = (left_end - row_rect.left()) + (row_rect.right() - right_start) + gap;
            // (as if the search were its full width)
            let base = used - measured.iter().flatten().sum::<f32>() + (SEARCH_WIDTH - search_w);
            if (base - self.bar_base).abs() > 0.5 {
                self.bar_base = base;
                ui.ctx().request_repaint();
            }
            // no narrower than the bar with everything hidden that can be (the panel's margins either side)
            let min = (self.bar_base - SEARCH_GIVES + ctx.screen_rect().width() - row).ceil();
            if (min - self.bar_min_sent).abs() > 0.5 {
                self.bar_min_sent = min;
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(min, 480.0)));
            }
        });
        self.top_rect = top.response.rect;
        if let Some((painter, idx)) = foot {
            // a deep shade of the bar's own colour (the selected game's), never black
            let deep = tint::mix(fill, egui::Color32::BLACK, if ctx.style().visuals.dark_mode { 0.45 } else { 0.25 });
            painter.set(idx, shade::bar_foot(top.response.rect, deep));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.top_items = items.into_iter().map(|(_, id)| id).collect();
    }

    /// A dialog takes every click beside it, but the window can still be closed, as with the desktop's own way.
    fn close_beside_dialog(&self, ctx: &egui::Context) {
        let Some(dialog) = ctx.memory(|m| m.top_modal_layer()) else { return };
        let at = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.primary_clicked()));
        let covers = |p| ctx.memory(|m| m.area_rect(dialog.id)).is_some_and(|r| r.contains(p));
        // (a list that is open over the dialog has a layer of its own; the dialog's own is everywhere, also beside it)
        if at.is_some_and(|p| self.arcade.is_none() && self.close_rect.contains(p) && ctx.layer_id_at(p) == Some(dialog) && !covers(p)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Anything to show under the top bar (what banners_ui shows).
    fn has_banners(&self) -> bool {
        // (wine-pogue's download or update shows in the Updating popup only)
        (!self.rt.installed() && !self.rt.managed()) || !self.missing_deps.is_empty() || !self.banners.is_empty() || self.ready_shows() || self.is_giving()
    }

    /// The notices, floating over the foot of the library (`area`): they never move the library or the sidebar.
    fn notices(&mut self, ctx: &egui::Context, area: egui::Rect) {
        self.notices_high = 0.0;
        if !self.has_banners() {
            return;
        }
        let width = (area.width() - 32.0).clamp(200.0, ready::CARD);
        // over the panels, under the dialogs (egui's modals and windows are in the foreground)
        let r = egui::Area::new(egui::Id::new("notices")).order(egui::Order::Middle)
            .pivot(egui::Align2::CENTER_BOTTOM).fixed_pos(egui::pos2(area.center().x, area.bottom() - 16.0))
            .show(ctx, |ui| {
                ui.set_width(width);
                // (the first start's screens have it in them)
                if !matches!(self.dialog, Some(Dialog::Welcome(_) | Dialog::Tutorial(_))) && !self.updating() {
                    self.ready_card(ui);
                }
                self.giving_ui(ui);
                self.banners_ui(ui);
            });
        self.notices_high = r.response.rect.height();
    }

    fn folder_unusable(&self) -> String {
        match runtime::usable_folder(&self.rt.dir) {
            Err(e) => t!("{e}. To go back to the wine-pogue Pogue downloads, open Settings, Updates.", e),
            Ok(()) => t!("The wine-pogue folder {folder} can't be used. To go back to the wine-pogue Pogue downloads, open Settings, Updates.", folder = self.rt.dir.display()),
        }.into()
    }

    /// Why nothing can be installed while there is no wine-pogue.
    fn why_no_install(&self) -> String {
        if !self.rt.managed() {
            return self.folder_unusable();
        }
        if self.runtime_job.is_some() {
            return t!("wine-pogue is still being set up: this works once it's ready.").into();
        }
        let none = t!("wine-pogue isn't installed yet.");
        match missing_text(self.missing_deps.iter().filter(|m| m.for_runner())) {
            Some(missing) => format!("{none}\n{missing}"),
            None => none.into(),
        }
    }

    fn banners_ui(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        if !self.rt.installed() && !self.rt.managed() {
            let text = self.folder_unusable();
            banner_frame(ui, Level::Warning, |ui| { ui.label(text); });
        }
        if !self.missing_deps.is_empty() {
            let required = self.missing_deps.iter().any(|m| m.required);
            let missing = missing_text(self.missing_deps.iter()).unwrap_or_default();
            let cmd = deps::install_command(&self.missing_deps);
            let mut dismiss = false;
            banner_frame(ui, if required { Level::Error } else { Level::Warning }, |ui| {
                ui.label(missing);
                if let Some(c) = &cmd {
                    ui.horizontal(|ui| {
                        ui.label(t!("Install with:"));
                        ui.code(c);
                        if ui.button(t!("Copy")).clicked() {
                            ui.ctx().copy_text(c.clone());
                        }
                        if ui.button(t!("Check again")).clicked() {
                            dismiss = true;
                        }
                    });
                }
            });
            if dismiss {
                self.missing_deps = deps::check();
            }
        }
        let mut remove = None;
        let mut act = None;
        // the countdown takes the real time between frames: frames come every 250 ms while it counts, where egui's
        // stable_dt is a sixtieth of a second, so 10 seconds took minutes
        let (now, dt, focused, clicked) = ui.input(|i| (i.time, i.unstable_dt.min(1.0), i.viewport().focused.unwrap_or(true), i.pointer.primary_clicked()));
        let mut animating = false;
        let mut counting = false;
        for (i, b) in self.banners.iter_mut().enumerate() {
            if let Some(since) = b.closing {
                // fading and sinking out of sight: drawn shifted down inside a shrinking, clipped space
                let t = ((now - since) / BANNER_SLIDE).clamp(0.0, 1.0) as f32;
                let t = 1.0 - (1.0 - t) * (1.0 - t);
                if t >= 1.0 || b.height <= 0.0 {
                    remove.get_or_insert(i);
                    continue;
                }
                animating = true;
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), b.height * (1.0 - t)), egui::Sense::hover());
                let full = egui::Rect::from_min_size(rect.min + egui::vec2(0.0, b.height * t * 0.5), egui::vec2(rect.width(), b.height));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(egui::Layout::top_down(egui::Align::Min)));
                child.set_clip_rect(rect.intersect(ui.clip_rect()));
                child.set_opacity(1.0 - t);
                child.disable();
                banner_frame(&mut child, b.level, |ui| { ui.add(egui::Label::new(&b.text).wrap()); });
                continue;
            }
            // a job still running: its step and progress, live
            let job = b.job.as_ref().and_then(|(id, _)| self.jobs.list.iter().find(|j| j.id == *id))
                .filter(|j| matches!(j.state, JobState::Queued | JobState::Running));
            // info and warnings close by themselves, a job's once it has finished (green); errors and what waits stay
            if focused && b.level != Level::Error && !b.stays && job.is_none() {
                b.shown += dt;
                counting = true;
                if b.shown >= BANNER_SECONDS {
                    b.closing = Some(now);
                }
            }
            let top = ui.cursor().top();
            let mut pressed = false;
            let output = b.output.filter(|id| self.jobs.list.iter().any(|j| j.id == *id && !j.lines.is_empty()));
            banner_frame(ui, b.level, |ui| {
                // the buttons first, from the right, so the text wraps in the width left of them
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if close_button(ui, t!("Dismiss")).clicked() {
                            pressed = true;
                        }
                        if let Some(id) = output {
                            if ui.button(t!("Output")).clicked() {
                                act = Some((i, BannerAction::ShowOutput(id)));
                            }
                        }
                        // a job that can be stopped (a transfer to or from another Pogue)
                        if let Some(j) = job.filter(|j| j.cancel.is_some()) {
                            let asked = j.cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst));
                            if ui.add_enabled(!asked, egui::Button::new(t!("Cancel"))).clicked() {
                                act = Some((i, BannerAction::CancelJob(j.id)));
                            }
                        }
                        for (label, a) in b.actions.iter().rev() {
                            if ui.button(label).clicked() {
                                act = Some((i, a.clone()));
                                // looking at a log or backtrace leaves the notice up, so the report can still be sent
                                // (or it closed by hand); the other actions close it
                                pressed = !matches!(a, BannerAction::OpenLog(_) | BannerAction::OpenCrash(_) | BannerAction::ShowOutput(_) | BannerAction::CancelJob(_));
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| match job {
                            Some(j) => {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    // in the notice's own text colour (strong text is its buttons' dark one)
                                    let text = ui.visuals().widgets.noninteractive.fg_stroke.color;
                                    ui.horizontal(|ui| {
                                        shade::turning(ui, Some(text));
                                        ui.add(egui::Label::new(egui::RichText::new(&b.text).color(text).size(theme::LARGE)).truncate().selectable(false));
                                    });
                                    let step = match j.state {
                                        JobState::Queued => t!("Waiting for the job before it").to_string(),
                                        _ => j.step.clone(),
                                    };
                                    if !step.is_empty() && step != b.text {
                                        ui.add(egui::Label::new(step).truncate().selectable(false));
                                    }
                                    if !j.warnings.is_empty() {
                                        let n = j.warnings.len();
                                        ui.label(tn!(n, "⚠ {n} warning: see Output", "⚠ {n} warnings: see Output"));
                                    }
                                });
                            }
                            None => {
                                ui.add(egui::Label::new(&b.text).wrap().selectable(false));
                            }
                        });
                    });
                });
                // (as wide as the notice, under its buttons: a light fill on a see-through track)
                if let Some(j) = job.filter(|j| j.state == JobState::Running) {
                    let text = ui.visuals().widgets.noninteractive.fg_stroke.color;
                    ui.visuals_mut().extreme_bg_color = egui::Color32::from_black_alpha(70);
                    ui.add_space(6.0);
                    ui.add(theme::progress(ui, j.progress.unwrap_or(0.0)).fill(text.gamma_multiply(0.85)));
                }
            });
            b.height = ui.cursor().top() - top;
            let area = egui::Rect::from_min_max(egui::pos2(ui.min_rect().left(), top), egui::pos2(ui.max_rect().right(), ui.cursor().top()));
            let hovered = ui.rect_contains_pointer(area);
            if hovered {
                b.shown = b.shown.min(BANNER_SECONDS - 2.0); // not while it is being read
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            // a click anywhere on it closes it (its buttons do their own thing first); a running job's only with its ✕
            if pressed || (hovered && clicked && act.is_none() && job.is_none() && !b.stays) {
                b.closing = Some(now);
                animating = true;
            }
        }
        if animating {
            ui.ctx().request_repaint();
        } else if counting {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        // (first: what is done below may change what there is)
        if let Some(i) = remove {
            self.banners.remove(i);
        }
        if let Some((_, a)) = act {
            match a {
                BannerAction::OpenLog(p) | BannerAction::OpenCrash(p) | BannerAction::OpenFolder(p) => util::open_path(&p),
                BannerAction::UpdateAll => self.update_all_waiting(),
                BannerAction::RetryChecks => {
                    self.asked_others = false;
                    self.start_checks(true)
                }
                BannerAction::ShowOutput(id) => self.output_job = Some(id),
                BannerAction::CancelJob(id) => self.jobs.cancel(id),
                BannerAction::Nearby => self.open_nearby(None),
                BannerAction::Family => self.open_family(),
                BannerAction::Decline(room) => self.decline(&room),
                BannerAction::SubmitReport(app, log) => {
                    let wine = self.rt.wine_version().unwrap_or_else(|| "?".into());
                    crate::crash_report::submit(&app, &wine, &log);
                    // sent once: the button goes, and whether it arrived is never shown
                    for b in &mut self.banners {
                        b.actions.retain(|(_, x)| !matches!(x, BannerAction::SubmitReport(_, l) if *l == log));
                    }
                    self.banner(About::Topic("report"), Level::Info, t!("Thanks: the crash report has been sent."));
                }
            }
        }
    }
}

/// What of the host's tools is missing and what each is for; None: nothing.
fn missing_text<'a>(missing: impl Iterator<Item = &'a deps::Missing>) -> Option<String> {
    let names: Vec<String> = missing.map(|m| t!("{what} ({why})", what = m.what, why = m.why).into()).collect();
    (!names.is_empty()).then(|| t!("Missing on this PC: {list}.", list = names.join("; ")).into())
}

pub fn banner_frame(ui: &mut egui::Ui, level: Level, add: impl FnOnce(&mut egui::Ui)) {
    let (fill, edge, text) = theme::banner(ui, level);
    let dark = ui.visuals().dark_mode;
    egui::Frame::default().fill(fill).stroke(egui::Stroke::new(1.0, edge)).inner_margin(theme::CARD_PAD)
        .corner_radius(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        // its text bright on its colour; its buttons light, with their text (and the close cross) in the notice's dark colour
        let deep = if dark { fill } else { tint::mix(edge, egui::Color32::BLACK, 0.5) };
        let (rest, hover) = if dark { (tint::mix(fill, egui::Color32::WHITE, 0.78), tint::mix(fill, egui::Color32::WHITE, 0.9)) }
                            else { (tint::mix(fill, egui::Color32::WHITE, 0.6), egui::Color32::WHITE) };
        fonts::use_medium(ui);
        let w = &mut ui.visuals_mut().widgets;
        w.noninteractive.fg_stroke.color = text;
        for (v, bg) in [(&mut w.inactive, rest), (&mut w.hovered, hover), (&mut w.active, hover)] {
            v.weak_bg_fill = bg;
            v.bg_fill = bg;
            v.fg_stroke.color = deep;
            v.bg_stroke = egui::Stroke::NONE;
        }
        add(ui)
    });
    ui.add_space(4.0);
}

/// The mouse pointer over a game's windows (wine-pogue's WINE_POINTER).
pub(super) fn pointer_choice(ui: &mut egui::Ui, p: &mut crate::apps::Pointer) {
    // radio buttons, not a list: this is in the right-click menu too, which a list's popup would close
    theme::choices(ui, t!("Mouse pointer"), t!("Over the game's windows. Hidden until the mouse moves: it shows when you \
            move or click the mouse, and hides again after a few seconds, so it isn't left over the picture while you \
            play with a controller."), |ui| {
        for c in crate::apps::Pointer::ALL {
            theme::radio(ui, p, c, crate::i18n::tr(c.label()));
        }
    });
}

/// What a game may reach: None is as in Settings (`all`), or as `suggested` for it. Whether it changed.
pub(super) fn net_choice(ui: &mut egui::Ui, own: &mut Option<crate::netlimit::Net>, suggested: Option<crate::netlimit::Net>, all: crate::netlimit::Net) -> bool {
    use crate::netlimit::Net;
    let before = *own;
    // (radio buttons for the same reason)
    theme::choices(ui, t!("Network"), t!("What the game can reach, from its next start."), |ui| {
        let level = crate::i18n::tr(suggested.unwrap_or(all).label());
        theme::radio(ui, own, None, if suggested.is_some() { t!("As suggested for this game ({level})", level) } else { t!("As in Settings ({level})", level) });
        for n in Net::ALL {
            theme::radio(ui, own, Some(n), crate::i18n::tr(n.label())).on_hover_text(crate::i18n::tr(n.about()));
        }
    });
    *own != before
}

impl Gui {
    /// A game that its launcher starts, while games are limited in Settings: this one can't be.
    pub(super) fn launcher_unlimited(&self, a: &App) -> bool {
        self.settings.games_net != crate::netlimit::Net::Internet && a.other.as_ref().is_some_and(|g| g.source.is_launcher())
    }

    pub(super) fn net_anyway_ui(&mut self, ui: &mut egui::Ui, a: &App) {
        let (id, launcher) = (a.id(), a.other.as_ref().map_or("", |g| crate::i18n::tr(g.source.label())));
        let mut on = self.settings.net_anyway.contains(&id);
        if check(ui, &mut on, t!("Start without a network limit"))
            .on_hover_text(t!("{launcher} starts this game itself, so Pogue can't limit what it reaches. Without this it doesn't start from Pogue while games are limited in Settings.", launcher)).changed() {
            if on { self.settings.net_anyway.insert(id) } else { self.settings.net_anyway.remove(&id) };
            self.settings.save();
        }
    }

    /// What a game may reach here, and what a copy of it can be kept to.
    pub(super) fn export_nets(&self, g: &crate::wingames::WinGame) -> (crate::netlimit::Net, &'static [crate::netlimit::Net]) {
        let may: &[_] = if g.kind() == crate::wingames::GameKind::Windows { &crate::netlimit::Net::ALL } else { &crate::export::WHOLE_OR_NONE };
        (g.net.unwrap_or(self.settings.net_on(crate::netlimit::On::of_game(g))), may)
    }

    /// What an exported copy begins with: the game's level here, or no network where a copy can't be kept to that.
    pub(super) fn export_net(&mut self, a: &App) -> Option<crate::netlimit::Net> {
        if let Some(g) = a.id().strip_prefix("win:").and_then(crate::wingames::load) {
            let (net, may) = self.export_nets(&g);
            return Some(if may.contains(&net) { net } else { crate::netlimit::Net::None });
        }
        a.is_uwp().then(|| {
            let all = self.settings.net_on(crate::netlimit::On::WinePogue);
            let o = &self.options_for(a).2;
            o.net.or(o.net_suggested()).unwrap_or(all)
        })
    }
}

impl Gui {
    /// A clear ring around the widget the keyboard or a controller is on (egui's own mark is faint), over everything.
    /// Maximised and fullscreen, as the window was last time: asked for again once it's shown (KDE ignores them when the
    /// window is made), and recorded as they change (a restart into an update doesn't go through on_exit).
    fn window_state(&mut self, ctx: &egui::Context, maximized: bool, fullscreen: bool) {
        if !self.window_state_asked && self.frames >= 2 {
            self.window_state_asked = true;
            if self.settings.maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
            if self.settings.fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            }
        }
        // until then the window manager may still be applying them
        if self.opened.elapsed() < Duration::from_secs(2) {
            return;
        }
        // minimised says nothing about either; fullscreen nothing about maximised
        if ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            return;
        }
        let mut changed = fullscreen != self.settings.fullscreen;
        self.settings.fullscreen = fullscreen;
        if !fullscreen {
            changed |= maximized != self.settings.maximized;
            self.settings.maximized = maximized;
        }
        if changed {
            self.settings.save();
        }
    }

    fn focus_ring(&self, ctx: &egui::Context) {
        // egui moves the focus (Tab, arrows in a dialog) at the end of the frame: one more shows where it went
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { .. }))) {
            ctx.request_repaint();
        }
        let Some(id) = ctx.memory(|m| m.focused()) else { return };
        if id == egui::Id::new(SEARCH_ID) {
            return; // a text field shows its own
        }
        let Some(r) = ctx.read_response(id) else { return };
        let rect = r.interact_rect;
        if !rect.is_positive() {
            return;
        }
        let color = ctx.style().visuals.selection.stroke.color;
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("focus_ring")));
        p.rect_stroke(rect.expand(2.0), f32::from(theme::ROUND) + 1.0, egui::Stroke::new(2.0, color), egui::StrokeKind::Outside);
    }
}

/// What the arrows need to know about a text field to leave it at its ends (see nav.rs): its length in characters, where
/// its first line ends and its last line starts, and whether Down is the field's own (the search's goes to
/// the results), and whether its text is read the other way than the interface.
#[derive(Clone, Copy, Default)]
pub struct TextInfo {
    pub len: usize,
    pub first_line_end: usize,
    pub last_line_start: usize,
    pub own_down: bool,
    pub against: bool,
}

/// Note a text field just added, so the arrows can leave it at its ends.
pub fn text_nav(ui: &egui::Ui, resp: &egui::Response, text: &str) {
    text_nav_with(ui, resp, text, false)
}

pub fn text_nav_with(ui: &egui::Ui, resp: &egui::Response, text: &str, own_down: bool) {
    let len = text.chars().count();
    let first_line_end = text.chars().position(|c| c == '\n').unwrap_or(len);
    let last_line_start = text.rfind('\n').map(|b| text[..b].chars().count() + 1).unwrap_or(0);
    ui.ctx().data_mut(|d| d.insert_temp(resp.id, TextInfo { len, first_line_end, last_line_start, own_down, against: egui::epaint::text::shaping::runs_against(text) }));
}

pub(super) const FOCUS_MOVED: &str = "focus_moved";

/// Scroll areas the arrows go through have drag_to_scroll off: its drag area takes the keyboard focus (egui's
/// Sense::drag is focusable), an invisible stop between their controls.
///
/// Lay out a scroll area's content, then scroll to the control the keyboard or a controller just moved to, if it's in
/// there. (egui scrolls to a widget that gains focus mid-frame, but the focus moved by Tab and the arrows changes
/// between frames, where egui's gained_focus never sees it.) Nested areas each bring it into their own view.
pub fn in_view<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    touch_scroll(ui);
    let r = add(ui);
    let ctx = ui.ctx().clone();
    if ctx.data(|d| d.get_temp::<bool>(egui::Id::new(FOCUS_MOVED))).unwrap_or(false) {
        if let Some(rect) = ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f)).map(|r| r.rect) {
            if ui.min_rect().contains(rect.center()) {
                ui.scroll_to_rect(rect.expand(6.0), None);
            }
        }
    }
    r
}

/// Swiping scrolls the scroll area this content ui is in, with momentum after a flick, as egui's drag_to_scroll does
/// but without its focusable drag area (see in_view). The drag area lies under the content: a tap still reaches the
/// control under the finger, a swipe scrolls, and a press that moved further than a tap (egui's max_click_dist) is no
/// click, so a swipe never changes what it started on. A tap during a flick stops it.
fn touch_scroll(ui: &mut egui::Ui) {
    let id = ui.id().with("touch-scroll");
    // (no further left than the content: egui clips only the ways an area scrolls, and what is beside it, as the sections of
    // Settings are, would lie under this and take no clicks)
    let mut area = ui.clip_rect();
    area.min.x = area.min.x.max(ui.max_rect().min.x);
    let resp = ui.interact(area, id, egui::Sense::DRAG);
    let ctx = ui.ctx().clone();
    let vel_id = id.with("velocity");
    let none = egui::style::ScrollAnimation::none();
    if resp.dragged_by(egui::PointerButton::Primary) {
        ui.scroll_with_delta_animation(ui.input(|i| i.pointer.delta()), none);
        ctx.data_mut(|d| d.remove::<egui::Vec2>(vel_id));
    } else if resp.drag_stopped() {
        let v = ui.input(|i| i.pointer.velocity());
        if v.length() > 60.0 {
            ctx.data_mut(|d| d.insert_temp(vel_id, v));
            ctx.request_repaint();
        }
    } else if let Some(v) = ctx.data(|d| d.get_temp::<egui::Vec2>(vel_id)) {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let speed = v.length();
        let slower = (speed - 2000.0 * dt).max(0.0);
        if ui.input(|i| i.pointer.any_pressed()) || slower < 20.0 {
            ctx.data_mut(|d| d.remove::<egui::Vec2>(vel_id));
        } else {
            ui.scroll_with_delta_animation(v * dt, none);
            ctx.data_mut(|d| d.insert_temp(vel_id, v * (slower / speed)));
            ctx.request_repaint();
        }
    }
}

/// Text can't be selected while a touch screen is in use, so a swipe that starts on text scrolls (a selectable label
/// takes the drag for selecting); a mouse moving with no finger down makes text selectable again. Called each frame.
pub(super) fn touch_mode(ctx: &egui::Context) {
    let (touched, mouse) = ctx.input(|i| {
        let touched = i.events.iter().any(|e| matches!(e, egui::Event::Touch { .. }));
        let moved = i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)));
        (touched, moved && !touched && !i.any_touches())
    });
    let selectable = ctx.style().interaction.selectable_labels;
    if touched && selectable {
        ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
    } else if mouse && !selectable {
        ctx.all_styles_mut(|s| s.interaction.selectable_labels = true);
    }
}

/// Enter (a controller's A) pressed in a dialog with no control taking it (none has the focus, or the text field it
/// was typed in has just let it go): the dialog's main button.
pub(super) fn enter_confirms(ui: &egui::Ui) -> bool {
    ui.input(|i| i.key_pressed(egui::Key::Enter)) && ui.memory(|m| m.focused().is_none() && !m.any_popup_open())
}

pub(super) const SEARCH_ID: &str = "search";
/// The search's width in the top bar, and how much of it goes in a narrow window.
const SEARCH_WIDTH: f32 = 212.0;
const SEARCH_GIVES: f32 = if paths::DEV { 142.0 } else { 44.0 };

/// Reading the games from elsewhere, one time after another.
#[derive(Default)]
struct Scans {
    loading: bool,
    /// Something changed while they were being read: they are read again when that's done.
    again: bool,
    /// They were read, with nothing that changed meanwhile: a game that isn't among them isn't there.
    done: bool,
}

impl Scans {
    /// Whether to read them now (not while they are being read: once more after that).
    fn begin(&mut self) -> bool {
        self.outdated();
        !std::mem::replace(&mut self.loading, true)
    }
    /// What is being read now, if anything is, is out of date.
    fn outdated(&mut self) {
        self.again |= self.loading;
    }
    /// They were read: whether that is out of date already, and whether it is the first time that it isn't.
    fn came(&mut self) -> (bool, bool) {
        self.loading = false;
        let stale = std::mem::take(&mut self.again);
        let first = !stale && !self.done;
        self.done |= !stale;
        (stale, first)
    }
}

/// What the empty search field says: how to get there too, where there is room for it.
fn search_hint(ui: &egui::Ui, width: f32) -> String {
    let all = t!("Search  (type, or Ctrl+F)");
    let long = ui.fonts(|f| f.layout_no_wrap(all.to_string(), egui::TextStyle::Body.resolve(ui.style()), egui::Color32::WHITE)).size().x > width;
    if long { without_the_rest(all).to_string() } else { all.to_string() }
}

/// A text without what stands in brackets at its end.
fn without_the_rest(text: &str) -> &str {
    text.split(['(', '（']).next().map(str::trim_end).filter(|t| !t.is_empty()).unwrap_or(text)
}

/// A button with a cross drawn in it, that closes something (red when pointed at).
pub(super) fn close_button(ui: &mut egui::Ui, hover: &str) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(theme::BAR_ICON)).on_hover_text(hover);
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(resp.rect, f32::from(theme::ROUND), theme::CLOSE);
    }
    let color = if resp.hovered() || resp.has_focus() { egui::Color32::WHITE } else { ui.style().interact(&resp).fg_stroke.color };
    let c = resp.rect.center();
    let stroke = egui::Stroke::new(1.6, color);
    let r = 5.5;
    ui.painter().line_segment([c + egui::vec2(-r, -r), c + egui::vec2(r, r)], stroke);
    ui.painter().line_segment([c + egui::vec2(-r, r), c + egui::vec2(r, -r)], stroke);
    resp
}

impl Gui {
    /// The top bar is the title bar: dragging it moves the window, double-clicking it maximises or restores. Added
    /// before the bar's controls, which take the pointer where they are.
    fn title_bar_drag(&self, ui: &mut egui::Ui, rect: egui::Rect) {
        if !rect.is_positive() || self.fullscreen {
            return;
        }
        let r = ui.interact(rect, egui::Id::new("title-bar-drag"), egui::Sense::click_and_drag());
        if r.double_clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!self.maximized));
        } else if r.drag_started_by(egui::PointerButton::Primary) {
            give_pointer_away(ui.ctx(), egui::ViewportCommand::StartDrag);
        }
    }

    /// With no window frame, the window's edges and corners resize it, as a frame's would (not maximised or fullscreen),
    /// and a line in the selected game's colour marks its edge.
    fn window_edges(&self, ctx: &egui::Context) {
        if self.fullscreen || self.maximized {
            return;
        }
        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("window-edge")))
            .rect_stroke(screen, 0.0, ctx.style().visuals.window_stroke, egui::StrokeKind::Inside);
        resize_at_edges(ctx);
    }
}

/// The part of window_edges that follows the pointer.
fn resize_at_edges(ctx: &egui::Context) {
    let screen = ctx.screen_rect();
    let (pos, pressed) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_pressed()));
    let Some(pos) = pos else { return };
    // something else being dragged keeps the pointer, but not what only took this very press: a list scrolled by
    // dragging it goes right up to the edge
    if !screen.contains(pos) || (ctx.dragged_id().is_some() && !pressed) {
        return;
    }
    let (edge, corner) = (5.0, 14.0);
    let left = pos.x - screen.left() < edge;
    let right = screen.right() - pos.x < edge;
    let top = pos.y - screen.top() < edge;
    let bottom = screen.bottom() - pos.y < edge;
    // near a corner along either edge counts as the corner, an easier target than 5 pixels square
    let near_left = pos.x - screen.left() < corner;
    let near_right = screen.right() - pos.x < corner;
    let near_top = pos.y - screen.top() < corner;
    let near_bottom = screen.bottom() - pos.y < corner;
    use egui::viewport::ResizeDirection as D;
    let dir = if (top && near_left) || (left && near_top) {
        D::NorthWest
    } else if (top && near_right) || (right && near_top) {
        D::NorthEast
    } else if (bottom && near_left) || (left && near_bottom) {
        D::SouthWest
    } else if (bottom && near_right) || (right && near_bottom) {
        D::SouthEast
    } else if top {
        D::North
    } else if bottom {
        D::South
    } else if left {
        D::West
    } else if right {
        D::East
    } else {
        return;
    };
    ctx.set_cursor_icon(match dir {
        D::North => egui::CursorIcon::ResizeNorth,
        D::South => egui::CursorIcon::ResizeSouth,
        D::West => egui::CursorIcon::ResizeWest,
        D::East => egui::CursorIcon::ResizeEast,
        D::NorthWest => egui::CursorIcon::ResizeNorthWest,
        D::NorthEast => egui::CursorIcon::ResizeNorthEast,
        D::SouthWest => egui::CursorIcon::ResizeSouthWest,
        D::SouthEast => egui::CursorIcon::ResizeSouthEast,
    });
    if pressed {
        give_pointer_away(ctx, egui::ViewportCommand::BeginResize(mirror::edge(dir)));
    }
}

fn pointer_given_away() -> egui::Id {
    egui::Id::new("pointer-given-away")
}

/// Have the window manager move or resize the window: it has the mouse from here on, and the button's release with it.
fn give_pointer_away(ctx: &egui::Context, command: egui::ViewportCommand) {
    ctx.send_viewport_cmd(command);
    ctx.data_mut(|d| d.insert_temp(pointer_given_away(), true));
    ctx.request_repaint();
}

/// After that the button is up as far as egui is concerned, or it would take the next press for the same one still held
/// and do nothing. It is let go far outside, where it can't click anything.
fn let_go_of_the_pointer(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if ctx.data_mut(|d| d.remove_temp::<bool>(pointer_given_away())).is_none() {
        return;
    }
    let pos = egui::pos2(-9999.0, -9999.0);
    let up = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
    raw.events.splice(0..0, [egui::Event::PointerMoved(pos), up, egui::Event::PointerGone]);
}

/// A button with the minimise sign drawn in it: a short line low down.
fn minimise_button(ui: &mut egui::Ui) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(theme::BAR_ICON)).on_hover_text(t!("Minimise"));
    let color = ui.style().interact(&resp).fg_stroke.color;
    let c = resp.rect.center() + egui::vec2(0.0, 4.0);
    ui.painter().line_segment([c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)], egui::Stroke::new(1.6, color));
    resp
}

impl Gui {
    /// The grid's zoom beside the search: smaller, a slider, larger (only for the grid).
    /// The library's filter beside the zoom: an icon button whose menu chooses the games shown, kept in the
    /// settings; lit while it hides some. Reached like the bar's other controls: the mouse, a
    /// tap, or the keyboard's and controller's left and right along the bar.
    fn filter_control(&mut self, ui: &mut egui::Ui, items: &mut Vec<(f32, egui::Id)>, was_focused: Option<egui::Id>) {
        let current = self.settings.filter;
        let on = current != GameFilter::All;
        let filter_id = self.filter_id;
        let only = self.settings.filter_only.clone();
        // what the library has: the kinds of games, and of each the consoles
        let mut there: Vec<(GameFilter, Vec<(&str, &str)>)> = Vec::new();
        for a in &self.apps {
            let f = GameFilter::of_app(a);
            let i = there.iter().position(|t| t.0 == f).unwrap_or_else(|| {
                there.push((f, Vec::new()));
                there.len() - 1
            });
            if let Some(m) = GameFilter::made_for(a).filter(|m| !there[i].1.contains(m)) {
                there[i].1.push(m);
            }
        }
        // (in the order the consoles are in, not the games')
        let place = |k: &str| crate::consoles::System::ALL.iter().position(|s| s.key() == k).unwrap_or(0);
        there.iter_mut().for_each(|t| t.1.sort_by_key(|m| (place(m.0), m.0)));
        let named = |k: &str| there.iter().flat_map(|t| &t.1).find(|m| m.0 == k).map(|m| m.1);
        let name = only.as_deref().and_then(named).unwrap_or_else(|| crate::i18n::tr(GameFilter::CHOICES.iter().find(|c| c.0 == current).map(|c| c.1).unwrap_or("All")));
        let mut chosen = None;
        let r = egui::menu::menu_custom_button(ui, theme::choice("", on).min_size(theme::BAR_ICON), |ui| {
            theme::menu(ui);
            for (filter, label, about) in GameFilter::CHOICES {
                let consoles = there.iter().find(|t| t.0 == filter).map(|t| t.1.as_slice());
                if filter != GameFilter::All && filter != current && consoles.is_none() {
                    continue;
                }
                let r = ui.add(theme::choice(crate::i18n::tr(label), filter == current && only.is_none())).on_hover_text(crate::i18n::tr(about));
                // opened from the keyboard or a controller: onto the current choice
                if filter == current && was_focused.is_some() && was_focused == filter_id {
                    r.request_focus();
                }
                if r.clicked() {
                    chosen = Some((filter, None));
                    ui.close_menu();
                }
                // one console of several, once their kind is chosen
                if filter == current {
                    for (key, name) in consoles.filter(|c| c.len() > 1).unwrap_or_default() {
                        let r = ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            ui.add(theme::choice(*name, only.as_deref() == Some(key)))
                        }).inner;
                        if r.clicked() {
                            chosen = Some((filter, Some(key.to_string())));
                            ui.close_menu();
                        }
                    }
                }
            }
        }).response.on_hover_text(t!("Show: {name}", name));
        self.filter_id = Some(r.id);
        items.push((r.rect.left(), r.id));
        // a funnel, filled while the filter hides some games
        let color = ui.style().interact(&r).fg_stroke.color;
        let c = r.rect.center();
        let at = |pts: &[(f32, f32)]| -> Vec<egui::Pos2> { pts.iter().map(|(x, y)| c + egui::vec2(*x, *y)).collect() };
        if on {
            // filled in two convex parts, the cone and its stem
            for part in [&[(-7.0, -5.5), (7.0, -5.5), (1.6, 0.5), (-1.6, 0.5)][..], &[(-1.6, 0.5), (1.6, 0.5), (1.6, 6.0), (-1.6, 4.5)]] {
                ui.painter().add(egui::Shape::convex_polygon(at(part), color, egui::Stroke::NONE));
            }
        }
        ui.painter().add(egui::Shape::closed_line(at(&[(-7.0, -5.5), (7.0, -5.5), (1.6, 0.5), (1.6, 6.0), (-1.6, 4.5), (-1.6, 0.5)]),
                                                  egui::Stroke::new(1.5, color)));
        if let Some((f, o)) = chosen.filter(|(f, o)| *f != current || *o != only) {
            (self.settings.filter, self.settings.filter_only) = (f, o);
            self.settings.save();
        }
    }

    fn zoom_control(&mut self, ui: &mut egui::Ui, items: &mut Vec<(f32, egui::Id)>) {
        let grid = self.settings.view == crate::settings::ViewMode::Grid;
        let small = egui::vec2(32.0, theme::HIGH);
        let mut step = None;
        let mut z = self.zoom();
        let r = ui.add_enabled_ui(grid, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().slider_width = 74.0;
            // (its knob in proportion to its rail; the row is as high as the buttons all the same)
            ui.spacing_mut().interact_size.y = 22.0;
            ui.spacing_mut().button_padding.y = 0.0;
            let out = ui.add(egui::Button::new(egui::RichText::new("−").size(theme::TITLE)).min_size(small))
                .on_hover_text(t!("Smaller cards (Ctrl and −, Ctrl and the mouse wheel, or a controller's left shoulder button)"));
            items.push((out.rect.left(), out.id));
            if out.clicked() {
                step = Some(-1);
            }
            let s = ui.add(egui::Slider::new(&mut z, library::ZOOMS[0]..=library::ZOOMS[library::ZOOMS.len() - 1]).show_value(false))
                .on_hover_text(t!("Card size (Ctrl+0: the usual size)"));
            if s.double_clicked() {
                step = Some(0);
            }
            let inn = ui.add(egui::Button::new(egui::RichText::new("+").size(theme::TITLE)).min_size(small))
                .on_hover_text(t!("Larger cards (Ctrl and +, Ctrl and the mouse wheel, or a controller's right shoulder button)"));
            items.push((inn.rect.left(), inn.id));
            if inn.clicked() {
                step = Some(1);
            }
        }).response;
        if !grid {
            r.on_hover_text(t!("Card size, for the grid view"));
        }
        match step {
            Some(d) => self.zoom_step(d),
            None => self.set_zoom(z),
        }
    }
}

/// A button with the maximise sign drawn in it (a square), or, maximised, the restore sign (two overlapping squares).
fn maximise_button(ui: &mut egui::Ui, maximized: bool) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(theme::BAR_ICON))
        .on_hover_text(if maximized { t!("Restore the window") } else { t!("Maximise") });
    let color = ui.style().interact(&resp).fg_stroke.color;
    let stroke = egui::Stroke::new(1.4, color);
    let c = resp.rect.center();
    let p = ui.painter();
    if maximized {
        // the front square, and the corner of the one behind it, up and to the right
        let front = egui::Rect::from_center_size(c + egui::vec2(-1.5, 1.5), egui::vec2(9.0, 9.0));
        p.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Middle);
        let back = front.translate(egui::vec2(3.0, -3.0));
        p.line_segment([egui::pos2(back.left(), back.top()), egui::pos2(back.right(), back.top())], stroke);
        p.line_segment([egui::pos2(back.right(), back.top()), egui::pos2(back.right(), back.bottom())], stroke);
    } else {
        p.rect_stroke(egui::Rect::from_center_size(c, egui::vec2(11.0, 11.0)), 1.0, stroke, egui::StrokeKind::Middle);
    }
    resp
}

/// A button with the fullscreen (or leave fullscreen) sign drawn in it: four corners, pointing out or in.
fn fullscreen_button(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(theme::BAR_ICON))
        .on_hover_text(if on { t!("Leave fullscreen (F11)") } else { t!("Fullscreen (F11)") });
    let color = ui.style().interact(&resp).fg_stroke.color;
    let r = egui::Rect::from_center_size(resp.rect.center(), egui::vec2(12.0, 12.0));
    let stroke = egui::Stroke::new(1.6, color);
    let l = 4.0;
    for (corner, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)] {
        // out: the corner itself; in: the corner moved toward the middle, its arms pointing out
        let (p, sx, sy) = if on { (corner + egui::vec2(dx * l, dy * l), -dx, -dy) } else { (corner, dx, dy) };
        ui.painter().line_segment([p, p + egui::vec2(sx * l, 0.0)], stroke);
        ui.painter().line_segment([p, p + egui::vec2(0.0, sy * l)], stroke);
    }
    resp
}

/// Settings: a gear, the size of the bar's other icon buttons.
fn settings_button(ui: &mut egui::Ui) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(theme::BAR_ICON)).on_hover_text(t!("Settings"));
    let color = ui.style().interact(&resp).fg_stroke.color;
    ui.painter().text(resp.rect.center(), egui::Align2::CENTER_CENTER, "⚙", egui::FontId::proportional(18.0), color);
    resp
}

/// The sidebar's toggle: a window with a pane down its right side, the pane filled while the sidebar shows.
fn sidebar_button(ui: &mut egui::Ui, shown: bool) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(theme::BAR_ICON))
        .on_hover_text(if shown { t!("Hide the sidebar (Ctrl+B)") } else { t!("Show the sidebar (Ctrl+B)") });
    let color = ui.style().interact(&resp).fg_stroke.color;
    let r = egui::Rect::from_center_size(resp.rect.center(), egui::vec2(16.0, 13.0));
    let stroke = egui::Stroke::new(1.5, color);
    let pane = egui::Rect::from_min_max(egui::pos2(r.right() - 6.0, r.top()), r.max);
    if shown {
        ui.painter().rect_filled(pane, egui::CornerRadius { nw: 0, sw: 0, ne: 2, se: 2 }, color.gamma_multiply(0.55));
    }
    ui.painter().rect_stroke(r, 2.0, stroke, egui::StrokeKind::Inside);
    ui.painter().line_segment([egui::pos2(pane.left(), r.top()), egui::pos2(pane.left(), r.bottom())], stroke);
    resp
}

pub fn file_uri(p: &Path) -> String {
    format!("file://{}", p.display())
}

/// When something was last done or finished (egui's time): what lately() read up to then is read again.
const STALE: &str = "stale";

/// What `read` gave, kept for about a second: for what is on disk and shown, which isn't read again at every frame.
pub(super) fn lately<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, key: impl std::hash::Hash, read: impl FnOnce() -> T) -> T {
    let id = egui::Id::new(("lately", key));
    let now = ctx.input(|i| i.time);
    let (kept, stale) = ctx.data_mut(|d| (d.get_temp::<(f64, T)>(id), d.get_temp::<f64>(egui::Id::new(STALE))));
    if let Some((_, v)) = kept.filter(|(at, _)| now - at < 0.9 && stale.is_none_or(|s| *at > s)) {
        return v;
    }
    let v = read();
    ctx.data_mut(|d| d.insert_temp(id, (now, v.clone())));
    v
}

/// Have lately() read everything anew.
pub(super) fn look_again(ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(STALE), now));
}

/// Whether what this console's games run on is here, as of lately.
pub(super) fn console_here(ctx: &egui::Context, c: Console) -> bool {
    lately(ctx, ("console", c as usize), || c.installed())
}

/// The same for Android's.
pub(super) fn android_here(ctx: &egui::Context) -> bool {
    lately(ctx, "android", crate::android::installed)
}

/// Whether a program is on the PATH, as of lately.
pub(super) fn have(ctx: &egui::Context, cmd: &str) -> bool {
    lately(ctx, ("have", cmd), || util::have(cmd))
}

#[cfg(test)]
mod tests {
    /// A scan that was out of date when it came isn't the first one: the game selected last may be in the next.
    #[test]
    fn a_first_scan_out_of_date() {
        let mut s = super::Scans::default();
        assert!(s.begin() && !s.begin());
        assert_eq!((s.came(), s.done), ((true, false), false));
        assert!(s.begin());
        s.outdated();
        assert_eq!((s.came(), s.done), ((true, false), false));
        assert!(s.begin());
        assert_eq!((s.came(), s.done), ((false, true), true));
        // once they were read, a later one out of date changes nothing about that
        s.outdated();
        assert!(s.begin() && !s.begin());
        assert_eq!((s.came(), s.done), ((true, false), true));
        assert!(s.begin());
        assert_eq!(s.came(), (false, false));
    }

    #[test]
    fn a_short_hint() {
        assert_eq!(super::without_the_rest("Search  (type, or Ctrl+F)"), "Search");
        assert_eq!(super::without_the_rest("検索（入力するか Ctrl+F）"), "検索");
        assert_eq!(super::without_the_rest("(all)"), "(all)");
    }

    /// The window moved twice, and a button clicked, with no release heard of the first two presses.
    #[test]
    fn a_press_after_the_window_was_moved() {
        use eframe::egui::{self, Event};
        let ctx = egui::Context::default();
        let (mut moves, mut clicks, mut time) = (0, 0, 0.0);
        let mut frame = |events: Vec<Event>| {
            time += 0.1;
            let mut raw = egui::RawInput { events, time: Some(time), ..Default::default() };
            super::let_go_of_the_pointer(&ctx, &mut raw);
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 40.0));
                    if ui.interact(bar, egui::Id::new("bar"), egui::Sense::click_and_drag()).drag_started() {
                        moves += 1;
                        super::give_pointer_away(ctx, egui::ViewportCommand::StartDrag);
                    }
                    clicks += ui.put(egui::Rect::from_min_size(egui::pos2(0.0, 60.0), egui::vec2(90.0, 30.0)), egui::Button::new("x")).clicked() as u32;
                });
            });
        };
        let button = |x: f32, y: f32, pressed: bool| {
            let pos = egui::pos2(x, y);
            Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
        };
        let at = |x: f32, y: f32| Event::PointerMoved(egui::pos2(x, y));
        frame(vec![]);
        for _ in 0..2 {
            frame(vec![at(50.0, 20.0)]);
            frame(vec![button(50.0, 20.0, true)]);
            frame(vec![at(90.0, 20.0)]);
            frame(vec![]);
        }
        frame(vec![at(40.0, 75.0)]);
        frame(vec![button(40.0, 75.0, true)]);
        frame(vec![button(40.0, 75.0, false)]);
        assert_eq!((moves, clicks), (2, 1));
    }

    #[test]
    fn what_cant_be_played_comes_last() {
        use crate::{apps::App, playable::Why};
        let all: Vec<App> = ["Boats", "Hills", "Kites", "Lakes", "Stars"].map(|n| App { name: n.into(), ..Default::default() }).into();
        let mut v: Vec<(usize, &App)> = all.iter().enumerate().collect();
        super::unplayable_last(&mut v, &|a| match a.name.as_str() {
            "Boats" => Some(Why::Gone),
            "Hills" => Some(Why::Extras),
            "Kites" => Some(Why::Away),
            _ => None,
        });
        assert_eq!(v.iter().map(|(_, a)| a.name.as_str()).collect::<Vec<_>>(), ["Kites", "Lakes", "Stars", "Boats", "Hills"]);
    }

    #[test]
    fn what_is_missing() {
        let curl = crate::deps::Missing::for_test("curl", "downloads framework packages");
        let xz = crate::deps::Missing::for_test("xz", "unpacks the wine-pogue runners");
        assert_eq!(super::missing_text([].iter()), None);
        assert_eq!(super::missing_text([curl, xz].iter()).unwrap(),
                   "Missing on this PC: curl (downloads framework packages); xz (unpacks the wine-pogue runners).");
    }

    /// The window's edge resizes it, also where a list that can be dragged goes up to it; a drag begun elsewhere doesn't.
    #[test]
    fn an_edge_beside_a_list() {
        use eframe::egui::{self, Event};
        let resized = |from: egui::Pos2, to: egui::Pos2| {
            let ctx = egui::Context::default();
            let mut resizes = 0;
            let press = Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
            for events in [vec![], vec![Event::PointerMoved(from)], vec![press], vec![Event::PointerMoved(to)], vec![]] {
                let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)));
                let mut raw = egui::RawInput { events, screen_rect, ..Default::default() };
                super::let_go_of_the_pointer(&ctx, &mut raw);
                let out = ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| ui.interact(ctx.screen_rect(), egui::Id::new("list"), egui::Sense::drag()));
                    super::resize_at_edges(ctx);
                });
                let sent = out.viewport_output.values().flat_map(|v| &v.commands);
                resizes += sent.filter(|c| matches!(c, egui::ViewportCommand::BeginResize(_))).count();
            }
            resizes
        };
        assert_eq!(resized(egui::pos2(398.0, 150.0), egui::pos2(420.0, 150.0)), 1);
        assert_eq!(resized(egui::pos2(200.0, 150.0), egui::pos2(398.0, 150.0)), 0);
    }

    /// What lies to the left of a scroll area takes clicks, though a swipe over the area scrolls it: long content, and short.
    #[test]
    fn a_list_beside_a_scroll_area() {
        use eframe::egui::{self, Event};
        for rows in [2, 100] {
            let ctx = egui::Context::default();
            let (mut beside, mut inside, mut swiped) = (0, 0, 0.0);
            let mut time = 0.0;
            let mut frame = |events: Vec<Event>| {
                time += 0.1;
                let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)));
                let _ = ctx.run(egui::RawInput { events, screen_rect, time: Some(time), ..Default::default() }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let at = |x: f32, w: f32| egui::Rect::from_min_size(egui::pos2(x, 20.0), egui::vec2(w, 200.0));
                        beside += ui.put(at(10.0, 100.0), egui::Button::new("beside")).clicked() as i32;
                        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(at(150.0, 200.0)));
                        swiped = egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(&mut body, |ui| super::in_view(ui, |ui| {
                            for i in 0..rows {
                                inside += ui.add_sized([150.0, 30.0], egui::Button::new(i.to_string())).clicked() as i32;
                            }
                        })).state.offset.y;
                    });
                });
            };
            let button = |x: f32, y: f32, pressed| Event::PointerButton { pos: egui::pos2(x, y), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let moved = |x: f32, y: f32| Event::PointerMoved(egui::pos2(x, y));
            frame(vec![]);
            for (x, y) in [(60.0, 120.0), (220.0, 35.0)] {
                frame(vec![moved(x, y)]);
                frame(vec![button(x, y, true)]);
                frame(vec![button(x, y, false)]);
            }
            frame(vec![moved(220.0, 150.0)]);
            frame(vec![button(220.0, 150.0, true)]);
            frame(vec![moved(220.0, 100.0)]);
            frame(vec![moved(220.0, 60.0)]);
            frame(vec![button(220.0, 60.0, false)]);
            frame(vec![]);
            assert_eq!((beside, inside, swiped > 0.0), (1, 1, rows == 100), "{rows} rows");
        }
    }

    #[test]
    fn monitor_rects() {
        let text = "Monitors: 2\n 0: +*eDP-1 1920/344x1080/194+0+0  eDP-1\n 1: +HDMI-1 2560/600x1440/340-2560+120  HDMI-1\n";
        assert_eq!(super::monitor_rects(text), vec![[0.0, 0.0, 1920.0, 1080.0], [-2560.0, 120.0, 2560.0, 1440.0]]);
    }
}
