//! pogue-known-editor: an editor for Pogue's list of known games (pogue-data's knownapps.json), for whoever
//! keeps the list. Not shipped with Pogue. It shares the list's options (knownapps_schema.rs), its pictures' shaping
//! (known_art.rs) and its program reading (peicon.rs) with Pogue, so what it shows is what Pogue does.
//!
//! Usage: pogue-known-editor [knownapps.json] [GAME.EXE ...]   (else the list last opened, else
//! ~/src/pogue-data'; programs given are added as games)
/// Pogue marks the shared tables' labels for translation with n! (src/i18n.rs); here they are only English.
macro_rules! n {
    ($s:literal) => {
        $s
    };
}

#[path = "../../../src/knownapps_schema.rs"]
#[allow(dead_code)]
mod schema;
#[path = "../../../src/known_art.rs"]
mod known_art;
#[path = "../../../src/peicon.rs"]
#[allow(dead_code)]
mod peicon;
mod data;
mod names;
mod pogue;
mod web;

/// What peicon.rs needs of Pogue's util.rs.
mod util {
    pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(tmp, path)
    }
}

/// `.roomy()`: a text field as tall as the buttons, with room around its text (as Pogue's).
trait Roomy {
    fn roomy(self) -> Self;
}

impl Roomy for egui::TextEdit<'_> {
    fn roomy(self) -> Self {
        self.margin(egui::Margin::symmetric(10, 8)).min_size(egui::vec2(0.0, 36.0)).vertical_align(egui::Align::Center)
    }
}

/// A popup window: centred, never bigger than the editor's window less a margin and kept inside it. egui 0.31's windows
/// grow to whatever their contents take, past any maximum (a wide row put the finder's close button off screen), so
/// the contents go in a scroll area that is never bigger than the popup: what doesn't fit scrolls, either way.
struct Popup<'o> {
    title: egui::WidgetText,
    open: Option<&'o mut bool>,
    /// The contents' width (the popup's less its margins), at most what fits in the editor's window.
    width: f32,
    /// The contents' fixed height; None: as tall as they are, up to what fits.
    height: Option<f32>,
}

fn popup<'o>(_ctx: &egui::Context, title: impl Into<egui::WidgetText>) -> Popup<'o> {
    Popup { title: title.into(), open: None, width: 460.0, height: None }
}

impl<'o> Popup<'o> {
    fn open(mut self, open: &'o mut bool) -> Self {
        self.open = Some(open);
        self
    }
    fn default_width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    fn default_size(mut self, size: impl Into<egui::Vec2>) -> Self {
        let size = size.into();
        self.width = size.x;
        self.height = Some(size.y);
        self
    }
    fn fixed_size(self, size: impl Into<egui::Vec2>) -> Self {
        self.default_size(size)
    }
    // (always so: kept so the call sites read as before)
    fn collapsible(self, _: bool) -> Self {
        self
    }
    fn resizable(self, _: bool) -> Self {
        self
    }

    fn show(self, ctx: &egui::Context, add: impl FnOnce(&mut egui::Ui)) {
        // in the middle, a margin from the window's edges, and kept inside that; the title bar (about 70) and the
        // frame's margins (18 a side) come on top of the contents
        let area = ctx.screen_rect().shrink(32.0);
        let max = egui::vec2((area.width() - 36.0).max(160.0), (area.height() - 70.0 - 36.0).max(80.0));
        let width = self.width.min(max.x);
        let height = self.height.map(|h| h.min(max.y));
        let mut w = egui::Window::new(self.title).collapsible(false).resizable(false).constrain_to(area)
            .pivot(egui::Align2::CENTER_CENTER).default_pos(area.center());
        if let Some(open) = self.open {
            w = w.open(open);
        }
        w.show(ctx, |ui| {
            ui.set_width(width);
            let scroll = egui::ScrollArea::both().auto_shrink([false, height.is_none()])
                .max_width(width).max_height(height.unwrap_or(max.y));
            scroll.show(ui, |ui| {
                // the contents wrap in the popup's width; only what can't (a long row of buttons) scrolls sideways
                ui.set_max_width(width);
                if let Some(h) = height {
                    ui.set_min_height(h);
                }
                add(ui);
            });
        });
    }
}

/// Rows as tall as the buttons, so a row's labels line up with them. Set in each panel and window's content: in the
/// whole style, it breaks windows' close buttons (egui 0.31's title bar takes it too).
fn roomy_rows(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = 34.0;
}

/// Room everywhere: bigger buttons and gaps than egui's.
fn style(ctx: &egui::Context) {
    ctx.style_mut(|s| {
        let sp = &mut s.spacing;
        sp.button_padding = egui::vec2(14.0, 8.0);
        sp.item_spacing = egui::vec2(12.0, 10.0);
        // (a taller interact_size breaks windows' close buttons in egui 0.31: the padding makes buttons tall instead)
        sp.icon_width = 18.0;
        sp.icon_spacing = 8.0;
        sp.combo_width = 200.0;
        sp.window_margin = egui::Margin::same(18);
        sp.menu_margin = egui::Margin::same(10);
        sp.indent = 22.0;
        for (t, f) in s.text_styles.iter_mut() {
            f.size = match t {
                egui::TextStyle::Small => 12.0,
                egui::TextStyle::Heading => 22.0,
                egui::TextStyle::Monospace => 14.0,
                _ => 15.0,
            };
        }
    });
}

fn panel_frame(ctx: &egui::Context, x: i8, y: i8) -> egui::Frame {
    egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(x, y))
}

use data::{kind_label, kind_of, list_of, str_of, List};
use eframe::egui::{self, Color32, RichText};
use schema::{For, Kind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Config {
    list: Option<PathBuf>,
    sgdb_key: String,
}

fn config_file() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("pogue").join("known-editor.json")
}

impl Config {
    fn load() -> Config {
        std::fs::read(config_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    fn save(&self) {
        let f = config_file();
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        if let Ok(d) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(&f, d);
            // it holds the SteamGridDB key
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600));
        }
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"))
}

/// A program added: its hash, what kind it is, and the names it suggests.
struct Prog {
    path: PathBuf,
    sha: Result<String, String>,
    kind: For,
    names: Vec<String>,
}

use pogue::PogueGame;

enum Msg {
    /// Programs hashed: added to the entry with this id, or as new entries.
    Progs { to: Option<String>, progs: Vec<Prog> },
    WebNames { id: String, names: Result<Vec<String>, String> },
    SgdbGames(Result<Vec<web::SgdbGame>, String>),
    Found(Result<Vec<web::Found>, String>),
    Thumb { url: String, data: Option<Vec<u8>> },
    Picture { id: String, slot: String, data: Result<Vec<u8>, String> },
    Pogue(Result<Vec<PogueGame>, String>),
    Git(String),
}

#[derive(PartialEq, Clone, Copy)]
enum Source {
    Sgdb,
    Wikipedia,
}

/// The picture finder for one entry's slot.
struct Finder {
    id: String,
    slot: String,
    query: String,
    source: Source,
    games: Vec<web::SgdbGame>,
    game: Option<u64>,
    found: Vec<web::Found>,
    busy: bool,
    error: Option<String>,
    url: String,
}

/// Files dropped on the window, waiting for what to do with them.
struct Dropped {
    programs: Vec<PathBuf>,
    pictures: Vec<PathBuf>,
}

struct Publish {
    status: String,
    message: String,
    output: String,
}

struct Editor {
    cfg: Config,
    list: Option<List>,
    error: Option<String>,
    selected: Option<usize>,
    search: String,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,
    /// Programs added this session, by hash: for their icon and names.
    programs: HashMap<String, PathBuf>,
    /// Names suggested for an entry (by id): from its programs and the web.
    suggested: HashMap<String, Vec<String>>,
    textures: HashMap<String, Option<egui::TextureHandle>>,
    /// The pictures shown, for the eyedropper (by the texture's key).
    pixels: HashMap<String, image::RgbaImage>,
    /// Picking a background colour from a picture: the entry and slot.
    picking: Option<(usize, String)>,
    thumbs: HashMap<String, Option<Vec<u8>>>,
    finder: Option<Finder>,
    importing: Option<Vec<PogueGame>>,
    dropped: Option<Dropped>,
    publish: Option<Publish>,
    settings_open: bool,
    problems_open: bool,
    store_pick: Option<String>,
    status: String,
    published: BTreeMap<String, Vec<String>>,
    confirm_close: bool,
    confirm_delete: Option<usize>,
    /// Merging another entry into this one (its index): the search, and the entry chosen.
    merging: Option<(usize, String, Option<usize>)>,
    new_hash: String,
    new_package: String,
}

fn main() -> eframe::Result<()> {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let is_list = |p: &PathBuf| p.extension().is_some_and(|x| x == "json");
    let arg = args.iter().find(|p| is_list(p)).cloned();
    let programs: Vec<PathBuf> = args.into_iter().filter(|p| !is_list(p)).collect();
    // POGUE_EDITOR_SIZE=WxH: the window's size (for screenshots)
    let size = std::env::var("POGUE_EDITOR_SIZE").ok().and_then(|s| {
        let (w, h) = s.split_once('x')?;
        Some([w.parse().ok()?, h.parse().ok()?])
    }).unwrap_or([1280.0, 860.0]);
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Pogue's known games").with_inner_size(size).with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("pogue-known-editor", opts, Box::new(move |cc| {
        let mut e = Editor::new(cc, arg);
        if !programs.is_empty() && e.list.is_some() {
            e.add_programs(programs, None);
        }
        Ok(Box::new(e))
    }))
}

impl Editor {
    fn new(cc: &eframe::CreationContext, arg: Option<PathBuf>) -> Editor {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        style(&cc.egui_ctx);
        let (tx, rx) = channel();
        let mut cfg = Config::load();
        let default = home().join("src/pogue-data/knownapps.json");
        let path = arg.or(cfg.list.clone()).or_else(|| default.is_file().then_some(default));
        let mut e = Editor {
            cfg: Config::default(), list: None, error: None, selected: None, search: String::new(), tx, rx, ctx: cc.egui_ctx.clone(),
            programs: HashMap::new(), suggested: HashMap::new(), textures: HashMap::new(), pixels: HashMap::new(), picking: None, thumbs: HashMap::new(), finder: None,
            importing: None, dropped: None, publish: None, settings_open: false, problems_open: false, store_pick: None,
            status: String::new(), published: BTreeMap::new(), confirm_close: false, confirm_delete: None, merging: None,
            new_hash: String::new(), new_package: String::new(),
        };
        if let Some(p) = path {
            cfg.list = Some(p.clone());
            e.cfg = cfg;
            e.open(&p);
        } else {
            e.cfg = cfg;
        }
        e
    }

    fn open(&mut self, p: &Path) {
        match List::load(p) {
            Ok(l) => {
                self.published = data::published(&l);
                // POGUE_EDITOR_SELECT=<id>: that entry open (for trying it, and screenshots)
                self.selected = std::env::var("POGUE_EDITOR_SELECT").ok().and_then(|id| l.find(&id));
                self.list = Some(l);
                self.error = None;
                self.cfg.list = Some(p.to_path_buf());
                self.cfg.save();
                // POGUE_EDITOR_POPUP=find-<icon|cover|wide> or merge: that popup open for the selected entry (screenshots)
                if let (Some(i), Ok(what)) = (self.selected, std::env::var("POGUE_EDITOR_POPUP")) {
                    let id = str_of(&self.list.as_ref().unwrap().apps()[i], "id");
                    match what.strip_prefix("find-") {
                        Some(slot) => self.act(Act::Find(id, slot.to_string())),
                        None if what == "merge" => self.act(Act::AskMerge(i)),
                        None => {}
                    }
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn send(&self) -> (Sender<Msg>, egui::Context) {
        (self.tx.clone(), self.ctx.clone())
    }

    fn save(&mut self) {
        if let Some(l) = self.list.as_mut() {
            match l.save() {
                Ok(()) => self.status = format!("Saved {}", l.path.display()),
                Err(e) => self.status = e,
            }
        }
    }

    /// Hash programs in the background: added to the entry `to`, or as new entries.
    fn add_programs(&mut self, paths: Vec<PathBuf>, to: Option<String>) {
        let (tx, ctx) = self.send();
        self.status = format!("Reading {} program(s)…", paths.len());
        std::thread::spawn(move || {
            let progs = paths.into_iter().map(|p| {
                let kind = match peicon::kind(&p) {
                    peicon::ExeKind::Win16 => For::Win3x,
                    peicon::ExeKind::Dos => For::Dos,
                    _ => For::Windows,
                };
                Prog { sha: data::sha256_file(&p), kind, names: names::suggestions(&p), path: p }
            }).collect();
            let _ = tx.send(Msg::Progs { to, progs });
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Progs { to, progs } => self.programs_read(to, progs),
                Msg::WebNames { id, names } => match names {
                    Ok(n) if n.is_empty() => self.status = "Wikipedia has no article of that name".into(),
                    Ok(n) => {
                        let s = self.suggested.entry(id).or_default();
                        for x in n {
                            if !s.contains(&x) {
                                s.push(x);
                            }
                        }
                        self.status.clear();
                    }
                    Err(e) => self.status = e,
                },
                Msg::SgdbGames(r) => if let Some(f) = self.finder.as_mut() {
                    f.busy = false;
                    match r {
                        Ok(g) => {
                            f.error = g.is_empty().then(|| "SteamGridDB knows no game of that name".to_string());
                            f.games = g;
                        }
                        Err(e) => f.error = Some(e),
                    }
                },
                Msg::Found(r) => if let Some(f) = self.finder.as_mut() {
                    f.busy = false;
                    match r {
                        Ok(found) => {
                            f.error = found.is_empty().then(|| "No pictures found".to_string());
                            for x in &found {
                                if !self.thumbs.contains_key(&x.thumb) {
                                    self.thumbs.insert(x.thumb.clone(), None);
                                    let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
                                    let url = x.thumb.clone();
                                    std::thread::spawn(move || {
                                        let data = web::fetch(&url).ok();
                                        let _ = tx.send(Msg::Thumb { url, data });
                                        ctx.request_repaint();
                                    });
                                }
                            }
                            f.found = found;
                        }
                        Err(e) => f.error = Some(e),
                    }
                },
                Msg::Thumb { url, data } => {
                    self.thumbs.insert(url, Some(data.unwrap_or_default()));
                }
                Msg::Picture { id, slot, data } => match data {
                    Ok(d) => self.set_picture(&id, &slot, &d),
                    Err(e) => self.status = e,
                },
                Msg::Pogue(Ok(mut games)) => {
                    if let Some(l) = &self.list {
                        pogue::match_list(l, &mut games);
                    }
                    self.status = format!("{} game(s) in Pogue", games.len());
                    self.importing = Some(games);
                }
                Msg::Pogue(Err(e)) => self.status = e,
                Msg::Git(out) => {
                    if let Some(p) = self.publish.as_mut() {
                        p.output = out;
                        p.status = git_status(&self.list.as_ref().map(List::dir).unwrap_or_default());
                    }
                    if let Some(l) = &self.list {
                        self.published = data::published(l);
                    }
                }
            }
        }
    }

    fn programs_read(&mut self, to: Option<String>, progs: Vec<Prog>) {
        let Some(list) = self.list.as_mut() else { return };
        let mut msgs = Vec::new();
        for p in progs {
            let name = p.path.file_name().unwrap_or_default().to_string_lossy().to_string();
            let sha = match p.sha {
                Ok(s) => s,
                Err(e) => {
                    msgs.push(e);
                    continue;
                }
            };
            self.programs.insert(sha.clone(), p.path.clone());
            let target = to.as_deref().and_then(|id| list.find(id));
            if let Some(owner) = list.hash_owner(&sha, target) {
                let who = str_of(&list.apps()[owner], "title");
                msgs.push(format!("{name} is already in the list, as {who}"));
                self.selected = Some(owner);
                continue;
            }
            let i = match target {
                Some(i) => i,
                None => {
                    let title = p.names.first().cloned().unwrap_or_default();
                    let id = list.new_id(&title, None);
                    let mut e = serde_json::json!({ "id": id, "title": title, "kind": data::kind_key(p.kind), "exe": name });
                    data::set_list(&mut e, "sha256", &[]);
                    list.apps_mut().push(e);
                    list.apps().len() - 1
                }
            };
            let e = &mut list.apps_mut()[i];
            let mut shas = list_of(e, "sha256");
            if !shas.contains(&sha) {
                shas.push(sha.clone());
            }
            data::set_list(e, "sha256", &shas);
            if str_of(e, "exe").is_empty() {
                data::set_str(e, "exe", &name);
            }
            let id = str_of(e, "id");
            let s = self.suggested.entry(id).or_default();
            for n in p.names {
                if !s.contains(&n) {
                    s.push(n);
                }
            }
            self.selected = Some(i);
        }
        self.status = if msgs.is_empty() { "Added".into() } else { msgs.join("; ") };
    }

    fn set_picture(&mut self, id: &str, slot: &str, d: &[u8]) {
        let Some(list) = self.list.as_mut() else { return };
        let Some(i) = list.find(id) else { return };
        match data::set_art(list, i, slot, d) {
            Ok(bg) => {
                let name = data::SLOTS.iter().find(|s| s.0 == slot).map(|s| s.1.to_lowercase()).unwrap_or_default();
                self.status = match bg {
                    Some(c) => format!("Put in its {name}, on {c} (the colour of its edge)"),
                    None => format!("Put in its {name}"),
                };
                self.finder = None;
            }
            Err(e) => self.status = e,
        }
    }

    /// The games set up in Pogue (`pogue --known-games`, which hashes a changed program), read in the background.
    fn read_pogue(&mut self) {
        let (tx, ctx) = self.send();
        self.status = "Reading Pogue's games…".into();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Pogue(pogue::read(&pogue_exe())));
            ctx.request_repaint();
        });
    }

    fn import(&mut self, games: Vec<PogueGame>) {
        let Some(list) = self.list.as_mut() else { return };
        let (mut added, mut updated) = (0, 0);
        for g in games.iter().filter(|g| g.pick && g.importable()) {
            let Some(i) = pogue::import(list, g) else { continue };
            let id = str_of(&list.apps()[i], "id");
            if g.listed.is_some() {
                updated += 1;
            } else {
                added += 1;
                if let (Some(sha), Some(exe)) = (&g.sha, &g.exe) {
                    self.programs.insert(sha.clone(), exe.clone());
                    self.suggested.insert(id, names::suggestions(exe));
                }
            }
            self.selected = Some(i);
        }
        self.status = format!("From Pogue: {added} added, {updated} updated (their pictures left as they are)");
    }

    /// A texture for a picture's bytes (cached by `key`).
    fn texture(&mut self, key: &str, bytes: impl FnOnce() -> Option<Vec<u8>>) -> Option<egui::TextureHandle> {
        if let Some(t) = self.textures.get(key) {
            return t.clone();
        }
        let t = bytes().and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
            let img = if img.width().max(img.height()) > 1024 { img.resize(1024, 1024, image::imageops::FilterType::Triangle) } else { img };
            let rgba = img.to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
            let t = self.ctx.load_texture(key, ci, egui::TextureOptions::LINEAR);
            self.pixels.insert(key.to_string(), rgba);
            t
        });
        self.textures.insert(key.to_string(), t.clone());
        t
    }

    fn find_pictures(&mut self) {
        let Some(f) = self.finder.as_mut() else { return };
        f.busy = true;
        f.error = None;
        f.found.clear();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let (q, key, slot, game, source) = (f.query.clone(), self.cfg.sgdb_key.clone(), f.slot.clone(), f.game, f.source);
        std::thread::spawn(move || {
            let msg = match (source, game) {
                (Source::Wikipedia, _) => Msg::Found(web::wiki_images(&q)),
                (Source::Sgdb, Some(g)) => Msg::Found(web::sgdb_images(&key, g, &slot)),
                (Source::Sgdb, None) => Msg::SgdbGames(web::sgdb_search(&key, &q)),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn download_picture(&mut self, id: String, slot: String, url: String) {
        let (tx, ctx) = self.send();
        self.status = "Downloading the picture…".into();
        std::thread::spawn(move || {
            let data = web::fetch(&url);
            let _ = tx.send(Msg::Picture { id, slot, data });
            ctx.request_repaint();
        });
    }

    /// Pogue, started with this list instead of the published one.
    fn try_in_pogue(&mut self) {
        self.save();
        let Some(l) = &self.list else { return };
        let sock = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".cache/pogue")).join("pogue.sock");
        if std::os::unix::net::UnixStream::connect(&sock).is_ok() {
            self.status = "Pogue is open: close it first (an open Pogue keeps the list it has)".into();
            return;
        }
        let exe = pogue_exe();
        match std::process::Command::new(&exe).env("POGUE_KNOWNAPPS_URL", &l.path).stdin(std::process::Stdio::null()).spawn() {
            Ok(_) => self.status = "Pogue started with this list: it matches your games against it (the published list comes back the next time it starts normally)".into(),
            Err(e) => self.status = format!("couldn't start {}: {e}", exe.display()),
        }
    }

    fn open_publish(&mut self) {
        self.save();
        let Some(l) = &self.list else { return };
        let dir = l.dir();
        let status = git_status(&dir);
        // what changed, as a message: the names of the entries added or changed since the last commit
        let titles: Vec<String> = l.apps().iter().filter(|e| {
            let id = str_of(e, "id");
            self.published.get(&id) != Some(&list_of(e, "sha256")) || status.contains("knownapps.json")
        }).filter(|e| !self.published.contains_key(&str_of(e, "id"))).map(|e| str_of(e, "title")).take(6).collect();
        let message = if titles.is_empty() { "knownapps: update entries".to_string() } else { format!("knownapps: {}", titles.join(", ")) };
        self.publish = Some(Publish { status, message, output: String::new() });
    }
}

/// The Pogue installed for this user, else the one on the PATH.
fn pogue_exe() -> PathBuf {
    let installed = data_home().join("pogue/bin/pogue");
    if installed.is_file() { installed } else { PathBuf::from("pogue") }
}

fn git_status(dir: &Path) -> String {
    std::process::Command::new("git").arg("-C").arg(dir).args(["status", "--short", "--", "knownapps.json", "art", "downloads.txt"])
        .output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_else(|e| e.to_string())
}

/// The installed Store apps' package names (wine-pogue's apps folder).
fn installed_packages() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(data_home().join("wine-pogue/apps")).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".source").map(|n| n.split('@').next().unwrap_or(n).to_string()))
        .collect();
    out.sort();
    out.dedup();
    out
}

impl eframe::App for Editor {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if self.picking.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.picking = None;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.save();
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.list.as_ref().is_some_and(List::dirty) && !self.confirm_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }
        self.dropped_files(ctx);
        self.top_bar(ctx);
        egui::TopBottomPanel::bottom("status").frame(panel_frame(ctx, 18, 8)).show(ctx, |ui| {
        roomy_rows(ui);
            ui.label(RichText::new(&self.status).small());
        });
        if self.list.is_none() {
            egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::same(28))).show(ctx, |ui| {
        roomy_rows(ui);
                ui.heading("Pogue's known games");
                if let Some(e) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, e);
                }
                ui.label("Open pogue-data's knownapps.json (Open… above), or make a new one.");
                if ui.button("New list…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name("knownapps.json").save_file() {
                        let mut l = List::new(&p);
                        if l.save().is_ok() {
                            self.open(&p);
                        }
                    }
                }
            });
            return;
        }
        self.side_list(ctx);
        egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(28, 20))).show(ctx, |ui| {
        roomy_rows(ui);
            // sideways too, in a narrow window (the entry's rows are as wide as they need)
            let mut area = egui::ScrollArea::both().auto_shrink(false);
            // POGUE_EDITOR_SCROLL=<pixels>: scrolled down so far (for screenshots)
            if let Some(y) = std::env::var("POGUE_EDITOR_SCROLL").ok().and_then(|y| y.parse().ok()) {
                area = area.vertical_scroll_offset(y);
            }
            area.show(ui, |ui| self.entry_ui(ui));
        });
        self.windows(ctx);
    }
}

impl Editor {
    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top").frame(panel_frame(ctx, 18, 12)).show(ctx, |ui| {
        roomy_rows(ui);
            // onto a second line when the window is narrow
            ui.horizontal_wrapped(|ui| {
                ui.strong("Pogue's known games");
                if let Some(l) = &self.list {
                    ui.label(RichText::new(l.path.display().to_string()).small().weak());
                }
                if ui.button("Open…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("knownapps.json", &["json"]).pick_file() {
                        self.open(&p);
                    }
                }
                let dirty = self.list.as_ref().is_some_and(List::dirty);
                if ui.add_enabled(dirty, egui::Button::new(if dirty { "Save •" } else { "Saved" })).on_hover_text("Ctrl+S").clicked() {
                    self.save();
                }
                if self.list.is_some() {
                    let problems = self.list.as_ref().map(|l| data::check(l, &self.published)).unwrap_or_default();
                    let serious = problems.iter().filter(|p| p.serious).count();
                    let text = match (problems.len(), serious) {
                        (0, _) => RichText::new("✔ No problems").color(Color32::from_rgb(90, 180, 90)),
                        (n, 0) => RichText::new(format!("⚠ {n} to look at")).color(Color32::from_rgb(220, 170, 60)),
                        (n, _) => RichText::new(format!("✖ {n} problem(s)")).color(Color32::LIGHT_RED),
                    };
                    if ui.button(text).clicked() {
                        self.problems_open = true;
                    }
                    if ui.button("▶ Try in Pogue").on_hover_text("Save, then start Pogue with this list instead of the published one, to see your games take it").clicked() {
                        self.try_in_pogue();
                    }
                    if ui.button("⬆ Publish…").on_hover_text("Commit the list and its pictures, and push them").clicked() {
                        self.open_publish();
                    }
                }
                if ui.button("⚙ Settings").clicked() {
                    self.settings_open = true;
                }
            });
        });
    }

    fn side_list(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("list").resizable(true).default_width(340.0).frame(panel_frame(ctx, 16, 14)).show(ctx, |ui| {
        roomy_rows(ui);
            ui.add(egui::TextEdit::singleline(&mut self.search).roomy().hint_text("Search names, ids, files, hashes").desired_width(f32::INFINITY));
            ui.horizontal_wrapped(|ui| {
                if ui.button("+ Game…").on_hover_text("Its program (several: one game each). Or drop programs on the window").clicked() {
                    if let Some(ps) = rfd::FileDialog::new().add_filter("Programs", &["exe", "EXE", "com", "COM", "bat", "BAT"]).pick_files() {
                        self.add_programs(ps, None);
                    }
                }
                if ui.button("+ Store app…").clicked() {
                    self.store_pick = Some(String::new());
                }
                if ui.button("Import from Pogue…").on_hover_text("Games set up in Pogue: new ones added, and the name and options of those in the list updated to how you set them up there (never their pictures)").clicked() {
                    self.read_pogue();
                }
            });
            ui.separator();
            // entries with a problem: ✖ when Pogue would skip it or do something unwanted, ⚠ to look at
            let mut marks: BTreeMap<usize, bool> = BTreeMap::new();
            for p in self.list.as_ref().map(|l| data::check(l, &self.published)).unwrap_or_default() {
                if let Some(i) = p.entry {
                    *marks.entry(i).or_default() |= p.serious;
                }
            }
            let q = self.search.to_lowercase();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let Some(l) = &self.list else { return };
                let mut order: Vec<usize> = (0..l.apps().len()).collect();
                order.sort_by_key(|&i| str_of(&l.apps()[i], "title").to_lowercase());
                for i in order {
                    let e = &l.apps()[i];
                    let hay = format!("{} {} {} {} {}", str_of(e, "title"), str_of(e, "id"), str_of(e, "exe"), list_of(e, "sha256").join(" "), list_of(e, "package").join(" ") + " " + &list_of(e, "game").join(" ")).to_lowercase();
                    if !q.is_empty() && !hay.contains(&q) {
                        continue;
                    }
                    let title = if str_of(e, "title").is_empty() { str_of(e, "id") } else { str_of(e, "title") };
                    let k = kind_of(e);
                    let n = list_of(e, "sha256").len() + list_of(e, "package").len() + list_of(e, "game").len();
                    let text = match marks.get(&i) {
                        Some(true) => RichText::new(format!("✖ {title}")).color(Color32::LIGHT_RED),
                        Some(false) => RichText::new(format!("⚠ {title}")).color(Color32::from_rgb(220, 170, 60)),
                        None => RichText::new(title),
                    };
                    let r = list_row(ui, self.selected == Some(i), text);
                    let r = r.on_hover_text(format!("{} · {n} {}", kind_label(k), if k == For::Store { "package(s)" } else if k == For::Console { "game(s)" } else { "release(s)" }));
                    if r.clicked() {
                        self.selected = Some(i);
                        self.picking = None;
                        self.new_hash.clear();
                        self.new_package.clear();
                    }
                }
            });
        });
    }

    fn dropped_files(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if files.is_empty() || self.list.is_none() {
            return;
        }
        let ext = |p: &PathBuf| p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let programs: Vec<PathBuf> = files.iter().filter(|p| ["exe", "com", "bat"].contains(&ext(p).as_str())).cloned().collect();
        let pictures: Vec<PathBuf> = files.iter().filter(|p| ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"].contains(&ext(p).as_str())).cloned().collect();
        if programs.is_empty() && pictures.is_empty() {
            self.status = "Drop programs (.exe, .com) or pictures".into();
        } else if self.selected.is_none() && pictures.is_empty() {
            self.add_programs(programs, None);
        } else {
            self.dropped = Some(Dropped { programs, pictures });
        }
    }

    // ------------------------------------------------------------------------------------------- the entry

    fn entry_ui(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.selected.filter(|&i| self.list.as_ref().is_some_and(|l| i < l.apps().len())) else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.heading("Choose a game, or add one");
                ui.label("Drop a game's program (.exe, .com) on the window to add it: its SHA-256 is counted and its name guessed.");
            });
            return;
        };
        let published = self.published.clone();
        // this entry's problems, at the top of its page
        let mine: Vec<data::Problem> = self.list.as_ref().map(|l| data::check(l, &published)).unwrap_or_default()
            .into_iter().filter(|p| p.entry == Some(i)).collect();
        if !mine.is_empty() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for p in &mine {
                    ui.label(RichText::new(format!("{} {}", if p.serious { "✖" } else { "⚠" }, p.text))
                        .color(if p.serious { Color32::LIGHT_RED } else { Color32::from_rgb(220, 170, 60) }));
                }
            });
            ui.add_space(8.0);
        }
        let mut act: Vec<Act> = Vec::new();
        {
            let list = self.list.as_mut().unwrap();
            let id_before = str_of(&list.apps()[i], "id");
            let is_published = published.contains_key(&id_before);
            let e = &mut list.apps_mut()[i];
            let k = kind_of(e);
            // ------------------------------------------------------------------ name, id, kind
            ui.horizontal(|ui| {
                let mut title = str_of(e, "title");
                ui.label(RichText::new("Name").strong());
                if ui.add(egui::TextEdit::singleline(&mut title).roomy().font(egui::TextStyle::Heading).desired_width(520.0)).changed() {
                    data::set_str(e, "title", &title);
                    if !is_published {
                        act.push(Act::IdFromTitle(i));
                    }
                }
                if ui.button("🔍 Names online").on_hover_text("Wikipedia's articles of this name (SteamGridDB's too, with a key)").clicked() {
                    act.push(Act::WebNames(str_of(e, "id"), title.clone()));
                }
            });
            if let Some(s) = self.suggested.get(&id_before).filter(|s| !s.is_empty()) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Suggested:").weak());
                    for n in s {
                        if ui.button(n).clicked() {
                            data::set_str(e, "title", n);
                            if !is_published {
                                act.push(Act::IdFromTitle(i));
                            }
                        }
                    }
                });
            }
            egui::Grid::new("ident").num_columns(2).spacing([18.0, 10.0]).show(ui, |ui| {
                ui.label("Id");
                ui.horizontal(|ui| {
                    let mut id = str_of(e, "id");
                    let r = ui.add_enabled(!is_published, egui::TextEdit::singleline(&mut id).roomy().font(egui::TextStyle::Monospace).desired_width(260.0));
                    if r.changed() {
                        data::set_str(e, "id", &data::slug(&id));
                    }
                    ui.label(RichText::new(if is_published { "published: never changed (games remember it)" } else { "made from the name until it's published" }).weak().small());
                });
                ui.end_row();
                ui.label("Kind");
                let mut kk = k;
                egui::ComboBox::from_id_salt("kind").selected_text(kind_label(kk)).show_ui(ui, |ui| {
                    for x in [For::Windows, For::Win3x, For::Dos, For::Store, For::Console] {
                        ui.selectable_value(&mut kk, x, kind_label(x));
                    }
                });
                if kk != k {
                    data::set_str(e, "kind", data::kind_key(kk));
                }
                ui.end_row();
                if !matches!(k, For::Store | For::Console) {
                    ui.label("Program");
                    let mut exe = str_of(e, "exe");
                    if ui.add(egui::TextEdit::singleline(&mut exe).roomy().hint_text("GAUNTLET.EXE (a note for readers)").desired_width(260.0)).changed() {
                        data::set_str(e, "exe", &exe);
                    }
                    ui.end_row();
                }
                ui.label("Needs Pogue");
                let mp = str_of(e, "min_pogue");
                ui.label(if mp.is_empty() { format!("any with the list ({}): set by the options it uses", schema::FIRST_VERSION) } else { mp });
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if ui.button("Duplicate").on_hover_text("A copy without its hashes: another edition with other options").clicked() {
                    act.push(Act::Duplicate(i));
                }
                if ui.button("Merge…").on_hover_text("Another entry for the same game merged into this one: its hashes, \
                    package names, and the pictures and options this one hasn't got").clicked() {
                    act.push(Act::AskMerge(i));
                }
                if ui.button(RichText::new("Delete…").color(Color32::LIGHT_RED)).clicked() {
                    act.push(Act::AskDelete(i));
                }
            });
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // ------------------------------------------------------------------ what finds it
            if matches!(k, For::Store | For::Console) {
                let key = if k == For::Store { "package" } else { "game" };
                ui.heading(if k == For::Store { "Package names" } else { "Games (Pogue's name for each release)" });
                let mut pk = list_of(e, key);
                let mut remove = None;
                for (j, p) in pk.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.monospace(p);
                        if ui.button("✖").clicked() {
                            remove = Some(j);
                        }
                    });
                }
                if let Some(j) = remove {
                    pk.remove(j);
                    data::set_list(e, key, &pk);
                }
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.new_package).roomy().hint_text(if k == For::Store { "Publisher.AppName" } else { "psp:ulus10160" }).desired_width(300.0));
                    if ui.button("Add").clicked() && !self.new_package.trim().is_empty() {
                        pk.push(self.new_package.trim().to_string());
                        data::set_list(e, key, &pk);
                        self.new_package.clear();
                    }
                    if k == For::Console {
                        return;
                    }
                    egui::ComboBox::from_id_salt("installed").selected_text("From installed apps…").width(240.0).show_ui(ui, |ui| {
                        for n in installed_packages() {
                            if ui.selectable_label(false, &n).clicked() && !pk.contains(&n) {
                                pk.push(n);
                                data::set_list(e, key, &pk);
                            }
                        }
                    });
                });
                // the free add-ons the Store listed, imported from Pogue: what a game gets when the Store can't be asked
                let mut addons = e.get("addons").and_then(Value::as_array).cloned().unwrap_or_default();
                if !addons.is_empty() {
                    ui.add_space(6.0);
                    ui.heading("Free add-ons");
                    ui.label(RichText::new(format!("Turned on in the game when the Microsoft Store can't list them (Store ID {}). Imported from Pogue.",
                                                   Some(str_of(e, "store_id")).filter(|s| !s.is_empty()).unwrap_or_else(|| "unknown".into()))).weak().small());
                    let mut remove = None;
                    for (j, a) in addons.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(str_of(a, "title"));
                            ui.monospace(RichText::new(str_of(a, "store_id")).weak());
                            if ui.button("✖").clicked() {
                                remove = Some(j);
                            }
                        });
                    }
                    if let Some(j) = remove {
                        addons.remove(j);
                        if let Value::Object(m) = e {
                            if addons.is_empty() {
                                m.remove("addons");
                                m.remove("store_id");
                            } else {
                                m.insert("addons".into(), Value::Array(addons));
                            }
                        }
                    }
                }
            } else {
                ui.heading("Releases (the program's SHA-256)");
                ui.label(RichText::new("One per release of the game whose program differs (shareware, registered, 1.0, 1.1, GOG …): each is found by it.").weak().small());
                let mut shas = list_of(e, "sha256");
                let mut releases = e.get("releases").and_then(Value::as_object).cloned().unwrap_or_default();
                let mut remove = None;
                let mut relabel = None;
                {
                    for (j, h) in shas.iter().enumerate() {
                        ui.horizontal(|ui| {
                        ui.monospace(format!("{}…{}", h.get(..16).unwrap_or(h), h.get(h.len().saturating_sub(8)..).unwrap_or(""))).on_hover_text(h);
                        let mut label = releases.get(h).and_then(Value::as_str).unwrap_or_default().to_string();
                        if ui.add(egui::TextEdit::singleline(&mut label).roomy().hint_text("which release (a note)").desired_width(220.0)).changed() {
                            relabel = Some((h.clone(), label));
                        }
                            if ui.button("✖").on_hover_text("Take it out").clicked() {
                                remove = Some(j);
                            }
                            if let Some(p) = self.programs.get(h) {
                                ui.add(egui::Label::new(RichText::new(p.display().to_string()).small().weak()).truncate()).on_hover_text(p.display().to_string());
                            }
                        });
                    }
                }
                if let Some((h, l)) = relabel {
                    if l.trim().is_empty() { releases.remove(&h); } else { releases.insert(h, Value::String(l)); }
                    if let Value::Object(m) = e {
                        if releases.is_empty() { m.remove("releases"); } else { m.insert("releases".into(), Value::Object(releases.clone())); }
                    }
                }
                if let Some(j) = remove {
                    let h = shas.remove(j);
                    data::set_list(e, "sha256", &shas);
                    if let Some(Value::Object(r)) = e.get_mut("releases") {
                        r.remove(&h);
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Add another release's program…").clicked() {
                        act.push(Act::AddPrograms(str_of(e, "id")));
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.new_hash).roomy().hint_text("or paste a SHA-256").font(egui::TextStyle::Monospace).desired_width(300.0));
                    let h = self.new_hash.trim().to_lowercase();
                    if ui.add_enabled(h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()), egui::Button::new("Add")).clicked() {
                        if !shas.contains(&h) {
                            shas.push(h);
                            data::set_list(e, "sha256", &shas);
                        }
                        self.new_hash.clear();
                    }
                });
            }
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // ------------------------------------------------------------------ notes
            ui.heading("Notes");
            ui.label(RichText::new("Shown in the game's sidebar: what to know to play it that an option can't set.").weak().small());
            let mut notes: Vec<(String, bool)> = e.get("notes").and_then(Value::as_array).into_iter().flatten().map(|n| match n {
                Value::String(s) => (s.clone(), false),
                v => (str_of(v, "text"), str_of(v, "level").eq_ignore_ascii_case("warning")),
            }).collect();
            let before = notes.clone();
            let mut remove = None;
            for (j, (t, w)) in notes.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt(("level", j)).width(90.0).selected_text(if *w { "Warning" } else { "Info" }).show_ui(ui, |ui| {
                        ui.selectable_value(w, false, "Info (blue)");
                        ui.selectable_value(w, true, "Warning (yellow)");
                    });
                    ui.add(egui::TextEdit::multiline(t).roomy().desired_rows(1).desired_width(560.0));
                    if ui.button("✖").clicked() {
                        remove = Some(j);
                    }
                });
            }
            if let Some(j) = remove {
                notes.remove(j);
            }
            if ui.button("+ Note").clicked() {
                notes.push((String::new(), false));
            }
            if notes != before {
                if let Value::Object(m) = e {
                    if notes.is_empty() {
                        m.remove("notes");
                    } else {
                        m.insert("notes".into(), Value::Array(notes.iter().map(|(t, w)| if *w {
                            serde_json::json!({ "text": t, "level": "warning" })
                        } else {
                            Value::String(t.clone())
                        }).collect()));
                    }
                }
            }
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // ------------------------------------------------------------------ options
            ui.heading("Options");
            ui.label(RichText::new("Only what's ticked is set: a player's own choice always wins, and what isn't set stays Pogue's default.").weak().small());
            options_ui(ui, e, k);
        }
        // ---------------------------------------------------------------------- pictures (they need self)
        ui.separator();
        self.pictures_ui(ui, i);
        for a in act {
            self.act(a);
        }
    }

    fn pictures_ui(&mut self, ui: &mut egui::Ui, i: usize) {
        ui.heading("Pictures");
        ui.label(RichText::new("PNG or JPEG files in the list's art/ folder. A picture that isn't its slot's shape sits on its background colour.").weak().small());
        let (id, k, dir) = {
            let l = self.list.as_ref().unwrap();
            (str_of(&l.apps()[i], "id"), kind_of(&l.apps()[i]), l.dir())
        };
        let mut act = Vec::new();
        ui.horizontal_top(|ui| {
            for (slot, label, help) in data::SLOTS {
                ui.vertical(|ui| {
                    ui.set_width(match *slot { "icon" => 300.0, "cover" => 220.0, _ => 300.0 });
                    ui.strong(*label);
                    ui.label(RichText::new(*help).small().weak());
                    let art = self.list.as_ref().unwrap().apps()[i].get(*slot).cloned();
                    let size = match *slot { "icon" => egui::vec2(180.0, 180.0), "cover" => egui::vec2(150.0, 225.0), _ => egui::vec2(290.0, 136.0) };
                    match &art {
                        Some(a) => {
                            let (file, sha) = (str_of(a, "file"), str_of(a, "sha256"));
                            let (bg, align) = (str_of(a, "background"), str_of(a, "align"));
                            let key = format!("{file}|{sha}|{bg}|{align}");
                            let path = dir.join(&file);
                            let tex = self.texture(&key, || {
                                let d = std::fs::read(&path).ok()?;
                                known_art::compose(&d, schema::art_aspect(slot), Some(bg.as_str()).filter(|s| !s.is_empty()), Some(align.as_str()).filter(|s| !s.is_empty()))
                            });
                            let picking = self.picking.as_ref().is_some_and(|(pi, ps)| *pi == i && ps == slot);
                            let (r, p) = ui.allocate_painter(size, if picking { egui::Sense::click() } else { egui::Sense::hover() });
                            p.rect_filled(r.rect, 4.0, ui.visuals().extreme_bg_color);
                            if let Some(t) = tex {
                                let s = t.size_vec2();
                                let k = (size.x / s.x).min(size.y / s.y);
                                let rect = egui::Rect::from_center_size(r.rect.center(), s * k);
                                p.image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                                if picking {
                                    p.rect_stroke(r.rect, 4.0, egui::Stroke::new(2.0, ui.visuals().selection.bg_fill), egui::StrokeKind::Outside);
                                    // the colour under the pointer, from the picture as shown
                                    let under = r.hover_pos().filter(|pos| rect.contains(*pos)).and_then(|pos| {
                                        let px = self.pixels.get(&key)?;
                                        let x = (((pos.x - rect.min.x) / rect.width()) * px.width() as f32) as u32;
                                        let y = (((pos.y - rect.min.y) / rect.height()) * px.height() as f32) as u32;
                                        let c = px.get_pixel(x.min(px.width() - 1), y.min(px.height() - 1)).0;
                                        (c[3] >= 128).then_some([c[0], c[1], c[2]])
                                    });
                                    if r.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                                    }
                                    if let (Some([cr, cg, cb]), Some(pos)) = (under, r.hover_pos()) {
                                        let hex = format!("#{cr:02x}{cg:02x}{cb:02x}");
                                        let sw = egui::Rect::from_min_size(pos + egui::vec2(14.0, 14.0), egui::vec2(26.0, 26.0));
                                        let fg = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("dropper")));
                                        fg.rect_filled(sw, 4.0, Color32::from_rgb(cr, cg, cb));
                                        fg.rect_stroke(sw, 4.0, egui::Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Outside);
                                        if r.clicked() {
                                            act.push(Act::ArtField(i, slot.to_string(), "background", Some(hex)));
                                            act.push(Act::StopPicking);
                                        }
                                    }
                                }
                            }
                            ui.label(RichText::new(&file).small().weak());
                            // the background colour and where it sits
                            if schema::art_aspect(slot).is_some() {
                                ui.horizontal(|ui| {
                                    let mut on = !bg.is_empty();
                                    if ui.checkbox(&mut on, "Background").changed() {
                                        act.push(Act::ArtField(i, slot.to_string(), "background", on.then(|| "#000000".to_string())));
                                    }
                                    if on {
                                        let [r, g, b, a] = known_art::parse_color(&bg).unwrap_or([0, 0, 0, 255]);
                                        let mut c = Color32::from_rgba_unmultiplied(r, g, b, a);
                                        if ui.color_edit_button_srgba(&mut c).changed() {
                                            let [r, g, b, a] = c.to_srgba_unmultiplied();
                                            let hex = if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") };
                                            act.push(Act::ArtField(i, slot.to_string(), "background", Some(hex)));
                                        }
                                        let mut hex = bg.clone();
                                        if ui.add(egui::TextEdit::singleline(&mut hex).roomy().desired_width(80.0).font(egui::TextStyle::Monospace)).changed() {
                                            act.push(Act::ArtField(i, slot.to_string(), "background", Some(hex)));
                                        }
                                    }
                                });
                                ui.horizontal(|ui| {
                                    let picking = self.picking.as_ref().is_some_and(|(pi, ps)| *pi == i && ps == slot);
                                    if ui.add(egui::Button::new("🖊 Pick from picture").selected(picking)).on_hover_text("Then click the colour on the picture (Esc: stop)").clicked() {
                                        act.push(if picking { Act::StopPicking } else { Act::StartPicking(i, slot.to_string()) });
                                    }
                                    if ui.button("Auto").on_hover_text("The colour most of the picture's edge is").clicked() {
                                        act.push(Act::AutoBackground(i, slot.to_string()));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Align");
                                    let name = schema::ALIGNS.iter().find(|a| a.0 == align).map(|a| a.1).unwrap_or("Centre");
                                    egui::ComboBox::from_id_salt(("align", *slot)).selected_text(name).show_ui(ui, |ui| {
                                        for (v, l) in schema::ALIGNS {
                                            if ui.selectable_label(*v == align, *l).clicked() {
                                                act.push(Act::ArtField(i, slot.to_string(), "align", Some(v.to_string()).filter(|v| !v.is_empty())));
                                            }
                                        }
                                    });
                                });
                            }
                        }
                        None => {
                            let (r, p) = ui.allocate_painter(size, egui::Sense::hover());
                            p.rect_stroke(r.rect, 4.0, egui::Stroke::new(1.0, ui.visuals().weak_text_color()), egui::StrokeKind::Inside);
                            p.text(r.rect.center(), egui::Align2::CENTER_CENTER, "none", egui::FontId::proportional(13.0), ui.visuals().weak_text_color());
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Find…").clicked() {
                            act.push(Act::Find(id.clone(), slot.to_string()));
                        }
                        if ui.button("File…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "PNG", "JPG"]).pick_file() {
                                match std::fs::read(&p) {
                                    Ok(d) => act.push(Act::Picture(id.clone(), slot.to_string(), d)),
                                    Err(e) => self.status = e.to_string(),
                                }
                            }
                        }
                        if *slot == "icon" && matches!(k, For::Windows | For::Win3x) && ui.button("From its program").on_hover_text("The program's own icon (one added this session)").clicked() {
                            act.push(Act::ProgramIcon(i));
                        }
                        if art.is_some() && ui.button("Remove").clicked() {
                            act.push(Act::RemoveArt(i, slot.to_string()));
                        }
                    });
                });
            }
        });
        for a in act {
            self.act(a);
        }
    }

    fn act(&mut self, a: Act) {
        match a {
            Act::StartPicking(i, slot) => self.picking = Some((i, slot)),
            Act::StopPicking => self.picking = None,
            Act::AutoBackground(i, slot) => {
                let l = self.list.as_mut().unwrap();
                let file = l.apps()[i].get(&slot).map(|a| str_of(a, "file")).unwrap_or_default();
                let img = std::fs::read(l.dir().join(&file)).ok().and_then(|d| image::load_from_memory(&d).ok());
                match img.as_ref().and_then(data::edge_colour) {
                    Some(c) => {
                        self.status = format!("Its edge is {c}");
                        self.act(Act::ArtField(i, slot, "background", Some(c)));
                    }
                    None => self.status = "Its edge isn't one colour: pick one from the picture".into(),
                }
            }
            Act::IdFromTitle(i) => {
                let l = self.list.as_mut().unwrap();
                let old = str_of(&l.apps()[i], "id");
                let id = l.new_id(&str_of(&l.apps()[i], "title"), Some(i));
                if id != old {
                    data::set_str(&mut l.apps_mut()[i], "id", &id);
                    if let Some(s) = self.suggested.remove(&old) {
                        self.suggested.insert(id, s);
                    }
                }
            }
            Act::WebNames(id, title) => {
                let (tx, ctx) = self.send();
                let key = self.cfg.sgdb_key.clone();
                self.status = "Looking for names…".into();
                std::thread::spawn(move || {
                    let mut names = web::wiki_titles(&title);
                    if !key.trim().is_empty() {
                        if let (Ok(n), Ok(g)) = (names.as_mut(), web::sgdb_search(&key, &title)) {
                            n.extend(g.into_iter().map(|g| g.name));
                        }
                    }
                    let _ = tx.send(Msg::WebNames { id, names });
                    ctx.request_repaint();
                });
            }
            Act::Duplicate(i) => {
                let l = self.list.as_mut().unwrap();
                let mut e = l.apps()[i].clone();
                let id = l.new_id(&format!("{} copy", str_of(&e, "title")), None);
                data::set_str(&mut e, "id", &id);
                if let Value::Object(m) = &mut e {
                    m.remove("sha256");
                    m.remove("releases");
                    m.remove("package");
                    m.remove("game");
                }
                l.apps_mut().push(e);
                self.selected = Some(l.apps().len() - 1);
            }
            Act::AskDelete(i) => self.confirm_delete = Some(i),
            Act::AskMerge(i) => self.merging = Some((i, String::new(), None)),
            Act::AddPrograms(id) => {
                if let Some(ps) = rfd::FileDialog::new().add_filter("Programs", &["exe", "EXE", "com", "COM", "bat", "BAT"]).pick_files() {
                    self.add_programs(ps, Some(id));
                }
            }
            Act::Find(id, slot) => {
                let l = self.list.as_ref().unwrap();
                let title = l.find(&id).map(|i| str_of(&l.apps()[i], "title")).unwrap_or_default();
                let source = if self.cfg.sgdb_key.trim().is_empty() { Source::Wikipedia } else { Source::Sgdb };
                self.finder = Some(Finder { id, slot, query: title, source, games: Vec::new(), game: None, found: Vec::new(), busy: false, error: None, url: String::new() });
                self.find_pictures();
            }
            Act::Picture(id, slot, d) => self.set_picture(&id, &slot, &d),
            Act::ProgramIcon(i) => {
                let l = self.list.as_ref().unwrap();
                let e = &l.apps()[i];
                let icon = list_of(e, "sha256").iter().filter_map(|h| self.programs.get(h)).find_map(|p| {
                    let mut f = std::fs::File::open(p).ok()?;
                    peicon::icon_png(&mut f)
                });
                match icon {
                    Some(png) => {
                        let id = str_of(e, "id");
                        self.set_picture(&id, "icon", &png);
                    }
                    None => self.status = "No icon: add the program this session (Add another release's program…), or it has none".into(),
                }
            }
            Act::RemoveArt(i, slot) => {
                let l = self.list.as_mut().unwrap();
                if let Value::Object(m) = &mut l.apps_mut()[i] {
                    m.remove(&slot);
                }
                self.status = format!("Its {slot} is out of the list (the file stays in art/ until you delete it)");
            }
            Act::ArtField(i, slot, field, v) => {
                let l = self.list.as_mut().unwrap();
                if let Some(Value::Object(a)) = l.apps_mut()[i].get_mut(&slot) {
                    match v {
                        Some(v) => {
                            a.insert(field.into(), Value::String(v));
                        }
                        None => {
                            a.remove(field);
                        }
                    }
                }
            }
        }
    }

    // --------------------------------------------------------------------------------------------- windows

    fn windows(&mut self, ctx: &egui::Context) {
        if let Some(i) = self.confirm_delete {
            let title = self.list.as_ref().and_then(|l| l.apps().get(i)).map(|e| str_of(e, "title")).unwrap_or_default();
            let mut keep = true;
            popup(ctx, "Delete the entry?").collapsible(false).resizable(false).show(ctx, |ui| {
        roomy_rows(ui);
                ui.label(format!("{title} goes from the list. Games that took its values keep them, and its pictures stay in art/."));
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Delete").color(Color32::LIGHT_RED)).clicked() {
                        if let Some(l) = self.list.as_mut() {
                            l.apps_mut().remove(i);
                        }
                        self.selected = None;
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
            if !keep {
                self.confirm_delete = None;
            }
        }
        self.merge_window(ctx);
        if self.confirm_close {
            popup(ctx, "Save the list?").collapsible(false).resizable(false).show(ctx, |ui| {
        roomy_rows(ui);
                ui.label("It has changes that aren't saved.");
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        self.save();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button("Don't save").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_close = false;
                    }
                });
            });
        }
        if self.settings_open {
            let mut open = true;
            popup(ctx, "Settings").open(&mut open).collapsible(false).show(ctx, |ui| {
        roomy_rows(ui);
                ui.label("SteamGridDB API key (free: steamgriddb.com, Preferences, API), for covers, icons and banners:");
                ui.horizontal(|ui| {
                    if ui.add(egui::TextEdit::singleline(&mut self.cfg.sgdb_key).roomy().password(true).desired_width(320.0)).changed() {
                        self.cfg.save();
                    }
                    if ui.button("Get one").clicked() {
                        web::open("https://www.steamgriddb.com/profile/preferences/api");
                    }
                });
                ui.label(RichText::new(format!("Kept in {} (only you can read it)", config_file().display())).small().weak());
            });
            self.settings_open = open;
        }
        if self.problems_open {
            let mut open = true;
            let problems = self.list.as_ref().map(|l| data::check(l, &self.published)).unwrap_or_default();
            let mut go = None;
            popup(ctx, "Problems").open(&mut open).default_width(560.0).show(ctx, |ui| {
        roomy_rows(ui);
                if problems.is_empty() {
                    ui.label("None: Pogue can use every entry.");
                }
                ui.vertical(|ui| {
                    for p in &problems {
                        let text = RichText::new(format!("{} {}", if p.serious { "✖" } else { "⚠" }, p.text))
                            .color(if p.serious { Color32::LIGHT_RED } else { Color32::from_rgb(220, 170, 60) });
                        if ui.selectable_label(false, text).clicked() {
                            go = p.entry;
                        }
                    }
                });
            });
            if go.is_some() {
                self.selected = go;
            }
            self.problems_open = open;
        }
        if let Some(mut q) = self.store_pick.take() {
            let mut keep = true;
            let mut add: Option<String> = None;
            popup(ctx, "Add a Store app").collapsible(false).show(ctx, |ui| {
        roomy_rows(ui);
                ui.label("Its package name: one installed here, or typed.");
                ui.add(egui::TextEdit::singleline(&mut q).roomy().hint_text("Publisher.AppName").desired_width(320.0));
                ui.vertical(|ui| {
                    for n in installed_packages().into_iter().filter(|n| n.to_lowercase().contains(&q.to_lowercase())) {
                        if ui.selectable_label(false, &n).clicked() {
                            add = Some(n);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!q.trim().is_empty(), egui::Button::new("Add")).clicked() {
                        add = Some(q.trim().to_string());
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
            if let Some(n) = add {
                let l = self.list.as_mut().unwrap();
                if let Some(j) = l.apps().iter().position(|e| list_of(e, "package").iter().any(|p| p.eq_ignore_ascii_case(&n))) {
                    self.selected = Some(j);
                    self.status = format!("{n} is in the list already");
                } else {
                    let title = n.rsplit('.').next().unwrap_or(&n).to_string();
                    let id = l.new_id(&title, None);
                    l.apps_mut().push(serde_json::json!({ "id": id, "title": "", "kind": "store", "package": [n] }));
                    self.selected = Some(l.apps().len() - 1);
                }
                keep = false;
            }
            if keep {
                self.store_pick = Some(q);
            }
        }
        if let Some(d) = self.dropped.take() {
            let mut keep = true;
            let sel = self.selected.and_then(|i| self.list.as_ref()?.apps().get(i).map(|e| (str_of(e, "id"), str_of(e, "title"))));
            popup(ctx, "Dropped files").collapsible(false).show(ctx, |ui| {
        roomy_rows(ui);
                if !d.programs.is_empty() {
                    ui.label(format!("{} program(s):", d.programs.len()));
                    ui.horizontal(|ui| {
                        if ui.button("New games").clicked() {
                            self.add_programs(d.programs.clone(), None);
                            if d.pictures.is_empty() {
                                keep = false;
                            }
                        }
                        if let Some((id, title)) = &sel {
                            if ui.button(format!("Other releases of {title}")).clicked() {
                                self.add_programs(d.programs.clone(), Some(id.clone()));
                                if d.pictures.is_empty() {
                                    keep = false;
                                }
                            }
                        }
                    });
                }
                if let (Some(p), Some((id, title))) = (d.pictures.first(), &sel) {
                    ui.label(format!("{} as {title}'s:", p.file_name().unwrap_or_default().to_string_lossy()));
                    ui.horizontal(|ui| {
                        for (slot, label, _) in data::SLOTS {
                            if ui.button(*label).clicked() {
                                match std::fs::read(p) {
                                    Ok(b) => self.set_picture(id, slot, &b),
                                    Err(e) => self.status = e.to_string(),
                                }
                                keep = false;
                            }
                        }
                    });
                } else if !d.pictures.is_empty() {
                    ui.label("Choose a game first to give it a picture.");
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
            if keep {
                self.dropped = Some(d);
            }
        }
        self.finder_window(ctx);
        self.import_window(ctx);
        self.publish_window(ctx);
    }

    fn finder_window(&mut self, ctx: &egui::Context) {
        let Some(mut f) = self.finder.take() else { return };
        let mut open = true;
        let mut search = false;
        let mut pick: Option<String> = None;
        let has_key = !self.cfg.sgdb_key.trim().is_empty();
        let slot_label = data::SLOTS.iter().find(|s| s.0 == f.slot).map(|s| s.1).unwrap_or("");
        // a fixed size, from the editor's window each frame: a search with many pictures wraps and scrolls inside it
        // rather than widening the window past the screen (where its close button can't be reached)
        let area = ctx.screen_rect().shrink(32.0);
        let size = egui::vec2((area.width() - 36.0).clamp(300.0, 980.0), (area.height() - 70.0 - 36.0).clamp(200.0, 760.0));
        popup(ctx, format!("Find a {}", slot_label.to_lowercase())).open(&mut open).fixed_size(size).show(ctx, |ui| {
        roomy_rows(ui);
        ui.set_max_width(size.x);
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut f.query).roomy().desired_width(ui.available_width().min(360.0)));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    f.game = None;
                    search = true;
                }
                if ui.button("Search").clicked() {
                    f.game = None;
                    search = true;
                }
                if ui.button("Google Images ↗").on_hover_text("In your browser: copy a picture's address there (right-click, Copy Image Address) and paste it below").clicked() {
                    let extra = match f.slot.as_str() { "icon" => " icon", "cover" => " box art cover", _ => " banner" };
                    web::open_google_images(&format!("{}{extra}", f.query));
                }
            });
            ui.horizontal_wrapped(|ui| {
                let before = f.source;
                ui.add_enabled_ui(has_key, |ui| ui.radio_value(&mut f.source, Source::Sgdb, "SteamGridDB"))
                    .response.on_disabled_hover_text("Needs an API key: Settings");
                ui.radio_value(&mut f.source, Source::Wikipedia, "Wikipedia (its articles' pictures)");
                if before != f.source {
                    f.game = None;
                    f.games.clear();
                    search = true;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Or a picture's address:");
                ui.add(egui::TextEdit::singleline(&mut f.url).roomy().hint_text("https://…").desired_width(ui.available_width().min(420.0)));
                if ui.add_enabled(f.url.starts_with("http"), egui::Button::new("Use it")).clicked() {
                    pick = Some(f.url.trim().to_string());
                }
            });
            ui.separator();
            if f.busy {
                ui.spinner();
            }
            if let Some(e) = &f.error {
                ui.colored_label(Color32::from_rgb(220, 170, 60), e);
            }
            if f.source == Source::Sgdb && f.game.is_none() && !f.games.is_empty() {
                ui.label("Which game?");
                ui.vertical(|ui| {
                    for g in f.games.clone() {
                        if ui.selectable_label(false, format!("{}{}", g.name, g.year.map(|y| format!(" ({y})")).unwrap_or_default())).clicked() {
                            f.game = Some(g.id);
                            search = true;
                        }
                    }
                });
            }
            if !f.found.is_empty() {
                if f.source == Source::Sgdb && ui.button("⬅ Other games").clicked() {
                    f.game = None;
                    f.found.clear();
                }
                ui.vertical(|ui| {
                    ui.set_max_width(size.x);
                    ui.horizontal_wrapped(|ui| {
                        for x in f.found.clone() {
                            ui.vertical(|ui| {
                                ui.set_width(170.0);
                                let data = self.thumbs.get(&x.thumb).cloned().flatten();
                                let tex = data.filter(|d| !d.is_empty()).and_then(|d| self.texture(&format!("thumb:{}", x.thumb), || Some(d)));
                                let size = egui::vec2(160.0, 160.0);
                                match tex {
                                    Some(t) => {
                                        let s = t.size_vec2();
                                        let k = (size.x / s.x).min(size.y / s.y);
                                        if ui.add(egui::ImageButton::new((t.id(), s * k))).on_hover_text(&x.full).clicked() {
                                            pick = Some(x.full.clone());
                                        }
                                    }
                                    None => {
                                        ui.allocate_ui(size, |ui| { ui.spinner(); });
                                    }
                                }
                                ui.label(RichText::new(&x.label).small());
                            });
                        }
                    });
                });
            }
        });
        if search {
            self.finder = Some(f);
            self.find_pictures();
            return;
        }
        if let Some(url) = pick {
            let (id, slot) = (f.id.clone(), f.slot.clone());
            self.finder = Some(f);
            self.download_picture(id, slot, url);
            return;
        }
        if open {
            self.finder = Some(f);
        }
    }

    /// Another entry of the same kind chosen and merged into entry `into` (data::merge), then taken out of the list.
    fn merge_window(&mut self, ctx: &egui::Context) {
        let Some((into, mut query, mut chosen)) = self.merging.take() else { return };
        let Some(l) = self.list.as_ref() else { return };
        let Some(target) = l.apps().get(into).cloned() else { return };
        let name = |e: &Value| { let t = str_of(e, "title"); if t.is_empty() { str_of(e, "id") } else { t } };
        let kind = data::kind_of(&target);
        let q = query.to_lowercase();
        let others: Vec<(usize, String)> = l.apps().iter().enumerate()
            .filter(|(j, e)| *j != into && data::kind_of(e) == kind)
            .map(|(j, e)| (j, format!("{} ({})", name(e), str_of(e, "id"))))
            .filter(|(_, label)| q.is_empty() || label.to_lowercase().contains(&q))
            .collect();
        let gains = chosen.and_then(|j| l.apps().get(j)).map(|e| {
            let mut copy = target.clone();
            (name(e), str_of(e, "id"), data::merge(&mut copy, e))
        });
        let mut open = true;
        let mut go = false;
        let mut cancel = false;
        popup(ctx, format!("Merge into {}", name(&target))).open(&mut open).default_width(560.0).show(ctx, |ui| {
            roomy_rows(ui);
            ui.label(format!("Choose another {} entry for the same game. This one keeps its id, name and pictures, and gains the \
                other's program hashes and package names, and the pictures and options it hasn't got; the other goes from the list.",
                data::kind_label(kind)));
            ui.add(egui::TextEdit::singleline(&mut query).roomy().hint_text("Search names and ids").desired_width(f32::INFINITY));
            // short enough that Merge stays in sight in a small window
            let list_height = (ctx.screen_rect().height() - 480.0).clamp(100.0, 260.0);
            egui::ScrollArea::vertical().max_height(list_height).auto_shrink([false, true]).show(ui, |ui| {
                for (j, label) in &others {
                    if ui.selectable_label(chosen == Some(*j), label).clicked() {
                        chosen = Some(*j);
                    }
                }
                if others.is_empty() {
                    ui.weak("No other entry of this kind matches.");
                }
            });
            ui.separator();
            match &gains {
                Some((other, id, got)) => {
                    let what = if got.is_empty() { "nothing new".to_string() } else { got.join(", ") };
                    ui.label(format!("From {other}: {what}."));
                    ui.weak(format!("Players' games that took \"{id}\"'s values match this entry by their program from now on, \
                        and take its values again."));
                }
                None => {
                    ui.weak("No entry chosen.");
                }
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(gains.is_some(), egui::Button::new("Merge")).clicked() {
                    go = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        let open = open && !cancel;
        match (go, chosen) {
            (true, Some(j)) => {
                let l = self.list.as_mut().unwrap();
                let from = l.apps()[j].clone();
                let got = data::merge(&mut l.apps_mut()[into], &from);
                l.apps_mut().remove(j);
                let kept = if j < into { into - 1 } else { into };
                self.selected = Some(kept);
                self.status = format!("Merged {} into {}: {}.", name(&from), name(&target),
                    if got.is_empty() { "nothing new".to_string() } else { got.join(", ") });
            }
            _ if open => self.merging = Some((into, query, chosen)),
            _ => {}
        }
    }

    fn import_window(&mut self, ctx: &egui::Context) {
        let Some(mut games) = self.importing.take() else { return };
        let mut open = true;
        let mut go = false;
        popup(ctx, "Import from Pogue").open(&mut open).default_size([700.0, 560.0]).show(ctx, |ui| {
            roomy_rows(ui);
            ui.label("The games set up in your Pogue. A new one comes in with its program's hash, name, options and the icon you chose; \
                      one already in the list takes the name and options it has in Pogue (a Store app keeps the list's name). \
                      Pictures already in the list are never replaced.");
            // above the list, so they're there without scrolling to its end
            ui.horizontal(|ui| {
                if ui.button("All changed").on_hover_text("Every listed game that differs from its entry").clicked() {
                    games.iter_mut().filter(|g| g.listed.is_some() && g.importable()).for_each(|g| g.pick = true);
                }
                if ui.button("All new").clicked() {
                    games.iter_mut().filter(|g| g.listed.is_none() && g.importable()).for_each(|g| g.pick = true);
                }
                if ui.button("None").clicked() {
                    games.iter_mut().for_each(|g| g.pick = false);
                }
                let n = games.iter().filter(|g| g.pick).count();
                if ui.add_enabled(n > 0, egui::Button::new(format!("Import {n}"))).clicked() {
                    go = true;
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (heading, listed) in [("Changed in Pogue", true), ("Not in the list", false)] {
                    let mut shown = false;
                    for g in games.iter_mut().filter(|g| g.listed.is_some() == listed && g.importable()) {
                        if !shown {
                            ui.strong(heading);
                            shown = true;
                        }
                        let label = pogue::label(g);
                        ui.checkbox(&mut g.pick, label);
                        let extra = !listed && (!g.options.is_empty() || g.icon.is_some());
                        if g.changes.is_empty() && !extra {
                            continue;
                        }
                        ui.indent(&g.title, |ui| {
                            for c in &g.changes {
                                ui.label(RichText::new(pogue::describe(c, g.kind)).small());
                            }
                            if extra {
                                ui.label(RichText::new(format!("{} option(s){}", g.options.len(), if g.icon.is_some() { ", its icon" } else { "" })).weak().small());
                            }
                        });
                    }
                    if shown {
                        ui.add_space(8.0);
                    }
                }
                let same: Vec<String> = games.iter().filter(|g| !g.importable()).map(|g| match &g.listed {
                    Some(id) => format!("{} (as {id})", pogue::label(g)),
                    None => format!("{}: its program isn't there", pogue::label(g)),
                }).collect();
                if !same.is_empty() {
                    ui.collapsing(RichText::new(format!("{} already as they are in the list, or can't be imported", same.len())).weak(), |ui| {
                        for s in same {
                            ui.label(RichText::new(s).weak().small());
                        }
                    });
                }
            });
        });
        if go {
            self.import(games);
        } else if open {
            self.importing = Some(games);
        }
    }

    fn publish_window(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.publish.take() else { return };
        let mut open = true;
        let mut run = false;
        let dir = self.list.as_ref().map(List::dir).unwrap_or_default();
        popup(ctx, "Publish").open(&mut open).default_width(560.0).show(ctx, |ui| {
        roomy_rows(ui);
            ui.label(format!("In {}:", dir.display()));
            if p.status.trim().is_empty() {
                ui.label("Nothing to commit: the list and its pictures are as last committed.");
            } else {
                ui.monospace(&p.status);
                ui.label("Commit message:");
                ui.add(egui::TextEdit::singleline(&mut p.message).roomy().desired_width(f32::INFINITY));
                ui.label(RichText::new("Commits knownapps.json and art/, then pushes: players get it the next time Pogue starts.").small().weak());
                if ui.button("Commit and push").clicked() {
                    run = true;
                }
            }
            if !p.output.is_empty() {
                ui.separator();
                egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| ui.monospace(&p.output));
            }
        });
        if run {
            let (tx, ctx2) = self.send();
            let msg = p.message.clone();
            p.output = "Working…".into();
            std::thread::spawn(move || {
                let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&dir).args(args).output()
                    .map(|o| (o.status.success(), format!("$ git {}\n{}{}", args.join(" "), String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))))
                    .unwrap_or_else(|e| (false, e.to_string()));
                let mut out = String::new();
                for args in [vec!["add", "knownapps.json", "art"], vec!["commit", "-m", msg.as_str()], vec!["push"]] {
                    let (ok, text) = git(&args);
                    out += &text;
                    if !ok {
                        break;
                    }
                }
                let _ = tx.send(Msg::Git(out));
                ctx2.request_repaint();
            });
        }
        if open {
            self.publish = Some(p);
        }
    }
}

enum Act {
    StartPicking(usize, String),
    StopPicking,
    AutoBackground(usize, String),
    IdFromTitle(usize),
    WebNames(String, String),
    Duplicate(usize),
    AskDelete(usize),
    AskMerge(usize),
    AddPrograms(String),
    Find(String, String),
    Picture(String, String, Vec<u8>),
    ProgramIcon(usize),
    RemoveArt(usize, String),
    ArtField(usize, String, &'static str, Option<String>),
}

/// The options the entry may set for its kind of game, from the shared list (knownapps_schema::FIELDS): each set or
/// not (ticked), and its value.
fn options_ui(ui: &mut egui::Ui, e: &mut Value, k: For) {
    egui::Grid::new("options").num_columns(2).spacing([18.0, 10.0]).striped(true).show(ui, |ui| {
        if k == For::Console {
            console_rows(ui, e);
        } else {
            for f in schema::FIELDS.iter().filter(|f| f.games.contains(&k)) {
                if !matches!(f.kind, Kind::Controls) {
                    field_row(ui, e, f, f.label);
                }
            }
        }
    });
    if let Some(f) = schema::FIELDS.iter().find(|f| f.games.contains(&k) && matches!(f.kind, Kind::Controls)) {
        ui.add_space(6.0);
        egui::CollapsingHeader::new(RichText::new(f.label).strong()).id_salt("controls").default_open(data::option(e, "controls").is_some()).show(ui, |ui| {
            ui.label(RichText::new(f.help).weak().small());
            let dos = k == For::Dos;
            egui::Grid::new("pad").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (input, label, stick) in schema::PAD_INPUTS {
                    let key = format!("controls.{input}");
                    let cur = data::option(e, &key).and_then(|v| v.as_str().map(String::from));
                    let default = schema::pad_default(input, dos);
                    let choices: Vec<(&str, &str)> = if *stick {
                        schema::PAD_STICKS.iter().copied().filter(|(c, _)| *c != "mouse" || (!dos && *input != "dpad")).collect()
                    } else {
                        schema::PAD_KEYS.iter().copied().filter(|(c, _)| !dos || !c.ends_with("mouse")).collect()
                    };
                    let name = |c: &str| choices.iter().find(|x| x.0 == c).map(|x| x.1).unwrap_or(c).to_string();
                    ui.label(*label);
                    let shown = match &cur { Some(c) => name(c), None => format!("{} (wine-pogue's)", name(default)) };
                    egui::ComboBox::from_id_salt(("pad", *input)).selected_text(shown).height(320.0).show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_none(), format!("Not set: {} (wine-pogue's)", name(default))).clicked() {
                            data::set_option(e, &key, None);
                        }
                        for (c, l) in &choices {
                            if ui.selectable_label(cur.as_deref() == Some(*c), *l).clicked() {
                                data::set_option(e, &key, Some(Value::String(c.to_string())));
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        });
    }
}

/// One option's row: ticked when the entry sets it, and its value.
fn field_row(ui: &mut egui::Ui, e: &mut Value, f: &schema::Field, label: &str) {
    let cur = data::option(e, f.key);
    let mut on = cur.is_some();
    let r = ui.checkbox(&mut on, label);
    if !f.help.is_empty() {
        r.clone().on_hover_text(f.help);
    }
    if r.changed() {
        data::set_option(e, f.key, on.then(|| default_value(f.kind)));
    }
    ui.add_enabled_ui(on, |ui| {
        let v = cur.unwrap_or_else(|| default_value(f.kind));
        if let Some(nv) = value_ui(ui, f, &v) {
            data::set_option(e, f.key, Some(nv));
        }
    });
    ui.end_row();
}

/// " (PSP, Xbox)" where only some of the entry's consoles have something.
fn only_on(have: &[&schema::Offers], all: &[&schema::Offers]) -> String {
    if have.is_empty() || have.len() == all.len() {
        return String::new();
    }
    format!(" ({})", have.iter().map(|c| c.name).collect::<Vec<_>>().join(", "))
}

/// A console game's options: what any of its releases' consoles offers, and whatever the entry sets already.
fn console_rows(ui: &mut egui::Ui, e: &mut Value) {
    let on = data::consoles_of(e);
    let field = |key: &str| schema::FIELDS.iter().find(|f| f.games.contains(&For::Console) && f.key == key).expect("a console's field");
    for key in ["windowed", "net"] {
        field_row(ui, e, field(key), field(key).label);
    }
    // sizes that are a number of their own (the others are among `set`'s)
    let have: Vec<&schema::Offers> = on.iter().copied().filter(|c| !c.resolutions.is_empty()).collect();
    if !have.is_empty() || data::option(e, "resolution").is_some() {
        let mut sizes: Vec<(u8, &str)> = Vec::new();
        for &(n, name) in have.iter().flat_map(|c| c.resolutions).filter(|r| r.0 > 0) {
            if !sizes.iter().any(|s| s.0 == n) {
                sizes.push((n, name));
            }
        }
        sizes.sort_by_key(|s| s.0);
        let cur = data::option(e, "resolution").and_then(|v| v.as_f64());
        let name = |n: f64| sizes.iter().find(|s| s.0 as f64 == n).map(|s| s.1.to_string()).unwrap_or_else(|| format!("{n}×"));
        ui.label(format!("Resolution{}", only_on(&have, &on))).on_hover_text(field("resolution").help);
        egui::ComboBox::from_id_salt("console-resolution").width(260.0).selected_text(cur.map(name).unwrap_or_else(|| "Not set".into())).show_ui(ui, |ui| {
            if ui.selectable_label(cur.is_none(), "Not set").clicked() {
                data::set_option(e, "resolution", None);
            }
            for (n, label) in &sizes {
                if ui.selectable_label(cur == Some(*n as f64), *label).clicked() {
                    data::set_option(e, "resolution", Some(Value::from(*n)));
                }
            }
        });
        ui.end_row();
    }
    for key in schema::SWITCHES {
        let have: Vec<&schema::Offers> = on.iter().copied().filter(|c| c.switches.contains(key)).collect();
        if !have.is_empty() || data::option(e, key).is_some() {
            let f = field(key);
            field_row(ui, e, f, &format!("{}{}", f.label, only_on(&have, &on)));
        }
    }
    // the runners' own options, each one line of `set`
    let mut names: Vec<&str> = Vec::new();
    for x in on.iter().flat_map(|c| c.choices) {
        if !names.contains(&x.set) {
            names.push(x.set);
        }
    }
    for name in names {
        let have: Vec<&schema::Offers> = on.iter().copied().filter(|c| c.choices.iter().any(|x| x.set == name)).collect();
        let mine: Vec<(&schema::Offers, &schema::Set)> = have.iter().filter_map(|c| Some((*c, c.choices.iter().find(|x| x.set == name)?))).collect();
        // every value any of them takes, and who takes it
        let mut values: Vec<(&str, &str, Vec<&schema::Offers>)> = Vec::new();
        for (c, x) in &mine {
            for &(value, label) in x.values {
                match values.iter_mut().find(|v| v.0 == value) {
                    Some(v) => v.2.push(c),
                    None => values.push((value, label, vec![c])),
                }
            }
        }
        let shown: Vec<(&str, String)> = values.iter().map(|(value, label, who)| {
            let text = match (*label, *value) {
                ("", "on") => "On",
                ("", "off") => "Off",
                ("", v) => v,
                (l, _) => l,
            };
            (*value, format!("{text}{}", only_on(who, &have)))
        }).collect();
        let text = data::option(e, "set").and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let cur = data::set_line(&text, name);
        let selected = match &cur {
            Some(c) => shown.iter().find(|v| v.0 == c).map(|v| v.1.clone()).unwrap_or_else(|| c.clone()),
            None => "Not set".into(),
        };
        let mut new = None;
        ui.label(format!("{}{}", mine[0].1.label, only_on(&have, &on))).on_hover_text(format!("{name} in the entry's options"));
        egui::ComboBox::from_id_salt(("set", name)).width(260.0).selected_text(selected).show_ui(ui, |ui| {
            if ui.selectable_label(cur.is_none(), "Not set").clicked() {
                new = Some(None);
            }
            for (value, label) in &shown {
                if ui.selectable_label(cur.as_deref() == Some(*value), label).clicked() {
                    new = Some(Some(*value));
                }
            }
        });
        ui.end_row();
        if let Some(value) = new {
            let text = data::with_set_line(&text, name, value);
            data::set_option(e, "set", (!text.is_empty()).then_some(Value::String(text)));
        }
    }
    field_row(ui, e, field("set"), "Options, as written");
    if on.iter().any(|c| c.patches) || data::option(e, "patches").is_some() {
        let have: Vec<&schema::Offers> = on.iter().copied().filter(|c| c.patches).collect();
        field_row(ui, e, field("patches"), &format!("Patches{}", only_on(&have, &on)));
    }
}

/// A row of the entry list: the whole width, highlighted when hovered or selected.
fn list_row(ui: &mut egui::Ui, selected: bool, text: RichText) -> egui::Response {
    let w = ui.available_width();
    let galley = egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Truncate), w - 24.0, egui::TextStyle::Button);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(w, galley.size().y + 16.0), egui::Sense::click());
    let v = ui.visuals();
    let fill = if selected {
        Some(v.selection.bg_fill)
    } else if r.hovered() {
        Some(v.widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    if let Some(f) = fill {
        ui.painter().rect_filled(rect, 6.0, f);
    }
    let color = if selected { v.selection.stroke.color } else if r.hovered() { v.widgets.hovered.text_color() } else { v.widgets.inactive.text_color() };
    ui.painter().galley(egui::pos2(rect.min.x + 12.0, rect.center().y - galley.size().y / 2.0), galley, color);
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

fn default_value(k: Kind) -> Value {
    match k {
        Kind::Bool => Value::Bool(true),
        Kind::OptBool => Value::Bool(true),
        Kind::Text | Kind::Env => Value::String(String::new()),
        Kind::Choice(c) => Value::String(c.first().map(|c| c.0).unwrap_or_default().to_string()),
        Kind::Preset { list, value, .. } => Value::String(list.first().map(|p| [p.0, p.1, p.2][value]).unwrap_or_default().to_string()),
        Kind::Number { min, .. } => Value::from(min.max(1.0) as f64),
        Kind::Controls | Kind::Patches => Value::Object(Map::new()),
    }
}

/// A field's value editor: the new value when changed.
fn value_ui(ui: &mut egui::Ui, f: &schema::Field, v: &Value) -> Option<Value> {
    match f.kind {
        Kind::Bool => {
            let mut b = v.as_bool().unwrap_or(false);
            ui.horizontal(|ui| {
                ui.radio_value(&mut b, true, "On");
                ui.radio_value(&mut b, false, "Off");
            });
            (Some(b) != v.as_bool()).then_some(Value::Bool(b))
        }
        Kind::OptBool => {
            let mut s = v.as_bool();
            ui.horizontal(|ui| {
                ui.radio_value(&mut s, Some(true), "On");
                ui.radio_value(&mut s, Some(false), "Off");
                ui.radio_value(&mut s, None, "Pogue decides");
            });
            (s != v.as_bool() || (s.is_none() && !v.is_null())).then(|| s.map(Value::Bool).unwrap_or(Value::Null))
        }
        Kind::Text => {
            let mut t = v.as_str().unwrap_or_default().to_string();
            ui.add(egui::TextEdit::singleline(&mut t).roomy().desired_width(420.0).font(egui::TextStyle::Monospace)).changed().then(|| Value::String(t))
        }
        Kind::Env => {
            let mut t = v.as_str().unwrap_or_default().to_string();
            let r = ui.vertical(|ui| {
                let r = ui.add(egui::TextEdit::multiline(&mut t).roomy().desired_rows(2).desired_width(420.0).font(egui::TextStyle::Monospace).hint_text("NAME=value"));
                for l in t.lines() {
                    if let Some((k, _)) = l.split_once('=') {
                        if !schema::env_name_safe(k) {
                            ui.colored_label(Color32::from_rgb(220, 170, 60), format!("Pogue never takes {} from the list", k.trim()));
                        }
                    }
                }
                r
            }).inner;
            r.changed().then(|| Value::String(t))
        }
        Kind::Choice(c) => {
            let cur = v.as_str().unwrap_or_default().to_string();
            let mut out = None;
            egui::ComboBox::from_id_salt(("choice", f.key)).width(260.0)
                .selected_text(c.iter().find(|x| x.0 == cur).map(|x| x.1).unwrap_or(cur.as_str())).show_ui(ui, |ui| {
                    for (val, label) in c {
                        if ui.selectable_label(cur == *val, *label).clicked() {
                            out = Some(Value::String(val.to_string()));
                        }
                    }
                });
            out
        }
        Kind::Preset { list, value, label } => {
            let cur = v.as_str().unwrap_or_default().to_string();
            let col = |p: &(&'static str, &'static str, &'static str), i: usize| [p.0, p.1, p.2][i];
            let mut out = None;
            ui.horizontal(|ui| {
                let shown = list.iter().find(|p| col(p, value) == cur).map(|p| col(p, label).to_string()).unwrap_or_else(|| "Your own".into());
                egui::ComboBox::from_id_salt(("preset", f.key)).width(240.0).selected_text(shown).show_ui(ui, |ui| {
                    for p in list {
                        if ui.selectable_label(col(p, value) == cur, col(p, label)).on_hover_text(p.2).clicked() {
                            out = Some(Value::String(col(p, value).to_string()));
                        }
                    }
                });
                let mut t = cur.clone();
                if ui.add(egui::TextEdit::singleline(&mut t).roomy().desired_width(200.0).font(egui::TextStyle::Monospace)).changed() {
                    out = Some(Value::String(t));
                }
            });
            out
        }
        Kind::Number { min, max, step } => {
            let mut n = v.as_f64().unwrap_or(1.0) as f32;
            let r = ui.add(egui::Slider::new(&mut n, min..=max).step_by(step as f64).suffix("×"));
            r.changed().then(|| Value::from(n as f64))
        }
        Kind::Controls => None,
        Kind::Patches => patches_ui(ui, v),
    }
}

/// A console game's patches: each by name, on or off, and what is chosen in one that is on.
fn patches_ui(ui: &mut egui::Ui, v: &Value) -> Option<Value> {
    let mut all = v.as_object().cloned().unwrap_or_default();
    let before = all.clone();
    let mono = |ui: &mut egui::Ui, t: &mut String, hint: &str, width: f32| {
        ui.add(egui::TextEdit::singleline(t).roomy().hint_text(hint).desired_width(width).font(egui::TextStyle::Monospace)).changed()
    };
    // what is being typed for a new one, kept between frames
    let typed = |ui: &egui::Ui, id: egui::Id| ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    ui.vertical(|ui| {
        let names: Vec<String> = all.keys().cloned().collect();
        for name in names {
            let mut on = all[&name] != Value::Bool(false);
            let mut values = all[&name].as_object().cloned().unwrap_or_default();
            let mut gone = false;
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.monospace(&name);
                changed |= ui.radio_value(&mut on, true, "On").changed();
                changed |= ui.radio_value(&mut on, false, "Off").changed();
                gone = ui.button("✖").clicked();
            });
            if on {
                ui.indent(("patch", &name), |ui| {
                    let keys: Vec<String> = values.keys().cloned().collect();
                    for key in keys {
                        ui.horizontal(|ui| {
                            ui.monospace(&key);
                            let mut t = values[&key].as_str().map(String::from).unwrap_or_else(|| values[&key].to_string());
                            if mono(ui, &mut t, "value", 160.0) {
                                values.insert(key.clone(), Value::String(t));
                                changed = true;
                            }
                            if ui.button("✖").clicked() {
                                values.shift_remove(&key);
                                changed = true;
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        let (a, b) = (ui.id().with("name"), ui.id().with("value"));
                        let (mut key, mut value) = (typed(ui, a), typed(ui, b));
                        mono(ui, &mut key, "name", 140.0);
                        mono(ui, &mut value, "value", 100.0);
                        if ui.button("Add value").clicked() && !key.trim().is_empty() && !value.trim().is_empty() {
                            values.insert(key.trim().to_string(), Value::String(value.trim().to_string()));
                            changed = true;
                            (key, value) = Default::default();
                        }
                        ui.data_mut(|d| {
                            d.insert_temp(a, key);
                            d.insert_temp(b, value);
                        });
                    });
                });
            }
            if gone {
                all.shift_remove(&name);
            } else if changed {
                let new = match (on, values.is_empty()) {
                    (false, _) => Value::Bool(false),
                    (true, true) => Value::Bool(true),
                    (true, false) => Value::Object(values),
                };
                all.insert(name, new);
            }
        }
        ui.horizontal(|ui| {
            let id = ui.id().with("new-patch");
            let mut name = typed(ui, id);
            mono(ui, &mut name, "a patch's name, as Pogue shows it", 300.0);
            if ui.button("Add patch").clicked() && !name.trim().is_empty() {
                all.entry(name.trim().to_string()).or_insert(Value::Bool(true));
                name.clear();
            }
            ui.data_mut(|d| d.insert_temp(id, name));
        });
    });
    // (a Map's == ignores the order)
    (all != before).then_some(Value::Object(all))
}
