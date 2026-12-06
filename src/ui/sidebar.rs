//! The sidebar: the selected app's artwork, facts, versions, options and actions.
use super::fonts::Weight;
use super::{file_uri, Gui, Pick};
use crate::apps::App;
use crate::{play, steam, util};
use eframe::egui::{self, Color32, RichText};

/// The shade laid over the sidebar.
pub(super) fn veil(dark: bool) -> Color32 {
    if dark { Color32::from_black_alpha(70) } else { Color32::from_white_alpha(110) }
}

impl Gui {
    /// The sidebar's veil fading in over the library's last few points, so it is whole where the sidebar begins.
    pub(super) fn veil_fade(&self, ui: &egui::Ui) {
        let Some(left) = self.sidebar_left else { return };
        let r = self.content_rect;
        let fade = 28.0;
        let c = veil(ui.visuals().dark_mode);
        let mut mesh = egui::Mesh::default();
        for (x, col) in [(left - fade, Color32::TRANSPARENT), (left, c)] {
            mesh.colored_vertex(egui::pos2(x, r.top()), col);
            mesh.colored_vertex(egui::pos2(x, r.bottom()), col);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        ui.painter().add(mesh);
    }

    pub(super) fn sidebar(&mut self, ctx: &egui::Context) {
        self.sidebar_left = None;
        let Some(app) = self.selected_app().cloned() else { return };
        let frame = egui::Frame::side_top_panel(&ctx.style()).fill(Color32::TRANSPARENT);
        egui::SidePanel::right("sidebar").frame(frame).show_separator_line(false).resizable(true).default_width(350.0)
            .width_range(300.0..=520.0).show(ctx, |ui| {
            // the library's backdrop carries on under the sidebar, with no line between them; a veil sets the sidebar
            // apart, whole from its edge (the library fades into it, under the sidebar's text: veil_fade)
            self.backdrop(ui);
            let panel = ui.clip_rect();
            ui.painter().rect_filled(panel, 0.0, veil(ui.visuals().dark_mode));
            self.sidebar_left = Some(panel.left());
            // another app: its details fade in, rising a little
            let now = ui.input(|i| i.time);
            if self.sidebar_for.as_deref() != Some(app.id().as_str()) {
                self.sidebar_for = Some(app.id());
                self.sidebar_since = now;
            }
            let t = ((now - self.sidebar_since) / 0.18).clamp(0.0, 1.0) as f32;
            let t = 1.0 - (1.0 - t) * (1.0 - t);
            if t < 1.0 {
                ui.ctx().request_repaint();
            }
            ui.multiply_opacity(t);
            egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false; 2]).show(ui, |ui| super::in_view(ui, |ui| {
                ui.add_space(6.0 * (1.0 - t));
                self.sidebar_body(ui, &app);
            }));
        });
    }

    fn sidebar_body(&mut self, ui: &mut egui::Ui, app: &App) {
        let w = ui.available_width();
        ui.add_space(8.0);
        // artwork: the wide tile, the square one, or the splash screen, on the app's colour
        let art = app.wide_image.as_ref().or(app.splash_image.as_ref()).or(app.square_image.as_ref()).or(app.icon.as_ref());
        let h = (w * 150.0 / 310.0).min(220.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        let color = app.background().or_else(|| app.splash_color.as_deref().and_then(crate::apps::parse_color))
            .map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(super::theme::tile(ui));
        ui.painter().rect_filled(rect, 10.0, color);
        if let Some(p) = art {
            let inner = if Some(p) == app.icon.as_ref() { rect.shrink(h * 0.2) } else { rect.shrink(2.0) };
            egui::Image::new(file_uri(p)).maintain_aspect_ratio(true).paint_at(ui, inner);
        }
        ui.add_space(8.0);
        ui.label(RichText::new(self.title_of(app)).size(22.0).title());
        if let Some(v) = self.version_label(app) {
            ui.label(RichText::new(format!("Version {v}")).color(Color32::GRAY));
        }
        if let Some(p) = &app.publisher {
            ui.label(RichText::new(p).color(Color32::GRAY));
        }
        ui.add_space(8.0);

        if app.broken() {
            super::banner_frame(ui, super::Level::Error, |ui| {
                ui.label(format!("The package folder it was set up from is gone{}. Set it up again from where it is now, or remove it.",
                                 app.source.as_ref().map(|s| format!(" ({})", s.display())).unwrap_or_default()));
            });
            ui.horizontal(|ui| {
                if ui.button("Choose its folder…").clicked() {
                    self.pick(Pick::Folder);
                }
                if ui.button("Remove…").clicked() {
                    self.dialog = Some(super::dialogs::uninstall(self, app));
                }
            });
            return;
        }

        // play / stop
        let running = self.is_running(app);
        let starting = self.starting.contains_key(&app.play_key());
        let (label, fill) = if running { ("■  Stop", Color32::from_rgb(150, 50, 50)) }
                            else if starting { ("Starting…", Color32::from_rgb(40, 90, 150)) }
                            else { ("▶  Play", Color32::from_rgb(40, 130, 70)) };
        let b = egui::Button::new(RichText::new(label).size(17.0).title().color(Color32::WHITE)).fill(fill).min_size(egui::vec2(w, 40.0));
        if ui.add_enabled(!starting, b).clicked() {
            if running { play::stop(&app.play_key()) } else { self.play(app) }
        }
        ui.add_space(8.0);

        // versions
        if app.home.is_none() && app.versions.len() > 1 {
            ui.horizontal(|ui| {
                ui.label("Version");
                let current = app.slot.clone().unwrap_or_default();
                let mut chosen = current.clone();
                egui::ComboBox::from_id_salt("versions").selected_text(&current).width(170.0).show_ui(ui, |ui| {
                    for v in &app.versions {
                        let text = if v.available { v.slot.clone() } else { format!("{} (folder missing)", v.slot) };
                        ui.add_enabled_ui(v.available || v.active, |ui| { ui.selectable_value(&mut chosen, v.slot.clone(), text); });
                    }
                });
                if chosen != current && !running {
                    self.switch_version(app, &chosen);
                }
                if ui.small_button("+").on_hover_text("Add a version (from a package file or folder)").clicked() {
                    self.dialog = Some(super::dialogs::Dialog::AddVersionChoice);
                }
            });
            ui.weak("Each version keeps its own saves, settings and logs.");
            let others: Vec<String> = app.versions.iter().filter(|v| !v.active).map(|v| v.slot.clone()).collect();
            if !others.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Remove:");
                    for s in others {
                        if ui.small_button(&s).on_hover_text(format!("Remove version {s}")).clicked() {
                            self.dialog = Some(super::dialogs::Dialog::RemoveVersion { app: app.clone(), slot: s.clone(), saves: false });
                        }
                    }
                });
            }
            ui.add_space(6.0);
        }

        // facts
        let rec = self.records.get(&app.play_key()).cloned().unwrap_or_default();
        let install = app.source.as_ref().and_then(|s| self.sizes.get(s));
        let saves = self.sizes.get(&app.data_dir);
        egui::Grid::new("facts").num_columns(2).spacing([12.0, 4.0]).min_row_height(18.0).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.label(RichText::new(k).color(Color32::GRAY));
                ui.add(egui::Label::new(v).truncate());
                ui.end_row();
            };
            if let Some(g) = &app.other {
                row(ui, "From", if g.is_windows() { "Set up here (Windows game)".into() } else { g.source.label().to_string() });
                row(ui, "Install size", if app.source.as_ref().map(|s| s.exists()).unwrap_or(false) { install.map(util::human_size).unwrap_or_else(|| "counting…".into()) } else { "?".into() });
                row(ui, "Last played", if rec.last_played > 0 { util::human_when(rec.last_played) } else { "never here".into() });
                row(ui, "Play time", util::human_duration(rec.seconds));
                if let Some(d) = &app.source {
                    row(ui, "Folder", d.display().to_string());
                }
                if let Some(p) = &g.prefix {
                    row(ui, "Prefix", p.display().to_string());
                }
                return;
            }
            row(ui, "Version", app.version.clone().unwrap_or_else(|| "?".into()));
            row(ui, "Install size", install.map(util::human_size).unwrap_or_else(|| "counting…".into()));
            row(ui, "Saves and settings", if app.data_dir.exists() { saves.map(util::human_size).unwrap_or_else(|| "counting…".into()) } else { "none yet".into() });
            row(ui, "Last played", if rec.last_played > 0 { util::human_when(rec.last_played) } else { "never".into() });
            row(ui, "Play time", util::human_duration(rec.seconds));
            row(ui, "Package", app.name.clone());
            row(ui, "Prefix", if app.own_prefix { app.prefix.display().to_string() } else { "shared".into() });
            if let Some(p) = app.source_prefix() {
                if let Some(s) = self.sizes.get(&p) {
                    row(ui, "Its own install prefix", util::human_size(s));
                }
            }
        });
        if let Some(desc) = app.description.as_ref().filter(|d| Some(d.as_str()) != app.display_name.as_deref() && d.len() > 12) {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(desc).color(Color32::GRAY)).wrap());
        }
        ui.add_space(6.0);

        // missing frameworks
        let missing = self.missing_frameworks(app);
        if !missing.is_empty() {
            super::banner_frame(ui, super::Level::Warning, |ui| {
                ui.label(format!("Needs {} from a Windows PC: there's no public download. Copy {} and import {}.",
                                 missing.join(", "),
                                 if missing.iter().any(|m| m == "mrt100.dll") { "mrt100.dll from C:\\Windows\\System32 (and framework packages from C:\\Program Files\\WindowsApps)" }
                                 else { "the x64 folders from C:\\Program Files\\WindowsApps" },
                                 if missing.len() == 1 { "it" } else { "them" }));
                ui.horizontal(|ui| {
                    if ui.button("Import a file…").clicked() {
                        self.pick(Pick::FrameworkFile(app.name.clone()));
                    }
                    if ui.button("Import a folder…").clicked() {
                        self.pick(Pick::FrameworkFolder(app.name.clone()));
                    }
                });
            });
        }

        // folders and logs
        ui.horizontal_wrapped(|ui| {
            if let Some(src) = &app.source {
                if ui.button("📂 Game files").clicked() {
                    util::open_path(src);
                }
            }
            if app.is_uwp() && ui.button("💾 Saves").clicked() {
                let _ = std::fs::create_dir_all(&app.data_dir);
                util::open_path(&app.data_dir);
            }
            match self.latest_log(app) {
                Some((log, crash)) => {
                    if ui.button("📄 Last log").clicked() {
                        util::open_path(&log);
                    }
                    if let Some(c) = crash {
                        if ui.button("⚠ Crash backtrace").clicked() {
                            util::open_path(&c);
                        }
                    }
                    if ui.button("📋 Copy problem report").on_hover_text("Versions, the end of the last log and the backtrace, for a bug report").clicked() {
                        ui.ctx().copy_text(self.problem_report(app, &log));
                        self.banner(super::Level::Info, "The problem report is on the clipboard.");
                    }
                }
                None => {
                    ui.add_enabled(false, egui::Button::new("📄 No log yet"));
                }
            }
        });
        ui.add_space(6.0);

        // options, per version
        // open or closed for every app alike, remembered in the settings
        let windows = app.other_source() == Some(crate::others::Source::Windows);
        if app.is_uwp() || windows {
            let r = egui::CollapsingHeader::new(if app.slot.is_some() { format!("Options for version {}", app.slot.as_deref().unwrap_or("")) } else { "Options".into() })
                .open(Some(self.settings.options_open)).show(ui, |ui| if windows { self.win_options_ui(ui, app, true) } else { self.options_ui(ui, app) });
            if r.header_response.clicked() {
                self.settings.options_open = !self.settings.options_open;
                self.settings.save();
            }
        }

        // add-ons, per version like the options
        if app.is_uwp() {
            let title = if app.slot.is_some() { format!("Add-ons (DLC) for version {}", app.slot.as_deref().unwrap_or("")) } else { "Add-ons (DLC)".into() };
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
        let r = egui::CollapsingHeader::new("Launchers").open(Some(self.settings.launchers_open)).show(ui, |ui| {
            let mut launcher = app.launcher.is_some();
            let own = app.home.is_none();
            let text = if app.is_uwp() { "In the applications menu and on the desktop" } else { "In the applications menu" };
            if ui.add_enabled(own, super::Check(egui::Checkbox::new(&mut launcher, text)))
                .on_disabled_hover_text("Only the first version of a game has a launcher: add the others to Steam, or start them here").changed() {
                self.set_launcher(app, launcher);
            }
            if steam::available() && app.other_source() != Some(crate::others::Source::Steam) {
                let in_steam = self.steam_state(app);
                ui.horizontal(|ui| {
                    if ui.button(if in_steam { "Remove from Steam" } else { "Add to Steam" }).clicked() {
                        self.toggle_steam(app);
                    }
                    if in_steam {
                        ui.weak("in your Steam library");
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
            let r = egui::CollapsingHeader::new("Permissions").open(Some(self.settings.permissions_open)).show(ui, |ui| {
                if perms.is_empty() {
                    ui.weak("Its manifest asks for nothing special.");
                }
                for p in &perms {
                    let r = ui.horizontal_wrapped(|ui| {
                        ui.label("•");
                        ui.label(&p.what);
                        if p.restricted {
                            ui.weak("(restricted)");
                        }
                    }).response;
                    let tip = if p.restricted { format!("{}: a restricted capability, which Windows only grants apps the Store allows", p.name) } else { p.name.clone() };
                    r.on_hover_text(tip);
                }
                ui.add_space(2.0);
                ui.weak("What its manifest says it may do. Under Wine it can reach whatever your account can.");
            });
            if r.header_response.clicked() {
                self.settings.permissions_open = !self.settings.permissions_open;
                self.settings.save();
            }
        }

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Rename…").clicked() {
                self.dialog = Some(super::dialogs::Dialog::Rename { name: app.name.clone(), text: self.title_of(app) });
            }
            if let Some(cmd) = app.other.as_ref().and_then(|g| g.open_launcher.clone().map(|c| (g.source.label(), c))) {
                if ui.button(format!("Open in {}", cmd.0)).clicked() {
                    if let Err(e) = crate::others::spawn_detached(&cmd.1) {
                        self.banner(super::Level::Warning, e);
                    }
                }
            }
            if app.is_uwp() && ui.button("Add a version…").on_hover_text("Keep another version of this game ready beside this one").clicked() {
                self.dialog = Some(super::dialogs::Dialog::AddVersionChoice);
            }
            if app.is_uwp() && ui.add_enabled(!self.is_running(app), egui::Button::new("Export as standalone…"))
                .on_hover_text("Copy this game, its saves and settings, and Wine into a folder of their own that runs without Pogue: for moving it to another computer")
                .on_disabled_hover_text("Close the game first")
                .clicked() {
                let block_net = self.options_for(app).2.block_net;
                self.dialog = Some(super::dialogs::Dialog::Export { app: app.clone(), saves: true, block_net });
            }
            if app.is_uwp() && ui.add_enabled(app.source.is_some(), egui::Button::new("Export to .appx…"))
                .on_hover_text("Pack the game into one package file again, with the frameworks it uses, to keep or install elsewhere")
                .clicked() {
                self.dialog = Some(super::dialogs::export_appx(app));
            }
            let remove = if app.other_source() == Some(crate::others::Source::Windows) { "Remove…" } else { "Uninstall…" };
            if ui.button(remove).clicked() {
                self.dialog = Some(super::dialogs::uninstall(self, app));
            }
            if ui.button("☰ All actions").on_hover_text("Everything for this game in one menu (Space, or X on a controller)").clicked() {
                self.open_game_menu();
            }
        });
        ui.add_space(12.0);
    }

    fn options_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let custom = crate::runtime::custom_dir(&self.settings).is_some();
        let default = self.settings.default_runner;
        let (_, opts, _) = self.options_for(app);
        super::game_menu::option_checks(ui, opts);
        let mut download = None;
        if !custom {
            ui.horizontal(|ui| {
                ui.label("Runner:");
                let name = |k: Option<crate::runtime::RunnerKind>| match k {
                    None => format!("Default ({})", default.label()),
                    Some(k) if k.installed() => k.label().to_string(),
                    Some(k) => format!("{} (not downloaded)", k.label()),
                };
                egui::ComboBox::from_id_salt(("runner", &app.settings_file)).selected_text(name(opts.runner)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut opts.runner, None, name(None));
                    for k in crate::runtime::RunnerKind::ALL {
                        if ui.selectable_value(&mut opts.runner, Some(k), name(Some(k))).on_hover_text(k.about()).clicked() && !k.installed() {
                            download = Some(k);
                        }
                    }
                });
            });
        }
        if app.is_uwp() {
            // the program to start, when the manifest's isn't the one to play (a launcher, a tool beside the game)
            let manifest = app.executable.clone().unwrap_or_else(|| "the manifest's".into());
            let exes = self.exe_lists.entry(app.app_dir.clone()).or_insert_with(|| crate::util::find_exes(&app.app_dir, 4)).clone();
            let (_, opts, _) = self.options_for(app);
            if exes.len() > 1 || opts.exe.is_some() {
                ui.horizontal(|ui| {
                    ui.label("Program to start:");
                    let shown = opts.exe.clone().unwrap_or_else(|| format!("Default ({manifest})"));
                    egui::ComboBox::from_id_salt(("exe", &app.settings_file)).selected_text(shown).width(260.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut opts.exe, None, format!("Default ({manifest})"));
                        for e in &exes {
                            if Some(e) != app.executable.as_ref() {
                                ui.selectable_value(&mut opts.exe, Some(e.clone()), e);
                            }
                        }
                    }).response.on_hover_text("Start another program in the game's package instead of the one its manifest names: a launcher, a tool or a second game beside it");
                });
            }
        }
        let (_, opts, _) = self.options_for(app);
        ui.label("Other environment variables (NAME=value, one per line):");
        let r = ui.add(egui::TextEdit::multiline(&mut opts.extra).desired_rows(2).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        super::text_nav(ui, &r, &opts.extra);
        ui.weak("Saved as you change them; used from the next start, by launchers too.");
        self.commit_options();
        if let Some(k) = download {
            self.download_runner(k);
        }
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
        let (_, opts, _) = self.options_for(app);
        let on = cat.map(|c| c.free_on(&opts.dlc_off).len()).unwrap_or(0);
        let free = cat.map(|c| c.addons.iter().filter(|a| a.free && a.reportable()).count()).unwrap_or(0);
        let mut refresh = false;
        ui.horizontal(|ui| {
            if cat.is_some() {
                ui.label(format!("{on} of {free} free add-ons on"));
            }
            if fetching {
                ui.spinner();
            } else if ui.small_button("⟳").on_hover_text("Fetch this game's add-ons from the Microsoft Store again").clicked() {
                refresh = true;
            }
        });
        if let Some(e) = failed {
            ui.weak(format!("Couldn't fetch the add-ons from the Microsoft Store: {e}"));
        } else if cat.is_none() {
            ui.weak("Fetching the add-ons from the Microsoft Store…");
        }
        if let Some(cat) = cat {
            if cat.addons.is_empty() {
                ui.weak("The Microsoft Store lists no add-ons for this game.");
            }
            // long names wrap at the sidebar's width rather than widening it
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for a in cat.addons.iter().filter(|a| a.free && a.reportable()) {
                let mut checked = !opts.dlc_off.iter().any(|o| o.eq_ignore_ascii_case(&a.store_id));
                if ui.add(super::Check(egui::Checkbox::new(&mut checked, &a.title)))
                    .on_hover_text(format!("{} ({})", a.store_id, a.token)).changed() {
                    opts.dlc_off.retain(|o| !o.eq_ignore_ascii_case(&a.store_id));
                    if !checked {
                        opts.dlc_off.push(a.store_id.clone());
                    }
                }
            }
            // paid ones and bundles: listed, but Wine has no Store to check a purchase
            let paid: Vec<&crate::dlc::Addon> = cat.addons.iter().filter(|a| !(a.free && a.reportable())).collect();
            if !paid.is_empty() {
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Paid (can't be turned on)").strong())
                    .on_hover_text("Wine has no Microsoft Store to check a purchase, so paid add-ons stay off");
                for a in paid {
                    let name = if a.contains.is_empty() { a.title.clone() } else { format!("{} (a bundle of {})", a.title, a.contains.len()) };
                    ui.label(format!("🔒 {name}")).on_hover_text(&a.store_id);
                }
            }
        }
        // wine-pogue's own list for the game (add-ons the catalogue may not show): always on
        let others: Vec<&String> = defaults.iter().filter(|e| cat.and_then(|c| c.find(crate::dlc::store_id_of(e))).is_none()).collect();
        if !others.is_empty() {
            ui.weak(format!("Also on, from wine-pogue's settings for this game: {}",
                            others.iter().map(|e| e.split(':').nth(1).unwrap_or(e)).collect::<Vec<_>>().join(", ")));
        }
        ui.label("Other free add-ons (StoreId:OfferToken:Durable, one per line):");
        let r = ui.add(egui::TextEdit::multiline(&mut opts.dlc).desired_rows(1).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        super::text_nav(ui, &r, &opts.dlc);
        ui.weak("Turned on and off from the game's next start.");
        if refresh {
            self.dlc.refresh(&rt, &app.name, crate::dlc::Target::for_app(&rt, app), ui.ctx());
        }
    }

    pub(super) fn problem_report(&self, app: &App, log: &std::path::Path) -> String {
        let tail = |p: &std::path::Path, n: usize| {
            let t = std::fs::read_to_string(p).unwrap_or_default();
            let l: Vec<&str> = t.lines().collect();
            l[l.len().saturating_sub(n)..].join("\n")
        };
        let os = std::fs::read_to_string("/etc/os-release").ok()
            .and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|s| s.trim_matches('"').to_string()))).unwrap_or_default();
        let gpu = std::process::Command::new("vulkaninfo").arg("--summary").output().ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.contains("deviceName") || l.contains("driverInfo")).map(|l| l.trim().to_string()).collect::<Vec<_>>().join("; "))
            .unwrap_or_default();
        let mut r = format!("App: {} ({}) {}{}\nPogue {}, wine-pogue {}\nSystem: {os}\nGPU: {gpu}\n\nEnd of {}:\n```\n{}\n```\n",
                            app.title(), app.name, app.version.as_deref().unwrap_or("?"),
                            app.slot.as_ref().map(|s| format!(" (slot {s})")).unwrap_or_default(),
                            crate::selfinstall::VERSION, self.rt.version().unwrap_or_else(|| "?".into()),
                            log.file_name().unwrap_or_default().to_string_lossy(), tail(log, 200));
        let crash = log.with_extension("crash.txt");
        if crash.exists() {
            r += &format!("\nCrash backtrace:\n```\n{}\n```\n", tail(&crash, 120));
        }
        r
    }
}
