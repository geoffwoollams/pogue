//! The look: every colour, size and distance of the windows is here, for the light and the dark theme.
use super::Level;
use eframe::egui::{self, vec2, Color32, CornerRadius, Margin, RichText, Stroke, Ui, WidgetText};

const fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// The colours of a theme.
pub struct Palette {
    pub text: Color32,
    /// Names, titles and what is emphasised.
    pub strong: Color32,
    /// Hints, paths and statuses: quieter, and still easy to read.
    pub dim: Color32,
    pub window: Color32,
    /// Inside a text field.
    pub field: Color32,
    /// Under a scroll bar's handle, and what a progress bar hasn't filled yet.
    pub groove: Color32,
    /// A game's card, or a group of settings, on the window.
    pub card: Color32,
    /// The top bar.
    pub bar: Color32,
    /// The frame and the glow of the game that is selected.
    pub selected: Color32,
    /// Where a picture goes that isn't there.
    pub tile: Color32,
    pub line: Color32,
    pub button: Color32,
    pub hover: Color32,
    /// What is chosen, and the text on it.
    pub chosen: Color32,
    pub on_chosen: Color32,
    /// Ticks, progress, and the edge of a text field in use.
    pub accent: Color32,
    /// Edges of tick boxes, scroll bars and sliders.
    pub edge: Color32,
    pub link: Color32,
    pub red: Color32,
    pub warn: Color32,
    pub ok: Color32,
    /// How letters' edges are drawn (epaint's text gamma): dark letters on light need less than light ones on dark.
    pub letters: f32,
}

pub const LIGHT: Palette = Palette {
    text: rgb(0x34425a), strong: rgb(0x1f2c42), dim: rgb(0x52617a), window: rgb(0xf4f7fb), field: rgb(0xffffff), groove: rgb(0xdfe6f0), card: rgb(0xfbfcfe),
    bar: rgb(0xe5ebf4), selected: rgb(0x1f63e0),
    tile: rgb(0xd3dce8), line: rgb(0xd3dce8), button: rgb(0xe4ebf4), hover: rgb(0xd5e0ee), chosen: rgb(0xcddffb), on_chosen: rgb(0x1d4fa8),
    accent: rgb(0x2f6fde), edge: rgb(0x75889f), link: rgb(0x1d4fa8), red: rgb(0xb0262b), warn: rgb(0x835400), ok: rgb(0x1c6e34), letters: 0.95,
};
pub const DARK: Palette = Palette {
    text: rgb(0xcfd9e8), strong: rgb(0xf0f5fc), dim: rgb(0x9fafc5), window: rgb(0x18202d), field: rgb(0x101722), groove: rgb(0x101722), card: rgb(0x131a26),
    bar: rgb(0x1f2a3a), selected: rgb(0x5b9cff),
    tile: rgb(0x2b3749), line: rgb(0x2f3c50), button: rgb(0x27344a), hover: rgb(0x34445e), chosen: rgb(0x264d8f), on_chosen: rgb(0xffffff),
    accent: rgb(0x3f80ee), edge: rgb(0x64789a), link: rgb(0x8fbcff), red: rgb(0xff9595), warn: rgb(0xe8c060), ok: rgb(0x7ad68c), letters: 0.7,
};

pub fn colours(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}
fn of(ui: &Ui) -> &'static Palette {
    colours(ui.visuals().dark_mode)
}

// The sizes of text: `BODY` is what everything is written in unless it says otherwise.
pub const SMALL: f32 = 12.5;
pub const NOTE: f32 = 13.5;
pub const BODY: f32 = 15.0;
pub const LARGE: f32 = 16.0;
pub const SUBTITLE: f32 = 17.5;
/// A game's name on its card.
pub const CARD_NAME: f32 = 14.0;
pub const TITLE: f32 = 19.5;
pub const HEADING: f32 = 23.0;
pub const BANNER: f32 = 26.0;
/// A code to read out.
pub const CODE: f32 = 42.0;

/// How high buttons and text fields are.
pub const HIGH: f32 = 38.0;
/// The one button a window is about: Play, Start.
pub const MAIN_HIGH: f32 = 46.0;
/// Buttons under each other, as wide as the widest needs.
pub const WIDE: f32 = 340.0;
pub const ROUND: u8 = 10;
pub const BUTTON_PAD: egui::Vec2 = vec2(15.0, 9.0);
const FIELD_PAD: Margin = Margin::symmetric(12, 9);
/// Inside a window, around everything in it, and what is left free around it on a small screen.
const DIALOG_PAD: Margin = Margin::symmetric(28, 24);
const DIALOG_EDGE: f32 = 10.0;
/// Inside a menu, a list or a tooltip, around everything in it.
const MENU_PAD: i8 = 10;
/// Inside a card or a notice.
pub const CARD_PAD: Margin = Margin::symmetric(18, 14);
/// Tick boxes and radio buttons.
const TICK: f32 = 20.0;
/// Between the name of a field or a list and what it names.
const NEAR: f32 = 5.0;
/// Above the buttons at the foot of a window.
const ABOVE_BUTTONS: f32 = 8.0;
/// The top bar: around its controls, and between them.
pub const BAR_PAD: Margin = Margin::symmetric(12, 7);
pub const BAR_GAP: f32 = 6.0;
/// Its buttons with a picture.
pub const BAR_ICON: egui::Vec2 = vec2(36.0, HIGH);

/// The contrast normal text needs with what is behind it (WCAG AA is 4.5).
pub const READS: f32 = 4.6;

pub fn red(ui: &Ui) -> Color32 {
    of(ui).red
}
pub fn warn(ui: &Ui) -> Color32 {
    of(ui).warn
}
pub fn ok(ui: &Ui) -> Color32 {
    of(ui).ok
}
/// Text and lines that point something out.
pub fn accent(ui: &Ui) -> Color32 {
    of(ui).link
}
/// What fills up.
pub fn fill(ui: &Ui) -> Color32 {
    of(ui).accent
}
pub fn log_text(ui: &Ui) -> Color32 {
    of(ui).text
}
pub fn tile(ui: &Ui) -> Color32 {
    of(ui).tile
}
pub fn card(ui: &Ui) -> Color32 {
    of(ui).card
}
/// The edge of a card on the light window: its shadow, and the line around it. `rest`: 1 for one that isn't selected, 0 for
/// one that is.
pub fn card_edge(ui: &Ui, rest: f32) -> Option<(egui::Shadow, Stroke)> {
    const SLATE: Color32 = Color32::from_rgb(0x2a, 0x3c, 0x5e);
    (!ui.visuals().dark_mode && rest > 0.0).then(|| (
        egui::Shadow { offset: [0, 2], blur: 10, spread: 0, color: SLATE.gamma_multiply(0.30 * rest) },
        Stroke::new(1.0_f32, SLATE.gamma_multiply(0.18 * rest)),
    ))
}
pub fn selected(ui: &Ui) -> Color32 {
    of(ui).selected
}
pub fn dim(ui: &Ui) -> Color32 {
    of(ui).dim
}

/// Over the picture of a game that can't be played.
pub fn veil(ui: &Ui) -> Color32 {
    of(ui).card.gamma_multiply(0.78)
}

/// The buttons that start, stop and show a game, with white text.
pub const PLAY: Color32 = rgb(0x28824a);
pub const FOCUS: Color32 = rgb(0x2a5c9a);
pub const STOP: Color32 = rgb(0x9a3434);
pub const KILL: Color32 = rgb(0xaa2828);
/// Under the pointer, the button that closes a window.
pub const CLOSE: Color32 = rgb(0xc42b1c);
/// A dot on a picture: the game runs, someone is there, someone asks.
pub const RUNS: Color32 = rgb(0x5ad26e);
pub const THERE: Color32 = rgb(0x3cb45a);
pub const ASKS: Color32 = rgb(0xc82846);

/// A notice's fill, its outline and its text.
pub fn banner(ui: &Ui, level: Level) -> (Color32, Color32, Color32) {
    banner_colours(ui.visuals().dark_mode, level)
}
fn banner_colours(dark: bool, level: Level) -> (Color32, Color32, Color32) {
    let (fill, edge) = match (dark, level) {
        (true, Level::Info) => (0x1f4273, 0x3f6eae),
        (true, Level::Warning) => (0x654a0f, 0xa9812b),
        (true, Level::Error) => (0x7a2529, 0xb9525a),
        (true, Level::Success) => (0x1d5a35, 0x3f9660),
        (false, Level::Info) => (0xd6e5fb, 0x8fb2e6),
        (false, Level::Warning) => (0xfaeac2, 0xd9b45c),
        (false, Level::Error) => (0xf9d7d8, 0xdc8b8f),
        (false, Level::Success) => (0xd0eed9, 0x7fc296),
    };
    (rgb(fill), rgb(edge), colours(dark).strong)
}

fn luminance(c: Color32) -> f32 {
    let linear = |v: u8| egui::ecolor::linear_f32_from_gamma_u8(v);
    0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
}
/// How well two colours are told apart: from 1 for the same to 21 for black and white.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `fill` as it can be behind `text`: lighter behind dark text and darker behind light text, only as far as the text needs
/// to be read.
pub fn behind(fill: Color32, text: Color32) -> Color32 {
    if contrast(fill, text) >= READS {
        return fill;
    }
    let to = if luminance(text) < 0.18 { Color32::WHITE } else { Color32::BLACK };
    (1..=40).map(|n| super::tint::mix(fill, to, n as f32 / 40.0)).find(|f| contrast(*f, text) >= READS).unwrap_or(to)
}

/// `fill` as it can be behind any text of the theme: a game's colour under the sidebar.
pub fn backdrop(fill: Color32, dark: bool) -> Color32 {
    let p = colours(dark);
    // (the one nearest to the fill needs the most)
    [p.dim, p.red, p.warn, p.ok, p.link].into_iter().fold(fill, behind)
}

/// Every window starts with this: the styles of both themes, and the theme chosen in Settings.
pub fn setup(ctx: &egui::Context, theme: crate::settings::Theme) {
    ctx.all_styles_mut(style);
    choose(ctx, theme);
}

pub fn choose(ctx: &egui::Context, theme: crate::settings::Theme) {
    ctx.set_theme(match theme {
        crate::settings::Theme::System => egui::ThemePreference::System,
        crate::settings::Theme::Light => egui::ThemePreference::Light,
        crate::settings::Theme::Dark => egui::ThemePreference::Dark,
    });
}

/// Before each frame: letters are drawn for the theme the frame will have, also when the desktop changes it.
pub fn letters(ctx: &egui::Context, raw: &egui::RawInput) {
    let theme = ctx.options(|o| match o.theme_preference {
        egui::ThemePreference::Dark => egui::Theme::Dark,
        egui::ThemePreference::Light => egui::Theme::Light,
        egui::ThemePreference::System => raw.system_theme.unwrap_or(o.fallback_theme),
    });
    egui::epaint::image::set_text_gamma(colours(theme == egui::Theme::Dark).letters);
}

fn style(s: &mut egui::Style) {
    let p = colours(s.visuals.dark_mode);
    for (style, size) in [(egui::TextStyle::Small, SMALL), (egui::TextStyle::Body, BODY), (egui::TextStyle::Button, BODY),
                          (egui::TextStyle::Heading, HEADING), (egui::TextStyle::Monospace, NOTE)] {
        if let Some(f) = s.text_styles.get_mut(&style) {
            f.size = size;
        }
    }
    let gap = &mut s.spacing;
    gap.item_spacing = vec2(9.0, 9.0);
    gap.button_padding = BUTTON_PAD;
    gap.interact_size.y = HIGH;
    gap.menu_margin = Margin::same(MENU_PAD);
    gap.window_margin = Margin::symmetric(24, 18);
    gap.icon_width = TICK;
    gap.icon_width_inner = 10.0;
    gap.icon_spacing = 9.0;
    gap.indent = 26.0;
    gap.combo_width = 140.0;
    gap.combo_height = 320.0;
    gap.slider_rail_height = 6.0;
    // scroll bars always shown where there is more to scroll to (egui's float in only under a mouse pointer, so never with a
    // touch screen or a controller), wide enough to drag with a finger
    gap.scroll = egui::style::ScrollStyle { bar_width: 9.0, bar_inner_margin: 6.0, handle_min_length: 32.0, ..egui::style::ScrollStyle::solid() };
    let v = &mut s.visuals;
    let dark = v.dark_mode;
    v.window_fill = p.window;
    v.panel_fill = p.window;
    v.extreme_bg_color = p.groove;
    v.faint_bg_color = p.card;
    v.code_bg_color = p.button;
    v.hyperlink_color = p.link;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.red;
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(if dark { 130 } else { 50 }) };
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 5], blur: 18, spread: 0, color: Color32::from_black_alpha(if dark { 120 } else { 45 }) };
    v.selection.bg_fill = p.chosen;
    v.selection.stroke = Stroke::new(1.5_f32, p.on_chosen);
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.link);
    v.slider_trailing_fill = true;
    let w = &mut v.widgets;
    w.noninteractive.weak_bg_fill = p.window;
    w.noninteractive.bg_fill = p.window;
    w.noninteractive.fg_stroke.color = p.text;
    w.noninteractive.bg_stroke.color = p.line;
    for (x, fill, text) in [(&mut w.inactive, p.button, p.text), (&mut w.hovered, p.hover, p.strong), (&mut w.active, p.hover, p.strong), (&mut w.open, p.hover, p.strong)] {
        x.corner_radius = CornerRadius::same(ROUND);
        x.weak_bg_fill = fill;
        // (scroll bars and sliders)
        x.bg_fill = p.edge;
        x.bg_stroke = Stroke::NONE;
        x.fg_stroke.color = text;
        x.expansion = 0.0;
    }
}

/// What is at the head of every menu that opens: egui gives menus nearly no room.
pub fn menu(ui: &mut Ui) {
    // (a long one has to go on a small screen too)
    let low = ui.ctx().screen_rect().height() < 720.0;
    let s = ui.spacing_mut();
    s.button_padding = vec2(13.0, if low { 5.0 } else { 7.0 });
    s.interact_size.y = if low { 29.0 } else { 34.0 };
    s.item_spacing.y = if low { 1.0 } else { 3.0 };
}

/// A menu of options to tick and choose from: with more room between them, and it scrolls when it is higher than the screen.
pub fn options<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    menu(ui);
    ui.spacing_mut().item_spacing.y = 7.0;
    let high = ui.ctx().screen_rect().height() - 2.0 * (MENU_PAD as f32 + DIALOG_EDGE) - 8.0;
    egui::Frame::NONE.inner_margin(Margin::symmetric(6, 4)).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("options").drag_to_scroll(false).max_height(high).min_scrolled_height(high)
            .show(ui, |ui| super::in_view(ui, add)).inner
    }).inner
}

/// `list` in place of egui's `show_ui`: the choices of a drop-down list with a menu's room.
pub trait Listed {
    fn list<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>>;
}
/// What a drop-down list can have of `width` where it stands: its padding comes on top of that.
pub fn fits(ui: &Ui, width: f32) -> f32 {
    width.min(ui.available_width() - 2.0 * ui.spacing().button_padding.x).max(60.0)
}

impl Listed for egui::ComboBox {
    fn list<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        ui.scope(|ui| {
            // (in a menu, where buttons have no ground of their own, it has one all the same)
            let ground = ui.ctx().style().visuals.widgets.inactive.weak_bg_fill;
            ui.visuals_mut().widgets.inactive.weak_bg_fill = ground;
            // (what doesn't fit in a line goes on in the next)
            self.wrap().show_ui(ui, |ui| {
                menu(ui);
                add(ui)
            })
        }).inner
    }
}

/// A button that is one of several to choose from, or is on.
pub fn choice<'a>(text: impl Into<WidgetText>, on: bool) -> egui::Button<'a> {
    let b = egui::Button::new(text).selected(on);
    if on { b.corner_radius(ROUND).stroke(Stroke::NONE) } else { b }
}

/// A small window of its own: around everything in it.
pub fn page(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::central_panel(&ctx.style()).inner_margin(DIALOG_PAD)
}

/// The frame of a window in front of the others.
pub fn window(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::window(&ctx.style()).inner_margin(DIALOG_PAD)
}

/// How much room there is in a window for what is in it.
pub fn room(ctx: &egui::Context) -> egui::Vec2 {
    ctx.screen_rect().size() - DIALOG_PAD.sum() - egui::Vec2::splat(2.0 * DIALOG_EDGE)
}

/// Between the lines of a window.
fn lines(ctx: &egui::Context) -> f32 {
    if ctx.screen_rect().height() < 700.0 { 9.0 } else { 11.0 }
}

/// Where the part of a window that scrolls is: the window's upper end, the part's lower end, and how much is below it.
#[derive(Clone, Copy, Default)]
struct Part {
    top: f32,
    end: Option<f32>,
    below: f32,
}
fn part_id() -> egui::Id {
    egui::Id::new("the part that scrolls")
}

/// What is in a window: it scrolls when it is too high for the screen, all of it or only its part in `scrolls`.
fn whole<R>(ui: &mut Ui, high: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::ScrollArea::vertical().id_salt("whole").drag_to_scroll(false).max_height(high).min_scrolled_height(high)
        .show(ui, |ui| super::in_view(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = lines(ui.ctx());
            let known = ui.id().with("below");
            let below = ui.data(|d| d.get_temp::<f32>(known)).unwrap_or(0.0);
            let top = ui.min_rect().top();
            ui.data_mut(|d| d.insert_temp(part_id(), Part { top, end: None, below }));
            let r = add(ui);
            let end = ui.data_mut(|d| d.remove_temp::<Part>(part_id())).and_then(|p| p.end);
            if let Some(now) = end.map(|e| ui.min_rect().bottom() - e).filter(|n| (n - below).abs() > 0.5) {
                // (how high that is is known only now)
                ui.data_mut(|d| d.insert_temp(known, now));
                ui.ctx().request_discard("the buttons under what scrolls");
            }
            r
        })).inner
}

/// The part of a window that scrolls when the window is too high for the screen, or this for `most`: what stands above and
/// below it, as the window's buttons, stays in sight. One in a window.
pub fn scrolls<R>(ui: &mut Ui, most: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let part = ui.data(|d| d.get_temp::<Part>(part_id())).unwrap_or(Part { top: ui.min_rect().top(), end: None, below: 0.0 });
    let above = ui.cursor().top() - part.top;
    let high = (room(ui.ctx()).y - above - part.below - 1.0).max(90.0).min(most);
    let shown = egui::ScrollArea::vertical().id_salt("part").drag_to_scroll(false).max_height(high).min_scrolled_height(high)
        .auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, add));
    ui.data_mut(|d| d.insert_temp(part_id(), Part { end: Some(ui.min_rect().bottom()), ..part }));
    shown.inner
}

/// The buttons at the foot of a window.
pub fn buttons<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(ABOVE_BUTTONS);
    ui.horizontal_wrapped(add).inner
}

/// A window in front of everything, as wide as `width` where the screen has the room; it scrolls when it is too high for it.
pub fn modal<R>(ctx: &egui::Context, id: impl std::hash::Hash, width: f32, add: impl FnOnce(&mut Ui) -> R) -> egui::ModalResponse<R> {
    let room = room(ctx);
    egui::Modal::new(egui::Id::new(id)).frame(window(ctx)).show(ctx, |ui| {
        ui.set_width(width.min(room.x));
        whole(ui, room.y, add)
    })
}

/// A window with a question that came by itself, in front of the others, which can still be used. It can be moved; `at`: how far
/// from the middle it opens.
pub fn asking(ctx: &egui::Context, id: impl std::hash::Hash, width: f32, at: egui::Vec2, add: impl FnOnce(&mut Ui)) {
    let room = room(ctx);
    egui::Window::new("").id(egui::Id::new(id)).title_bar(false).resizable(false).order(egui::Order::Foreground)
        .frame(window(ctx))
        .pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center() + at)
        .show(ctx, |ui| {
            ui.set_width(width.min(room.x));
            whole(ui, room.y, add)
        });
}

/// Things beside each other, in the middle of the width.
pub fn middle<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.next_auto_id().with("middle");
    let was = ui.data(|d| d.get_temp::<f32>(id));
    ui.horizontal(|ui| {
        ui.add_space(((ui.available_width() - was.unwrap_or(0.0)) / 2.0).max(0.0));
        let r = ui.scope(add);
        let wide = r.response.rect.width();
        if was.is_none_or(|w| (w - wide).abs() > 0.5) {
            // (how wide they are is known only now)
            ui.data_mut(|d| d.insert_temp(id, wide));
            ui.ctx().request_discard("things in the middle");
        }
        r.inner
    }).inner
}

/// A code to type on another computer, `then`: what happens once it is. Whether it was cancelled.
pub fn code_shown(ui: &mut Ui, name: &str, code: &str, then: &str, tries_left: Option<usize>) -> bool {
    ui.vertical_centered(|ui| {
        ui.add_space(4.0);
        ui.heading(t!("Type this code on {name}", name));
        ui.add_space(12.0);
        ui.label(RichText::new(crate::net::pair::show(code)).monospace().size(CODE).strong());
        ui.add_space(12.0);
        ui.label(then);
        if let Some(left) = tries_left {
            ui.colored_label(warn(ui), tn!(left, "The code typed there was wrong: {n} try left.", "The code typed there was wrong: {n} tries left."));
        }
        ui.add_space(12.0);
        ui.button(t!("Cancel")).clicked()
    }).inner
}

/// What the options under it are about, in a window: some room above it, unless it comes first.
pub fn headline(ui: &mut Ui, text: impl Into<String>) {
    use super::fonts::Weight;
    if ui.min_rect().height() > 1.0 {
        ui.add_space(9.0);
    }
    ui.label(RichText::new(text).bold());
}

/// A line of `words` with `buttons` at its end (the last one first), each in the middle of the other's height.
pub fn row(ui: &mut Ui, buttons: impl FnOnce(&mut Ui), words: impl FnOnce(&mut Ui)) {
    let id = ui.next_auto_id().with("row");
    let known = ui.data(|d| d.get_temp::<f32>(id));
    let was = known.unwrap_or(0.0);
    let high = was.max(HIGH);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), high), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_height(high);
        buttons(ui);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.add_space((high - was) / 2.0);
            let now = ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 0.0;
                ui.spacing_mut().item_spacing.y = 3.0;
                words(ui);
            }).response.rect.height();
            if known.is_none_or(|w| (w - now).abs() > 0.5) {
                // (how high they are is known only now)
                ui.data_mut(|d| d.insert_temp(id, now));
                ui.ctx().request_discard("words beside buttons");
            }
        });
    });
}

/// A field or a drop-down list with its name above it. (Beside it, no two of them would begin at the same place.)
pub fn named<R>(ui: &mut Ui, name: impl Into<WidgetText>, about: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = ui.vertical(|ui| {
        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, NEAR);
        ui.label(name);
        ui.spacing_mut().item_spacing.y = gap;
        add(ui)
    });
    if !about.is_empty() {
        r.response.on_hover_text(about);
    }
    r.inner
}

/// How wide a drop-down list is that takes all the room there is.
pub fn full(ui: &Ui) -> f32 {
    ui.available_width().max(60.0)
}

/// Choices to pick one of, under what they are for.
pub fn choices<R>(ui: &mut Ui, name: &str, about: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = ui.label(name);
    if !about.is_empty() {
        r.on_hover_text(about);
    }
    ui.indent(name, add).inner
}

/// A tick box or a radio button with where the thing is under its words, and some room before the next.
pub fn with_path<R>(ui: &mut Ui, path: &std::path::Path, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let r = add(ui);
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal(|ui| {
            ui.add_space(TICK + ui.spacing().icon_spacing);
            let c = dim(ui);
            ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(c).size(SMALL)).truncate());
        });
        r
    }).inner;
    ui.add_space(3.0);
    r
}

/// One of several things listed: its further lines begin under the first one's words.
pub fn point(ui: &mut Ui, text: impl Into<RichText>) -> egui::Response {
    let text = text.into();
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal_top(|ui| {
            ui.label("•");
            ui.add(egui::Label::new(text).wrap());
        }).response
    }).inner
}

/// A box with round corners for things that belong together, in a window.
pub fn group(ui: &Ui) -> egui::Frame {
    egui::Frame::default().fill(card(ui)).stroke(ui.visuals().window_stroke).corner_radius(12.0).inner_margin(CARD_PAD)
}

/// A bar that fills as something is done.
pub fn progress(ui: &Ui, far: f32) -> egui::ProgressBar {
    egui::ProgressBar::new(far).fill(fill(ui)).desired_height(8.0)
}

/// The same with words in it.
pub fn counted(far: f32) -> egui::ProgressBar {
    egui::ProgressBar::new(far).desired_height(24.0)
}

/// `ui.dim(text)`: a label in the `dim` colour, in place of `ui.weak`.
pub trait Dim {
    fn dim(&mut self, text: impl Into<RichText>) -> egui::Response;
}

impl Dim for Ui {
    fn dim(&mut self, text: impl Into<RichText>) -> egui::Response {
        let c = dim(self);
        self.label(text.into().color(c))
    }
}

/// `.roomy()`, the last of a text field: as high as the buttons, with room around its text and an edge to be seen by.
pub trait Roomy<'t> {
    fn roomy(self) -> Field<'t>;
}
pub struct Field<'t>(egui::TextEdit<'t>);

impl<'t> Roomy<'t> for egui::TextEdit<'t> {
    fn roomy(self) -> Field<'t> {
        Field(self.margin(FIELD_PAD).min_size(vec2(0.0, HIGH)).vertical_align(egui::Align::Center))
    }
}
impl egui::Widget for Field<'_> {
    fn ui(self, ui: &mut Ui) -> egui::Response {
        let p = of(ui);
        ui.scope(|ui| {
            let v = ui.visuals_mut();
            v.extreme_bg_color = p.field;
            v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, super::tint::mix(p.line, p.edge, 0.35));
            v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.edge);
            // (its edge while it is typed in)
            v.selection.stroke.color = p.accent;
            ui.add(self.0)
        }).inner
    }
}

/// A tick box.
pub struct Check<'a> {
    on: &'a mut bool,
    text: WidgetText,
}
impl<'a> Check<'a> {
    pub fn new(on: &'a mut bool, text: impl Into<WidgetText>) -> Self {
        Check { on, text: text.into() }
    }
}
impl egui::Widget for Check<'_> {
    fn ui(self, ui: &mut Ui) -> egui::Response {
        ticked(ui, self.on, self.text, false)
    }
}

pub fn check(ui: &mut Ui, on: &mut bool, text: impl Into<WidgetText>) -> egui::Response {
    ui.add(Check::new(on, text))
}

/// A radio button that sets `value` to `this`, in place of egui's `radio_value`.
pub fn radio<V: PartialEq>(ui: &mut Ui, value: &mut V, this: V, text: impl Into<WidgetText>) -> egui::Response {
    let mut on = *value == this;
    let r = ticked(ui, &mut on, text.into(), true);
    if r.changed() {
        *value = this;
    }
    r
}

/// A tick box or a radio button (`round`): filled in the accent colour when it is on, with an edge when it isn't.
fn ticked(ui: &mut Ui, on: &mut bool, text: WidgetText, round: bool) -> egui::Response {
    let gap = ui.spacing().icon_spacing;
    let galley = text.into_galley(ui, None, ui.available_width() - TICK - gap - 8.0, egui::TextStyle::Button);
    let high = (ui.spacing().interact_size.y - 10.0).max(TICK);
    // (and some room behind the words: the next one's box mustn't look like theirs)
    let words = if galley.text().is_empty() { 0.0 } else { gap + galley.size().x + 8.0 };
    let (rect, mut r) = ui.allocate_exact_size(vec2(TICK + words, galley.size().y.max(high)), egui::Sense::click());
    if r.clicked() && !(round && *on) {
        *on = !*on;
        r.mark_changed();
    }
    let kind = if round { egui::WidgetType::RadioButton } else { egui::WidgetType::Checkbox };
    r.widget_info(|| egui::WidgetInfo::selected(kind, ui.is_enabled(), *on, galley.text()));
    if ui.is_rect_visible(rect) {
        let at = egui::pos2(rect.left() + TICK + gap, rect.center().y - galley.size().y / 2.0);
        // (beside the first line of several)
        let line = galley.rows.first().map_or(TICK, |row| row.rect.height());
        let c = egui::pos2(rect.left() + TICK / 2.0, if galley.rows.len() > 1 { at.y + line / 2.0 } else { rect.center().y });
        tick_box(ui, c, *on, r.hovered() || r.has_focus(), round);
        let color = ui.style().interact(&r).text_color();
        ui.painter().galley(at, galley, color);
    }
    r
}

/// The box itself, around `c`.
pub fn tick_box(ui: &Ui, c: egui::Pos2, on: bool, pointed: bool, round: bool) {
    let p = of(ui);
    let fill = match (on, pointed) {
        (true, true) => super::tint::mix(p.accent, p.strong, 0.18),
        (true, false) => p.accent,
        (false, _) => p.field,
    };
    let edge = if on { Stroke::NONE } else { Stroke::new(1.5_f32, if pointed { p.accent } else { p.edge }) };
    let square = egui::Rect::from_center_size(c, egui::Vec2::splat(TICK));
    ui.painter().rect(square, if round { TICK / 2.0 } else { 5.0 }, fill, edge, egui::StrokeKind::Inside);
    if on && round {
        ui.painter().circle_filled(c, 4.0, Color32::WHITE);
    } else if on {
        let tick = [(-4.6, 0.3), (-1.4, 3.5), (4.8, -3.4)].map(|(x, y)| c + vec2(x, y));
        ui.painter().add(egui::Shape::line(tick.to_vec(), Stroke::new(2.2_f32, Color32::WHITE)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tint;

    fn both() -> [(bool, &'static Palette); 2] {
        [(false, &LIGHT), (true, &DARK)]
    }

    #[test]
    fn all_text_can_be_read() {
        for (dark, p) in both() {
            let reads = |what: &str, text: Color32, on: Color32| assert!(contrast(text, on) >= 4.5, "dark {dark}: {what} {text:?} on {on:?} is {:.2}", contrast(text, on));
            for on in [p.window, p.field, p.card, p.button] {
                for (what, text) in [("text", p.text), ("strong", p.strong), ("dim", p.dim), ("red", p.red), ("warn", p.warn), ("ok", p.ok), ("link", p.link)] {
                    reads(what, text, on);
                }
            }
            for on in [p.hover, p.chosen] {
                reads("strong", p.strong, on);
                reads("red", p.red, p.hover);
            }
            reads("chosen", p.on_chosen, p.chosen);
            reads("a letter for a picture", p.strong, p.tile);
            for level in [Level::Info, Level::Warning, Level::Error, Level::Success] {
                let (fill, _, text) = banner_colours(dark, level);
                reads("a notice", text, fill);
            }
            // (what isn't text)
            for (mark, on) in [(p.edge, p.field), (p.edge, p.window), (p.accent, p.field), (Color32::WHITE, p.accent)] {
                assert!(contrast(mark, on) >= 3.0, "dark {dark}: {mark:?} on {on:?}");
            }
        }
        for fill in [PLAY, FOCUS, STOP, KILL, CLOSE, ASKS] {
            assert!(contrast(Color32::WHITE, fill) >= 4.5, "{fill:?}");
        }
    }

    /// Every colour a game can have.
    fn games(dark: bool) -> impl Iterator<Item = Color32> {
        (0..36).flat_map(|h| (0..=5).flat_map(move |s| (0..=5).map(move |v| egui::ecolor::Hsva::new(h as f32 / 36.0, s as f32 / 5.0, v as f32 / 5.0, 1.0))))
            .map(move |c| tint::tame(Color32::from(c), dark))
    }

    #[test]
    fn text_can_be_read_on_every_games_colour() {
        for (dark, p) in both() {
            for c in games(dark) {
                for k in [0.1, 0.38, 0.54, 0.58, 0.8, 1.0] {
                    let on = backdrop(tint::mix(p.window, c, k), dark);
                    for text in [p.text, p.strong, p.dim, p.red, p.warn, p.ok, p.link] {
                        assert!(contrast(text, on) >= 4.5, "dark {dark}: {text:?} on {c:?} is {:.2}", contrast(text, on));
                    }
                    let card = behind(tint::mix(p.card, c, k), p.strong);
                    assert!(contrast(p.strong, card) >= 4.5, "dark {dark}: a name on {c:?}");
                }
            }
        }
    }

    #[test]
    fn only_as_much_as_needed() {
        assert_eq!(behind(LIGHT.window, LIGHT.text), LIGHT.window);
        let blue = rgb(0x3060c0);
        let on = behind(blue, LIGHT.strong);
        assert!(contrast(on, LIGHT.strong) < READS + 0.5 && on.b() > on.r());
    }

    #[test]
    fn letters_follow_the_theme() {
        let ctx = egui::Context::default();
        setup(&ctx, crate::settings::Theme::System);
        let mut last = None;
        for theme in [egui::Theme::Light, egui::Theme::Dark, egui::Theme::Light] {
            let raw = egui::RawInput { system_theme: Some(theme), ..Default::default() };
            letters(&ctx, &raw);
            let out = ctx.run(raw, |ctx| { egui::CentralPanel::default().show(ctx, |ui| { ui.label("Pogue"); }); });
            assert_eq!(egui::epaint::image::text_gamma(), colours(theme == egui::Theme::Dark).letters);
            // the letters are all drawn again, though nothing else of them changed
            let whole = out.textures_delta.set.iter().any(|(id, d)| *id == egui::TextureId::default() && d.is_whole());
            assert!(whole, "{last:?} to {theme:?}");
            last = Some(theme);
        }
    }

    /// Every text field, menu and list in the code has the look: egui's own are cramped.
    #[test]
    fn everything_has_the_look() {
        let mut wrong = Vec::new();
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ui")).unwrap().map(|f| f.unwrap().path()) {
            if f.file_name().unwrap() == "theme.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&f).unwrap();
            let mut say = |at: usize, what: &str| wrong.push(format!("{}:{}: {what}", f.file_name().unwrap().to_string_lossy(), text[..at].lines().count()));
            for new in ["TextEdit::singleline(", "TextEdit::multiline("] {
                for (at, _) in text.match_indices(new) {
                    let end = text[at..].find(";\n").map_or(text.len(), |e| at + e);
                    if !text[at..end].contains("roomy") {
                        say(at, "a text field without .roomy()");
                    }
                }
            }
            for opens in ["menu_button(", "context_menu(|", "menu_custom_button("] {
                for (at, _) in text.match_indices(opens) {
                    let end = text[at..].char_indices().map(|c| c.0).nth(400).map_or(text.len(), |e| at + e);
                    if !text[at..end].contains("theme::menu(ui)") && !text[at..end].contains("theme::options(ui") {
                        say(at, "a menu without theme::menu");
                    }
                }
            }
            for (old, new) in [(".show_ui(", "list"), (".radio_value(", "theme::radio"), ("Checkbox::new(", "theme::Check"), ("text_edit_singleline(", "TextEdit and .roomy()"),
                               ("egui::Modal::new(", "theme::modal"), ("ProgressBar::new(", "theme::progress")] {
                for (at, _) in text.match_indices(old) {
                    say(at, &format!("{old} in place of {new}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
