//! A job's output (from its notice), and the Updating popup.
use super::Dim;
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
                        JobState::Queued => (t!("Waiting").to_string(), super::theme::dim(ui)),
                        JobState::Running => (j.step.clone(), super::theme::accent(ui)),
                        JobState::Done(_) => (t!("Finished").to_string(), super::theme::ok(ui)),
                        JobState::Failed(e) => (t!("Failed: {e}", e), super::theme::red(ui)),
                    };
                    if ui.button(t!("Copy output")).clicked() {
                        ui.ctx().copy_text(j.lines.join("\n"));
                    }
                    ui.add(egui::Label::new(RichText::new(state).color(color)).truncate());
                });
                ui.separator();
                egui::ScrollArea::both().auto_shrink([false; 2]).stick_to_bottom(true).show(ui, |ui| {
                    for l in &j.lines {
                        let color = if l.starts_with("warning:") { super::theme::warn(ui) }
                                    else if l.starts_with("error:") { super::theme::red(ui) }
                                    else if l.starts_with("==> ") { super::theme::accent(ui) }
                                    else { super::theme::log_text(ui) };
                        ui.label(RichText::new(l).monospace().size(12.0).color(color));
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
        egui::Modal::new(egui::Id::new("updating")).show(ctx, |ui| {
            egui::Frame::default().inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
                let first = !self.rt.installed();
                // (room for a row of six kinds of games)
                ui.set_width(if first { 640.0_f32.min(ctx.screen_rect().width() - 80.0) } else { 480.0 });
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
                    ui.add(egui::Label::new(RichText::new(&j.step).color(super::theme::dim(ui))).truncate());
                    let bar = match j.progress {
                        Some(p) => egui::ProgressBar::new(p).show_percentage(),
                        None => egui::ProgressBar::new(0.0),
                    };
                    ui.add(bar);
                }
                ui.add_space(6.0);
                ui.dim(if first { t!("Your library opens once Windows games are ready. The rest goes on in the background.") } else { t!("Games can't be started until this finishes.") });
                if let Some(j) = self.jobs.list.iter().filter(|j| ids.contains(&j.id)).last() {
                    egui::CollapsingHeader::new(t!("Output")).show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(180.0).stick_to_bottom(true).show(ui, |ui| {
                            for l in &j.lines {
                                ui.label(RichText::new(l).monospace().size(11.5).color(super::theme::log_text(ui)));
                            }
                        });
                    });
                }
            });
        });
    }
}
