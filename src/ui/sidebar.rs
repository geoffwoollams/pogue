//! The sidebar: the selected app's artwork, facts, versions, options and actions.
use super::notes::About;
use super::{theme, Dim, Listed, Roomy};
use super::fonts::Weight;
use super::{file_uri, Gui, Pick};
use crate::apps::App;
use crate::{play, playable, steam, util};
use eframe::egui::{self, Color32, RichText};

/// What is `of` something, with a scroll bar when it is too high for its place. Beside the bar it is narrower, and may be lower
/// for that (its picture is) and fit: the bar would go, come back with the room it left, and so on without end. Once it was too
/// high, the bar's room stays free, until something else is shown or the place has another size.
fn scrolled(ui: &mut egui::Ui, of: &str, add: impl FnOnce(&mut egui::Ui)) {
    let (id, place) = (ui.id().with("bar"), (of.to_string(), ui.available_size().round().to_string()));
    // (its own size: the scroll area is smaller while a bar goes)
    let high = ui.available_height();
    let beside = ui.available_width() - ui.spacing().scroll.allocated_width();
    let narrow = ui.data(|d| d.get_temp::<(String, String)>(id)).is_some_and(|p| p == place);
    let shown = egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false; 2]).show(ui, |ui| {
        if narrow {
            ui.set_max_width(beside);
        }
        add(ui);
    });
    if shown.content_size.y > high {
        ui.data_mut(|d| d.insert_temp(id, place));
    }
}

impl Gui {
    /// Fold the sidebar away, or bring it back (remembered): the top bar's button, or Ctrl+B.
    pub(super) fn toggle_sidebar(&mut self) {
        self.settings.sidebar_hidden = !self.settings.sidebar_hidden;
        self.settings.save();
    }

    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        if self.settings.sidebar_hidden {
            return;
        }
        let Some(app) = self.selected_app().cloned() else { return };
        let frame = egui::Frame::default().inner_margin(egui::Margin { left: 16, right: 10, top: 8, bottom: 4 });
        egui::SidePanel::right("sidebar").frame(frame).show_separator_line(false).resizable(true).default_width(344.0)
            .width_range(300.0..=540.0).show(ctx, |ui| {
            // the selected game's colour; along its left edge a fine line and a darker band fading out before its text, as along
            // the top bar's foot
            let panel = ui.clip_rect();
            self.backdrop(ui, panel);
            let dark = ui.visuals().dark_mode;
            let fill = super::tint::mix(ui.visuals().panel_fill, self.shade(), if dark { 0.55 } else { 0.42 });
            let deep = super::tint::mix(fill, Color32::BLACK, if dark { 0.45 } else { 0.25 });
            ui.painter().add(super::shade::side_edge(panel, 12.0, deep));
            // another app: its details fade in, rising a little
            let now = ui.input(|i| i.time);
            if self.sidebar_for.as_deref() != Some(app.id().as_str()) {
                // switched from another game: its lists start closed (on Pogue's start they are as they were left)
                if self.sidebar_for.is_some() {
                    self.collapse_sidebar_lists();
                }
                self.sidebar_for = Some(app.id());
                self.sidebar_since = now;
            }
            let t = ((now - self.sidebar_since) / 0.18).clamp(0.0, 1.0) as f32;
            let t = 1.0 - (1.0 - t) * (1.0 - t);
            if t < 1.0 {
                ui.ctx().request_repaint();
            }
            ui.multiply_opacity(t);
            // the panel's width is only ever what it was dragged to: egui widens a panel to fit what's in it (and keeps
            // that width), so a game with a long line would push the library over, rewrapping its cards. Its contents
            // are laid out in a child that doesn't tell the panel its size; the panel is given its full size instead.
            let full = ui.max_rect();
            let mut body = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(*ui.layout()));
            scrolled(&mut body, &app.id(), |ui| super::in_view(ui, |ui| {
                ui.add_space(6.0 * (1.0 - t));
                self.sidebar_body(ui, &app);
            }));
            ui.expand_to_include_rect(full);
        });
    }

    /// Every list in the sidebar closed (the options, add-ons, launchers, ...).
    fn collapse_sidebar_lists(&mut self) {
        let s = &mut self.settings;
        let open = [s.options_open, s.launchers_open, s.permissions_open, s.addons_open, s.dos_open, s.controls_open, s.players_open];
        // (POGUE_TEST_OPEN: for pictures of what is in them)
        if open.iter().any(|o| *o) && std::env::var_os("POGUE_TEST_OPEN").is_none() {
            s.options_open = false;
            s.launchers_open = false;
            s.permissions_open = false;
            s.addons_open = false;
            s.dos_open = false;
            s.controls_open = false;
            s.players_open = false;
            s.save();
        }
    }

    fn sidebar_body(&mut self, ui: &mut egui::Ui, app: &App) {
        let w = ui.available_width();
        ui.add_space(8.0);
        // artwork: the wide tile, the splash screen, the square tile or the icon. Wide art that is a picture edge to edge
        // fills its place; anything else (a logo on a transparent tile, as Media Player's) sits on a slanting gradient
        // from its logo's brightest colour to its darkest, or on the app's tile colour when the logo is grey
        let art = super::tint::sidebar_art(app);
        // Steam's header shape (460 by 215), the commonest wide game art (SteamGridDB's, the known games list's banners)
        let h = (w * 215.0 / 460.0).min(220.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        let color = app.background().or_else(|| app.splash_color.as_deref().and_then(crate::apps::parse_color))
            .map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(theme::tile(ui));
        let fills = art.is_some_and(|p| Some(p) != app.icon.as_ref() && self.tints.look(p).is_some_and(|l| l.picture));
        let range = super::lately(ui.ctx(), ("logo", &app.icon, &app.square_image), || super::tint::logo(app).cloned()).and_then(|p| self.tints.look(&p)).and_then(|l| l.range);
        match range.filter(|_| !fills) {
            Some((bright, dark)) => {
                let (bright, dark) = super::tint::widen(bright, dark);
                let c = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
                super::tint::angled(ui.painter(), rect, 10.0, c(bright), c(dark));
            }
            None => { ui.painter().rect_filled(rect, 10.0, color); }
        }
        if art.is_none() {
            // (as in the library)
            super::library::letter(ui, ui.painter(), app, rect);
        }
        if let Some(p) = art {
            // an icon, square, in the middle (painting stretches an image to its rect)
            let inner = if Some(p) == app.icon.as_ref() {
                egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(rect.height() * 0.6))
            } else if fills {
                rect
            } else {
                rect.shrink(2.0)
            };
            // never stretched: a picture edge to edge is cropped to fill its place (a Store app's 310:150 wide tile
            // loses a sliver top and bottom), anything else fits inside it on the tile's colour
            let image = egui::Image::new(file_uri(p));
            if let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), inner.size()) {
                let (iw, ih) = (texture.size.x.max(1.0), texture.size.y.max(1.0));
                let (place, uv) = shape(inner, iw / ih, fills);
                egui::widgets::paint_texture_at(ui.painter(), place, &egui::widgets::ImageOptions {
                    uv, corner_radius: egui::CornerRadius::same(if fills { 10 } else { 0 }), ..image.image_options().clone() }, &texture);
            }
        }
        ui.add_space(8.0);
        ui.label(RichText::new(self.title_of(app)).size(theme::HEADING).title());
        if let Some(v) = self.version_label(app) {
            ui.label(RichText::new(t!("Version {v}", v)).color(theme::dim(ui)));
        }
        if let Some(p) = &app.publisher {
            ui.label(RichText::new(p).color(theme::dim(ui)));
        }
        ui.add_space(8.0);

        let off = playable::why(app).filter(|_| !self.is_running(app));
        if off == Some(playable::Why::Package) {
            super::banner_frame(ui, super::Level::Error, |ui| {
                ui.label(match &app.source {
                    Some(s) => t!("The package folder it was set up from is gone ({folder}). Set it up again from where it is now, or remove it.",
                                  folder = s.display()),
                    None => t!("The package folder it was set up from is gone. Set it up again from where it is now, or remove it.").to_string(),
                });
            });
            ui.horizontal(|ui| {
                if ui.button(t!("Choose its folder…")).clicked() {
                    self.pick(Pick::Folder);
                }
                if ui.button(t!("Remove…")).clicked() {
                    self.dialog = Some(super::dialogs::uninstall(self, app));
                }
            });
            return;
        }

        if let Some(why) = off {
            super::banner_frame(ui, super::Level::Warning, |ui| {
                ui.label(why.text());
            });
            ui.add_space(4.0);
        }
        if let Some(g) = app.other.as_ref().filter(|g| !g.extras.is_empty()) {
            theme::headline(ui, t!("Extra content here"));
            for e in &g.extras {
                ui.add(egui::Label::new(e.title()).wrap()).on_hover_text(e.path.display().to_string());
            }
            ui.add_space(10.0);
            if ui.button(t!("Remove…")).clicked() {
                self.dialog = Some(super::dialogs::uninstall(self, app));
            }
            return;
        }
        // play / stop
        self.look_at_pads(app);
        let running = self.is_running(app);
        let starting = self.starting.contains_key(&app.play_key());
        // a booted Windows shuts down when stopped, and is offered Force quit when it hasn't after a while
        let stop_state = if running { play::stop_state(&app.play_key()) } else { play::StopState::Stop };
        if stop_state != play::StopState::Stop {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
        let (label, fill) = if running && stop_state == play::StopState::ForceQuit { (t!("■  Force quit"), theme::KILL) }
                            else if running && stop_state == play::StopState::ShuttingDown { (t!("Shutting down…"), theme::STOP) }
                            else if running && stop_state == play::StopState::Closing { (t!("Closing…"), theme::STOP) }
                            else if running { (t!("■  Stop"), theme::STOP) }
                            else if starting { (t!("Starting…"), theme::FOCUS) }
                            else { (t!("▶  Play"), theme::PLAY) };
        if running {
            // Stop, and Focus beside it: the game's window to the front, also after it was minimised
            // (an Android game's is a Wayland window, which only the desktop can bring forward)
            let can_focus = app.other_source() != Some(crate::others::Source::Android);
            ui.horizontal(|ui| {
                let gap = ui.spacing().item_spacing.x;
                let stop = egui::Button::new(RichText::new(label).size(theme::SUBTITLE).title().color(Color32::WHITE)).fill(fill)
                    .min_size(egui::vec2(if can_focus { (w - gap) * 0.5 } else { w }, theme::MAIN_HIGH));
                let stop = ui.add(stop);
                let stop = match stop_state {
                    play::StopState::ForceQuit => stop.on_hover_text(t!("Windows hasn't shut down: end it now. What it hasn't saved is lost, and its disk may need checking the next time it starts.")),
                    play::StopState::ShuttingDown => stop.on_hover_text(t!("Windows is shutting down. Click to ask again (Windows 3.x closes the program in front first).")),
                    play::StopState::Closing => stop.on_hover_text(t!("The game was asked to close, so that it can save. Click to end it now.")),
                    play::StopState::Stop => stop,
                };
                if stop.clicked() {
                    if stop_state == play::StopState::ForceQuit {
                        play::force_quit(&app.play_key());
                    } else {
                        play::stop(&app.play_key());
                    }
                }
                let focus = egui::Button::new(RichText::new(t!("⬈  Focus")).size(theme::SUBTITLE).title().color(Color32::WHITE))
                    .fill(theme::FOCUS).min_size(egui::vec2((w - gap) * 0.5, theme::MAIN_HIGH));
                if can_focus && ui.add(focus).on_hover_text(t!("Bring the game's window to the front")).clicked() {
                    let key = app.play_key();
                    std::thread::spawn(move || play::focus(&key));
                }
            });
        } else {
            let b = egui::Button::new(RichText::new(label).size(theme::SUBTITLE).title().color(Color32::WHITE)).fill(fill).min_size(egui::vec2(w, theme::MAIN_HIGH));
            if ui.add_enabled(!starting && off.is_none(), b).clicked() {
                self.play(app)
            }
            for n in super::consoles::discs_of(app) {
                let b = egui::Button::new(t!("Start disc {n}", n)).min_size(egui::vec2(w, theme::HIGH));
                if ui.add_enabled(!starting && off.is_none(), b).clicked() {
                    self.start_disc(app, n);
                }
            }
            if self.offers_several(app) {
                let b = egui::Button::new(t!("Several players…")).min_size(egui::vec2(w, theme::HIGH));
                let mut b = ui.add_enabled(!starting && off.is_none(), b);
                if super::consoles::console_of(app).is_some() {
                    b = b.on_hover_text(t!("Everyone at this computer, each with a console and a part of the screen of their own"));
                }
                if b.clicked() {
                    self.ask_several(app);
                }
            }
        }
        for (n, key) in self.copies_running(app) {
            if ui.add(egui::Button::new(t!("■  Stop player {n}'s game", n)).min_size(egui::vec2(w, theme::HIGH))).clicked() {
                play::stop(&key);
            }
        }
        ui.add_space(8.0);

        // versions
        if app.home.is_none() && app.versions.len() > 1 {
            theme::named(ui, t!("Version"), "", |ui| ui.horizontal(|ui| {
                let current = app.slot.clone().unwrap_or_default();
                let mut chosen = current.clone();
                // (beside it, a button for another)
                egui::ComboBox::from_id_salt("versions").selected_text(&current).width(theme::full(ui) - 50.0).list(ui, |ui| {
                    for v in &app.versions {
                        let text = if v.available { v.slot.clone() } else { t!("{version} (folder missing)", version = v.slot) };
                        ui.add_enabled_ui(v.available || v.active, |ui| { ui.selectable_value(&mut chosen, v.slot.clone(), text); });
                    }
                });
                if chosen != current && !running {
                    self.switch_version(app, &chosen);
                }
                if ui.button("+").on_hover_text(t!("Add a version (from a package file or folder)")).clicked() {
                    self.dialog = Some(super::dialogs::Dialog::AddVersionChoice);
                }
            }));
            ui.dim(t!("Each version keeps its own saves, settings and logs."));
            let others: Vec<String> = app.versions.iter().filter(|v| !v.active).map(|v| v.slot.clone()).collect();
            if !others.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.dim(t!("Remove:"));
                    for s in others {
                        if ui.button(&s).on_hover_text(t!("Remove version {version}", version = s)).clicked() {
                            self.dialog = Some(super::dialogs::Dialog::RemoveVersion { boxes: super::removal::Boxes::new(self, app, Some(&s)), app: app.clone(), slot: s.clone() });
                        }
                    }
                });
            }
            ui.add_space(6.0);
        }

        // facts
        let rec = self.records.get(&app.play_key()).cloned().unwrap_or_default();
        // (what isn't there isn't asked)
        let there = playable::why(app).is_none() && !playable::is_asked_for(&app.id());
        let install = app.source.as_ref().filter(|_| there).and_then(|s| self.sizes.get(s));
        let saves = self.sizes.get(&app.data_dir);
        let mut copied = None;
        let console = super::consoles::console_of(app);
        let console_size = console.zip(app.other.as_ref()).filter(|_| there).map(|(c, g)| self.console_size(c, g.native_id()));
        let facts = console.zip(app.other.as_ref()).map(|(c, g)| self.console_facts(c, g.native_id())).unwrap_or_default();
        for note in &facts.0 {
            ui.dim(note.as_str());
        }
        egui::Grid::new("facts").num_columns(2).spacing([16.0, 7.0]).min_row_height(20.0).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.label(RichText::new(k).color(theme::dim(ui)));
                ui.add(egui::Label::new(v).truncate());
                ui.end_row();
            };
            // its ID, for its pogue:// link (a click copies the link)
            if let Some(id) = self.state.game_ids.get(&app.id()) {
                let link = crate::links::run_link(id);
                ui.label(RichText::new(t!("ID")).color(theme::dim(ui)));
                let r = ui.add(egui::Label::new(id.as_str()).truncate().sense(egui::Sense::click()))
                    .on_hover_text(t!("{link}: plays it from a link, a shortcut or a terminal. Click to copy the link.", link));
                if r.clicked() {
                    ui.ctx().copy_text(link.clone());
                    copied = Some(link);
                }
                ui.end_row();
            }
            if let Some(g) = &app.other {
                row(ui, t!("From"), if g.is_own() { t!("Set up here ({kind})", kind = crate::i18n::tr(g.label())) } else { g.source.label().to_string() });
                if let Some(name) = self.state.received_from.get(&app.id()) {
                    row(ui, t!("Received from"), name.clone());
                }
                if g.source == crate::others::Source::Android {
                    row(ui, t!("Version"), app.version.clone().unwrap_or_else(|| "?".into()));
                    row(ui, t!("Package"), g.native_id().to_string());
                } else if console.is_some() {
                    row(ui, t!("Install size"), match console_size {
                        Some(None) => t!("counting…").into(),
                        s => s.flatten().flatten().map(util::human_size).unwrap_or_else(|| "?".into()),
                    });
                    if let Some(size) = facts.1 {
                        row(ui, t!("Installed data"), util::human_size(size));
                    }
                } else {
                    row(ui, t!("Install size"), if off.is_none() && app.source.is_some() { install.map(util::human_size).unwrap_or_else(|| t!("counting…").into()) } else { "?".into() });
                }
                row(ui, t!("Last opened"), if rec.last_played > 0 { util::human_when(rec.last_played) } else { t!("never here").into() });
                row(ui, t!("Play time"), util::human_duration(rec.seconds));
                if let Some(d) = &app.source {
                    row(ui, t!("Folder"), d.display().to_string());
                }
                if let Some(p) = &g.prefix {
                    row(ui, t!("Prefix"), p.display().to_string());
                }
                return;
            }
            row(ui, t!("Version"), app.version.clone().unwrap_or_else(|| "?".into()));
            if let Some(k) = &app.kind {
                row(ui, t!("Type"), k.clone());
            }
            row(ui, t!("Install size"), install.map(util::human_size).unwrap_or_else(|| t!("counting…").into()));
            row(ui, t!("Saves and settings"), if super::lately(ui.ctx(), ("data", &app.data_dir), || app.data_dir.exists()) { saves.map(util::human_size).unwrap_or_else(|| t!("counting…").into()) } else { t!("none yet").into() });
            row(ui, t!("Last opened"), if rec.last_played > 0 { util::human_when(rec.last_played) } else { t!("never").into() });
            row(ui, t!("Play time"), util::human_duration(rec.seconds));
            row(ui, t!("Package"), app.name.clone());
            row(ui, t!("Prefix"), if app.own_prefix { app.prefix.display().to_string() } else { t!("shared").into() });
            if let Some(p) = app.source_prefix() {
                if let Some(s) = self.sizes.get(&p) {
                    row(ui, t!("Its own install prefix"), util::human_size(s));
                }
            }
        });
        if let Some(link) = copied {
            self.banner(About::Topic("clipboard"), super::Level::Info, t!("Copied {link}", link));
        }
        if let Some(desc) = app.description.as_ref().filter(|d| Some(d.as_str()) != app.display_name.as_deref() && d.len() > 12) {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(desc).color(theme::dim(ui))).wrap());
        }
        ui.add_space(6.0);

        // notes from Pogue's list of known games (what to know to play it), like the missing frameworks below
        let notes: Vec<(bool, String)> = app.known.as_deref().and_then(|id| self.known.by_id(id))
            .map(|e| e.notes.iter().filter(|n| !n.text().trim().is_empty()).map(|n| (n.warning(), n.text().trim().to_string())).collect())
            .unwrap_or_default();
        for (warning, text) in notes {
            super::banner_frame(ui, if warning { super::Level::Warning } else { super::Level::Info }, |ui| {
                ui.add(egui::Label::new(text).wrap());
            });
            ui.add_space(4.0);
        }

        // missing frameworks
        let missing = self.missing_frameworks(app);
        if !missing.is_empty() {
            super::banner_frame(ui, super::Level::Warning, |ui| {
                let names = missing.join(", ");
                ui.label(if missing.iter().any(|m| m == "mrt100.dll") { // not translated: a file name
                    tn!(missing.len(), "Needs {names} from a Windows PC: there's no public download. Copy mrt100.dll from {system32} (and framework \
                                        packages from {windowsapps}) and import it.",
                        "Needs {names} from a Windows PC: there's no public download. Copy mrt100.dll from {system32} (and framework \
                         packages from {windowsapps}) and import them.",
                        names, system32 = "C:\\Windows\\System32", windowsapps = "C:\\Program Files\\WindowsApps")
                } else {
                    tn!(missing.len(), "Needs {names} from a Windows PC: there's no public download. Copy the x64 folders from {windowsapps} \
                                        and import it.",
                        "Needs {names} from a Windows PC: there's no public download. Copy the x64 folders from {windowsapps} and import them.",
                        names, windowsapps = "C:\\Program Files\\WindowsApps")
                });
                ui.horizontal(|ui| {
                    if ui.button(t!("Import a file…")).clicked() {
                        self.pick(Pick::FrameworkFile(app.name.clone()));
                    }
                    if ui.button(t!("Import a folder…")).clicked() {
                        self.pick(Pick::FrameworkFolder(app.name.clone()));
                    }
                });
            });
        }

        // folders and logs
        ui.horizontal_wrapped(|ui| {
            if let Some(src) = &app.source {
                if ui.add_enabled(off.is_none(), egui::Button::new(t!("📂 Game files"))).clicked() {
                    util::open_path(src);
                }
            }
            if app.is_uwp() && ui.button(t!("💾 Saves")).clicked() {
                let _ = std::fs::create_dir_all(&app.data_dir);
                util::open_path(&app.data_dir);
            }
            if self.keeps_saves(app) && ui.button(t!("🕘 Earlier saves…")).on_hover_text(t!("Go back to the saves of another day")).clicked() {
                self.earlier_saves(app);
            }
            match self.latest_log(app) {
                Some((log, crash)) => {
                    if ui.button(t!("📄 Last log")).clicked() {
                        util::open_path(&log);
                    }
                    if let Some(c) = crash {
                        if ui.button(t!("⚠ Crash backtrace")).clicked() {
                            util::open_path(&c);
                        }
                    }
                    if ui.button(t!("📋 Copy problem report")).on_hover_text(t!("Versions, the end of the last log and the backtrace, for a bug report")).clicked() {
                        ui.ctx().copy_text(self.problem_report(app, &log));
                        self.banner(About::Topic("clipboard"), super::Level::Info, t!("The problem report is on the clipboard."));
                    }
                    if !crate::arcade::is_on() && ui.button(t!("📨 Submit last log")).on_hover_text(t!("Send the last log to Pogue's developer, for a game that went wrong without an error")).clicked() {
                        self.dialog = Some(super::dialogs::Dialog::SubmitLog { app: app.clone(), log: log.clone(), note: String::new() });
                    }
                }
                None => {
                    ui.add_enabled(false, egui::Button::new(t!("📄 No log yet")));
                }
            }
        });
        ui.add_space(6.0);

        // options, per version
        // open or closed for every app alike, remembered in the settings
        let windows = app.other_source() == Some(crate::others::Source::Windows);
        if app.is_uwp() || windows {
            let r = egui::CollapsingHeader::new(if app.slot.is_some() { t!("Options for version {version}", version = app.slot.as_deref().unwrap_or("")) } else { t!("Options").into() })
                .open(Some(self.settings.options_open)).show(ui, |ui| if windows { self.win_options_ui(ui, app, true) } else { self.options_ui(ui, app) });
            if r.header_response.clicked() {
                self.settings.options_open = !self.settings.options_open;
                self.settings.save();
            }
        }

        if app.other_source() == Some(crate::others::Source::Android) {
            let r = egui::CollapsingHeader::new(t!("Options")).open(Some(self.settings.options_open)).show(ui, |ui| self.android_options_ui(ui, app));
            if r.header_response.clicked() {
                self.settings.options_open = !self.settings.options_open;
                self.settings.save();
            }
        }

        if self.launcher_unlimited(app) {
            let r = egui::CollapsingHeader::new(t!("Options")).open(Some(self.settings.options_open)).show(ui, |ui| self.net_anyway_ui(ui, app));
            if r.header_response.clicked() {
                self.settings.options_open = !self.settings.options_open;
                self.settings.save();
            }
        }

        if let Some(c) = console {
            let r = egui::CollapsingHeader::new(t!("Options")).open(Some(self.settings.options_open)).show(ui, |ui| self.console_options_ui(ui, c, app));
            if r.header_response.clicked() {
                self.settings.options_open = !self.settings.options_open;
                self.settings.save();
            }
            let r = egui::CollapsingHeader::new(t!("Players")).open(Some(self.settings.players_open)).show(ui, |ui| self.players_ui(ui, c));
            r.header_response.clone().on_hover_text(t!("Which player each controller and the keyboard are"));
            if r.header_response.clicked() {
                self.settings.players_open = !self.settings.players_open;
                self.settings.save();
            }
        }

        // a DOS game's DOSBox settings
        if windows && app.other.as_ref().and_then(|g| g.kind) == Some(crate::wingames::GameKind::Dos) {
            let r = egui::CollapsingHeader::new(t!("DOS settings")).open(Some(self.settings.dos_open))
                .show(ui, |ui| self.dos_settings_ui(ui, app));
            r.header_response.clone().on_hover_text(t!("How DOSBox runs this game: its speed, picture, window and network play"));
            if r.header_response.clicked() {
                self.settings.dos_open = !self.settings.dos_open;
                self.settings.save();
            }
        }

        // a DOS or Windows 3.x game's controller layout
        let kind = app.other.as_ref().and_then(|g| g.kind);
        if windows && matches!(kind, Some(crate::wingames::GameKind::Dos) | Some(crate::wingames::GameKind::Win3x)) {
            let r = egui::CollapsingHeader::new(t!("Controller")).open(Some(self.settings.controls_open))
                .show(ui, |ui| self.controls_ui(ui, app));
            r.header_response.clone().on_hover_text(t!("What each of the controller's buttons and sticks does in this game"));
            if r.header_response.clicked() {
                self.settings.controls_open = !self.settings.controls_open;
                self.settings.save();
            }
        }

        // add-ons, per version like the options
        if app.is_uwp() {
            let title = if app.slot.is_some() { t!("Add-ons (DLC) for version {version}", version = app.slot.as_deref().unwrap_or("")) } else { t!("Add-ons (DLC)").to_string() };
            let r = egui::CollapsingHeader::new(title).open(Some(self.settings.addons_open)).show(ui, |ui| {
                self.dlc_ui(ui, app);
                self.commit_options();
            });
            if r.header_response.clicked() {
                self.settings.addons_open = !self.settings.addons_open;
                self.settings.save();
            }
        }

        // launcher and Steam
        let r = egui::CollapsingHeader::new(t!("Launchers")).open(Some(self.settings.launchers_open)).show(ui, |ui| {
            let mut launcher = app.launcher.is_some();
            let own = app.home.is_none();
            let text = if app.is_uwp() { t!("In the applications menu and on the desktop") } else { t!("In the applications menu") };
            if ui.add_enabled(own, super::Check::new(&mut launcher, text))
                .on_disabled_hover_text(t!("Only the first version of a game has a launcher: add the others to Steam, or start them here")).changed() {
                self.set_launcher(app, launcher);
            }
            if steam::available() && app.other_source() != Some(crate::others::Source::Steam) {
                let in_steam = self.steam_state(app);
                ui.horizontal(|ui| {
                    if ui.button(if in_steam { t!("Remove from Steam") } else { t!("Add to Steam") }).clicked() {
                        self.toggle_steam(app);
                    }
                    if in_steam {
                        ui.dim(t!("in your Steam library"));
                    }
                });
            }
        });
        if r.header_response.clicked() {
            self.settings.launchers_open = !self.settings.launchers_open;
            self.settings.save();
        }

        // what its manifest says it may do
        if app.is_uwp() {
            let perms = self.permissions.entry(app.app_dir.clone())
                .or_insert_with(|| crate::assoc::manifest_xml(app).map(|x| crate::manifest::permissions(&x)).unwrap_or_default()).clone();
            let r = egui::CollapsingHeader::new(t!("Permissions")).open(Some(self.settings.permissions_open)).show(ui, |ui| {
                if perms.is_empty() {
                    ui.dim(t!("Its manifest asks for nothing special."));
                }
                for p in &perms {
                    let r = ui.horizontal_wrapped(|ui| {
                        ui.label("•");
                        ui.label(&p.what);
                        if p.restricted {
                            ui.dim(t!("(restricted)"));
                        }
                    }).response;
                    let tip = if p.restricted { t!("{capability}: a restricted capability, which Windows only grants apps the Store allows", capability = p.name) } else { p.name.clone() };
                    r.on_hover_text(tip);
                }
                ui.add_space(2.0);
                ui.dim(t!("What its manifest says it may do. Under Wine it can reach whatever your account can."));
            });
            if r.header_response.clicked() {
                self.settings.permissions_open = !self.settings.permissions_open;
                self.settings.save();
            }
        }

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(t!("Rename…")).clicked() {
                self.dialog = Some(super::dialogs::Dialog::Rename { name: app.name.clone(), text: self.title_of(app) });
            }
            if let Some(cmd) = app.other.as_ref().and_then(|g| g.open_launcher.clone().map(|c| (g.source.label(), c))) {
                if ui.button(t!("Open in {launcher}", launcher = cmd.0)).clicked() {
                    if let Err(e) = crate::others::spawn_detached(&cmd.1) {
                        self.banner(About::Of("launcher", app.id()), super::Level::Warning, e);
                    }
                }
            }
            if app.is_uwp() && ui.button(t!("Add a version…")).on_hover_text(t!("Keep another version of this game ready beside this one")).clicked() {
                self.dialog = Some(super::dialogs::Dialog::AddVersionChoice);
            }
            if super::game_menu::can_export(app) && ui.add_enabled(!self.is_running(app), egui::Button::new(t!("Export as standalone…")))
                .on_hover_text(t!("Copy this game, its saves and settings, and Wine into a folder of their own that runs without Pogue: for moving it to another computer"))
                .on_disabled_hover_text(t!("Close the game first"))
                .clicked() {
                let net = self.export_net(app);
                self.dialog = Some(super::dialogs::Dialog::Export { app: app.clone(), saves: true, net, appimage: false });
            }
            if app.is_uwp() && ui.add_enabled(app.source.is_some(), egui::Button::new(t!("Export to .appx…")))
                .on_hover_text(t!("Pack the game into one package file again, with the frameworks it uses, to keep or install elsewhere"))
                .clicked() {
                self.dialog = Some(super::dialogs::export_appx(app));
            }
            let remove = if app.other_source() == Some(crate::others::Source::Windows) || console.is_some() { t!("Remove…") } else { t!("Uninstall…") };
            if ui.button(remove).clicked() {
                self.dialog = Some(super::dialogs::uninstall(self, app));
            }
            if ui.button(t!("☰ All actions")).on_hover_text(t!("Everything for this game in one menu (Space, or X on a controller)")).clicked() {
                self.open_game_menu();
            }
        });
        ui.add_space(12.0);
    }

    fn options_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let all = self.settings.net_on(crate::netlimit::On::WinePogue);
        let (_, opts, _) = self.options_for(app);
        super::game_menu::option_checks(ui, opts, all);
        self.controller_ui(ui, app);
        if app.is_uwp() {
            // the program to start, when the manifest's isn't the one to play (a launcher, a tool beside the game)
            let default_exe = match &app.executable {
                Some(e) => t!("Default ({program})", program = e),
                None => t!("Default (the manifest's)").to_string(),
            };
            let exes = crate::reach::soon("programs", &app.app_dir, |d| crate::util::find_exes(d, 4)).unwrap_or_default();
            let (_, opts, _) = self.options_for(app);
            if exes.len() > 1 || opts.exe.is_some() {
                let about = t!("Start another program in the game's package instead of the one its manifest names: a launcher, a tool or a second game beside it");
                theme::named(ui, t!("Program to start"), about, |ui| {
                    let shown = opts.exe.clone().unwrap_or_else(|| default_exe.clone());
                    egui::ComboBox::from_id_salt(("exe", &app.settings_file)).selected_text(shown).width(theme::full(ui)).list(ui, |ui| {
                        ui.selectable_value(&mut opts.exe, None, default_exe.clone());
                        for e in &exes {
                            // the manifest's own program, whatever the case of its file's name
                            if !app.executable.as_ref().is_some_and(|m| m.replace('/', "\\").eq_ignore_ascii_case(e)) {
                                ui.selectable_value(&mut opts.exe, Some(e.clone()), e);
                            }
                        }
                    });
                });
            }
        }
        let (_, opts, _) = self.options_for(app);
        theme::named(ui, t!("Other environment variables (NAME=value, one per line)"), "", |ui| {
            let r = ui.add(egui::TextEdit::multiline(&mut opts.extra).desired_rows(2).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &opts.extra);
        });
        ui.dim(t!("Saved as you change them; used from the next start, by launchers too."));
        self.commit_options();
    }

    /// The game's add-ons: the Store catalogue's (cached, with a refresh button), free ones on unless turned off and paid
    /// ones listed but not offered (dlc.rs), wine-pogue's own list for the game, and a box for others typed in.
    fn dlc_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        use crate::dlc::State;
        let rt = self.rt.clone();
        let state = self.dlc.get(&rt, &app.name, || crate::dlc::Target::for_app(&rt, app), ui.ctx());
        let (cat, fetching, failed) = match &state {
            State::Ready(c) => (Some(c), false, None),
            State::Fetching(c) => (c.as_ref(), true, None),
            State::Failed(e) => (None, false, Some(e.as_str())),
        };
        let defaults: Vec<String> = crate::export::defaults_vars(&rt, &app.name).get("WINE_APP_STORE_PACKAGES")
            .map(|v| v.split(';').map(str::trim).filter(|e| !e.is_empty()).map(String::from).collect()).unwrap_or_default();
        let shown_since = self.sidebar_since.to_bits();
        let (_, opts, _) = self.options_for(app);
        let on = cat.map(|c| c.free_on(&opts.dlc_off).len()).unwrap_or(0);
        let free = cat.map(|c| c.addons.iter().filter(|a| a.free && a.reportable()).count()).unwrap_or(0);
        let mut refresh = false;
        let mut copied = None;
        ui.horizontal(|ui| {
            if cat.is_some() {
                ui.label(tn!(free, "{on} of {n} free add-on on", "{on} of {n} free add-ons on", on));
            }
            if fetching {
                super::shade::turning(ui, None);
            } else {
                // a game the Store doesn't answer for is often just old: no error, only the reason on the button
                let tip = match failed {
                    Some(e) => t!("Fetch this game's add-ons from the Microsoft Store again (it didn't list them: {error})", error = e),
                    None => t!("Fetch this game's add-ons from the Microsoft Store again").to_string(),
                };
                if ui.button("⟳").on_hover_text(tip).clicked() {
                    refresh = true;
                }
            }
        });
        if failed.is_some() {
            ui.dim(t!("No add-ons are listed for this game."));
        } else if cat.is_none() {
            ui.dim(t!("Fetching the add-ons from the Microsoft Store…"));
        }
        if let Some(cat) = cat {
            if cat.from_list {
                ui.dim(t!("From Pogue's list of games (the Microsoft Store didn't list them)."));
            }
            if cat.addons.is_empty() {
                ui.dim(t!("The Microsoft Store lists no add-ons for this game."));
            }
            // long names wrap at the sidebar's width rather than widening it
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for a in cat.addons.iter().filter(|a| a.free && a.reportable()) {
                let mut checked = !opts.dlc_off.iter().any(|o| o.eq_ignore_ascii_case(&a.store_id));
                if ui.add(super::Check::new(&mut checked, &a.title))
                    .on_hover_text(format!("{} ({})", a.store_id, a.token)).changed() {
                    opts.dlc_off.retain(|o| !o.eq_ignore_ascii_case(&a.store_id));
                    if !checked {
                        opts.dlc_off.push(a.store_id.clone());
                    }
                }
            }
            // paid ones and bundles: listed for manual activation
            let paid: Vec<&crate::dlc::Addon> = cat.addons.iter().filter(|a| !(a.free && a.reportable())).collect();
            if !paid.is_empty() {
                ui.add_space(4.0);
                // collapsed at first: these can be added manually (and again each time the game is selected: its
                // id changes with the time the sidebar switched to it)
                egui::CollapsingHeader::new(egui::RichText::new(t!("Other add-ons")).strong()).id_salt(("paid-addons", &app.name, shown_since))
                    .default_open(false).show(ui, |ui| {
                    for a in paid {
                        let name = if a.contains.is_empty() { a.title.clone() } else { tn!(a.contains.len(), "{title} (a bundle of {n})", "{title} (a bundle of {n})", title = a.title) };
                        // a click copies the full add-on entry
                        let entry = a.entry();
                        let r = ui.add(egui::Label::new(format!("🔑 {name}")).sense(egui::Sense::click()).selectable(false))
                            .on_hover_text(t!("{entry} (click to copy)", entry = entry))
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if r.clicked() {
                            ui.ctx().copy_text(entry.clone());
                            copied = Some(t!("Copied {title}'s add-on code: {entry}", title = a.title, entry = entry));
                        }
                    }
                });
            }
        }
        // wine-pogue's own list for the game (add-ons the catalogue may not show): always on
        let others: Vec<&String> = defaults.iter().filter(|e| cat.and_then(|c| c.find(crate::dlc::store_id_of(e))).is_none()).collect();
        if !others.is_empty() {
            ui.dim(t!("Also on, from wine-pogue's settings for this game: {addons}",
                       addons = others.iter().map(|e| e.split(':').nth(1).unwrap_or(e)).collect::<Vec<_>>().join(", ")));
        }
        theme::named(ui, t!("Other add-ons (StoreId:OfferToken:Durable, one per line)"), "", |ui| {
            let r = ui.add(egui::TextEdit::multiline(&mut opts.dlc).desired_rows(1).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &opts.dlc);
        });
        ui.dim(t!("Turned on and off from the game's next start."));
        if refresh {
            self.dlc.refresh(&rt, &app.name, crate::dlc::Target::for_app(&rt, app), ui.ctx());
        }
        if let Some(text) = copied {
            self.banner(About::Topic("clipboard"), super::Level::Success, text);
        }
    }

    pub(super) fn problem_report(&self, app: &App, log: &std::path::Path) -> String {
        crate::crash_report::text(app, &self.rt.wine_version().unwrap_or_else(|| "?".into()), log)
    }
}

/// Where a picture of this aspect (width / height) goes in `rect`, and which part of it shows: cropped to fill (`fill`)
/// or whole, fitted in the middle.
fn shape(rect: egui::Rect, aspect: f32, fill: bool) -> (egui::Rect, egui::Rect) {
    let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    let ra = rect.width() / rect.height().max(1.0);
    if (aspect / ra - 1.0).abs() < 0.001 {
        return (rect, whole);
    }
    if fill {
        // the middle part of the picture of the rect's shape
        let uv = if aspect > ra {
            let w = ra / aspect;
            egui::Rect::from_min_max(egui::pos2((1.0 - w) / 2.0, 0.0), egui::pos2((1.0 + w) / 2.0, 1.0))
        } else {
            let h = aspect / ra;
            egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - h) / 2.0), egui::pos2(1.0, (1.0 + h) / 2.0))
        };
        (rect, uv)
    } else {
        let size = if aspect > ra { egui::vec2(rect.width(), rect.width() / aspect) } else { egui::vec2(rect.height() * aspect, rect.height()) };
        (egui::Rect::from_center_size(rect.center(), size), whole)
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    /// How many of the last 100 of 200 frames ask for another at once, and how wide the content is in the end, in a place this
    /// high, for content that is lower where it has less room, as a picture is.
    fn redraws(ctx: &egui::Context, high: f32, of: &str) -> (usize, f32) {
        let (mut asked, mut wide) = (0, 0.0);
        for n in 0..200 {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(350.0, high))), time: Some(n as f64 / 60.0), ..Default::default() };
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| super::scrolled(ui, of, |ui| {
                    wide = ui.available_width();
                    ui.allocate_space(egui::vec2(wide, wide * 215.0 / 460.0 + 300.0));
                }));
            });
            asked += (n >= 100 && out.viewport_output.values().any(|v| v.repaint_delay.is_zero())) as usize;
        }
        (asked, wide)
    }

    #[test]
    fn a_still_sidebar_isnt_drawn_again() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.spacing.scroll = egui::style::ScrollStyle { bar_width: 10.0, ..egui::style::ScrollStyle::solid() });
        let bar = ctx.style().spacing.scroll.allocated_width();
        // (463.6 high with all the room, and 457.0 beside a bar)
        for (high, wide) in [(440.0, 350.0 - bar), (456.0, 350.0 - bar), (458.0, 350.0 - bar), (460.0, 350.0 - bar), (463.0, 350.0 - bar), (465.0, 350.0), (500.0, 350.0)] {
            assert_eq!(redraws(&ctx, high, "a"), (0, wide), "{high} high");
        }
        // another game has all the room again
        assert_eq!(redraws(&ctx, 460.0, "a"), (0, 350.0 - bar));
        ctx.style_mut(|s| s.spacing.item_spacing.y = 0.0);
        assert_eq!(redraws(&ctx, 500.0, "b"), (0, 350.0));
    }

    #[test]
    fn pictures_keep_their_shape() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(460.0, 215.0));
        // a Store app's wide tile: cropped top and bottom to fill, or whole and narrower
        let (place, uv) = super::shape(rect, 310.0 / 150.0, true);
        assert_eq!(place, rect);
        assert!(uv.min.x == 0.0 && uv.max.x == 1.0 && uv.min.y > 0.0 && uv.max.y < 1.0);
        let (place, uv) = super::shape(rect, 310.0 / 150.0, false);
        assert!(place.width() < 460.0 && (place.height() - 215.0).abs() < 0.01 && uv.max == egui::pos2(1.0, 1.0));
        // a hero (1920x620): cropped at the sides
        let (_, uv) = super::shape(rect, 1920.0 / 620.0, true);
        assert!(uv.min.x > 0.0 && uv.min.y == 0.0);
    }
}
