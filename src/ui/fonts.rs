//! The app's typeface, Inter (SIL Open Font License, fonts/OFL.txt), built in, in a weight for each role: body text,
//! buttons and game names, emphasised text, and large titles. Symbols and other scripts come from egui's own fonts.
use eframe::egui::{self, FontFamily, RichText};
use std::sync::Arc;

const MEDIUM: &[u8] = include_bytes!("../../fonts/Inter_18pt-Medium.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../fonts/Inter_18pt-SemiBold.ttf");
const BOLD: &[u8] = include_bytes!("../../fonts/Inter_18pt-Bold.ttf");
// the display cut, drawn tighter, for titles
const TITLE_BOLD: &[u8] = include_bytes!("../../fonts/Inter_24pt-Bold.ttf");

const ROLE_MEDIUM: &str = "medium";
const ROLE_STRONG: &str = "strong";
const ROLE_TITLE: &str = "title";

/// The weights for body text, buttons and game names, emphasis, and titles: on the heavy side, for reading on colour.
const WEIGHTS: [(&str, &[u8]); 4] = [("medium", MEDIUM), ("semibold", SEMIBOLD), ("bold", BOLD), ("title-bold", TITLE_BOLD)];

pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let [body, medium, strong, title] = WEIGHTS;
    for (family, (name, data)) in [(FontFamily::Proportional, body), (FontFamily::Name(ROLE_MEDIUM.into()), medium),
                                   (FontFamily::Name(ROLE_STRONG.into()), strong), (FontFamily::Name(ROLE_TITLE.into()), title)] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(data)));
        let mut chain = vec![name.to_string()];
        chain.extend(fallback.iter().cloned());
        fonts.families.insert(family, chain);
    }
    // egui's monospace stays, with Inter after it for anything it lacks
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        if let Some(f) = s.text_styles.get_mut(&egui::TextStyle::Button) {
            f.family = medium_family();
        }
        if let Some(f) = s.text_styles.get_mut(&egui::TextStyle::Heading) {
            f.family = title_family();
        }
    });
}

pub fn medium_family() -> FontFamily {
    FontFamily::Name(ROLE_MEDIUM.into())
}
pub fn strong_family() -> FontFamily {
    FontFamily::Name(ROLE_STRONG.into())
}
pub fn title_family() -> FontFamily {
    FontFamily::Name(ROLE_TITLE.into())
}

/// Text and buttons in this ui in the medium weight (notices).
pub fn use_medium(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    for s in [egui::TextStyle::Body, egui::TextStyle::Button] {
        if let Some(f) = style.text_styles.get_mut(&s) {
            f.family = medium_family();
        }
    }
}

/// Weights for a piece of text: `.strong()` only brightens it.
pub trait Weight {
    /// Brighter and heavier.
    fn bold(self) -> Self;
    /// A large title's weight, in the display cut.
    fn title(self) -> Self;
}

impl Weight for RichText {
    fn bold(self) -> Self {
        self.strong().family(strong_family())
    }
    fn title(self) -> Self {
        self.strong().family(title_family())
    }
}
