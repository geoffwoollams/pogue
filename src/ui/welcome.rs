//! Pogue's first start, once it has installed itself: what to show and how to run, chosen before the library opens.
//! The launchers whose games are found here are ticked (counted in the background as the screen shows), as are
//! updates, and, on a Steam Deck or in gamescope, controller and TV mode;
//! opening Windows programs with wine-pogue, sending problem reports without asking and sending analytics are left for
//! the player to tick.
use super::dialogs::Outcome;
use super::fonts::Weight;
use super::{check, theme, Dim, Gui};
use crate::others::Source;
use crate::selfinstall;
use eframe::egui::{self, RichText};
use std::sync::{Arc, Mutex};

pub struct WelcomeForm {
    /// Each launcher with games here, and how many: None while they're being counted.
    found: Arc<Mutex<Option<Vec<(Source, usize)>>>>,
    /// The launchers ticked, once the count is in (all those found, at first).
    sources: Option<Vec<(Source, usize, bool)>>,
    wine: bool,
    tv: bool,
    updates: bool,
    prereleases: bool,
    reports: bool,
    analytics: bool,
    /// Pogue's icon, for the title.
    icon: Option<egui::TextureHandle>,
}

impl WelcomeForm {
    pub fn new(settings: &crate::settings::Settings, wake: impl Fn() + Send + 'static) -> WelcomeForm {
        let found = Arc::new(Mutex::new(None));
        let to = found.clone();
        std::thread::spawn(move || {
            let counts = crate::others::launcher_counts();
            *to.lock().unwrap() = Some(counts);
            wake();
        });
        WelcomeForm {
            found,
            sources: None,
            wine: false,
            tv: crate::util::couch(),
            updates: settings.auto_update_self && settings.auto_update_runtime,
            prereleases: settings.prereleases,
            reports: settings.auto_submit_reports,
            analytics: settings.analytics,
            icon: None,
        }
    }
}

impl Gui {
    pub(super) fn welcome_dialog(&mut self, ui: &mut egui::Ui, f: &mut WelcomeForm) -> Outcome {
        if f.sources.is_none() {
            if let Some(found) = f.found.lock().unwrap().take() {
                f.sources = Some(found.into_iter().map(|(s, n)| (s, n, true)).collect());
            }
        }
        let icon = f.icon.get_or_insert_with(|| {
            let d = super::icon_data();
            let img = egui::ColorImage::from_rgba_unmultiplied([d.width as usize, d.height as usize], &d.rgba);
            ui.ctx().load_texture("welcome-icon", img, Default::default())
        }).clone();
        let mut start = false;
        // a short screen (a Steam Deck's 800 lines) scrolls rather than cutting the Start button off
        let max_h = (ui.ctx().screen_rect().height() - 130.0).max(260.0);
        egui::ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h.min(600.0)).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            // the title, on the accent colour
            let (fill, _, text) = theme::banner(ui, super::Level::Info);
            egui::Frame::default().fill(fill).corner_radius(12.0).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new(&icon).fit_to_exact_size(egui::vec2(46.0, 46.0)));
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(t!("Welcome to Pogue")).title().size(24.0).color(text));
                        ui.label(RichText::new(t!("A few choices before your library opens.")).color(text.gamma_multiply(0.85)));
                    });
                });
            });
            self.welcome_download(ui);

            ui.add_space(6.0);
            section(ui, t!("Your library"), colour(ui, (120, 175, 240), (30, 95, 180)), |ui| {
                match &mut f.sources {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.dim(t!("Looking for Steam, Lutris, Heroic and Bottles games…"));
                        });
                    }
                    Some(s) if s.is_empty() => {
                        ui.dim(t!("No Steam, Lutris, Heroic or Bottles games found."));
                    }
                    Some(s) => {
                        ui.label(t!("Show games from"));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            for (src, n, on) in s.iter_mut() {
                                check(ui, on, format!("{} ({n})", crate::i18n::tr(src.label())));
                            }
                        });
                    }
                }
                ui.add_space(4.0);
                check(ui, &mut f.wine, t!("Open .exe and .msi files with wine-pogue"));
            });
            section(ui, t!("Playing"), colour(ui, (110, 205, 130), (30, 130, 60)), |ui| {
                check(ui, &mut f.tv, t!("Controller and TV mode"));
                option_hint(ui, t!("Pogue and its games start fullscreen, for a Steam Deck or a TV. F11 switches back."));
            });
            section(ui, t!("Updates and reports"), colour(ui, (235, 180, 80), (160, 100, 0)), |ui| {
                check(ui, &mut f.updates, t!("Keep Pogue and wine-pogue up to date"));
                ui.add_enabled_ui(f.updates, |ui| {
                    ui.indent("pre", |ui| check(ui, &mut f.prereleases, t!("Include pre-releases")));
                });
                ui.add_space(4.0);
                check(ui, &mut f.reports, t!("Send problem reports automatically"));
                check(ui, &mut f.analytics, t!("Send analytics")).on_hover_text(super::dialogs::analytics_about());
                ui.horizontal(|ui| {
                    option_hint(ui, t!("What your computer is and how your games run, to help decide what to fix next."));
                    if ui.small_button(t!("Show what's sent")).clicked() {
                        super::dialogs::show_analytics();
                    }
                });
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.dim(t!("You can change these later in Settings."));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (_, edge, _) = theme::banner(ui, super::Level::Info);
                let fill = if ui.visuals().dark_mode { edge } else { theme::accent(ui) };
                let b = egui::Button::new(RichText::new(t!("Start")).bold().size(17.0).color(egui::Color32::WHITE))
                    .fill(fill).corner_radius(8.0).min_size(egui::vec2(150.0, 40.0));
                start = ui.add(b).clicked();
            });
        });
        if !start {
            return Outcome::Keep;
        }
        self.welcome_done(f);
        Outcome::Close
    }

    /// wine-pogue downloading meanwhile (a new user's first start), then the frameworks: shown here, not over this screen.
    fn welcome_download(&self, ui: &mut egui::Ui) {
        let ids = self.overlay_jobs();
        let shown = |j: &&crate::jobs::Job| ids.contains(&j.id)
            || (j.title == crate::setup::JOB_TITLE && matches!(j.state, crate::jobs::JobState::Queued | crate::jobs::JobState::Running));
        for j in self.jobs.list.iter().filter(shown) {
            ui.add_space(6.0);
            egui::Frame::default().fill(if ui.visuals().dark_mode { card(ui) } else { egui::Color32::from_gray(236) }).corner_radius(10.0).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(crate::i18n::tr(&j.title)).bold());
                    ui.dim(t!("· in the background"));
                });
                let bar = match j.progress {
                    Some(p) => egui::ProgressBar::new(p).show_percentage(),
                    None => egui::ProgressBar::new(0.0).animate(true),
                };
                ui.add(bar);
                if !j.step.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&j.step).color(theme::dim(ui))).truncate());
                }
            });
        }
    }

    /// Apply the first start's choices. Closing it any other way (Escape) keeps Pogue's defaults.
    fn welcome_done(&mut self, f: &WelcomeForm) {
        let s = &mut self.settings;
        if let Some(sources) = &f.sources {
            s.sources_on = sources.iter().filter(|x| x.2).map(|x| x.0.key().to_string()).collect();
        }
        s.auto_update_self = f.updates;
        s.auto_update_runtime = f.updates;
        s.prereleases = f.updates && f.prereleases;
        s.auto_submit_reports = f.reports;
        s.analytics = f.analytics;
        if f.wine {
            s.wine_default = true;
            selfinstall::set_wine_default(true);
        }
        if f.tv {
            s.fullscreen = true;
            s.fullscreen_games = true;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        } else if s.fullscreen {
            // a Steam Deck's first start opened fullscreen: without TV mode the window is maximised instead
            s.fullscreen = false;
            s.maximized = true;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        self.settings.save();
        crate::analytics::send_if_on();
        if !self.settings.sources_on.is_empty() {
            self.scan_others();
        }
    }
}

/// A section's card: a coloured stripe down its left edge and its title in that colour.
fn section(ui: &mut egui::Ui, title: &str, colour: egui::Color32, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(2.0);
    let r = egui::Frame::default().fill(card(ui)).stroke(card_edge(ui)).corner_radius(10.0)
        .inner_margin(egui::Margin { left: 20, right: 16, top: 12, bottom: 14 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(title).title().size(16.0).color(colour));
            ui.add_space(2.0);
            add(ui);
        }).response.rect;
    let stripe = egui::Rect::from_min_max(r.left_top() + egui::vec2(0.0, 0.0), egui::pos2(r.left() + 5.0, r.bottom()));
    ui.painter().rect_filled(stripe, egui::CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, colour);
}

/// The line under an option saying what it does, lined up with its text.
fn option_hint(ui: &mut egui::Ui, text: &str) {
    let left = (ui.spacing().icon_width + ui.spacing().icon_spacing) as i8;
    ui.add_space(-4.0);
    egui::Frame::NONE.inner_margin(egui::Margin { left, ..Default::default() }).show(ui, |ui| ui.dim(text));
}

fn card(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode { egui::Color32::from_gray(40) } else { egui::Color32::WHITE }
}

fn card_edge(ui: &egui::Ui) -> egui::Stroke {
    if ui.visuals().dark_mode { egui::Stroke::NONE } else { egui::Stroke::new(1.0, egui::Color32::from_gray(222)) }
}

fn colour(ui: &egui::Ui, dark: (u8, u8, u8), light: (u8, u8, u8)) -> egui::Color32 {
    let (r, g, b) = if ui.visuals().dark_mode { dark } else { light };
    egui::Color32::from_rgb(r, g, b)
}
