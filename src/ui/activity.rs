//! A job's output (from its notice), and the Updating popup.
use super::{theme, Dim};
use super::fonts::Weight;
use super::Gui;
use crate::jobs::JobState;
use eframe::egui::{self, RichText};

impl Gui {
    /// A job's output, from its notice's Output button: the lines it wrote, with a way to copy them.
    pub(super) fn output_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.output_job else {
            (self.output_keys, self.output_stays) = (None, false);
            return;
        };
        let Some(j) = self.jobs.list.iter().find(|j| j.id == id) else {
            self.output_job = None;
            return;
        };
        let area = ctx.screen_rect().shrink(32.0);
        let mut open = true;
        let mut keys = None;
        let scroll = std::mem::take(&mut self.output_scroll);
        let most = theme::room(ctx).min(area.size() - egui::vec2(56.0, 48.0));
        egui::Window::new("").id(egui::Id::new("job output")).title_bar(false).frame(theme::window(ctx))
            .constrain_to(area).pivot(egui::Align2::CENTER_CENTER).default_pos(area.center())
            .default_size(egui::vec2(760.0_f32.min(most.x), 460.0_f32.min(most.y)))
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = super::close_button(ui, t!("Close"));
                    open = !close.clicked();
                    keys = Some(close.id);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(crate::i18n::tr(&j.title)).heading()).truncate().selectable(false));
                    });
                }));
                ui.horizontal(|ui| {
                    let (state, color) = match &j.state {
                        JobState::Queued => (t!("Waiting").to_string(), theme::dim(ui)),
                        JobState::Running => (j.step.clone(), theme::accent(ui)),
                        JobState::Done(_) => (t!("Finished").to_string(), theme::ok(ui)),
                        JobState::Failed(e) => (t!("Failed: {e}", e), theme::red(ui)),
                    };
                    let copy = ui.button(t!("Copy output"));
                    if copy.clicked() {
                        ui.ctx().copy_text(j.lines.join("\n"));
                    }
                    if let Some(close) = keys {
                        // (just opened: the keyboard and a controller are in it)
                        if self.output_keys.replace([copy.id, close]).is_none() {
                            copy.request_focus();
                        }
                    }
                    ui.add(egui::Label::new(RichText::new(state).color(color)).truncate());
                });
                ui.separator();
                // (it stays at the newest line until the keys leave that, and again once they are back there)
                if scroll != 0.0 {
                    self.output_stays = true;
                }
                let area = egui::ScrollArea::both().auto_shrink([false; 2]).stick_to_bottom(!self.output_stays).animated(false).show(ui, |ui| {
                    if scroll != 0.0 {
                        let high = ui.text_style_height(&egui::TextStyle::Monospace) + ui.spacing().item_spacing.y;
                        ui.scroll_with_delta(egui::vec2(0.0, scroll * high));
                    }
                    for l in &j.lines {
                        let color = if l.starts_with("warning:") { theme::warn(ui) }
                                    else if l.starts_with("error:") { theme::red(ui) }
                                    else if l.starts_with("==> ") { theme::accent(ui) }
                                    else { theme::log_text(ui) };
                        ui.label(RichText::new(l).monospace().size(theme::SMALL).color(color));
                    }
                });
                if area.state.offset.y >= area.content_size.y - area.inner_rect.height() - 1.0 {
                    self.output_stays = false;
                }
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
            let mut stop = None;
            for j in self.jobs.list.iter().filter(|j| ids.contains(&j.id) && !first) {
                ui.add_space(6.0);
                ui.label(RichText::new(crate::i18n::tr(&j.title)).bold());
                ui.add(egui::Label::new(RichText::new(&j.step).color(theme::dim(ui))).truncate());
                ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // (what comes from another computer can be stopped)
                    if j.cancel.is_some() && j.state == JobState::Running && ui.add_enabled(!j.stopped(), egui::Button::new(t!("Stop"))).clicked() {
                        stop = Some(j.id);
                    }
                    ui.add(match j.progress {
                        Some(p) => theme::counted(p).show_percentage(),
                        None => theme::counted(0.0),
                    });
                }));
            }
            if let Some(id) = stop {
                self.jobs.cancel(id);
            }
            if first {
                self.coming_inline(ui);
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
