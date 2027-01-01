//! The other runners for Windows games (runners.rs): downloading, updating and removing them in Settings, and choosing one for
//! a game.
use super::notes::About;
use super::theme::Listed;
use super::fonts::Weight;
use super::{theme, Dim, Gui};
use crate::jobs::JobState;
use crate::runners::{self, Family};
use crate::util;
use crate::wingames::{self, Runner};
use eframe::egui::{self, RichText};

/// What is here of a runner, as of lately (each of these reads the list of what is installed).
#[derive(Clone)]
struct Here {
    installed: bool,
    version: Option<String>,
    /// About how much there is to download.
    size: u64,
}

fn here(ctx: &egui::Context, f: Family) -> Here {
    super::lately(ctx, ("family", f as usize), || Here { installed: f.installed(), version: f.version(), size: f.size() })
}

#[derive(Default)]
pub(super) struct RunnersUi {
    jobs: [Option<usize>; Family::ALL.len()],
    /// Those with an update that waits for the player.
    pub(super) available: Vec<Family>,
    /// Asked whether it is to go, and how many games use it.
    removing: Option<(Family, usize)>,
}

fn about(f: Family) -> &'static str {
    match f {
        Family::Wine => t!("Wine as its makers release it, without what wine-pogue adds. It has no .NET, and Direct3D goes through OpenGL, which is slower in many games."),
        Family::GeProton => t!("GloriousEggroll's Proton, with fixes for many games and Direct3D on Vulkan. The Steam Linux Runtime it needs comes with it; Steam isn't needed."),
    }
}

/// What doesn't work with any of them.
fn limits() -> &'static str {
    t!("Pogue's menu in the game and its title bar are wine-pogue's: they aren't there with another runner. The game's files and saved files stay the same with each of them, \
        but settings a game keeps in the Windows registry are kept apart.")
}

impl Gui {
    fn runner_job(&self, f: Family) -> Option<&crate::jobs::Job> {
        let id = self.runners.jobs[f as usize]?;
        self.jobs.list.iter().find(|j| j.id == id && matches!(j.state, JobState::Queued | JobState::Running))
    }

    /// Download it, or its newer version.
    pub(super) fn runner_set_up(&mut self, f: Family) {
        if self.runner_job(f).is_some() {
            return;
        }
        let title = if f.installed() { t!("Updating {runner}", runner = f.name()) } else { t!("Downloading {runner}", runner = f.name()) };
        let update = f.installed();
        let id = self.jobs.spawn_cancellable(title, move |ctx| runners::set_up(ctx, f));
        self.runners.jobs[f as usize] = Some(id);
        self.runners.available.retain(|a| *a != f);
        self.withdraw(&About::update(f.name()));
        if update {
            self.show_update(|r| r.runners[f as usize] = Some(id));
        }
    }

    pub(super) fn runners_settings(&mut self, ui: &mut egui::Ui) {
        if !runners::exist_here() {
            return;
        }
        super::theme::headline(ui, t!("Other runners for Windows games"));
        ui.dim(if self.settings.ge_proton_by_default {
            t!("New Windows games run with GE-Proton, as set under Advanced, unless you choose another runner in a game's options. Store apps, DOS and Windows 3.x games always run with wine-pogue.")
        } else {
            t!("Windows games run with wine-pogue unless you choose another runner in a game's options. Store apps, DOS and Windows 3.x games always run with wine-pogue.")
        });
        for f in Family::ALL {
            ui.add_space(4.0);
            let Here { version, size, .. } = here(ui.ctx(), f);
            let busy = self.runner_job(f).map(|j| (j.progress, j.step.clone()));
            let (mut get, mut ask) = (false, false);
            ui.horizontal_wrapped(|ui| {
                let name = version.as_ref().map(|v| if v.starts_with(|c: char| c.is_ascii_digit()) { format!("{} {v}", f.name()) } else { format!("{}{v}", f.name()) });
                ui.label(RichText::new(name.unwrap_or_else(|| f.name().into())).bold());
                match (&busy, &version) {
                    (Some((far, step)), _) => {
                        super::shade::turning(ui, None);
                        ui.dim(match far {
                            Some(p) => t!("{step}: {percent}%", step, percent = (p * 100.0) as u32),
                            None => step.clone(),
                        });
                    }
                    (None, None) => get = ui.button(t!("Download ({size})", size = util::human_size(size))).on_hover_text(t!("It takes about {size} on the disk", size = util::human_size(f.disk()))).clicked(),
                    (None, Some(_)) => {
                        if self.runners.available.contains(&f) {
                            get = ui.button(t!("Update")).clicked();
                        }
                        ask = ui.button(t!("Remove")).clicked();
                    }
                }
            });
            ui.dim(about(f));
            if get {
                self.runner_set_up(f);
            }
            if ask {
                self.runners.removing = Some((f, runners::games_of(f)));
            }
            // (it would be fetched again)
            let default = f == Family::GeProton && self.settings.ge_proton_by_default;
            if let Some((_, games)) = self.runners.removing.filter(|(r, _)| *r == f) {
                if version.is_none() || busy.is_some() {
                    self.runners.removing = None;
                    continue;
                }
                ui.colored_label(theme::warn(ui), match games {
                    0 => t!("Remove {runner} from this computer? No game uses it.", runner = f.name()),
                    n => tn!(n as u64, "Remove {runner} from this computer? {n} game uses it, and runs with wine-pogue from then on.",
                             "Remove {runner} from this computer? {n} games use it, and run with wine-pogue from then on.", runner = f.name()),
                });
                if default {
                    ui.colored_label(theme::warn(ui), t!("New Windows games run with wine-pogue again too: \"Default win32 games to use GE-Proton runner\" is switched off with it."));
                }
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(t!("Remove")).color(theme::red(ui))).clicked() {
                        self.runners.removing = None;
                        if default {
                            self.settings.ge_proton_by_default = false;
                            self.settings.save();
                        }
                        self.jobs.queue(t!("Removing {runner}", runner = f.name()), move |_| runners::remove(f));
                    }
                    if ui.button(t!("Cancel")).clicked() {
                        self.runners.removing = None;
                    }
                });
            }
        }
        ui.add_space(4.0);
        ui.dim(limits());
    }
}

impl Gui {
    /// GE-Proton as the default: ticked, it is downloaded. Without the internet games go on with wine-pogue until it is here.
    pub(super) fn default_runner_settings(&mut self, ui: &mut egui::Ui) {
        if !runners::exist_here() {
            return;
        }
        let f = Family::GeProton;
        let mut hint = t!("Ordinary Windows games, 32-bit and 64-bit, that have no runner chosen in their options and haven't been started yet. Those you have played stay on the \
                           runner they have, and what is installed from a disc image begins with wine-pogue. Store apps, DOS and Windows 3.x games always run with wine-pogue.").to_string();
        let Here { installed, size, .. } = here(ui.ctx(), f);
        if !installed {
            hint = format!("{hint}\n{}", t!("Ticking this downloads GE-Proton ({size}).", size = util::human_size(size)));
        }
        if super::check(ui, &mut self.settings.ge_proton_by_default, t!("Default win32 games to use GE-Proton runner")).on_hover_text(hint).changed() {
            self.settings.save();
            if self.settings.ge_proton_by_default && !installed {
                self.runner_set_up(f);
            }
        }
        if self.settings.ge_proton_by_default && !installed {
            let line = match self.runner_job(f).map(|j| (j.progress, j.step.clone())) {
                Some((Some(p), step)) => t!("{step}: {percent}%", step, percent = (p * 100.0) as u32),
                Some((None, step)) => step,
                None => t!("GE-Proton isn't here yet: games run with wine-pogue. Pogue tries again when it next looks for updates.").into(),
            };
            ui.dim(line);
        }
    }

    /// A game starts that would have begun on the default runner, were it here: it is looked for again, without a word when
    /// there is no internet.
    pub(super) fn default_runner_wanted(&mut self, f: Family) {
        if crate::arcade::is_on() || self.runner_job(f).is_some() {
            return;
        }
        let (checks, wake) = (self.checks.clone(), self.wake());
        std::thread::spawn(move || {
            if runners::online_list().is_ok() {
                checks.lock().unwrap().runners.push(f);
                wake();
            }
        });
    }
}

/// Which runner a Windows game has, and what the default is for it. The one that is to be downloaded, if the player asks for that
/// here.
pub(super) fn choice(ui: &mut egui::Ui, runner: &mut Runner, default: Runner, windows: bool) -> Option<Family> {
    let umu = wingames::umu().is_some();
    let others = windows && runners::exist_here();
    if !umu && !others && matches!(*runner, Runner::WinePogue | Runner::Default) {
        return None;
    }
    let label = |r: Runner| match r {
        Runner::Default => t!("Default ({runner})", runner = crate::i18n::tr(default.label())),
        r => crate::i18n::tr(r.label()).to_string(),
    };
    let tip = t!("wine-pogue's Wine comes with Pogue, and suits most games. Another one can help with a game that doesn't run well on it.");
    theme::named(ui, t!("Run it with"), tip, |ui| {
        egui::ComboBox::from_id_salt("runner").selected_text(label(*runner)).width(theme::full(ui)).list(ui, |ui| {
            let mut all = vec![Runner::Default, Runner::WinePogue];
            all.extend(Family::ALL.into_iter().filter(|_| others).map(Runner::Other));
            if umu || *runner == Runner::Umu {
                all.push(Runner::Umu);
            }
            for r in all {
                ui.selectable_value(runner, r, label(r));
            }
        });
    });
    let f = if *runner == Runner::Default { default } else { *runner }.family().filter(|_| others)?;
    ui.dim(limits());
    if f == Family::Wine {
        ui.dim(about(f));
    }
    let Here { installed, size, .. } = here(ui.ctx(), f);
    if installed {
        return None;
    }
    ui.colored_label(theme::warn(ui), t!("{runner} isn't on this computer: until it is, the game runs with wine-pogue's Wine.", runner = f.name()));
    ui.button(t!("Download ({size})", size = util::human_size(size))).clicked().then_some(f)
}
