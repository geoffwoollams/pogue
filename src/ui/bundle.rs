//! .pogue bundles in the window: games picked in the library (Ctrl+click) exported into one, and a bundle opened or
//! dropped on the window listed for adding (crate::bundle does the work).
use super::notes::About;
use super::dialogs::Outcome;
use super::fonts::Weight;
use super::{Dim, Gui, Level, Pick, Roomy};
use crate::util;
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};

impl Gui {
    /// The games a bundle is made of: those picked with Ctrl+click when this one is among them, else this one.
    pub(super) fn bundle_ids(&self, id: &str) -> Vec<String> {
        let picked: Vec<String> = self.picked.iter()
            .filter(|p| self.apps.iter().any(|a| &a.id() == *p && crate::bundle::can_export(a))).cloned().collect();
        if picked.len() > 1 && picked.iter().any(|p| p == id) { picked } else { vec![id.to_string()] }
    }

    /// Ask where the bundle goes.
    pub(super) fn ask_bundle_file(&mut self, ids: Vec<String>) {
        let name = match ids.as_slice() {
            [one] => self.apps.iter().find(|a| &a.id() == one).map(|a| self.title_of(a)).unwrap_or_else(|| "Games".into()), // not translated: a file name
            _ => format!("{} games", ids.len()), // not translated: a file name
        };
        let file_name = format!("{}.{}", name.replace(['/', '\\', ':'], " ").trim(), crate::bundle::EXTENSION);
        self.pick(Pick::SaveBundle { ids, file_name });
    }

    pub(super) fn export_bundle(&mut self, ids: &[String], dest: PathBuf) {
        let apps: Vec<crate::apps::App> = ids.iter().filter_map(|id| self.apps.iter().find(|a| &a.id() == id).cloned()).collect();
        if apps.is_empty() {
            return;
        }
        let dest = if dest.extension().is_some_and(|e| e.eq_ignore_ascii_case(crate::bundle::EXTENSION)) {
            dest
        } else {
            let mut s = dest.into_os_string();
            s.push(".");
            s.push(crate::bundle::EXTENSION);
            PathBuf::from(s)
        };
        let title = match apps.as_slice() {
            [a] => t!("Saving {title} as a .pogue bundle", title = self.title_of(a)),
            _ => tn!(apps.len(), "Saving {n} game as a .pogue bundle", "Saving {n} games as a .pogue bundle"),
        };
        let rt = self.rt.clone();
        self.jobs.spawn(title, move |ctx| crate::bundle::export(ctx, &rt, &apps, &dest, crate::bundle::Options::BUNDLE));
        self.picked.clear();
    }

    /// A bundle opened or dropped: its games listed for adding.
    pub(super) fn open_bundle(&mut self, path: PathBuf) {
        match crate::bundle::read(&path) {
            Ok(manifest) if manifest.games.is_empty() => self.banner(About::File(path.clone()), Level::Warning, t!("{file} has no games in it.", file = path.display())),
            Ok(manifest) => {
                let rows = manifest.games.iter().map(|g| (true, g.title.clone())).collect();
                self.ask(super::dialogs::Dialog::ImportBundle { path, manifest, rows, launcher: self.settings.install_launcher });
            }
            Err(e) => self.banner(About::File(path.clone()), Level::Error, e),
        }
    }

    pub(super) fn import_bundle_dialog(&mut self, ui: &mut egui::Ui, path: &Path, m: &crate::bundle::Manifest, rows: &mut [(bool, String)],
                                       launcher: &mut bool) -> Outcome {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        ui.heading(t!("Add the games in {name}", name));
        ui.label(t!("Each comes with its name, pictures, options and controller layout as it was set up. Games installed in Wine \
                  go back into Pogue's own prefix; the others into a folder of their own in {folder}.", folder = util::short(&self.settings.games_dir())));
        if !m.made_by.is_empty() {
            ui.dim(t!("Made by {who}.", who = m.made_by));
        }
        let games = self.settings.games_dir();
        let set_up: Vec<String> = self.apps.iter().filter(|a| a.is_uwp()).map(|a| a.name.clone()).collect();
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(380.0).show(ui, |ui| super::in_view(ui, |ui| {
            for (i, (g, (on, title))) in m.games.iter().zip(rows.iter_mut()).enumerate() {
                ui.push_id(i, |ui| {
                    let here = g.kind == "store" && set_up.iter().any(|n| Some(n) == g.package.as_ref());
                    if here {
                        *on = false;
                    }
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!here, |ui| super::check(ui, on, ""));
                        let edit = ui.add_enabled(*on, egui::TextEdit::singleline(title).desired_width(440.0).roomy());
                        super::text_nav(ui, &edit, title);
                    });
                    ui.indent("about", |ui| {
                        let (kind, size) = (crate::i18n::tr(g.kind_label()), util::human_size(g.size));
                        let about = if here {
                            t!("{kind}, {size}: set up here already", kind, size)
                        } else {
                            match g.folder.and_then(|f| m.folders.get(f)).map(|f| (&f.drive_c, &f.name)) {
                                Some((Some(c), _)) => t!("{kind}, {size}, into {folder}", kind, size, folder = format!("C:\\{}", c.replace('/', "\\"))),
                                Some((None, name)) => t!("{kind}, {size}, into {folder}", kind, size, folder = util::short(&crate::gamesdir::place(&games, g.place(None)).join(name))),
                                None => t!("{kind}, {size}", kind, size),
                            }
                        };
                        ui.dim(about);
                    });
                    ui.add_space(4.0);
                });
            }
        }));
        super::check(ui, launcher, t!("Add launchers to the applications menu"));
        ui.add_space(8.0);
        let can = self.rt.installed();
        if !can {
            ui.colored_label(super::theme::warn(ui), t!("wine-pogue is still being set up: this works once it's ready."));
        }
        let picked: Vec<(String, String)> = m.games.iter().zip(rows.iter())
            .filter(|(_, (on, t))| *on && !t.trim().is_empty()).map(|(g, (_, t))| (g.id.clone(), t.trim().to_string())).collect();
        // a folder several games share counts once
        let mut folders = std::collections::BTreeSet::new();
        let size: u64 = m.games.iter().filter(|g| picked.iter().any(|(id, _)| id == &g.id)).map(|g| {
            let shared = g.folder.and_then(|f| m.folders.get(f).map(|x| (f, x.size)));
            match shared {
                Some((f, folder_size)) if !folders.insert(f) => g.size.saturating_sub(folder_size),
                _ => g.size,
            }
        }).sum();
        ui.horizontal(|ui| {
            let label = tn!(picked.len(), "Add {n} game ({size})", "Add {n} games ({size})", size = util::human_size(size));
            if ui.add_enabled(can && !picked.is_empty(), egui::Button::new(RichText::new(label).bold())).clicked() {
                self.settings.install_launcher = *launcher;
                self.settings.save();
                let req = crate::bundle::Import { path: path.to_path_buf(), games: picked.clone(), launcher: *launcher, set_up: set_up.clone() };
                let rt = self.rt.clone();
                self.jobs.queue(t!("Adding the games in {name}", name), move |ctx| crate::bundle::import(ctx, &rt, req));
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }
}
