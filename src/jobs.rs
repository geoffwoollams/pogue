//! Background jobs and their output, shown in the activity panel.
//!
//! Jobs that change the runtime or the prefix (installs, updates, uninstalls, version switches) run one at a time on a
//! worker thread, in the order queued: they all write to the shared prefix or wine-pogue's build folder. Each job's
//! output, current step and progress are sent to the UI thread, which keeps the last few jobs for the panel.
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A queued job is running (it may use the runners' Wine).
pub static QUEUE_BUSY: AtomicBool = AtomicBool::new(false);
/// A runner is being replaced in the background (runtime::install_in_background): queued jobs wait for it.
pub static SWAPPING: AtomicBool = AtomicBool::new(false);

/// The queue's worker starts a job: not while a runner is being replaced (each side sets its own flag, then backs off
/// if the other's is set, so they never both go ahead).
fn enter_queue() {
    loop {
        QUEUE_BUSY.store(true, Ordering::SeqCst);
        if !SWAPPING.load(Ordering::SeqCst) {
            return;
        }
        QUEUE_BUSY.store(false, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// Something a job asks the UI to do: show a choice, refresh the library, select an app.
#[derive(Debug, Clone)]
pub enum UiEvent {
    RefreshApps { select: Option<String> },
    IsoInspected(crate::iso::Inspection),
    IsoInstalled(crate::iso::Installed),
    FoundExisting(Vec<crate::install::Found>),
    RuntimeReady,
    /// PlayStation 2 games were added, and there is no BIOS for them (ps2.rs).
    NeedsBios,
    /// What was opened, and what was seen in the folders of it.
    Looked { paths: Vec<std::path::PathBuf>, seen: Vec<(std::path::PathBuf, crate::consoles::detect::Seen)> },
    /// What was given, and what of it isn't in the folder of games.
    BringPlanned { id: u64, items: Vec<crate::bringin::Item> },
    /// It was moved or copied there, as far as it could be.
    Brought { id: u64, brought: Box<crate::ui::bringin::Brought> },
    /// What a folder with consoles' games had besides them.
    Beside { more: Vec<std::path::PathBuf>, asked: Vec<(crate::consoles::Console, std::path::PathBuf)> },
    /// An archive that was opened: how much room it takes unpacked, if there is a game in it, or why it couldn't be. And how
    /// much there is.
    Archive { archive: std::path::PathBuf, size: Result<Option<u64>, String>, free: Option<u64> },
    /// One that is unpacked without a question.
    Incoming(std::path::PathBuf),
    /// What is in it is in the folder of games: the archive isn't needed any more.
    Taken(std::path::PathBuf),
    /// An archive from the player's folders is unpacked, and what is in it has to be chosen from (None: it couldn't be).
    Unpacked { archive: std::path::PathBuf, dir: Option<std::path::PathBuf> },
    /// The player said that a game is to be started.
    Start { id: String, several: bool },
    Exported(std::path::PathBuf),
    ExportedAppx(std::path::PathBuf),
    /// A Windows installer finished: which of what it installed is the game?
    WinInstalled(crate::wingames::Installed),
    /// A game is out of the library: what is kept about it here goes.
    Removed { id: String, name: String },
    /// A Store app's name in the library, as the player gave it (a .pogue bundle's).
    Renamed { name: String, title: String },
    /// Sending to another Pogue: the player is to type the code it shows (None back: cancelled).
    NetAskCode { transfer: String, peer: String, tries: u32, wrong: bool, reply: Sender<Option<String>> },
    /// Pairing for a transfer went through (or a try failed, with the tries left).
    NetPaired { transfer: String, ok: bool, tries: u32 },
    /// A connected computer sends things that nothing here can compare with their makers' lists: take them all the same?
    NetAskUnchecked { peer: String, what: String, reply: Sender<bool>, waits: std::sync::Weak<()> },
    /// Some of what games run on was put in place from another computer.
    ThingsCame,
    /// A newer Pogue came from another computer and is in place: Pogue restarts into it.
    NewPogue,
    /// Games received from another Pogue, to set up.
    NetReceived(Box<crate::net::receive::Received>),
    /// The transfer this job waited for goes on in another one: nothing is said of it any more.
    NetTakenOver,
}

#[derive(Debug, Clone)]
pub enum Event {
    Line(String),
    Step(String),
    Progress(Option<f32>),
    /// Which part of the job this is, for one made of several (setup.rs).
    Stage(usize),
    Warning(String),
    Finished(Result<String, String>),
    Ui(UiEvent),
}

#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Queued,
    Running,
    Done(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: usize,
    pub title: String,
    pub lines: Vec<String>,
    pub step: String,
    pub progress: Option<f32>,
    pub stage: usize,
    pub warnings: Vec<String>,
    pub state: JobState,
    /// A job that can be cancelled (its notice has Cancel): set to ask it to stop.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Job {
    /// Whether the player asked for it to stop.
    pub fn stopped(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
    }
}

/// What a job's closure gets: a way to report, and to run commands with their output reported.
#[derive(Clone)]
pub struct Ctx {
    id: usize,
    tx: Sender<(usize, Event)>,
    wake: Arc<dyn Fn() + Send + Sync>,
    cancel: Option<Arc<AtomicBool>>,
}

impl Ctx {
    /// For work done outside a job (a game's start, in `pogue --run`): what it reports goes nowhere.
    pub fn quiet() -> Ctx {
        let (tx, _) = std::sync::mpsc::channel();
        Ctx { id: 0, tx, wake: Arc::new(|| {}), cancel: None }
    }

    /// For work done outside a job that somebody watches, and may stop.
    pub fn watched(tx: Sender<(usize, Event)>, stop: Arc<AtomicBool>) -> Ctx {
        Ctx { id: 0, tx, wake: Arc::new(|| {}), cancel: Some(stop) }
    }

    #[cfg(any(test, debug_assertions))]
    pub fn for_test(tx: Sender<(usize, Event)>) -> Ctx {
        Ctx { id: 0, tx, wake: Arc::new(|| {}), cancel: None }
    }

    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Ctx {
        self.cancel = Some(cancel);
        self
    }

    fn send(&self, e: Event) {
        let _ = self.tx.send((self.id, e));
        (self.wake)();
    }
    pub fn line(&self, s: impl Into<String>) {
        self.send(Event::Line(s.into()));
    }
    pub fn step(&self, s: impl Into<String>) {
        let s = s.into();
        self.send(Event::Line(format!("==> {s}")));
        self.send(Event::Step(s));
    }
    /// The same step in other words: not in the output once more.
    pub fn step_now(&self, s: impl Into<String>) {
        self.send(Event::Step(s.into()));
    }
    pub fn progress(&self, p: Option<f32>) {
        self.send(Event::Progress(p));
    }
    pub fn stage(&self, n: usize) {
        self.send(Event::Stage(n));
    }
    pub fn warning(&self, s: impl Into<String>) {
        self.send(Event::Warning(s.into()));
    }
    pub fn ui(&self, e: UiEvent) {
        self.send(Event::Ui(e));
    }
    /// The player asked the job to stop (its notice's Cancel).
    pub fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
    }

    /// Run a command with stdout and stderr reported line by line: "==> " lines become the step, "warning:" lines
    /// warnings, and curl's progress bar ("####   42.0%", redrawn with \r) the progress. Returns the exit code.
    pub fn run(&self, cmd: &mut Command) -> Result<i32, String> {
        self.line(format!("$ {}", describe(cmd)));
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| t!("couldn't start {command}: {error}", command = describe(cmd), error = e))?;
        let out = child.stdout.take().unwrap();
        let err = child.stderr.take().unwrap();
        let c2 = self.clone();
        let t = std::thread::spawn(move || c2.pump(err));
        self.pump(out);
        let _ = t.join();
        let status = child.wait().map_err(|e| e.to_string())?;
        Ok(status.code().unwrap_or(-1))
    }

    /// As run, failing unless the command succeeds; the error is the last line it printed.
    pub fn run_ok(&self, cmd: &mut Command, what: &str) -> Result<(), String> {
        let last = Arc::new(Mutex::new(String::new()));
        let l2 = last.clone();
        let tx = self.tx.clone();
        let id = self.id;
        // remember the last line as the reason, by watching our own events
        let (wtx, wrx) = channel::<(usize, Event)>();
        let watcher = Ctx { id, tx: wtx, wake: self.wake.clone(), cancel: self.cancel.clone() };
        let fwd = std::thread::spawn(move || {
            for (i, e) in wrx {
                if let Event::Line(s) = &e {
                    if !s.trim().is_empty() && !s.starts_with("$ ") {
                        *l2.lock().unwrap() = s.clone();
                    }
                }
                let _ = tx.send((i, e));
            }
        });
        let rc = watcher.run(cmd);
        drop(watcher);
        let _ = fwd.join();
        match rc? {
            0 => Ok(()),
            rc => {
                let last = last.lock().unwrap().clone();
                let last = last.trim_start_matches("error: ").to_string();
                Err(if last.is_empty() { t!("{what} failed (exit status {status})", what, status = rc) } else { t!("{what} failed: {reason}", what, reason = last) })
            }
        }
    }

    fn pump(&self, r: impl Read) {
        let mut reader = std::io::BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            // split on \n and \r, so curl's redrawn progress line arrives as it changes
            let mut byte = [0u8; 1];
            let mut got = false;
            loop {
                match reader.read(&mut byte) {
                    Ok(0) => break,
                    Ok(_) => {
                        got = true;
                        if byte[0] == b'\n' || byte[0] == b'\r' {
                            break;
                        }
                        buf.push(byte[0]);
                    }
                    Err(_) => break,
                }
            }
            if !got {
                return;
            }
            let line = String::from_utf8_lossy(&buf).to_string();
            if let Some(p) = curl_progress(&line) {
                self.send(Event::Progress(Some(p)));
                continue;
            }
            // curl draws "#=#=#" and "##O#-#" before the download's size is known
            if line.trim().is_empty() || line.trim().chars().all(|c| matches!(c, '#' | '=' | 'O' | '-' | ' ')) {
                continue;
            }
            if let Some(step) = line.strip_prefix("==> ") {
                self.send(Event::Step(step.to_string()));
                self.send(Event::Progress(None));
            } else if let Some(w) = line.strip_prefix("warning: ") {
                self.send(Event::Warning(w.to_string()));
            }
            self.send(Event::Line(line));
        }
    }
}

/// curl --progress-bar draws "######...   42.0%".
pub fn curl_progress(line: &str) -> Option<f32> {
    let t = line.trim();
    let pct = t.strip_suffix('%')?;
    let num = pct.rsplit(' ').next()?;
    if !t.starts_with('#') && !t.starts_with(num) {
        return None;
    }
    num.parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0))
}

pub fn describe(cmd: &Command) -> String {
    let mut s = cmd.get_program().to_string_lossy().to_string();
    for a in cmd.get_args() {
        let a = a.to_string_lossy();
        if a.contains(' ') { s += &format!(" \"{a}\"") } else { s += &format!(" {a}") }
    }
    s
}

type Work = Box<dyn FnOnce(&Ctx) -> Result<String, String> + Send>;

pub struct Jobs {
    pub list: Vec<Job>,
    next_id: usize,
    tx: Sender<(usize, Event)>,
    rx: Receiver<(usize, Event)>,
    queue: Sender<(usize, Work, Option<Arc<AtomicBool>>)>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Jobs {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = channel();
        let (qtx, qrx) = channel::<(usize, Work, Option<Arc<AtomicBool>>)>();
        let wtx = tx.clone();
        let wwake = wake.clone();
        std::thread::Builder::new()
            .name("jobs".into())
            .spawn(move || {
                for (id, work, cancel) in qrx {
                    let ctx = Ctx { id, tx: wtx.clone(), wake: wwake.clone(), cancel };
                    let _ = wtx.send((id, Event::Step(t!("Starting").into())));
                    enter_queue();
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&ctx)))
                        .unwrap_or_else(|_| Err(t!("the job stopped unexpectedly (a bug in Pogue)").into()));
                    QUEUE_BUSY.store(false, Ordering::SeqCst);
                    let _ = wtx.send((id, Event::Finished(r)));
                    wwake();
                }
            })
            .expect("job thread");
        Jobs { list: Vec::new(), next_id: 1, tx, rx, queue: qtx, wake }
    }

    /// Queue a job that changes things: it runs after the ones queued before it.
    pub fn queue(&mut self, title: impl Into<String>, work: impl FnOnce(&Ctx) -> Result<String, String> + Send + 'static) -> usize {
        let id = self.add(title.into());
        let _ = self.queue.send((id, Box::new(work), None));
        id
    }

    /// The same for one the player can cancel: it looks at Ctx::cancelled.
    pub fn queue_cancellable(&mut self, title: impl Into<String>, work: impl FnOnce(&Ctx) -> Result<String, String> + Send + 'static) -> usize {
        let id = self.add(title.into());
        let cancel = Some(Arc::new(AtomicBool::new(false)));
        if let Some(j) = self.list.iter_mut().find(|j| j.id == id) {
            j.cancel = cancel.clone();
        }
        let _ = self.queue.send((id, Box::new(work), cancel));
        id
    }

    /// Run a job now on a thread of its own: for work that only reads (inspecting an ISO, looking for games).
    pub fn spawn(&mut self, title: impl Into<String>, work: impl FnOnce(&Ctx) -> Result<String, String> + Send + 'static) -> usize {
        self.spawn_with(title, None, work)
    }

    /// For what isn't a job, and only tells the window something.
    pub fn ctx(&self) -> Ctx {
        Ctx { id: usize::MAX, tx: self.tx.clone(), wake: self.wake.clone(), cancel: None }
    }

    /// As spawn, for a job the player can cancel: it looks at Ctx::cancelled.
    pub fn spawn_cancellable(&mut self, title: impl Into<String>, work: impl FnOnce(&Ctx) -> Result<String, String> + Send + 'static) -> usize {
        self.spawn_with(title, Some(Arc::new(AtomicBool::new(false))), work)
    }

    fn spawn_with(&mut self, title: impl Into<String>, cancel: Option<Arc<AtomicBool>>,
                  work: impl FnOnce(&Ctx) -> Result<String, String> + Send + 'static) -> usize {
        let id = self.add(title.into());
        if let Some(j) = self.list.iter_mut().find(|j| j.id == id) {
            j.cancel = cancel.clone();
        }
        let ctx = Ctx { id, tx: self.tx.clone(), wake: self.wake.clone(), cancel };
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&ctx)))
                .unwrap_or_else(|_| Err(t!("the job stopped unexpectedly (a bug in Pogue)").into()));
            ctx.send(Event::Finished(r));
        });
        id
    }

    fn add(&mut self, title: String) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.list.push(Job { id, title, lines: Vec::new(), step: t!("Waiting for the jobs before it").into(), progress: None, stage: 0,
                             warnings: Vec::new(), state: JobState::Queued, cancel: None });
        // keep the last 20
        let excess = self.list.len().saturating_sub(20);
        if excess > 0 {
            let mut removed = 0;
            self.list.retain(|j| {
                let drop = removed < excess && matches!(j.state, JobState::Done(_) | JobState::Failed(_));
                if drop { removed += 1; }
                !drop
            });
        }
        id
    }

    /// Apply events from the jobs; returns the UI events, each with its job, and the jobs that just finished.
    pub fn poll(&mut self) -> (Vec<(usize, UiEvent)>, Vec<(String, Result<String, String>)>) {
        let mut ui = Vec::new();
        let mut finished = Vec::new();
        while let Ok((id, e)) = self.rx.try_recv() {
            let Some(job) = self.list.iter_mut().find(|j| j.id == id) else {
                // (of what isn't a job: `ctx`)
                if let Event::Ui(u) = e {
                    ui.push((id, u));
                }
                continue;
            };
            if job.state == JobState::Queued {
                job.state = JobState::Running;
            }
            match e {
                Event::Line(l) => {
                    job.lines.push(l);
                    if job.lines.len() > 5000 {
                        job.lines.drain(..1000);
                    }
                }
                Event::Step(s) => job.step = s,
                Event::Progress(p) => job.progress = p,
                Event::Stage(n) => job.stage = n,
                Event::Warning(w) => job.warnings.push(w),
                Event::Ui(u) => ui.push((id, u)),
                Event::Finished(r) => {
                    job.progress = None;
                    match &r {
                        Ok(m) => {
                            job.step = m.clone();
                            job.state = JobState::Done(m.clone());
                        }
                        Err(m) => {
                            job.lines.push(format!("error: {m}"));
                            job.step = m.clone();
                            job.state = JobState::Failed(m.clone());
                        }
                    }
                    finished.push((job.title.clone(), r));
                }
            }
        }
        (ui, finished)
    }

    /// Ask a cancellable job to stop.
    pub fn cancel(&self, id: usize) {
        if let Some(c) = self.list.iter().find(|j| j.id == id).and_then(|j| j.cancel.as_ref()) {
            c.store(true, Ordering::SeqCst);
        }
    }

    pub fn busy(&self) -> bool {
        self.list.iter().any(|j| matches!(j.state, JobState::Queued | JobState::Running))
    }

    pub fn current(&self) -> Option<&Job> {
        self.list.iter().find(|j| j.state == JobState::Running).or_else(|| self.list.iter().find(|j| j.state == JobState::Queued))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl() {
        assert_eq!(curl_progress("######                     42.0%"), Some(0.42));
        assert_eq!(curl_progress("  100.0%"), Some(1.0));
        assert_eq!(curl_progress("==> Downloading 50%"), None);
    }
}
