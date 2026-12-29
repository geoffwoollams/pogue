//! A job's output (from its notice), and the Updating popup.
use super::{theme, Dim};
use super::fonts::Weight;
use super::Gui;
use crate::jobs::JobState;
use eframe::egui::{self, RichText};

impl Gui {
    /// A job's output, from its notice's Output button: the lines it wrote, with a way to copy them.
    pub(super) fn output_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.output_job else { return };
        let Some(j) = self.jobs.list.iter().find(|j| j.id == id) else {
            self.output_job = None;
            return;
        };
        let area = ctx.screen_rect().shrink(32.0);
        let mut open = true;
        egui::Window::new(crate::i18n::tr(&j.title).to_string()).id(egui::Id::new("job output")).open(&mut open)
            .collapsible(false).constrain_to(area).pivot(egui::Align2::CENTER_CENTER).default_pos(area.center())
            .default_size(egui::vec2(760.0_f32.min(area.width() - 36.0), 420.0_f32.min(area.height() - 110.0)))
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (state, color) = match &j.state {
                        JobState::Queued => (t!("Waiting").to_string(), theme::dim(ui)),
                        JobState::Running => (j.step.clone(), theme::accent(ui)),
                        JobState::Done(_) => (t!("Finished").to_string(), theme::ok(ui)),
                        JobState::Failed(e) => (t!("Failed: {e}", e), theme::red(ui)),
                    };
                    if ui.button(t!("Copy output")).clicked() {
                        ui.ctx().copy_text(j.lines.join("\n"));
                    }
                    ui.add(egui::Label::new(RichText::new(state).color(color)).truncate());
                });
                ui.separator();
                egui::ScrollArea::both().auto_shrink([false; 2]).stick_to_bottom(true).show(ui, |ui| {
                    for l in &j.lines {
                        let color = if l.starts_with("warning:") { theme::warn(ui) }
                                    else if l.starts_with("error:") { theme::red(ui) }
                                    else if l.starts_with("==> ") { theme::accent(ui) }
                                    else { theme::log_text(ui) };
                        ui.label(RichText::new(l).monospace().size(theme::SMALL).color(color));
                    }
                });
            });
        if !open {
            self.output_job = None;
        }
    }
}

impl Gui {
    /// While Pogue or wine-pogue updates, a modal covers the window: nothing can be started or changed.
    pub(super) fn update_overlay(&mut self, ctx: &egui::Context) {
        let ids = self.overlay_jobs();
        // (room for a row of six kinds of games)
        let first = !self.rt.installed();
        theme::modal(ctx, "updating", if first { 700.0 } else { 520.0 }, |ui| {
            ui.horizontal(|ui| {
                super::shade::turning(ui, None);
                // the first start: wine-pogue isn't there yet
                ui.heading(if self.restart_pending { t!("Restarting Pogue") } else if !self.rt.installed() { t!("Setting up") } else { t!("Updating") });
            });
            if self.restart_pending {
                ui.label(t!("The new version starts as soon as the other updates finish."));
            }
            // the first start: all that is being downloaded, not only what this waits for
            if first {
                self.ready_inline(ui);
            }
            for j in self.jobs.list.iter().filter(|j| ids.contains(&j.id) && !first) {
                ui.add_space(6.0);
                ui.label(RichText::new(crate::i18n::tr(&j.title)).bold());
                ui.add(egui::Label::new(RichText::new(&j.step).color(theme::dim(ui))).truncate());
                ui.add(match j.progress {
                    Some(p) => theme::counted(p).show_percentage(),
                    None => theme::counted(0.0),
                });
            }
            // (what comes from another computer can be stopped)
            let stops = self.jobs.list.iter().find(|j| ids.contains(&j.id) && j.cancel.is_some() && j.state == JobState::Running).map(|j| (j.id, j.stopped()));
            if let Some((id, asked)) = stops {
                ui.add_space(6.0);
                if ui.add_enabled(!asked, egui::Button::new(t!("Stop"))).clicked() {
                    self.jobs.cancel(id);
                }
            }
            ui.add_space(6.0);
            ui.dim(if first { t!("Your library opens once Windows games are ready. The rest goes on in the background.") } else { t!("Games can't be started until this finishes.") });
            if let Some(j) = self.jobs.list.iter().filter(|j| ids.contains(&j.id)).last() {
                egui::CollapsingHeader::new(t!("Output")).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(180.0).stick_to_bottom(true).show(ui, |ui| {
                        for l in &j.lines {
                            ui.label(RichText::new(l).monospace().size(theme::SMALL).color(theme::log_text(ui)));
                        }
                    });
                });
            }
        });
    }
}
