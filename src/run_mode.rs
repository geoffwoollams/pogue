//! `wine-uwp-gui --run <package>`: start a game without the library window, keep its play time, and show what went
//! wrong in a small window if it fails to start (unless the library started it: then the library shows it).
use crate::apps::App;
use crate::runtime::Runtime;
use crate::settings::Settings;
use crate::{paths, play};
use eframe::egui;
use std::path::PathBuf;

/// The app from wine-uwp's record, without the full list (which reads every manifest).
/// `id` is a package name, or `name@slot` for a version kept ready beside the first (with a data folder of its own).
fn quick_app(id: &str) -> Option<App> {
    let (pkg, slot) = match id.split_once('@') {
        Some((p, s)) => (p, Some(s)),
        None => (id, None),
    };
    let home = slot.map(|s| paths::version_home(pkg, s)).filter(|h| h.join("apps").join(format!("{pkg}.source")).is_file());
    let data = home.clone().unwrap_or_else(paths::uwp_data);
    let source = std::fs::read_to_string(data.join("apps").join(format!("{pkg}.source"))).unwrap_or_default();
    let lines: Vec<&str> = source.lines().collect();
    let shared = match &home {
        Some(h) => h.join("prefix"),
        None => std::env::var_os("UWP_PREFIX").map(PathBuf::from).unwrap_or_else(|| data.join("prefix")),
    };
    let prefix = lines.get(2).filter(|l| !l.is_empty()).map(PathBuf::from).unwrap_or(shared);
    let app_dir = prefix.join("drive_c/UWP").join(pkg);
    if !app_dir.is_dir() {
        return None;
    }
    let display = std::fs::read_to_string(app_dir.join("AppxManifest.xml")).ok()
        .and_then(|x| crate::install::info_from_manifest(&x)).map(|i| i.display_name);
    Some(App {
        name: pkg.to_string(),
        display_name: display,
        prefix,
        home,
        app_dir,
        slot: lines.get(3).filter(|l| !l.is_empty()).map(|s| s.to_string()),
        source: lines.first().map(PathBuf::from),
        ..Default::default()
    })
}

/// `--run` for a game that isn't a UWP app: one from another launcher, or a Windows game set up here.
fn run_other(id: &str, from_gui: bool) -> i32 {
    let settings = Settings::load();
    let Some(game) = crate::others::find(id) else {
        if !from_gui {
            show_error(format!("{id} isn't installed"), "It may have been uninstalled. Open UWP Launcher to see what is.".into(), None, None);
        }
        return 1;
    };
    let o = if game.is_windows() {
        let Some(g) = crate::wingames::load(game.native_id()) else { return 1 };
        let rt = Runtime::current(&settings);
        // it runs on wine-uwp's Wine: brought up to date first, as for a UWP app
        if !from_gui && g.runner == crate::wingames::Runner::WineUwp && crate::updates::before_run(&settings, &rt, &g.title) {
            if let Some(exe) = crate::selfinstall::exe_path() {
                crate::selfinstall::restart(&exe);
            }
        }
        crate::wingames::run(&Runtime::current(&settings), &g, id)
    } else {
        crate::others::run(&game)
    };
    let failed = !o.stopped && (o.error.is_some() || (o.exit != 0 && o.seconds < 20));
    if failed && !from_gui {
        let what = o.error.clone().unwrap_or_else(|| format!("{} stopped after {} seconds with exit status {}.", game.title, o.seconds, o.exit));
        show_error(format!("{} didn't run", game.title), what, o.log, o.crash);
    }
    o.exit
}

pub fn main(pkg: &str, from_gui: bool, open: Option<String>) -> i32 {
    if crate::others::source_of(pkg).is_some() {
        return run_other(pkg, from_gui);
    }
    let settings = Settings::load();
    let rt = Runtime::current(&settings);
    // started from a launcher or Steam: update first, as the library would (the library does it itself)
    if !from_gui {
        let title = quick_app(pkg).map(|a| a.title().to_string()).unwrap_or_else(|| pkg.to_string());
        if crate::updates::before_run(&settings, &rt, &title) {
            if let Some(exe) = crate::selfinstall::exe_path() {
                crate::selfinstall::restart(&exe);
            }
        }
    }
    let rt = Runtime::current(&settings);
    if !rt.installed() {
        if !from_gui {
            show_error("wine-uwp isn't installed".into(),
                       "Open UWP Launcher once: it downloads and installs wine-uwp, then games start from here.".into(), None, None);
        }
        return 1;
    }
    let Some(app) = quick_app(pkg) else {
        if !from_gui {
            show_error(format!("{pkg} isn't set up"), "It may have been removed. Open UWP Launcher to install it again.".into(), None, None);
        }
        return 1;
    };
    let o = play::run_game(&rt, &app, open.as_deref());
    let failed = !o.stopped && (o.crash.is_some() || o.error.is_some() || (o.exit != 0 && o.seconds < 20));
    if failed && !from_gui {
        let what = if o.crash.is_some() {
            format!("{} crashed. The backtrace and log below help when reporting it.", app.title())
        } else if let Some(e) = &o.error {
            e.clone()
        } else {
            format!("{} stopped after {} seconds with exit status {}.", app.title(), o.seconds, o.exit)
        };
        show_error(format!("{} didn't run", app.title()), what, o.log, o.crash);
    }
    o.exit
}

fn tail(p: &PathBuf, n: usize) -> String {
    let text = std::fs::read_to_string(p).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

struct ErrorWindow {
    title: String,
    text: String,
    log: Option<PathBuf>,
    crash: Option<PathBuf>,
    tail: String,
}

impl eframe::App for ErrorWindow {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(&self.title);
            ui.label(&self.text);
            if !self.tail.is_empty() {
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(260.0).stick_to_bottom(true).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&self.tail).monospace().size(11.0)).wrap());
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if let Some(l) = &self.log {
                    if ui.button("Open the log").clicked() {
                        crate::util::open_path(l);
                    }
                }
                if let Some(c) = &self.crash {
                    if ui.button("Open the backtrace").clicked() {
                        crate::util::open_path(c);
                    }
                }
                if ui.button("Open UWP Launcher").clicked() {
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe).spawn();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("Close").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

fn show_error(title: String, text: String, log: Option<PathBuf>, crash: Option<PathBuf>) {
    let tail = crash.as_ref().map(|c| tail(c, 25)).or_else(|| log.as_ref().map(|l| tail(l, 25))).unwrap_or_default();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_app_id(crate::selfinstall::APP_ID)
            .with_inner_size([640.0, if tail.is_empty() { 180.0 } else { 460.0 }])
            .with_icon(std::sync::Arc::new(crate::ui::icon_data())),
        ..Default::default()
    };
    let _ = eframe::run_native("UWP Launcher", opts, Box::new(move |_cc| {

        Ok(Box::new(ErrorWindow { title, text, log, crash, tail }))
    }));
}
