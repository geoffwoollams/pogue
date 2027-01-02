//! The Details window: all that is known about a game, in groups. What is on a disk is read on the side.
use super::fonts::Weight;
use super::{theme, Dim, Gui};
use crate::apps::App;
use crate::consoles::{self, Console};
use crate::{play, util, wingames};
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What the sidebar says under a game's title: the kind of game it is, shortly.
pub(super) fn kind_line(app: &App) -> String {
    if let Some(g) = &app.other {
        return crate::i18n::tr(g.label()).to_string();
    }
    // a Store app's is what Windows it was made for, and its code: "Windows 8.1, .NET (IL-only)"
    match app.kind.as_deref().map(|k| k.split(',').next().unwrap_or("").trim()).filter(|k| !k.is_empty()) {
        // (a Game Development Kit game is a PC game)
        Some("GDK") => "Windows 10/11".into(),
        Some(k) => k.into(),
        None => t!("Store app").into(),
    }
}

/// A file or folder that was found, with what opens it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Place {
    pub path: PathBuf,
    /// The folder to open for it: itself, or the one a file is in.
    pub folder: PathBuf,
}

impl Place {
    fn of(path: &Path) -> Place {
        let folder = if path.is_dir() { path.to_path_buf() } else { path.parent().unwrap_or(path).to_path_buf() };
        Place { path: path.to_path_buf(), folder }
    }
}

/// What the disks say, read on the side.
#[derive(Clone, Debug, Default)]
pub(super) struct Found {
    pub declared: crate::manifest::Declared,
    /// A console's game as its runner describes it.
    pub known: Option<consoles::Known>,
    /// The game's own file or folder, where that isn't its folder (`App::source`).
    pub file: Option<Place>,
    /// What is started.
    pub program: Option<String>,
    pub saves: Vec<Place>,
    /// The bytes of `saves`.
    pub saves_size: u64,
    pub updates: Vec<(String, Place)>,
    pub extra: Vec<(String, Place)>,
    pub log: Option<Place>,
    pub runs_with: Option<String>,
}

/// A size, which may still be counted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Size {
    #[default]
    None,
    Counting,
    Bytes(u64),
}

impl Size {
    fn of(s: Option<u64>) -> Size {
        s.map_or(Size::Counting, Size::Bytes)
    }
    fn text(self) -> Option<String> {
        match self {
            Size::None => None,
            Size::Counting => Some(t!("counting…").into()),
            Size::Bytes(b) => Some(util::human_size(b)),
        }
    }
}

/// What Pogue itself knows of the game, and the sizes it counts.
#[derive(Clone, Debug, Default)]
pub(super) struct Facts {
    pub title: String,
    pub received_from: Option<String>,
    /// The ID and its pogue:// link.
    pub id: Option<(String, String)>,
    /// The name of its entry in Pogue's list of known games.
    pub known_as: Option<String>,
    pub record: play::Record,
    pub install: Size,
    /// A Store app's saves and settings; None: none yet.
    pub data: Option<Size>,
    /// What a console's game installed, and a package kept in a prefix of its own.
    pub installed_data: Option<u64>,
    pub own_install_prefix: Option<(PathBuf, Size)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Row {
    pub label: String,
    pub value: String,
    /// A button opens this folder or file.
    pub open: Option<PathBuf>,
    /// A click on the value copies this.
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group {
    pub name: String,
    pub rows: Vec<Row>,
}

/// The rows of a group: one with nothing to say is left out.
struct Rows(Vec<Row>);

impl Rows {
    fn add(&mut self, label: &str, value: impl Into<String>) -> Option<&mut Row> {
        let value = value.into();
        if value.trim().is_empty() {
            return None;
        }
        self.0.push(Row { label: label.into(), value, ..Default::default() });
        self.0.last_mut()
    }
    fn maybe(&mut self, label: &str, value: Option<impl Into<String>>) {
        if let Some(v) = value {
            self.add(label, v);
        }
    }
    fn place(&mut self, label: &str, value: String, open: &Path) {
        if let Some(r) = self.add(label, value) {
            r.open = Some(open.to_path_buf());
        }
    }
}

/// All there is to say about a game.
pub(super) fn groups(app: &App, facts: &Facts, found: &Found) -> Vec<Group> {
    let mut out = Vec::new();
    let mut group = |name: &str, rows: Rows| {
        if !rows.0.is_empty() {
            out.push(Group { name: name.into(), rows: rows.0 });
        }
    };
    let g = app.other.as_deref();
    let console = super::consoles::console_of(app);

    let mut r = Rows(Vec::new());
    r.add(t!("Name"), facts.title.as_str());
    if facts.title != app.title() {
        r.add(t!("Original name"), app.title());
    }
    // a Store app's is the whole of what was found, under the short form in the sidebar
    r.add(t!("Type"), app.kind.clone().filter(|_| g.is_none()).unwrap_or_else(|| kind_line(app)));
    // (a game that isn't a Store app has its kind there)
    r.maybe(t!("Publisher"), app.publisher.as_deref().filter(|_| g.is_none()));
    r.maybe(t!("Version"), app.version.as_deref());
    let others: Vec<String> = app.versions.iter().filter(|v| !v.active)
        .map(|v| if v.available { v.slot.clone() } else { t!("{version} (folder missing)", version = v.slot) }).collect();
    r.add(t!("Versions"), others.join("\n"));
    r.maybe(t!("Description"), app.description.as_deref().filter(|d| Some(*d) != app.display_name.as_deref() && d.len() > 12));
    if let Some(c) = console.filter(|c| !matches!(c, Console::Adventure | Console::Flash | Console::Linux)) {
        r.add(t!("Console"), g.and_then(|g| g.system).map_or_else(|| c.label().to_string(), |y| y.name().to_string()));
    }
    if let Some(k) = &found.known {
        r.add(t!("Region"), k.region.as_str());
        r.add(t!("Title ID"), k.title_id.as_str());
        let discs = (k.disc_count as usize).max(k.discs.len());
        if discs > 1 {
            r.add(t!("Discs"), discs.to_string());
        }
        r.add(t!("Made with"), k.engine.as_str());
    }
    r.add(t!("Language"), found.declared.languages.join(", "));
    group(t!("Game"), r);

    let mut r = Rows(Vec::new());
    if let Some(d) = &app.source {
        r.place(t!("Folder"), d.display().to_string(), d);
    }
    if let Some(f) = &found.file {
        r.place(t!("File"), f.path.display().to_string(), &f.folder);
    }
    r.maybe(t!("Program"), found.program.as_deref());
    r.maybe(t!("Install size"), facts.install.text());
    r.maybe(t!("Installed data"), facts.installed_data.map(util::human_size));
    if g.is_none() {
        match facts.data {
            Some(size) => r.place(t!("Saves and settings"), [Some(app.data_dir.display().to_string()), size.text()].into_iter().flatten().collect::<Vec<_>>().join("\n"), &app.data_dir),
            None => {
                r.add(t!("Saves and settings"), t!("none yet"));
            }
        }
        if app.own_prefix {
            r.place(t!("Prefix"), app.prefix.display().to_string(), &app.prefix);
        } else if !app.prefix.as_os_str().is_empty() {
            r.place(t!("Prefix"), format!("{}\n{}", app.prefix.display(), t!("shared")), &app.prefix);
        }
    } else {
        for (n, s) in found.saves.iter().enumerate() {
            let size = (n == 0 && found.saves_size > 0).then(|| util::human_size(found.saves_size));
            r.place(t!("Saves and settings"), [Some(s.path.display().to_string()), size].into_iter().flatten().collect::<Vec<_>>().join("\n"), &s.folder);
        }
        if let Some(p) = g.and_then(|g| g.prefix.as_deref()) {
            r.place(t!("Prefix"), p.display().to_string(), p);
        }
    }
    if let Some((p, size)) = &facts.own_install_prefix {
        r.place(t!("Its own install prefix"), [Some(p.display().to_string()), size.text()].into_iter().flatten().collect::<Vec<_>>().join("\n"), p);
    }
    if let Some(l) = &found.log {
        r.place(t!("Log"), l.path.display().to_string(), &l.path);
    }
    group(t!("Files"), r);

    let mut r = Rows(Vec::new());
    if g.is_none() {
        r.add(t!("Package"), app.name.as_str());
        r.maybe(t!("Family name"), app.family.as_deref());
        r.maybe(t!("Architecture"), found.declared.architecture.as_deref());
        r.add(t!("Made for"), found.declared.made_for.join("\n"));
        r.add(t!("Frameworks"), app.dependencies.join("\n"));
    } else if app.other_source() == Some(crate::others::Source::Android) {
        r.maybe(t!("Package"), g.map(|g| g.native_id()));
    }
    group(t!("Package"), r);

    let mut r = Rows(Vec::new());
    let rec = &facts.record;
    // (a launcher's game may well have been played outside Pogue)
    let never = if g.is_some() { t!("never here") } else { t!("never") };
    r.add(t!("Last opened"), if rec.last_played > 0 { util::human_when(rec.last_played) } else { never.into() });
    r.add(t!("Play time"), util::human_duration(rec.seconds));
    if rec.sessions > 0 {
        r.add(t!("Times played"), rec.sessions.to_string());
    }
    r.maybe(t!("Runs with"), found.runs_with.as_deref());
    for (title, p) in &found.updates {
        r.place(t!("Updates"), format!("{title}\n{}", p.path.display()), &p.folder);
    }
    let here = g.map(|g| g.extras.as_slice()).unwrap_or_default();
    for (title, p) in found.extra.iter().cloned().chain(here.iter().map(|e| (e.title(), Place { path: e.path.clone(), folder: e.path.parent().unwrap_or(&e.path).to_path_buf() }))) {
        r.place(t!("Extra content"), format!("{title}\n{}", p.path.display()), &p.folder);
    }
    group(t!("Playing"), r);

    let mut r = Rows(Vec::new());
    if let Some((id, link)) = &facts.id {
        if let Some(row) = r.add(t!("ID"), id.as_str()) {
            row.value = format!("{id}\n{link}");
            row.link = Some(link.clone());
        }
    }
    if let Some(g) = g {
        r.add(t!("From"), if g.is_own() { t!("Set up here ({kind})", kind = crate::i18n::tr(g.label())) } else { g.source.label().to_string() });
    }
    r.maybe(t!("Received from"), facts.received_from.as_deref());
    r.maybe(t!("Known games list"), facts.known_as.as_deref());
    group("Pogue", r);
    out
}

/// All of it as plain text.
pub(super) fn plain(title: &str, groups: &[Group]) -> String {
    let mut out = format!("{title}\n");
    for g in groups {
        out += &format!("\n{}\n", g.name);
        for r in &g.rows {
            out += &format!("  {}: {}\n", r.label, r.value.replace('\n', "\n    "));
        }
    }
    out
}

/// What is read from the disks for `app`, which can take its time.
fn look(app: &App, wine: Option<String>, logs: PathBuf) -> Found {
    let mut f = Found { log: crate::apps::latest_log(&logs, app).map(|(l, _)| Place::of(&l)), ..Default::default() };
    let with_wine = || Some(wine.as_ref().map_or_else(|| "wine-pogue".to_string(), |v| format!("wine-pogue {v}")));
    let Some(g) = app.other.as_deref() else {
        f.declared = crate::assoc::manifest_xml(app).map(|x| crate::manifest::declared(&x)).unwrap_or_default();
        f.program = app.executable.clone();
        f.runs_with = with_wine();
        return f;
    };
    if let Some(c) = super::consoles::console_of(app) {
        f.runs_with = Some(match c.version() {
            Some(v) => format!("{} {v}", c.runner().program()),
            None => c.runner().program().to_string(),
        });
        let Some(k) = c.known(g.native_id()) else { return f };
        if Some(&k.path) != app.source.as_ref() && !k.path.as_os_str().is_empty() {
            f.file = Some(Place::of(&k.path));
        }
        let data = c.data();
        let saves: Vec<PathBuf> = c.runner().saves(&data, &k).into_iter().filter(|p| p.exists() && *p != data).collect();
        f.saves_size = saves.iter().map(|p| if p.is_dir() { crate::sizes::folder_size(p) } else { p.metadata().map_or(0, |m| m.len()) }).sum();
        f.saves = saves.iter().map(|p| Place::of(p)).collect();
        let (updates, extra): (Vec<_>, Vec<_>) = c.extras_of(&k).into_iter().partition(|e| e.is_update());
        let place = |e: consoles::extras::Extra| (e.title(), Place::of(&e.path));
        f.updates = updates.into_iter().map(place).collect();
        f.extra = extra.into_iter().map(place).collect();
        f.known = Some(k);
    } else if g.source == crate::others::Source::Windows {
        if let Some(w) = wingames::load(g.native_id()) {
            f.program = Some(w.exe.display().to_string()).filter(|p| !p.is_empty() && w.os.is_none());
            f.runs_with = match crate::runners::effective(&w) {
                wingames::Runner::Umu => Some("umu".into()),
                wingames::Runner::Other(family) => Some(family.name().into()),
                _ if w.os.is_some() => Some("DOSBox-X".into()),
                _ if w.kind() == wingames::GameKind::Dos => with_wine().map(|w| format!("{w}, DOSBox-X")),
                _ => with_wine(),
            };
        }
    } else if g.source == crate::others::Source::Android {
        f.runs_with = Some("waydroid-pogue".into());
    }
    f
}

/// The window's game, and what has been read for it.
pub struct Details {
    pub app: App,
    found: Arc<Mutex<Option<Found>>>,
}

impl Gui {
    pub(super) fn details_dialog_for(&mut self, app: &App) -> super::dialogs::Dialog {
        let found: Arc<Mutex<Option<Found>>> = Default::default();
        let (to, of, wake) = (found.clone(), app.clone(), self.wake());
        let wine = self.rt.version();
        let logs = if app.is_uwp() { crate::paths::uwp_logs() } else { play::own_logs() };
        std::thread::spawn(move || {
            let got = std::panic::catch_unwind(|| look(&of, wine, logs)).unwrap_or_default();
            *to.lock().unwrap_or_else(|e| e.into_inner()) = Some(got);
            wake();
        });
        super::dialogs::Dialog::Details(Box::new(Details { app: app.clone(), found }))
    }

    fn facts_of(&mut self, ctx: &egui::Context, app: &App) -> Facts {
        let there = crate::playable::why(app).is_none() && !crate::playable::is_asked_for(&app.id());
        let console = super::consoles::console_of(app).zip(app.other.as_ref());
        let install = match console {
            Some((c, g)) if there => match self.console_size(c, g.native_id()) {
                None => Size::Counting,
                Some(s) => s.map_or(Size::None, Size::Bytes),
            },
            None if there && app.other_source() != Some(crate::others::Source::Android) => app.source.as_ref().map_or(Size::None, |s| Size::of(self.sizes.get(s))),
            _ => Size::None,
        };
        let data = (app.is_uwp() && super::lately(ctx, ("data", &app.data_dir), || app.data_dir.exists())).then(|| Size::of(self.sizes.get(&app.data_dir)));
        let installed_data = console.and_then(|(c, g)| self.console_facts(c, g.native_id()).1);
        let own_install_prefix = app.source_prefix().map(|p| {
            let size = Size::of(self.sizes.get(&p));
            (p, size)
        });
        let known = app.known.as_deref().or_else(|| app.other.as_ref().and_then(|g| g.known.as_deref()));
        Facts {
            title: self.title_of(app),
            received_from: self.state.received_from.get(&app.id()).cloned(),
            id: self.state.game_ids.get(&app.id()).map(|id| (id.clone(), crate::links::run_link(id))),
            known_as: known.and_then(|id| self.known.by_id(id)).map(|e| e.title.clone().unwrap_or_else(|| e.id.clone())),
            record: self.records.get(&app.play_key()).cloned().unwrap_or_default(),
            install,
            data,
            installed_data,
            own_install_prefix,
        }
    }

    /// Whether it is to close.
    pub(super) fn details_dialog(&mut self, ui: &mut egui::Ui, details: &Details) -> bool {
        // the game as the library has it now (renamed, or another version)
        let app = self.apps.iter().find(|a| a.id() == details.app.id()).cloned().unwrap_or_else(|| details.app.clone());
        let found = details.found.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let facts = self.facts_of(ui.ctx(), &app);
        let title = facts.title.clone();
        let reading = found.is_none();
        let groups = groups(&app, &facts, &found.unwrap_or_default());
        ui.heading(&title);
        let max_h = (theme::room(ui.ctx()).y - 130.0).max(160.0);
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max_h).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
            let names = (ui.available_width() * 0.3).min(170.0);
            for g in &groups {
                theme::headline(ui, g.name.as_str());
                for row in &g.rows {
                    self.details_row(ui, names, row);
                }
            }
            if reading {
                ui.dim(t!("counting…"));
            }
        }));
        let copied = egui::Id::new(("details copied", app.id()));
        let mut close = false;
        theme::buttons(ui, |ui| {
            close = ui.button(t!("Close")).clicked();
            let r = ui.button(t!("Copy all"));
            if r.clicked() {
                ui.ctx().copy_text(plain(&title, &groups));
                ui.data_mut(|d| d.insert_temp(copied, true));
            }
            if ui.data(|d| d.get_temp::<bool>(copied)).unwrap_or(false) {
                if r.has_focus() || r.hovered() {
                    ui.dim(t!("Copied"));
                } else {
                    ui.data_mut(|d| d.remove::<bool>(copied));
                }
            }
        });
        close
    }

    fn details_row(&mut self, ui: &mut egui::Ui, names: f32, row: &Row) {
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(egui::vec2(names, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(names);
                ui.add(egui::Label::new(RichText::new(&row.label).color(theme::dim(ui)).title()).wrap());
            });
            let button = row.open.as_ref().map(|_| if row.open.as_deref().is_some_and(|p| p.extension().is_some_and(|e| e == "log")) { t!("Open") } else { t!("Open folder") });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if let (Some(text), Some(p)) = (button, &row.open) {
                    if ui.button(text).clicked() {
                        util::open_path(p);
                    }
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    // (it takes the keys, so that the arrows and a controller go down the rows: pressing one copies it)
                    let r = ui.add(egui::Label::new(&row.value).wrap().selectable(true).sense(egui::Sense::click()));
                    if r.has_focus() {
                        ui.painter().rect_stroke(r.rect.expand(2.0), 4.0, ui.visuals().selection.stroke, egui::StrokeKind::Outside);
                    }
                    match &row.link {
                        Some(link) if r.clicked() => {
                            ui.ctx().copy_text(link.clone());
                            self.banner(super::notes::About::Topic("clipboard"), super::Level::Info, t!("Copied {link}", link));
                        }
                        None if r.clicked() && !r.clicked_by(egui::PointerButton::Primary) => ui.ctx().copy_text(row.value.clone()),
                        _ => {}
                    }
                    if let Some(link) = &row.link {
                        r.on_hover_text(t!("{link}: plays it from a link, a shortcut or a terminal. Click to copy the link.", link));
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consoles::System;
    use crate::others::{Game, Source};
    use crate::wingames::GameKind;

    fn game(source: Source, kind: Option<GameKind>, system: Option<System>) -> App {
        let g = Game { id: format!("{}:made-up", source.key()), source, title: "Harbour Lights".into(), icon: None, cover: None, wide: None,
            dir: None, prefix: None, launch: Vec::new(), uninstall: None, open_launcher: None, matcher: Default::default(), kind, system,
            known: None, version: None, extras: Vec::new() };
        // (a game that isn't a Store app has its kind for a publisher)
        let kind = g.label().to_string();
        App { name: "made-up".into(), publisher: Some(kind), display_name: Some("Harbour Lights".into()), other: Some(Box::new(g)), ..Default::default() }
    }

    fn store(kind: Option<&str>) -> App {
        App { name: "Example.HarbourLights".into(), display_name: Some("Harbour Lights".into()), publisher: Some("Example Games".into()),
              kind: kind.map(String::from), ..Default::default() }
    }

    #[test]
    fn the_line_under_the_title_says_the_kind_of_game() {
        for (kind, line) in [("Windows Phone 8.1, .NET (IL-only)", "Windows Phone 8.1"), ("Windows 8, native code", "Windows 8"),
                             ("Windows 8.1, .NET Native", "Windows 8.1"), ("Windows 10 Mobile, mixed .NET and native code", "Windows 10 Mobile"),
                             ("Windows 10/11, native code", "Windows 10/11"), ("GDK, native code", "Windows 10/11")] {
            assert_eq!(kind_line(&store(Some(kind))), line, "{kind}");
        }
        // none from an older wine-pogue
        assert_eq!(kind_line(&store(None)), "Store app");
        assert_eq!(kind_line(&store(Some(""))), "Store app");
        // every source, by itself
        for s in Source::LAUNCHERS.into_iter().chain([Source::Windows, Source::Android]).chain(Console::ALL.map(|c| c.source())) {
            let line = kind_line(&game(s, None, None));
            assert!(!line.is_empty(), "{s:?}");
            assert_eq!(line, s.label());
        }
        for (s, name) in [(Source::Steam, "Steam"), (Source::Lutris, "Lutris"), (Source::Heroic, "Heroic"), (Source::Bottles, "Bottles"),
                          (Source::Windows, "Windows game"), (Source::Android, "Android game"), (Source::Psx, "PlayStation game")] {
            assert_eq!(kind_line(&game(s, None, None)), name);
        }
        for (k, name) in [(GameKind::Windows, "Windows game"), (GameKind::Win3x, "Windows 3.x game"), (GameKind::Dos, "DOS game")] {
            assert_eq!(kind_line(&game(Source::Windows, Some(k), None)), name);
        }
        use crate::guestos::OsVersion as Os;
        for os in [Os::Win1, Os::Win2, Os::Win30, Os::Win31, Os::Win95, Os::Win98, Os::Win98Se, Os::WinMe, Os::WinNt31, Os::WinNt351, Os::WinNt4] {
            assert_eq!(kind_line(&game(Source::Windows, Some(GameKind::Os(os)), None)), os.label());
        }
        for y in System::ALL {
            assert_eq!(kind_line(&game(y.console().source(), None, Some(y))), y.label());
        }
    }

    fn row<'a>(groups: &'a [Group], group: &str, label: &str) -> Option<&'a Row> {
        groups.iter().find(|g| g.name == group)?.rows.iter().find(|r| r.label == label)
    }

    fn value<'a>(groups: &'a [Group], group: &str, label: &str) -> &'a str {
        &row(groups, group, label).unwrap_or_else(|| panic!("{group}: {label}")).value
    }

    /// Nothing is said of what isn't known.
    fn no_empty_rows(groups: &[Group]) {
        for g in groups {
            assert!(!g.rows.is_empty(), "{}", g.name);
            for r in &g.rows {
                assert!(!r.value.trim().is_empty() && r.value != "?", "{}: {}", g.name, r.label);
            }
        }
    }

    #[test]
    fn a_store_apps_details() {
        let mut app = store(Some("Windows Phone 8.1, .NET (IL-only)"));
        app.version = Some("1.2.0.0".into());
        app.family = Some("Example.HarbourLights_abc123".into());
        app.source = Some("/home/player/Games/Harbour Lights".into());
        app.data_dir = "/home/player/data/harbour".into();
        app.prefix = "/home/player/prefix".into();
        app.executable = Some("Harbour.exe".into());
        app.dependencies = vec!["Microsoft.VCLibs.120.00".into()];
        let found = Found { declared: crate::manifest::Declared { architecture: Some("neutral".into()), made_for: vec!["Windows 6.3".into()],
            languages: vec!["en-us".into(), "de-de".into()] }, program: app.executable.clone(), runs_with: Some("wine-pogue 1".into()), ..Default::default() };
        let facts = Facts { title: "Harbour".into(), id: Some(("harbour".into(), "pogue://run/harbour".into())), install: Size::Bytes(2048),
            data: Some(Size::Counting), record: play::Record { seconds: 120, sessions: 3, last_played: 1_700_000_000, ..Default::default() },
            ..Default::default() };
        let g = groups(&app, &facts, &found);
        no_empty_rows(&g);
        assert_eq!(value(&g, "Game", "Name"), "Harbour");
        assert_eq!(value(&g, "Game", "Original name"), "Harbour Lights");
        assert_eq!(value(&g, "Game", "Type"), "Windows Phone 8.1, .NET (IL-only)");
        assert_eq!(value(&g, "Game", "Publisher"), "Example Games");
        assert_eq!(value(&g, "Game", "Language"), "en-us, de-de");
        assert_eq!(value(&g, "Files", "Folder"), "/home/player/Games/Harbour Lights");
        assert_eq!(value(&g, "Files", "Saves and settings"), "/home/player/data/harbour\ncounting…");
        assert_eq!(value(&g, "Files", "Prefix"), "/home/player/prefix\nshared");
        assert_eq!(value(&g, "Package", "Package"), "Example.HarbourLights");
        assert_eq!(value(&g, "Package", "Family name"), "Example.HarbourLights_abc123");
        assert_eq!(value(&g, "Package", "Architecture"), "neutral");
        assert_eq!(value(&g, "Package", "Frameworks"), "Microsoft.VCLibs.120.00");
        assert_eq!(value(&g, "Package", "Made for"), "Windows 6.3");
        assert_eq!(value(&g, "Playing", "Times played"), "3");
        assert_eq!(value(&g, "Playing", "Runs with"), "wine-pogue 1");
        assert_eq!(value(&g, "Pogue", "ID"), "harbour\npogue://run/harbour");
        assert_eq!(row(&g, "Pogue", "ID").unwrap().link.as_deref(), Some("pogue://run/harbour"));
        assert!(row(&g, "Pogue", "From").is_none() && row(&g, "Pogue", "Received from").is_none());
        let text = plain("Harbour", &g);
        assert!(text.starts_with("Harbour\n\nGame\n  Name: Harbour\n") && text.contains("  Prefix: /home/player/prefix\n    shared\n"), "{text}");
    }

    #[test]
    fn a_console_games_details() {
        let mut app = game(Source::Psx, None, None);
        app.source = Some("/home/player/Games/Harbour".into());
        let known = consoles::Known { title_id: "SLUS-00000".into(), region: "Europe".into(), disc_count: 2, ..Default::default() };
        let found = Found { known: Some(known), file: Some(Place { path: "/home/player/Games/Harbour/a.cue".into(), folder: "/home/player/Games/Harbour".into() }),
            saves: vec![Place { path: "/home/player/saves".into(), folder: "/home/player/saves".into() }], saves_size: 4096,
            updates: vec![("Update 2".into(), Place { path: "/home/player/u.bin".into(), folder: "/home/player".into() })],
            runs_with: Some("psx-pogue 1".into()), ..Default::default() };
        let facts = Facts { title: "Harbour Lights".into(), received_from: Some("A friend".into()), install: Size::Bytes(10), ..Default::default() };
        let g = groups(&app, &facts, &found);
        no_empty_rows(&g);
        assert!(row(&g, "Game", "Original name").is_none() && row(&g, "Game", "Publisher").is_none());
        assert_eq!(value(&g, "Game", "Console"), "PlayStation");
        assert_eq!(value(&g, "Game", "Region"), "Europe");
        assert_eq!(value(&g, "Game", "Title ID"), "SLUS-00000");
        assert_eq!(value(&g, "Game", "Discs"), "2");
        assert_eq!(row(&g, "Files", "File").unwrap().open.as_deref(), Some(Path::new("/home/player/Games/Harbour")));
        assert!(value(&g, "Files", "Saves and settings").starts_with("/home/player/saves\n"));
        assert_eq!(value(&g, "Playing", "Updates"), "Update 2\n/home/player/u.bin");
        assert_eq!(value(&g, "Playing", "Last opened"), "never here");
        assert_eq!(value(&g, "Pogue", "From"), "Set up here (PlayStation game)");
        assert_eq!(value(&g, "Pogue", "Received from"), "A friend");
        assert!(g.iter().all(|g| g.name != "Package"));
    }

    #[test]
    fn a_launchers_game_says_little() {
        let g = groups(&game(Source::Steam, None, None), &Facts { title: "Harbour Lights".into(), ..Default::default() }, &Found::default());
        no_empty_rows(&g);
        assert_eq!(value(&g, "Pogue", "From"), "Steam");
        assert!(g.iter().all(|g| g.name != "Files" && g.name != "Package"));
        let android = game(Source::Android, None, None);
        let g = groups(&android, &Facts::default(), &Found::default());
        assert_eq!(value(&g, "Package", "Package"), "made-up");
    }
}
