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
pub fn banner(ui: &Ui, level: Level) -> Color32 {
    match (ui.visuals().dark_mode, level) {
        (true, Level::Info) => Color32::from_rgb(34, 52, 72),
        (true, Level::Warning) => Color32::from_rgb(82, 64, 20),
        (true, Level::Error) => Color32::from_rgb(96, 30, 30),
        (false, Level::Info) => Color32::from_rgb(214, 230, 248),
        (false, Level::Warning) => Color32::from_rgb(252, 238, 196),
        (false, Level::Error) => Color32::from_rgb(250, 214, 214),
    }
}
