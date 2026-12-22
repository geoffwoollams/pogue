//! What Pogue can play, as parts to tick: shown on the first start (after the welcome screen), once to whoever had Pogue
//! before there was a choice, and again from Settings. Everything is ticked at first. What is unticked isn't downloaded
//! ahead of time; a game that needs it still gets it when it is added or started.
use super::dialogs::Outcome;
use super::fonts::Weight;
use super::{check, theme, Dim, Gui};
use crate::runtime::{self, RunnerKind};
use crate::settings::Parts;
use crate::util;
use eframe::egui::{self, RichText};

pub struct PartsForm {
    parts: Parts,
    /// It has to be answered (the first time): Escape doesn't close it.
    pub first: bool,
    /// Why Android games can't run here, if they can't.
    no_android: Option<String>,
}

impl PartsForm {
    pub fn new(chosen: Option<Parts>) -> PartsForm {
        let no_android = crate::android::unsupported();
        let mut parts = chosen.unwrap_or_default();
        parts.android &= no_android.is_none();
        PartsForm { parts, first: chosen.is_none(), no_android }
    }
}

impl Gui {
    pub(super) fn parts_dialog(&mut self, ui: &mut egui::Ui, f: &mut PartsForm) -> Outcome {
        ui.heading(t!("What would you like to play?"));
        ui.dim(t!("Pogue downloads what you tick in the background. What you leave out is fetched only if a game needs it."));
        ui.add_space(4.0);
        let own = runtime::custom_dir(&self.settings).is_some();
        let gecko = RunnerKind::Gecko.installed() || own;
        ui.add_enabled_ui(false, |ui| {
            part(ui, &mut true, t!("wine-pogue-gecko (required)"), t!("Runs Windows games and apps, with the web pages some of them show."), size(gecko, 251_000_000));
        });
        let done = |p: bool| p && self.state.first_setup_done;
        let had = self.settings.parts;
        part(ui, &mut f.parts.retro, t!("Retro Gaming"), t!("DOSBox-X for DOS games, and what games for Windows 1 to 3.x, 95, 98, ME, NT and 2000 need."),
             size(done(had.is_none_or(|p| p.retro)), 40_000_000));
        part(ui, &mut f.parts.modern, t!("Modern Gaming"), t!("The frameworks and runtimes newer Windows games and Microsoft Store apps need: Visual C++, .NET, DirectX and more."),
             size(done(had.is_none_or(|p| p.modern)), 640_000_000));
        part(ui, &mut f.parts.xbox360, t!("xenia-pogue (Xbox 360 support)"), t!("Xbox 360 games, from disc images and game folders."), size(crate::xbox360::installed(), crate::xbox360::download_size()));
        ui.add_enabled_ui(f.no_android.is_none(), |ui| {
            let about = f.no_android.as_deref().unwrap_or(t!("Android games, on a small Android of their own."));
            part(ui, &mut f.parts.android, t!("waydroid-pogue (Android support)"), about, size(crate::android::installed(), crate::android::download_size(false)));
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(if f.first { t!("Continue") } else { t!("Done") }).bold()).clicked() {
                self.parts_chosen(f.parts);
                return Outcome::Close;
            }
            if !f.first && ui.button(t!("Cancel")).clicked() {
                return Outcome::Close;
            }
            if f.first {
                ui.dim(t!("You can change these later in Settings."));
            }
            Outcome::Keep
        }).inner
    }

    /// Get what was ticked and isn't here. Unticking keeps what is here: games may be using it.
    fn parts_chosen(&mut self, parts: Parts) {
        let before = self.settings.parts.replace(parts);
        if runtime::custom_dir(&self.settings).is_none() {
            // (the 64-bit-only one was chosen, not given: it stays the default)
            if self.settings.default_runner == RunnerKind::Normal {
                self.settings.default_runner = RunnerKind::Gecko;
            }
            // (with no runner at all, the default is being downloaded already)
            if !RunnerKind::Gecko.installed() && !runtime::installed_kinds().is_empty() {
                self.download_runner(RunnerKind::Gecko);
            }
        }
        self.settings.save();
        // something ticked now that wasn't before: the first setup hasn't been through for it
        if before.is_some_and(|b| (parts.retro && !b.retro) || (parts.modern && !b.modern)) {
            self.state.first_setup_done = false;
            self.state.save();
        }
        self.first_setup();
        if parts.xbox360 && !crate::xbox360::installed() {
            self.xbox360_set_up();
        }
        if parts.android && !crate::android::installed() && crate::android::unsupported().is_none() {
            self.android_get_ready();
        }
    }
}

fn size(here: bool, bytes: u64) -> String {
    if here || bytes == 0 { t!("Already here").to_string() } else { t!("about {size}", size = util::human_size(bytes)) }
}

/// One part: its tickbox and size, and what it is for under it.
fn part(ui: &mut egui::Ui, on: &mut bool, name: &str, about: &str, size: String) {
    ui.horizontal(|ui| {
        check(ui, on, RichText::new(name).title().size(16.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.dim(size));
    });
    let left = (ui.spacing().icon_width + ui.spacing().icon_spacing) as i8;
    egui::Frame::NONE.inner_margin(egui::Margin { left, bottom: 6, ..Default::default() })
        .show(ui, |ui| ui.add(egui::Label::new(RichText::new(about).color(theme::dim(ui))).wrap()));
}
