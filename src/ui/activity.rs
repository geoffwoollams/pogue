//! The activity panel: the job running now with its step and progress, and the full output of recent jobs.
use super::Dim;
use super::fonts::Weight;
use super::Gui;
use crate::jobs::JobState;
use eframe::egui::{self, RichText};

impl Gui {
    pub(super) fn activity_panel(&mut self, ctx: &egui::Context) {
        let panel = egui::TopBottomPanel::bottom("activity").resizable(self.activity_open);
        let panel = if self.activity_open { panel.default_height(240.0).min_height(120.0) } else { panel };
        let k = if ctx.style().visuals.dark_mode { 0.2 } else { 0.14 };
        let frame = egui::Frame::side_top_panel(&ctx.style()).fill(self.bar_fill(ctx, k));
        panel.frame(frame).show_separator_line(false).show(ctx, |ui| {
            // the status line's text centred in the strip (measured: its capitals' middle on the strip's)
            ui.add_space(3.0);
            // what the Updating popup shows (wine-pogue's download) isn't repeated here
            let hidden = self.overlay_jobs();
            let shown = |j: &&crate::jobs::Job| !hidden.contains(&j.id);
            let current = self.jobs.list.iter().filter(shown).find(|j| j.state == JobState::Running)
                .or_else(|| self.jobs.list.iter().filter(shown).find(|j| j.state == JobState::Queued))
                .or_else(|| self.jobs.list.iter().filter(shown).last()).cloned();
            ui.horizontal(|ui| {
                match &current {
                    Some(j) => {
                        let (icon, color) = match j.state {
                            JobState::Running | JobState::Queued => ("", super::theme::accent(ui)),
                            JobState::Done(_) => ("✔", super::theme::ok(ui)),
                            JobState::Failed(_) => ("✖", super::theme::red(ui)),
                        };
                        if matches!(j.state, JobState::Running | JobState::Queued) {
                            ui.spinner();
                        } else {
                            ui.colored_label(color, icon);
                        }
                        ui.label(RichText::new(&j.title).bold());
                        ui.add(egui::Label::new(RichText::new(&j.step).color(super::theme::dim(ui))).truncate());
                    }
                    None => {
                        ui.label(RichText::new("Nothing running").color(super::theme::dim(ui)));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let version = match &self.rt_version {
                        Some(v) => format!("wine-pogue {v}"),
                        None => "wine-pogue not installed".into(),
                    };
                    ui.dim(version).on_hover_text(format!("{}{}", self.rt.dir.display(),
                                                           if self.rt.managed() { " (downloaded by Pogue)" } else { " (your own folder)" }));
                    ui.separator();
                    if ui.small_button(if self.activity_open { "Hide output" } else { "Show output" }).clicked() {
                        self.activity_open = !self.activity_open;
                    }
                    if let Some(j) = &current {
                        if !j.warnings.is_empty() {
                            ui.colored_label(super::theme::warn(ui), format!("⚠ {}", j.warnings.len()));
                        }
                        if matches!(j.state, JobState::Running) {
                            let bar = match j.progress {
                                Some(p) => egui::ProgressBar::new(p).show_percentage(),
                                None => egui::ProgressBar::new(0.0).animate(true),
                            };
                            ui.add(bar.desired_width(220.0));
                        }
                        let queued = self.jobs.list.iter().filter(|j| j.state == JobState::Queued && !hidden.contains(&j.id)).count();
                        if queued > 0 {
                            ui.dim(format!("{queued} waiting"));
                        }
                    }
                });
            });
            if !self.activity_open || self.jobs.list.is_empty() {
                ui.add_space(1.0);
                return;
            }
            ui.separator();
            let shown = self.activity_job.filter(|id| self.jobs.list.iter().any(|j| j.id == *id))
                .or(current.as_ref().map(|j| j.id)).unwrap_or(0);
            let mut chosen = shown;
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("job").width(360.0)
                    .selected_text(self.jobs.list.iter().find(|j| j.id == shown).map(|j| j.title.clone()).unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for j in self.jobs.list.iter().rev() {
                            let mark = match j.state { JobState::Done(_) => "✔ ", JobState::Failed(_) => "✖ ", JobState::Running => "… ", JobState::Queued => "· " };
                            ui.selectable_value(&mut chosen, j.id, format!("{mark}{}", j.title));
                        }
                    });
                if let Some(j) = self.jobs.list.iter().find(|j| j.id == shown) {
                    if ui.small_button("Copy output").clicked() {
                        ui.ctx().copy_text(j.lines.join("\n"));
                    }
                }
            });
            if chosen != shown {
                self.activity_job = Some(chosen);
            }
            if let Some(j) = self.jobs.list.iter().find(|j| j.id == shown) {
                egui::ScrollArea::vertical().auto_shrink([false; 2]).stick_to_bottom(true).show(ui, |ui| {
                    for l in &j.lines {
                        let color = if l.starts_with("warning:") { super::theme::warn(ui) }
                                    else if l.starts_with("error:") { super::theme::red(ui) }
                                    else if l.starts_with("==> ") { super::theme::accent(ui) }
                                    else { super::theme::log_text(ui) };
                        ui.label(RichText::new(l).monospace().size(12.0).color(color));
                    }
                });
            }
        });
    }
}

impl Gui {
    /// While Pogue or wine-pogue updates, a modal covers the window: nothing can be started or changed.
    pub(super) fn update_overlay(&mut self, ctx: &egui::Context) {
        let ids = self.overlay_jobs();
        egui::Modal::new(egui::Id::new("updating")).show(ctx, |ui| {
            egui::Frame::default().inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.set_width(480.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    // the first start: wine-pogue isn't there yet
                    ui.heading(if self.restart_pending { "Restarting Pogue" } else if !self.rt.installed() { "Setting up" } else { "Updating" });
                });
                if self.restart_pending {
                    ui.label("The new version starts as soon as the other updates finish.");
                }
                for j in self.jobs.list.iter().filter(|j| ids.contains(&j.id)) {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&j.title).bold());
                    ui.add(egui::Label::new(RichText::new(&j.step).color(super::theme::dim(ui))).truncate());
                    let bar = match j.progress {
                        Some(p) => egui::ProgressBar::new(p).show_percentage(),
                        None => egui::ProgressBar::new(0.0).animate(true),
                    };
                    ui.add(bar);
                }
                ui.add_space(6.0);
                ui.dim("Games can't be started until this finishes.");
                if let Some(j) = self.jobs.list.iter().filter(|j| ids.contains(&j.id)).last() {
                    egui::CollapsingHeader::new("Output").show(ui, |ui| {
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
