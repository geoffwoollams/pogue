//! Colours that read well in both the light and the dark theme.
use super::Level;
use eframe::egui::{Color32, Ui};

fn pick(ui: &Ui, dark: Color32, light: Color32) -> Color32 {
    if ui.visuals().dark_mode { dark } else { light }
}
pub fn red(ui: &Ui) -> Color32 {
    pick(ui, Color32::LIGHT_RED, Color32::from_rgb(180, 30, 30))
}
pub fn warn(ui: &Ui) -> Color32 {
    pick(ui, Color32::from_rgb(230, 190, 80), Color32::from_rgb(150, 100, 0))
}
pub fn ok(ui: &Ui) -> Color32 {
    pick(ui, Color32::from_rgb(110, 210, 120), Color32::from_rgb(30, 130, 50))
}
pub fn accent(ui: &Ui) -> Color32 {
    pick(ui, Color32::from_rgb(140, 190, 240), Color32::from_rgb(30, 90, 170))
}
pub fn log_text(ui: &Ui) -> Color32 {
    pick(ui, Color32::from_gray(190), Color32::from_gray(50))
}
pub fn tile(ui: &Ui) -> Color32 {
    pick(ui, Color32::from_gray(52), Color32::from_gray(205))
}
/// A notice's fill, its outline and its text.
pub fn banner(ui: &Ui, level: Level) -> (Color32, Color32, Color32) {
    match (ui.visuals().dark_mode, level) {
        (true, Level::Info) => (Color32::from_rgb(32, 70, 120), Color32::from_rgb(70, 120, 190), Color32::from_gray(245)),
        (true, Level::Warning) => (Color32::from_rgb(110, 80, 12), Color32::from_rgb(190, 145, 40), Color32::from_gray(250)),
        (true, Level::Error) => (Color32::from_rgb(128, 34, 34), Color32::from_rgb(200, 80, 80), Color32::from_gray(250)),
        (true, Level::Success) => (Color32::from_rgb(28, 96, 48), Color32::from_rgb(70, 165, 95), Color32::from_gray(250)),
        (false, Level::Info) => (Color32::from_rgb(208, 226, 250), Color32::from_rgb(120, 160, 220), Color32::from_gray(15)),
        (false, Level::Warning) => (Color32::from_rgb(252, 232, 176), Color32::from_rgb(210, 165, 60), Color32::from_gray(15)),
        (false, Level::Error) => (Color32::from_rgb(250, 206, 206), Color32::from_rgb(215, 110, 110), Color32::from_gray(15)),
        (false, Level::Success) => (Color32::from_rgb(204, 240, 212), Color32::from_rgb(95, 180, 115), Color32::from_gray(15)),
    }
}
/// Secondary text (hints, paths, statuses): quieter than the main text but still easy to read, unlike egui's own weak
/// text, which fades most of the way into the background.
pub fn dim(ui: &Ui) -> Color32 {
    pick(ui, Color32::from_gray(178), Color32::from_gray(82))
}

/// `ui.dim(text)`: a label in the `dim` colour, in place of `ui.weak`.
pub trait Dim {
    fn dim(&mut self, text: impl Into<eframe::egui::RichText>) -> eframe::egui::Response;
}

impl Dim for Ui {
    fn dim(&mut self, text: impl Into<eframe::egui::RichText>) -> eframe::egui::Response {
        let c = dim(self);
        self.label(text.into().color(c))
    }
}

/// `.roomy()`: a text field as tall as the buttons (egui's are cramped), with room around its text.
pub trait Roomy {
    fn roomy(self) -> Self;
}

impl Roomy for eframe::egui::TextEdit<'_> {
    fn roomy(self) -> Self {
        self.margin(eframe::egui::Margin::symmetric(8, 7)).min_size(eframe::egui::vec2(0.0, 32.0)).vertical_align(eframe::egui::Align::Center)
    }
}
