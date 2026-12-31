//! `pogue --android <file>`: an Android game's file that was opened in a file manager. The game is added to Pogue, or updated, if
//! need be, and played, without the library's window: only what takes a while, or has to be asked, is seen, in the small window of
//! what Android games run on. Where that has none, Pogue's own ask and say what went wrong, and the rest is done without a word.
use crate::android::{self, Plan};
use crate::jobs::{Ctx, Event};
use crate::settings::Settings;
use crate::{controllers, ipc, paths, play, run_mode, selfinstall, util};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the player said yes to in a window of Pogue's own, before this process took that one's place: a process has one only.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Agreed {
    Nothing,
    Download,
    /// To that, and to the changes in the system.
    Allow,
}
const DOWNLOAD: &str = "--download";
const ALLOW: &str = "--allow";

pub fn main(args: Vec<OsString>) -> i32 {
    let (agreed, file) = match args.as_slice() {
        [file] => (Agreed::Nothing, file),
        [said, file] if said == DOWNLOAD => (Agreed::Download, file),
        [said, file] if said == ALLOW => (Agreed::Allow, file),
        _ => {
            eprintln!("usage: pogue --android <file>");
            return 2;
        }
    };
    if crate::arcade::is_on() {
        eprintln!("pogue: arcade mode is on");
        return 1;
    }
    controllers::enter(controllers::Asked { player: 1, ..Default::default() });
    let given = crate::assoc::open_path(file);
    let file = std::fs::canonicalize(&given).unwrap_or(given);
    let view = View::new(file.file_name().unwrap_or_default().to_string_lossy().to_string());
    let exit = open(&file, agreed, &view);
    view.close();
    exit
}

/// Why it ends before the game was played.
enum End {
    /// The player wanted that.
    Quietly,
    Failed { title: String, why: String },
    /// The player closed the window, and has to know this all the same.
    Closed { title: String, but: String },
}

fn open(file: &Path, agreed: Agreed, view: &View) -> i32 {
    // (opened twice, by an impatient player: the first one does it)
    let Some(turn) = Turn::wait(file, view) else { return 0 };
    let id = match ready(file, agreed, view, &turn) {
        Ok(_) if view.is_closed() => return 0,
        Ok(id) => id,
        Err(End::Failed { title, why }) if !view.is_closed() => {
            eprintln!("pogue: {title}: {why}");
            // (while this is read, the file may be opened again)
            drop(turn);
            if !view.tell(&title, &why) {
                run_mode::show_error(title, why, None, None, None);
            }
            return 1;
        }
        Err(End::Closed { title, but }) => {
            drop(turn);
            if !view.tell_anew(&title, &but) {
                run_mode::show_error(title, but, None, None, None);
            }
            return 0;
        }
        Err(_) => return 0,
    };
    if play::running(&id).is_some() {
        view.close();
        play::focus(&id);
        return 0;
    }
    if let Some(g) = android::find(&id) {
        view.say(&t!("Starting {title}…", title = g.title), None);
    }
    view.starts(turn);
    run_mode::run_other(&id, false, Some(view))
}

/// Everything until the game can be played: its id.
fn ready(file: &Path, agreed: Agreed, view: &View, turn: &Turn) -> Result<String, End> {
    let name = &view.name;
    let not_started = |why: String| End::Failed { title: t!("{name} didn't start", name), why };
    if !file.is_file() {
        return Err(not_started(t!("{file} isn't there any more: was it moved?", file = file.display())));
    }
    if let Some(why) = android::unsupported() {
        return Err(not_started(why));
    }
    if !android::installed() {
        // (the library may be at it already)
        if agreed < Agreed::Download && !android::is_being_set_up() {
            let size = android::download_size().map_err(not_started)?;
            if size > 0 {
                let size = util::human_size(size);
                let text = vec![t!("Download what Android games run on?").to_string(),
                                t!("{name} needs it, like every Android game. It is downloaded only once, and is {size}.", name, size)];
                if !run_mode::ask(name, text, [t!("Download ({size})", size), t!("Not now").into()]) {
                    return Err(End::Quietly);
                }
                again(turn, DOWNLOAD, file);
            }
        }
        view.watch(t!("Getting ready for Android games"), None, android::set_up).0.map_err(not_started)?;
    }
    let needs = android::check().map_err(|e| not_started(t!("Android games can't run: {e}", e)))?.setup;
    if !needs.is_empty() {
        if agreed < Agreed::Allow {
            let mut text = vec![tn!(needs.len(), "Your computer needs one change that only an administrator can make:",
                                    "Your computer needs {n} changes that only an administrator can make:")];
            text.extend(needs.iter().map(|n| format!("• {}", android::need_about(n))));
            text.push(t!("This is done once. Your desktop asks for your password next; Pogue never sees it.").into());
            let (title, answers) = (t!("One more step for Android games"), [t!("Continue").to_string(), t!("Cancel").to_string()]);
            match view.ask(title, &text.join("\n"), &answers) {
                Some(true) => {}
                Some(false) => return Err(End::Quietly),
                None => {
                    text.insert(0, title.into());
                    if !run_mode::ask(name, text, answers) {
                        return Err(End::Quietly);
                    }
                    again(turn, ALLOW, file);
                }
            }
        }
        view.watch(t!("Getting ready for Android games"), None, android::allow).0.map_err(not_started)?;
    }
    let (package, plan) = android::about(file).map_or((String::new(), Plan::Install), |a| (a.package, a.plan));
    let there = (!package.is_empty()).then(|| android::find(&format!("android:{package}"))).flatten();
    let title = there.as_ref().map_or(name, |g| &g.title);
    let doing = match (plan, &there) {
        (Plan::Play | Plan::Keep, Some(g)) => return Ok(g.id.clone()),
        (Plan::Unsigned, _) => {
            return Err(End::Failed { title: t!("{title} wasn't updated", title),
                                     why: t!("This file isn't signed, so Android can't tell whether it belongs to the game that is installed. Nothing was changed. To have this one instead, uninstall the game in Pogue first.").into() });
        }
        (Plan::OtherMakers, _) => {
            return Err(End::Failed { title: t!("{title} wasn't updated", title),
                                     why: t!("This file is signed by somebody else than the game that is installed, so it can't update it. Nothing was changed. To have this one instead, uninstall the game in Pogue first.").into() });
        }
        (Plan::Update, _) => t!("Updating the game. Its saves stay…"),
        _ => t!("Installing the game…"),
    };
    let (files, launcher) = ([file.to_path_buf()], Settings::load().install_launcher);
    let (done, warnings) = view.watch(name, Some(doing), |ctx| android::install_games(ctx, &files, launcher, Some(doing)));
    let not_installed = |why| End::Failed { title: t!("{name} wasn't installed", name), why };
    let (games, failed) = done.map_err(not_installed)?;
    // (a library that is open shows it)
    if !games.is_empty() {
        ipc::changed();
    }
    if let Some((_, why)) = failed.into_iter().next() {
        return Err(not_installed(why));
    }
    let Some(game) = games.into_iter().next() else { return Err(not_installed(t!("it gave no reason").into())) };
    // (its saves from before couldn't be put back, say: the player may not want to play without them)
    if !warnings.is_empty() {
        let text = warnings.join("\n");
        eprintln!("pogue: {text}");
        if view.is_closed() {
            return Err(End::Closed { title: game.title, but: text });
        }
        let answers = [t!("Continue").to_string(), t!("Cancel").to_string()];
        if !view.ask(&game.title, &text, &answers).unwrap_or_else(|| run_mode::ask(&game.title, vec![game.title.clone(), text], answers)) {
            return Err(End::Quietly);
        }
    }
    Ok(game.id)
}

/// Go on in a new process, which can have a window of Pogue's own again.
fn again(turn: &Turn, agreed: &str, file: &Path) -> ! {
    turn.over();
    selfinstall::restart_with(&selfinstall::exe_path().unwrap_or_else(paths::installed_exe), vec![OsString::from("--android"), agreed.into(), file.into()])
}

// ------------------------------------------------------------------------------------------------------ one at a time

/// Files are opened one after the other, each until its game is on the screen.
struct Turn(#[allow(dead_code)] Option<util::Alone>);

impl Turn {
    /// The file whose turn it is.
    fn whose() -> PathBuf {
        paths::gui_data().join("locks").join("android-open.file")
    }

    /// None: it is this file's already, or the player didn't want to wait.
    fn wait(file: &Path, view: &View) -> Option<Turn> {
        use std::os::unix::ffi::OsStrExt;
        let since = Instant::now();
        let give_up = || {
            if since.elapsed() > Duration::from_secs(1) {
                view.show(t!("Waiting for the job before it"), None);
            }
            view.is_closed() || std::fs::read(Turn::whose()).is_ok_and(|f| f == file.as_os_str().as_bytes())
        };
        let alone = match util::alone_unless("android-open", &give_up) {
            Ok(None) => return None,
            Ok(alone) => alone,
            Err(e) => {
                eprintln!("pogue: {e}");
                None
            }
        };
        let _ = std::fs::write(Turn::whose(), file.as_os_str().as_bytes());
        Some(Turn(alone))
    }

    fn over(&self) {
        let _ = std::fs::remove_file(Turn::whose());
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.over();
    }
}

// --------------------------------------------------------------------------------------------------------- the window

/// How long the window may take to say whether there is one.
const WINDOW_WAIT: Duration = Duration::from_secs(5);

enum Said {
    Shown(bool),
    Pressed,
    Another,
    Closed,
}

struct Window {
    child: Child,
    to: Option<ChildStdin>,
    said: Receiver<Said>,
    /// What it shows.
    now: String,
}

enum State {
    /// Nothing had to be shown so far, or nothing that shows it is there.
    NotYet,
    There(Window),
    /// There can't be one, or it was needed no longer.
    Without,
}

/// What the player sees of it.
pub(crate) struct View {
    /// The file's name.
    name: String,
    window: Mutex<State>,
    /// The player closed it: everything is to end.
    closed: Arc<AtomicBool>,
    /// Held until the game is on the screen.
    turn: Mutex<Option<Turn>>,
}

impl View {
    fn new(name: String) -> View {
        View { name, window: Mutex::new(State::NotYet), closed: Default::default(), turn: Mutex::new(None) }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// The window, opened if it wasn't. None: there is none.
    fn with<T>(&self, what: impl FnOnce(&mut Window) -> T) -> Option<T> {
        let mut state = self.window.lock().unwrap();
        if matches!(*state, State::NotYet) && android::program_here() {
            *state = Window::open(&self.closed).map_or(State::Without, State::There);
        }
        match &mut *state {
            State::There(w) => Some(what(w)),
            _ => None,
        }
    }

    /// Show what is being done, in a window that opens for it.
    fn show(&self, text: &str, part: Option<f32>) {
        self.show_as(&self.name, text, part);
    }
    fn show_as(&self, title: &str, text: &str, part: Option<f32>) {
        // (no more often than it can be seen)
        let part = part.map(|p| (p * 200.0).round() / 200.0);
        self.with(|w| w.show(title, text, part, &[]));
    }

    /// The same if it is open.
    fn say(&self, text: &str, part: Option<f32>) {
        if matches!(*self.window.lock().unwrap(), State::There(_)) {
            self.show(text, part);
        }
    }

    /// None: there is no window to ask in.
    fn ask(&self, title: &str, text: &str, answers: &[String; 2]) -> Option<bool> {
        self.with(|w| w.answer(title, text, answers)).flatten()
    }

    /// Say what went wrong, where the window is open, and wait until the player has read it. False: nobody was told.
    pub(crate) fn tell(&self, title: &str, text: &str) -> bool {
        // (while it is read, the file may be opened again)
        *self.turn.lock().unwrap() = None;
        // (the player ended it)
        if self.is_closed() {
            return true;
        }
        match &mut *self.window.lock().unwrap() {
            State::There(w) => w.answer(title, text, &[t!("Close").to_string()]).is_some(),
            _ => false,
        }
    }

    /// Say something in a window of its own, the first one being closed. False: nobody was told.
    fn tell_anew(&self, title: &str, text: &str) -> bool {
        self.close();
        Window::open(&Default::default()).is_some_and(|mut w| w.answer(title, text, &[t!("Close").to_string()]).is_some())
    }

    /// The game starts now: the next file's turn comes once it is there.
    fn starts(&self, turn: Turn) {
        *self.turn.lock().unwrap() = Some(turn);
    }

    /// The game is on the screen, or all is over.
    pub(crate) fn close(&self) {
        *self.window.lock().unwrap() = State::Without;
        *self.turn.lock().unwrap() = None;
    }

    /// Do a job of the library's, with how far it is in the window. `text`: said until the job says something else. What came of
    /// it, and what the player has to know.
    fn watch<T>(&self, title: &str, text: Option<&str>, job: impl FnOnce(&Ctx) -> Result<T, String>) -> (Result<T, String>, Vec<String>) {
        let (tx, rx) = channel();
        std::thread::scope(|s| {
            let shown = s.spawn(move || {
                let (mut step, mut warnings) = (text.map(str::to_string), Vec::new());
                if let Some(t) = &step {
                    self.show_as(title, t, None);
                }
                for (_, e) in rx {
                    let part = match e {
                        Event::Step(t) => {
                            step = Some(t);
                            None
                        }
                        Event::Progress(p) => p,
                        Event::Warning(w) => {
                            warnings.push(w);
                            continue;
                        }
                        _ => continue,
                    };
                    if let Some(t) = &step {
                        self.show_as(title, t, part);
                    }
                }
                warnings
            });
            let done = job(&Ctx::watched(tx, self.closed.clone()));
            (done, shown.join().unwrap_or_default())
        })
    }
}

impl Window {
    fn open(closed: &Arc<AtomicBool>) -> Option<Window> {
        let mut child = android::window()?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let (to, from, closed) = (child.stdin.take(), child.stdout.take()?, closed.clone());
        let (tx, said) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                let what = if let Some(shown) = v["shown"].as_bool() {
                    Said::Shown(shown)
                } else if v["closed"] == true {
                    // (what is being done, and the game that starts)
                    closed.store(true, Ordering::SeqCst);
                    play::ask_to_stop();
                    Said::Closed
                } else if let Some(n) = v["pressed"].as_u64() {
                    if n == 0 { Said::Pressed } else { Said::Another }
                } else {
                    continue;
                };
                if tx.send(what).is_err() {
                    return;
                }
            }
        });
        let w = Window { child, to, said, now: String::new() };
        matches!(w.said.recv_timeout(WINDOW_WAIT), Ok(Said::Shown(true))).then_some(w)
    }

    fn show(&mut self, title: &str, text: &str, part: Option<f32>, buttons: &[String]) {
        let line = serde_json::json!({ "title": title, "text": text, "part": part, "buttons": buttons }).to_string();
        if line != self.now {
            if let Some(to) = &mut self.to {
                let _ = writeln!(to, "{line}").and_then(|()| to.flush());
            }
            self.now = line;
        }
    }

    /// Whether the first button was pressed. None: the window is gone, though the player didn't close it.
    fn answer(&mut self, title: &str, text: &str, buttons: &[String]) -> Option<bool> {
        self.show(title, text, None, buttons);
        match self.said.recv() {
            Ok(Said::Pressed) => Some(true),
            Ok(Said::Another | Said::Closed | Said::Shown(_)) => Some(false),
            Err(_) => None,
        }
    }
}

impl Drop for Window {
    /// It goes when nothing can come any more; one that doesn't is ended.
    fn drop(&mut self) {
        self.to = None;
        let until = Instant::now() + Duration::from_secs(1);
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() > until {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
