//! `pogue --run <package>`: start a game without the library window, keep its play time, and show what went
//! wrong in a small window if it fails to start (unless the library started it: then the library shows it).
use crate::ui::Dim;
use crate::apps::App;
use crate::runtime::Runtime;
use crate::settings::Settings;
use crate::{paths, play};
use eframe::egui;
use std::path::PathBuf;

/// The app from wine-pogue's record, without the full list (which reads every manifest).
/// `id` is a package name, or `name@slot` for a version kept ready beside the first (with a data folder of its own).
pub(crate) fn quick_app(id: &str) -> Option<App> {
    let (pkg, slot) = match id.split_once('@') {
        Some((p, s)) => (p, Some(s)),
        None => (id, None),
    };
    if !crate::uwp::safe_name(pkg) || !slot.map(crate::uwp::safe_name).unwrap_or(true) {
        return None;
    }
    let home = slot.map(|s| paths::version_home(pkg, s)).filter(|h| h.join("apps").join(format!("{pkg}.source")).is_file());
    let d = crate::uwp::Data::of(home.as_deref());
    let source = d.read_source(pkg).unwrap_or_default();
    let prefix = d.app_prefix(pkg);
    let app_dir = d.app_dir(pkg);
    if !app_dir.is_dir() {
        return None;
    }
    let manifest = std::fs::read_to_string(app_dir.join("AppxManifest.xml")).ok();
    let info = manifest.as_deref().and_then(crate::install::info_from_manifest);
    let (icon, square_image, wide_image) = pictures(&app_dir, manifest.as_deref());
    Some(App {
        name: pkg.to_string(),
        display_name: info.as_ref().map(|i| i.display_name.clone()),
        version: info.map(|i| i.version),
        settings_file: d.settings_file(pkg),
        prefix,
        home,
        app_dir,
        slot: source.slot.clone(),
        source: Some(source.pkg_dir).filter(|p| !p.as_os_str().is_empty()),
        icon,
        square_image,
        wide_image,
        ..Default::default()
    })
}

/// The package's icon, square tile and wide tile (wine-pogue's in-game menu shows one of them over its menu): as the
/// library last found them, else as its manifest names them.
fn pictures(app_dir: &std::path::Path, manifest: Option<&str>) -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    let file = |p: &Option<PathBuf>| p.clone().filter(|p| p.is_file());
    if let Some(a) = crate::apps::Cached::load().uwp.into_iter().find(|a| a.app_dir == app_dir) {
        let found = (file(&a.icon), file(&a.square_image), file(&a.wide_image));
        if found.0.is_some() || found.1.is_some() || found.2.is_some() {
            return found;
        }
    }
    let Some(m) = manifest else { return (None, None, None) };
    let m = crate::manifest::strip_comments(m);
    // Windows 8.1 and 10's names, then Windows 8.0's
    let named = |tags: &[(&str, &str)]| tags.iter()
        .find_map(|(tag, attr)| crate::util::xml_attr(&m, tag, attr).and_then(|r| crate::tiles::package_file(app_dir, &r)));
    (named(&[("VisualElements", "Square44x44Logo"), ("VisualElements", "SmallLogo")]),
     named(&[("DefaultTile", "Square310x310Logo"), ("VisualElements", "Square150x150Logo"), ("VisualElements", "Logo")]),
     named(&[("DefaultTile", "Wide310x150Logo"), ("DefaultTile", "WideLogo")]))
}

/// `--run` for a game that isn't a UWP app: one from another launcher, or a Windows game set up here. `view`: what the player
/// sees of a file that is being opened (open_android.rs).
pub(crate) fn run_other(id: &str, from_gui: bool, view: Option<&crate::open_android::View>) -> i32 {
    let settings = Settings::load();
    // (player 2's copy is of the game in the library)
    let Some(game) = crate::controllers::as_player(1, || crate::others::find(id)) else {
        if !from_gui {
            show_error(t!("{game} isn't installed", game = id), t!("It may have been uninstalled. Open Pogue to see what is.").into(), None, None, None);
        }
        return 1;
    };
    let as_app = crate::others::to_app(&game);
    if let Err(e) = its_controller(&as_app) {
        eprintln!("pogue: {e}");
        return 2;
    }
    if let Some(exit) = cant_be_played(&as_app, from_gui, view) {
        return exit;
    }
    crate::arcade::log::starts(&as_app);
    let o = if game.is_windows() {
        let Some(g) = crate::wingames::load(game.native_id()) else { return 1 };
        let rt = Runtime::current(&settings);
        // it runs on wine-pogue's Wine: brought up to date first, as for a UWP app
        if !from_gui && crate::runners::effective(&g) == crate::wingames::Runner::WinePogue && crate::updates::before_run(&settings, &rt, &g.title) {
            if let Some(exe) = crate::selfinstall::exe_path() {
                crate::selfinstall::restart(&exe);
            }
        }
        crate::wingames::run(&Runtime::current(&settings), &g, &crate::controllers::key(id))
    } else if game.source == crate::others::Source::Android {
        let up = view.map(|v| || v.close());
        crate::android::run(&game, up.as_ref().map(|u| u as &dyn Fn()))
    } else if let Some(console) = crate::consoles::Console::of(game.source) {
        crate::consoles::run(console, &game)
    } else {
        crate::others::run(&game)
    };
    if let Some(asks) = play::record(&crate::controllers::key(id)).last_asks {
        // (the library asks by itself)
        if !from_gui && ask_without(&game.title, &asks.names) {
            if let Some((c, k)) = crate::bundle::console_game(&as_app) {
                c.go_without_extras(&k);
            }
            // (a process has one window only, and the game may need one for what goes wrong)
            if let Some(exe) = crate::selfinstall::exe_path() {
                crate::selfinstall::restart(&exe);
            }
        }
        return o.exit;
    }
    let failed = !o.stopped && (o.error.is_some() || (o.exit != 0 && o.seconds < 20));
    crate::arcade::log::over(&o, failed);
    if failed && crate::arcade::is_on() {
        crate::arcade::keep_report(&as_app, &Runtime::current(&settings).wine_version().unwrap_or_else(|| "?".into()), &o);
    }
    if failed && !from_gui {
        let what = o.error.clone().unwrap_or_else(|| tn!(o.seconds, "{title} stopped after {n} second with exit status {status}.",
            "{title} stopped after {n} seconds with exit status {status}.", title = game.title, status = o.exit));
        if view.is_some_and(|v| v.tell(&t!("{title} didn't run", title = game.title), &what)) {
            return o.exit;
        }
        // the report "Submit Crash Report" sends, as for a UWP app
        let report = o.log.as_ref().map(|l| (as_app.clone(), Runtime::current(&settings).wine_version().unwrap_or_else(|| "?".into()), l.clone()));
        show_error(t!("{title} didn't run", title = game.title), what, o.log, o.crash, report);
    }
    o.exit
}

/// A game whose files aren't there isn't started: the player is told why. The exit status if so.
fn cant_be_played(app: &App, from_gui: bool, view: Option<&crate::open_android::View>) -> Option<i32> {
    let why = crate::playable::ask_now(app)?;
    if from_gui {
        // (the library says it)
        return Some(match play::begin(&crate::controllers::key(&app.play_key()), app.title()) {
            Ok(s) => s.failed(1, why.short().into(), None).exit,
            Err(o) => o.exit,
        });
    }
    let what = t!("{title} didn't run", title = app.title());
    // (also where no window can be opened)
    eprintln!("pogue: {what}: {}", why.text());
    if !view.is_some_and(|v| v.tell(&what, why.text())) {
        show_error(what, why.text().into(), None, None, None);
    }
    Some(1)
}

/// Which controller this start has, and whether it can be the start it was asked to be.
fn its_controller(app: &App) -> Result<(), String> {
    use crate::controllers;
    let n = controllers::player();
    if n > 1 && (crate::arcade::is_on() || controllers::on(app).filter(|o| n <= o.most_copies() && o.can_twice(app)).is_none()) {
        return Err(format!("{} can't run for player {n} beside itself here", app.id())); // not translated: the command line's
    }
    controllers::look_up(app)?;
    if let Some(name) = controllers::waits_for() {
        eprintln!("pogue: {name} isn't plugged in: the game waits for it"); // not translated: the command line's
    }
    Ok(())
}

/// `--wine <file>`: a Windows program (or installer, shortcut, batch file) the desktop opened, run with wine-pogue's
/// Wine in the prefix kept for these (made the first time), started as Windows would (`wine start /unix`), in its own
/// folder. Pogue doesn't wait for it.
pub fn open_with_wine(file: &std::path::Path, args: Vec<String>) -> i32 {
    if crate::arcade::is_on() {
        eprintln!("pogue: arcade mode is on");
        return 1;
    }
    let settings = Settings::load();
    let rt = Runtime::current(&settings);
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| file.display().to_string());
    match crate::wingames::open_with_wine(&rt, file, &args) {
        Ok(()) => 0,
        Err(e) => {
            show_error(t!("{name} didn't start", name), e, None, None, None);
            1
        }
    }
}

pub fn main(pkg: &str, from_gui: bool, open: Option<String>) -> i32 {
    if let Err(e) = crate::arcade::enter(pkg) {
        eprintln!("pogue: {e}");
        return 1;
    }
    if crate::others::source_of(pkg).is_some() {
        return run_other(pkg, from_gui, None);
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
    let settings = Settings::load();
    let rt = quick_app(pkg).map(|a| play::runner_for(&settings, &a)).unwrap_or_else(|| Runtime::current(&settings));
    if !rt.installed() {
        if !from_gui {
            show_error(t!("wine-pogue isn't installed").into(),
                       t!("Open Pogue once: it downloads the wine-pogue runner, then games start from here.").into(), None, None, None);
        }
        return 1;
    }
    let Some(app) = quick_app(pkg) else {
        if !from_gui {
            show_error(t!("{game} isn't set up", game = pkg), t!("It may have been removed. Open Pogue to install it again.").into(), None, None, None);
        }
        return 1;
    };
    if let Err(e) = its_controller(&app) {
        eprintln!("pogue: {e}");
        return 2;
    }
    if let Some(exit) = cant_be_played(&app, from_gui, None) {
        return exit;
    }
    crate::arcade::log::starts(&app);
    let o = play::run_game(&rt, &app, open.as_deref());
    let failed = !o.stopped && (o.crash.is_some() || o.error.is_some() || (o.exit != 0 && o.seconds < 20));
    crate::arcade::log::over(&o, failed);
    if failed && crate::arcade::is_on() {
        crate::arcade::keep_report(&app, &rt.wine_version().unwrap_or_else(|| "?".into()), &o);
    }
    if failed && !from_gui {
        let what = if o.crash.is_some() {
            t!("{title} crashed. The backtrace and log below help when reporting it.", title = app.title())
        } else if let Some(e) = &o.error {
            e.clone()
        } else {
            tn!(o.seconds, "{title} stopped after {n} second with exit status {status}.",
                "{title} stopped after {n} seconds with exit status {status}.", title = app.title(), status = o.exit)
        };
        // the report "Submit Crash Report" sends: any failed run with a log, not only one with a backtrace
        let report = o.log.as_ref().map(|l| (app.clone(), rt.wine_version().unwrap_or_else(|| "?".into()), l.clone()));
        show_error(t!("{title} didn't run", title = app.title()), what, o.log, o.crash, report);
    }
    o.exit
}

/// What a player is asked before a game starts without some of its updates and extra content: the question, what is missing,
/// and what may come of it.
pub fn without_text(title: &str, names: &[String]) -> [String; 3] {
    [t!("Start {title} without all of its extra content?", title),
     t!("These aren't where they were: {names}", names = names.join(", ")),
     t!("If they are on another disk or a network share, connect that first. Without them, the game may not open your saves, or may harm them.").to_string()]
}

struct QuestionWindow {
    text: Vec<String>,
    /// The buttons: yes, and no.
    answers: [String; 2],
    yes: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl eframe::App for QuestionWindow {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::ui::mirror::input(ctx, raw);
        crate::ui::theme::letters(ctx, raw);
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().frame(crate::ui::theme::page(ctx)).show(ctx, |ui| {
            for (i, t) in self.text.iter().enumerate() {
                if i == 0 { ui.heading(t) } else { ui.label(t) };
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let yes = ui.button(&self.answers[0]).clicked();
                if yes {
                    self.yes.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                if ui.button(&self.answers[1]).clicked() || yes {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

fn ask_without(title: &str, names: &[String]) -> bool {
    ask(title, without_text(title, names).into(), [t!("Start without them").into(), t!("Not now").into()])
}

/// Ask something in a window of its own, which is the only one this process can have: the question, then what is to be said
/// about it. No, where there can't be one.
pub(crate) fn ask(title: &str, text: Vec<String>, answers: [String; 2]) -> bool {
    let yes = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let said = yes.clone();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(title).with_app_id(crate::selfinstall::APP_ID).with_inner_size([640.0, if text.len() > 2 { 260.0 } else { 180.0 }])
            .with_icon(std::sync::Arc::new(crate::ui::icon_data())),
        ..Default::default()
    };
    let shown = eframe::run_native(crate::paths::NAME, opts, Box::new(move |cc| {
        crate::ui::theme::setup(&cc.egui_ctx, Settings::load().theme);
        crate::ui::fonts::language_changed(&cc.egui_ctx);
        Ok(Box::new(QuestionWindow { text, answers, yes }))
    }));
    if let Err(e) = shown {
        eprintln!("pogue: {e}");
    }
    said.load(std::sync::atomic::Ordering::SeqCst)
}

/// The app, wine-pogue's version and the run's log, for "Submit Report" (crash_report.rs).
type Report = (crate::apps::App, String, PathBuf);

struct ErrorWindow {
    title: String,
    text: String,
    log: Option<PathBuf>,
    crash: Option<PathBuf>,
    tail: String,
    report: Option<Report>,
    /// The report being sent, once "Submit Report" was clicked: waited for when the window closes.
    sending: std::sync::Arc<std::sync::Mutex<Option<std::thread::JoinHandle<()>>>>,
    /// When the window closes by itself (20 s, for a player on the couch with a controller), until a click or a key
    /// says someone is reading it.
    closes_at: Option<std::time::Instant>,
}

/// How long the window waits before closing by itself.
const AUTO_CLOSE: std::time::Duration = std::time::Duration::from_secs(20);

impl eframe::App for ErrorWindow {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::ui::mirror::input(ctx, raw);
        crate::ui::theme::letters(ctx, raw);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.closes_at.is_some() && ctx.input(|i| i.pointer.any_pressed() || i.events.iter().any(|e| matches!(e, egui::Event::Key { .. })))
        {
            self.closes_at = None;
        }
        let left = self.closes_at.map(|t| t.saturating_duration_since(std::time::Instant::now()));
        if left.is_some_and(|l| l.is_zero()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if left.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        egui::CentralPanel::default().frame(crate::ui::theme::page(ctx)).show(ctx, |ui| {
            ui.heading(&self.title);
            ui.label(&self.text);
            if !self.tail.is_empty() {
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(260.0).stick_to_bottom(true).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&self.tail).monospace().size(crate::ui::theme::SMALL)).wrap());
                });
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(l) = &self.log {
                    if ui.button(t!("Open the log")).clicked() {
                        crate::util::open_path(l);
                    }
                }
                if let Some(c) = &self.crash {
                    if ui.button(t!("Open the backtrace")).clicked() {
                        crate::util::open_path(c);
                    }
                }
                if let Some((app, wine, log)) = &self.report {
                    let sent = self.sending.lock().map(|s| s.is_some()).unwrap_or(true);
                    if sent {
                        ui.dim(t!("Thanks: the crash report has been sent."));
                    } else if ui.button(t!("Submit Crash Report")).clicked() {
                        if let Ok(mut s) = self.sending.lock() {
                            *s = Some(crate::crash_report::submit(app, wine, log));
                        }
                    }
                }
                if ui.button(t!("Open Pogue")).clicked() {
                    if let Some(exe) = crate::selfinstall::exe_path() {
                        let _ = std::process::Command::new(exe).spawn();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let close = match left {
                    Some(l) => t!("Close ({seconds})", seconds = l.as_secs_f32().ceil() as u64),
                    None => t!("Close").to_string(),
                };
                if ui.button(close).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

pub fn show_error(title: String, text: String, log: Option<PathBuf>, crash: Option<PathBuf>, report: Option<Report>) {
    // (what a runner says went wrong for Pogue to read is in the text, in words)
    let tail = crash.as_ref().map(|c| crate::crash_report::tail(c, 25)).or_else(|| log.as_ref().map(|l| crate::consoles::without_error(&crate::crash_report::tail(l, 25)))).unwrap_or_default();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_app_id(crate::selfinstall::APP_ID)
            .with_inner_size([700.0, if tail.is_empty() { 230.0 } else { 520.0 }])
            .with_icon(std::sync::Arc::new(crate::ui::icon_data())),
        ..Default::default()
    };
    // (arcade mode keeps reports for the owner's desk: none is sent from here, nor offered)
    let report = report.filter(|_| !crate::arcade::is_on());
    // sent at once when Settings says so: the window then thanks for it instead of offering it
    let auto = report.as_ref().filter(|_| Settings::load().auto_submit_reports)
        .map(|(app, wine, log)| crate::crash_report::submit(app, wine, log));
    let sending = std::sync::Arc::new(std::sync::Mutex::new(auto));
    let window_sending = sending.clone();
    let _ = eframe::run_native(crate::paths::NAME, opts, Box::new(move |cc| {
        crate::ui::theme::setup(&cc.egui_ctx, Settings::load().theme);
        crate::ui::fonts::language_changed(&cc.egui_ctx);
        Ok(Box::new(ErrorWindow { title, text, log, crash, tail, report, sending: window_sending, closes_at: Some(std::time::Instant::now() + AUTO_CLOSE) }))
    }));
    // a report on its way when the window closed: let it finish (it gives up by itself), whatever its outcome
    let handle = sending.lock().ok().and_then(|mut s| s.take());
    if let Some(h) = handle {
        let _ = h.join();
    }
}
