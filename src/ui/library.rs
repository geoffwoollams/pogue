//! The library: every app as a card (grid) or a row (list).
use super::{file_uri, Gui};
use crate::apps::App;
use crate::settings::ViewMode;
use crate::util;
use eframe::egui::{self, Color32, Rect, Sense, Vec2};

const CARD: Vec2 = Vec2::new(156.0, 196.0);
const TILE: f32 = 124.0;

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

impl Gui {
    pub(super) fn library(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            if !self.rt.installed() {
                ui.centered_and_justified(|ui| {
                    ui.label(egui::RichText::new(if self.runtime_job.is_some() { "Setting up wine-uwp: the library appears when it's ready." }
                                                 else { "wine-uwp isn't installed yet." }).size(16.0));
                });
                return;
            }
            if let Some(e) = &self.apps_error {
                ui.colored_label(super::theme::red(ui), format!("Couldn't read the library: {e}"));
            }
            let apps: Vec<App> = self.visible_apps().into_iter().cloned().collect();
            if apps.is_empty() {
                if self.apps_loading {
                    ui.centered_and_justified(|ui| ui.spinner());
                } else {
                    self.empty_state(ui);
                }
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                ui.add_space(6.0);
                match self.settings.view {
                    ViewMode::Grid => {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                            for a in &apps {
                                self.card(ui, a);
                            }
                        });
                    }
                    ViewMode::List => {
                        for a in &apps {
                            self.row(ui, a);
                        }
                    }
                }
            });
        });
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(80.0);
            ui.label(egui::RichText::new("No games yet").size(22.0).strong());
            ui.label("Install a UWP app or game, or add the ones already on this PC.");
            ui.add_space(16.0);
            if ui.add(egui::Button::new("Install from a package file (.appx, .msix)…").min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::Package);
            }
            if ui.add(egui::Button::new("Add an unpacked package folder…").min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::Folder);
            }
            if ui.add(egui::Button::new("Install from an ISO image…").min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::Iso);
            }
            if ui.add(egui::Button::new("Look for games already on this PC").min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.scan_existing();
            }
            ui.add_space(10.0);
            ui.weak("You can also drop a package file, folder or ISO on this window.");
        });
    }

    fn tile_color(ui: &egui::Ui, a: &App) -> Color32 {
        match a.background() {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => super::theme::tile(ui),
        }
    }

    fn paint_icon(ui: &egui::Ui, a: &App, rect: Rect, rounding: f32) {
        ui.painter().rect_filled(rect, rounding, Self::tile_color(ui, a));
        match &a.icon {
            Some(icon) => {
                egui::Image::new(file_uri(icon)).maintain_aspect_ratio(true).paint_at(ui, rect.shrink(rect.width() * 0.14));
            }
            None => {
                let letter = a.title().chars().next().unwrap_or('?').to_uppercase().to_string();
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(rect.height() * 0.45), ui.visuals().strong_text_color());
            }
        }
    }

    fn status_line(&self, ui: &egui::Ui, a: &App) -> (String, Color32) {
        if a.broken() {
            return ("Package folder missing".into(), super::theme::red(ui));
        }
        if self.is_running(a) {
            return ("Running".into(), super::theme::ok(ui));
        }
        if self.starting.contains_key(&a.play_key()) {
            return ("Starting…".into(), super::theme::accent(ui));
        }
        let rec = self.records.get(&a.play_key()).cloned().unwrap_or_default();
        let ver = String::new();
        if rec.last_played > 0 {
            (format!("{ver}Played {}", util::human_when(rec.last_played)), Color32::GRAY)
        } else {
            (format!("{ver}Not played yet"), Color32::GRAY)
        }
    }

    fn card(&mut self, ui: &mut egui::Ui, a: &App) {
        let (rect, resp) = ui.allocate_exact_size(CARD, Sense::click());
        let selected = self.selected.as_deref() == Some(a.id().as_str());
        let v = ui.visuals();
        let bg = if selected { v.selection.bg_fill.gamma_multiply(0.6) } else if resp.hovered() { v.widgets.hovered.bg_fill } else { v.faint_bg_color };
        ui.painter().rect_filled(rect, 10.0, bg);
        let tile = Rect::from_min_size(rect.min + egui::vec2((CARD.x - TILE) / 2.0, 10.0), Vec2::splat(TILE));
        Self::paint_icon(ui, a, tile, 8.0);
        if self.is_running(a) {
            ui.painter().circle_filled(tile.right_top() + egui::vec2(-10.0, 10.0), 6.0, Color32::from_rgb(90, 210, 110));
        }
        let title = truncate(&self.title_of(a), 21);
        ui.painter().text(egui::pos2(rect.center().x, tile.bottom() + 10.0), egui::Align2::CENTER_TOP, title,
                          egui::FontId::proportional(14.0), ui.visuals().strong_text_color());
        let (status, color) = self.status_line(ui, a);
        let status = match self.version_label(a) {
            Some(v) => format!("{v} · {status}"),
            None => status,
        };
        ui.painter().text(egui::pos2(rect.center().x, tile.bottom() + 32.0), egui::Align2::CENTER_TOP, truncate(&status, 26),
                          egui::FontId::proportional(11.5), color);
        self.item_interaction(&resp, a);
    }

    fn row(&mut self, ui: &mut egui::Ui, a: &App) {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 52.0), Sense::click());
        let selected = self.selected.as_deref() == Some(a.id().as_str());
        let v = ui.visuals();
        if selected || resp.hovered() {
            let bg = if selected { v.selection.bg_fill.gamma_multiply(0.6) } else { v.widgets.hovered.bg_fill };
            ui.painter().rect_filled(rect, 6.0, bg);
        }
        let icon = Rect::from_min_size(rect.min + egui::vec2(8.0, 6.0), Vec2::splat(40.0));
        Self::paint_icon(ui, a, icon, 5.0);
        let x = icon.right() + 12.0;
        ui.painter().text(egui::pos2(x, rect.top() + 8.0), egui::Align2::LEFT_TOP, self.title_of(a), egui::FontId::proportional(15.0), ui.visuals().strong_text_color());
        let sub = match self.version_label(a) {
            Some(v) => format!("Version {v} · {}", a.publisher.as_deref().unwrap_or(&a.name)),
            None => format!("{} · {}", a.publisher.as_deref().unwrap_or(&a.name), a.version.as_deref().unwrap_or("?")),
        };
        ui.painter().text(egui::pos2(x, rect.top() + 29.0), egui::Align2::LEFT_TOP, sub, egui::FontId::proportional(12.0), Color32::GRAY);
        let (status, color) = self.status_line(ui, a);
        let rec = self.records.get(&a.play_key()).cloned().unwrap_or_default();
        ui.painter().text(egui::pos2(rect.right() - 12.0, rect.top() + 9.0), egui::Align2::RIGHT_TOP, status, egui::FontId::proportional(12.5), color);
        ui.painter().text(egui::pos2(rect.right() - 12.0, rect.top() + 29.0), egui::Align2::RIGHT_TOP, util::human_duration(rec.seconds),
                          egui::FontId::proportional(12.0), Color32::GRAY);
        self.item_interaction(&resp, a);
    }

    fn item_interaction(&mut self, resp: &egui::Response, a: &App) {
        if resp.clicked() {
            self.selected = Some(a.id());
            self.settings.last_selected = Some(a.id());
            self.settings.save();
        }
        if resp.double_clicked() && !a.broken() {
            self.play(a);
        }
        let a2 = a.clone();
        resp.context_menu(|ui| {
            if !a2.broken() {
                if self.is_running(&a2) {
                    if ui.button("Stop").clicked() {
                        crate::play::stop(&a2.play_key());
                        ui.close_menu();
                    }
                } else if ui.button("Play").clicked() {
                    self.play(&a2);
                    ui.close_menu();
                }
            }
            if let Some(src) = &a2.source {
                if ui.button("Open the game's folder").clicked() {
                    util::open_path(src);
                    ui.close_menu();
                }
            }
            if ui.button("Open the saves folder").clicked() {
                let _ = std::fs::create_dir_all(&a2.data_dir);
                util::open_path(&a2.data_dir);
                ui.close_menu();
            }
            if let Some((log, _)) = self.latest_log(&a2) {
                if ui.button("View the last log").clicked() {
                    util::open_path(&log);
                    ui.close_menu();
                }
            }
            ui.separator();
            let hidden = self.settings.hidden.contains(&a2.id());
            if ui.button(if hidden { "Show in the library" } else { "Hide from the library" }).clicked() {
                if hidden { self.settings.hidden.retain(|n| n != &a2.id()) } else { self.settings.hidden.push(a2.id()) }
                self.settings.save();
                ui.close_menu();
            }
            if ui.button("Uninstall…").clicked() {
                self.dialog = Some(super::dialogs::uninstall(self, &a2));
                ui.close_menu();
            }
        });
    }
}
