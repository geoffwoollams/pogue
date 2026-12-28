//! The Location settings: the place games get as their location, found when Pogue starts while there is none, or
//! searched for and chosen.
use super::fonts::Weight;
use super::{Dim, Roomy};
use super::Gui;
use crate::location::{self, Location};
use eframe::egui::{self, RichText};
use std::sync::mpsc;

enum Msg {
    /// A detection finished: what it found, and whether it ran by itself at start.
    Detected(Result<Location, String>, bool),
    Found(Result<Vec<Location>, String>),
}

#[derive(Default)]
pub(super) struct LocationUi {
    rx: Option<mpsc::Receiver<Msg>>,
    tx: Option<mpsc::Sender<Msg>>,
    detecting: bool,
    searching: bool,
    query: String,
    results: Vec<Location>,
    error: Option<String>,
}

impl Gui {
    fn location_sender(&mut self) -> mpsc::Sender<Msg> {
        if self.location.tx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.location.tx = Some(tx);
            self.location.rx = Some(rx);
        }
        self.location.tx.clone().unwrap()
    }

    /// Looks for the player's location in the background. `auto`: as Pogue starts, used only if there is still none
    /// and the player hasn't cleared it meanwhile.
    pub(super) fn location_detect(&mut self, auto: bool) {
        if self.location.detecting {
            return;
        }
        self.location.detecting = true;
        self.location.error = None;
        let tx = self.location_sender();
        let wake = self.wake();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Detected(location::detect(), auto));
            wake();
        });
    }

    /// At start: finds the location when there is none and the player hasn't cleared it.
    pub(super) fn location_at_start(&mut self) {
        if self.settings.location.is_none() && !self.settings.location_cleared {
            self.location_detect(true);
        }
    }

    /// Applies what the background lookups brought.
    pub(super) fn location_poll(&mut self) {
        let Some(rx) = &self.location.rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Detected(r, auto) => {
                    self.location.detecting = false;
                    match r {
                        Ok(l) if !auto || (self.settings.location.is_none() && !self.settings.location_cleared) => {
                            self.settings.location = Some(l);
                            self.settings.location_cleared = false;
                            self.settings.save();
                        }
                        Ok(_) => {}
                        Err(e) => {
                            eprintln!("location: {e}");
                            self.location.error = Some(t!("Pogue couldn't find your location: {e}", e));
                        }
                    }
                }
                Msg::Found(r) => {
                    self.location.searching = false;
                    match r {
                        Ok(v) if v.is_empty() => self.location.error = Some(t!("No place of that name was found.").into()),
                        Ok(v) => self.location.results = v,
                        Err(e) => self.location.error = Some(t!("The search didn't work: {e}", e)),
                    }
                }
            }
        }
    }

    fn location_search(&mut self) {
        let q = self.location.query.trim().to_string();
        if q.is_empty() || self.location.searching {
            return;
        }
        self.location.searching = true;
        self.location.error = None;
        self.location.results.clear();
        let tx = self.location_sender();
        let wake = self.wake();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Found(location::search(&q)));
            wake();
        });
    }

    /// Settings > General > Location.
    pub(super) fn location_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(t!("Location")).bold());
        match &self.settings.location {
            Some(l) => {
                ui.label(t!("Games that ask where you are get {place}", place = l.name));
                ui.dim(format!("{:.4}, {:.4}, {}", l.lat, l.lon, l.how()));
            }
            None if self.location.detecting => {
                ui.label(t!("Finding your location…"));
            }
            None => {
                ui.label(t!("None: games are told location is turned off."));
            }
        }
        ui.horizontal(|ui| {
            let find = ui.add_enabled(!self.location.detecting, egui::Button::new(t!("Find my location")))
                .on_hover_text(t!("Asks your desktop's location service, or else beaconDB, from the Wi-Fi networks around \
                                (or your internet address)"));
            if find.clicked() {
                self.location_detect(false);
            }
            if self.location.detecting {
                super::shade::turning(ui, None);
            }
            let clear = ui.add_enabled(self.settings.location.is_some(), egui::Button::new(t!("Clear")))
                .on_hover_text(t!("Games are told location is turned off, and Pogue doesn't look for it again"));
            if clear.clicked() {
                self.settings.location = None;
                self.settings.location_cleared = true;
                self.settings.save();
            }
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.location.query).desired_width(260.0)
                .hint_text(t!("Or choose a town or city")).roomy());
            super::text_nav(ui, &r, &self.location.query);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let search = ui.add_enabled(!self.location.searching && !self.location.query.trim().is_empty(), egui::Button::new(t!("Search")));
            if enter || search.clicked() {
                self.location_search();
            }
            if self.location.searching {
                super::shade::turning(ui, None);
            }
        });
        let mut chosen = None;
        for (i, l) in self.location.results.iter().enumerate() {
            if ui.selectable_label(false, &l.name).clicked() {
                chosen = Some(i);
            }
        }
        if let Some(i) = chosen {
            let l = self.location.results.remove(i);
            self.settings.location = Some(l);
            self.settings.location_cleared = false;
            self.location.results.clear();
            self.location.query.clear();
            self.settings.save();
        }
        if let Some(e) = &self.location.error {
            ui.colored_label(ui.visuals().warn_fg_color, e);
        }
        ui.dim(t!("Found when Pogue starts while there is none: by your desktop's location service, or else by beaconDB from the \
                Wi-Fi networks around (or your internet address, which is less precise). Place names and the search come from \
                OpenStreetMap. Used from each game's next start."));
    }
}
