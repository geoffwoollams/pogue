//! The other runners for Windows games (runners.rs): downloading, updating and removing them in Settings, and choosing one for
//! a game.
use super::fonts::Weight;
use super::{theme, Dim, Gui};
use crate::jobs::JobState;
use crate::runners::{self, Family};
use crate::util;
use crate::wingames::{self, Runner};
use eframe::egui::{self, RichText};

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
        self.runners.jobs[f as usize] = Some(self.jobs.spawn_cancellable(title, move |ctx| runners::set_up(ctx, f)));
        self.runners.available.retain(|a| *a != f);
    }

    pub(super) fn runners_settings(&mut self, ui: &mut egui::Ui) {
        if !runners::exist_here() {
            return;
        }
        ui.label(RichText::new(t!("Other runners for Windows games")).bold());
        ui.dim(t!("Windows games run with wine-pogue unless you choose another runner in a game's options. Store apps, DOS and Windows 3.x games always run with wine-pogue."));
        for f in Family::ALL {
            ui.add_space(4.0);
            let version = f.version();
            let busy = self.runner_job(f).map(|j| (j.progress, j.step.clone()));
            let (mut get, mut ask) = (false, false);
            ui.horizontal_wrapped(|ui| {
                let name = version.as_ref().map(|v| if v.starts_with(|c: char| c.is_ascii_digit()) { format!("{} {v}", f.name()) } else { format!("{}{v}", f.name()) });
                ui.label(RichText::new(name.unwrap_or_else(|| f.name().into())).bold());
                match (&busy, &version) {
                    (Some((far, step)), _) => {
                        ui.spinner();
                        ui.dim(match far {
                            Some(p) => t!("{step}: {percent}%", step, percent = (p * 100.0) as u32),
                            None => step.clone(),
                        });
                    }
                    (None, None) => get = ui.button(t!("Download ({size})", size = util::human_size(f.size()))).on_hover_text(t!("It takes about {size} on the disk", size = util::human_size(f.disk()))).clicked(),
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
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(t!("Remove")).color(theme::red(ui))).clicked() {
                        self.runners.removing = None;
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

/// Which runner a Windows game has. The one that is to be downloaded, if the player asks for that here.
pub(super) fn choice(ui: &mut egui::Ui, runner: &mut Runner, windows: bool) -> Option<Family> {
    let umu = wingames::umu().is_some();
    let others = windows && runners::exist_here();
    if !umu && !others && *runner == Runner::WinePogue {
        return None;
    }
    ui.horizontal(|ui| {
        ui.label(t!("Run it with"));
        egui::ComboBox::from_id_salt("runner").selected_text(crate::i18n::tr(runner.label())).width(200.0).show_ui(ui, |ui| {
            let mut all = vec![Runner::WinePogue];
            all.extend(Family::ALL.into_iter().filter(|_| others).map(Runner::Other));
            if umu || *runner == Runner::Umu {
                all.push(Runner::Umu);
            }
            for r in all {
                ui.selectable_value(runner, r, crate::i18n::tr(r.label()));
            }
        });
    }).response.on_hover_text(t!("wine-pogue's Wine comes with Pogue, and suits most games. Another one can help with a game that doesn't run well on it."));
    let f = runner.family().filter(|_| others)?;
    ui.dim(limits());
    if f == Family::Wine {
        ui.dim(about(f));
    }
    if f.installed() {
        return None;
    }
    ui.colored_label(theme::warn(ui), t!("{runner} isn't on this computer: until it is, the game runs with wine-pogue's Wine.", runner = f.name()));
    ui.button(t!("Download ({size})", size = util::human_size(f.size()))).clicked().then_some(f)
}
