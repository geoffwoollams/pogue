//! Updates before a game starts from a launcher or Steam (`--run`): Pogue and the wine-pogue runner are brought up to date
//! the same way the library does it, in a small window, then the game starts (after a restart into a new UWP
//! Launcher, which keeps the game to start in its arguments). Checked at most once an hour, so starts stay quick.
use crate::jobs::{JobState, Jobs};
use crate::runtime::{self, Runtime};
use crate::settings::Settings;
use crate::{github, paths, selfinstall, util};
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const EVERY: u64 = 3600;
/// Set for the new Pogue that goes on where this one left off: it only looks at what games run on.
const REST: &str = "POGUE_UPDATE_REST";

fn stamp() -> std::path::PathBuf {
    paths::gui_data().join("last-update-check")
}

/// Bring things up to date for `--run`. Returns true if Pogue itself was replaced (the caller restarts).
pub fn before_run(settings: &Settings, rt: &Runtime, title: &str) -> bool {
    // (a visitor's game: updates come from the owner's desk, and never when somebody plays)
    if crate::arcade::is_on() {
        return false;
    }
    let rest = std::env::var_os(REST).is_some();
    std::env::remove_var(REST);
    let waiting = runtime::update_in_progress().is_some();
    let last: u64 = std::fs::read_to_string(stamp()).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let due = util::now().saturating_sub(last) >= EVERY || rest || !rt.installed();
    let mut self_rel = None;
    let mut rt_rel = None;
    if due {
        let _ = util::write_atomic(&stamp(), util::now().to_string().as_bytes());
        if !rest && settings.auto_update_self && selfinstall::can_self_update() {
            self_rel = selfinstall::check_update().ok().flatten();
        }
        if !crate::paths::DEV && runtime::custom_dir(settings).is_none() && (settings.auto_update_runtime || !rt.installed()) {
            if let Ok(r) = github::newest_release(runtime::REPO) {
                if runtime::outdated(&r) {
                    rt_rel = Some(r);
                }
            }
        }
    }
    if self_rel.is_none() && rt_rel.is_none() && !waiting {
        return false;
    }
    let replaced = Arc::new(AtomicBool::new(false));
    let r2 = replaced.clone();
    let title = title.to_string();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(t!("Updating before {title} starts", title))
            .with_app_id(selfinstall::APP_ID)
            .with_inner_size([560.0, 210.0])
            .with_resizable(false)
            .with_icon(Arc::new(crate::ui::icon_data())),
        ..Default::default()
    };
    let _ = eframe::run_native(crate::paths::NAME, opts, Box::new(move |cc| {
        crate::ui::theme::setup(&cc.egui_ctx, Settings::load().theme);
        crate::ui::fonts::language_changed(&cc.egui_ctx);
        let c = cc.egui_ctx.clone();
        let mut jobs = Jobs::new(Arc::new(move || c.request_repaint()));
        if waiting {
            jobs.queue(t!("Waiting for Pogue to finish updating wine-pogue"), |ctx| {
                ctx.step(t!("Another copy of Pogue is updating wine-pogue"));
                while runtime::update_in_progress().is_some() {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                Ok(t!("Done").into())
            });
        }
        if let Some(rel) = self_rel {
            let r3 = r2.clone();
            jobs.queue(t!("Updating Pogue to {tag}", tag = rel.tag_name), move |ctx| {
                ctx.step(t!("Downloading"));
                selfinstall::apply_update(&rel, |p| ctx.progress(p))?;
                r3.store(true, Ordering::SeqCst);
                Ok(t!("Updated").into())
            });
        }
        if let Some(rel) = rt_rel {
            let r3 = r2.clone();
            jobs.queue(t!("Updating wine-pogue to {tag}", tag = rel.tag_name), move |ctx| {
                // (the new Pogue does it, which may handle it in another way)
                if r3.load(Ordering::SeqCst) {
                    return Ok(String::new());
                }
                runtime::install(ctx, &rel)?;
                if paths::managed_runtime().exists() {
                    runtime::remove_old_managed(ctx)?;
                }
                Ok(t!("Updated").into())
            });
        }
        Ok(Box::new(UpdateWindow { jobs, title }))
    }));
    let replaced = replaced.load(Ordering::SeqCst);
    if replaced {
        std::env::set_var(REST, "1");
    }
    replaced
}

struct UpdateWindow {
    jobs: Jobs,
    title: String,
}

impl eframe::App for UpdateWindow {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::ui::mirror::input(ctx, raw);
        crate::ui::theme::letters(ctx, raw);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _ = self.jobs.poll();
        egui::CentralPanel::default().frame(crate::ui::theme::page(ctx)).show(ctx, |ui| {
            ui.heading(t!("Updating before {title} starts", title = self.title));
            let job = self.jobs.current().cloned().or_else(|| self.jobs.list.last().cloned());
            if let Some(j) = job {
                ui.label(egui::RichText::new(&j.title).strong());
                ui.add(egui::Label::new(egui::RichText::new(&j.step).color(crate::ui::theme::dim(ui))).truncate());
                ui.add(match j.progress {
                    Some(p) => crate::ui::theme::counted(p).show_percentage(),
                    None => crate::ui::theme::counted(0.0),
                });
            }
            let failed: Vec<String> = self.jobs.list.iter().filter_map(|j| match &j.state { JobState::Failed(e) => Some(e.clone()), _ => None }).collect();
            for e in &failed {
                ui.colored_label(crate::ui::theme::red(ui), t!("{error} (the game starts anyway)", error = e));
            }
        });
        if !self.jobs.busy() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
}
