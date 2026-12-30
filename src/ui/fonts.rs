//! The app's typeface, Onest (SIL Open Font License, fonts/OFL.txt), built in, in a weight for each role: body text,
//! buttons and game names, emphasised text, and large titles. Symbols come from egui's own fonts.
//!
//! Pogue's text in scripts Onest hasn't is drawn with Noto Sans (also OFL, fonts/noto/OFL.txt), built in too, with the
//! letters of the translations only (scripts/fonts.py): regular for body text, bold for the other roles.
//!
//! Text that isn't Pogue's (games' titles, names) can have any character. Noto Sans is built in for the Latin, Greek and Cyrillic
//! letters Onest lacks. Others come from the system's fonts. For Chinese, Japanese and Korean the whole of Noto Sans CJK is there,
//! the system's when it has one (most desktops do), else downloaded once into Pogue's data folder (`CJK_URLS`, checked against
//! `CJK_SHA256`): with Pogue in one of these languages, or once a name needs it.
use eframe::egui::{self, FontFamily, RichText};
use std::sync::Arc;

const REGULAR: &[u8] = include_bytes!("../../fonts/Onest-Regular.ttf");
const MEDIUM: &[u8] = include_bytes!("../../fonts/Onest-Medium.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../fonts/Onest-SemiBold.ttf");
const BOLD: &[u8] = include_bytes!("../../fonts/Onest-Bold.ttf");

const ROLE_MEDIUM: &str = "medium";
const ROLE_STRONG: &str = "strong";
const ROLE_TITLE: &str = "title";

/// The weights for body text, buttons and game names, emphasis, and titles.
const WEIGHTS: [(&str, &[u8]); 4] = [("regular", REGULAR), ("medium", MEDIUM), ("semibold", SEMIBOLD), ("bold", BOLD)];

macro_rules! noto {
    ($code:literal, $kind:literal) => {
        ($code, include_bytes!(concat!("../../fonts/noto/", $code, "-Regular.", $kind)), include_bytes!(concat!("../../fonts/noto/", $code, "-Bold.", $kind)))
    };
}
/// For each language Onest hasn't the letters of: regular and bold.
const NOTO: [(&str, &[u8], &[u8]); 7] =
    [noto!("zh-CN", "otf"), noto!("zh-TW", "otf"), noto!("ja", "otf"), noto!("ko", "otf"), noto!("hi", "ttf"), noto!("th", "ttf"), noto!("ar", "ttf")];

/// The Latin, Greek and Cyrillic letters Onest hasn't: regular and bold.
const NAMES: (&str, &[u8], &[u8]) = ("names", include_bytes!("../../fonts/noto/names-Regular.ttf"), include_bytes!("../../fonts/noto/names-Bold.ttf"));

/// Those of the language shown first: it says how a character of several of them looks.
fn noto() -> Vec<(&'static str, &'static [u8], &'static [u8])> {
    let mut all = NOTO.to_vec();
    all.sort_by_key(|f| f.0 != crate::i18n::current().code);
    all
}

/// Noto Sans CJK Regular, a collection: its first four faces are the Japanese, the Korean, and those of Simplified and
/// Traditional Chinese.
const CJK_FILE: &str = "NotoSansCJK-Regular.ttc";
/// Where to download it: pogue-data's copy (the Debian/Ubuntu fonts-noto-cjk 20240730 file).
pub const CJK_URLS: &[&str] = &["https://github.com/geoffwoollams/pogue-data/releases/download/fonts-1/NotoSansCJK-Regular.ttc"];
pub const CJK_SHA256: &str = "b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a";

fn cjk_index(code: &str) -> u32 {
    match code {
        "ja" => 0,
        "ko" => 1,
        "zh-TW" => 3,
        _ => 2,
    }
}

/// The downloaded copy.
pub fn cjk_download() -> std::path::PathBuf {
    crate::paths::gui_data().join("fonts").join(CJK_FILE)
}

/// A CJK font file for `code` and the face in it: the system's Noto Sans CJK (fontconfig), else the downloaded one.
fn cjk_font(code: &str) -> Option<(std::path::PathBuf, u32)> {
    // (one that was found is kept; none may be there later)
    static FOUND: std::sync::Mutex<Option<(String, (std::path::PathBuf, u32))>> = std::sync::Mutex::new(None);
    let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, f)) = found.as_ref().filter(|(c, f)| c == code && f.0.is_file()) {
        return Some(f.clone());
    }
    let f = look_for_cjk_font(code)?;
    *found = Some((code.into(), f.clone()));
    Some(f)
}

fn look_for_cjk_font(code: &str) -> Option<(std::path::PathBuf, u32)> {
    let family = match code {
        "ja" => "Noto Sans CJK JP",
        "ko" => "Noto Sans CJK KR",
        "zh-TW" => "Noto Sans CJK TC",
        _ => "Noto Sans CJK SC",
    };
    let out = std::process::Command::new("fc-match").args(["-f", "%{family}\t%{file}\t%{index}", &format!("{family}:style=Regular")])
        .output().ok().filter(|o| o.status.success());
    if let Some(o) = out {
        let t = String::from_utf8_lossy(&o.stdout).to_string();
        let f: Vec<&str> = t.split('\t').collect();
        // fc-match always answers: only take what it found if it is the family asked for
        if f.len() == 3 && f[0].split(',').any(|x| x == family) {
            return Some((f[1].into(), f[2].parse().unwrap_or(0)));
        }
    }
    let d = cjk_download();
    d.exists().then(|| (d, cjk_index(code)))
}

/// The fonts for words drawn without the window: as in it.
pub fn plain() -> egui::FontDefinitions {
    definitions()
}

/// Fonts of the system for the letters of names (games, people), which may be in any script.
static OTHERS: std::sync::Mutex<Vec<(std::path::PathBuf, u32)>> = std::sync::Mutex::new(Vec::new());
const MOST_OTHERS: usize = 4;

/// Letters of names from before the first picture.
static WAITING: std::sync::Mutex<Vec<char>> = std::sync::Mutex::new(Vec::new());

/// At each picture: looks for the letters of names that were known before there were fonts.
pub fn waiting(ctx: &egui::Context) {
    if WAITING.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return;
    }
    if ctx.cumulative_pass_nr() == 0 {
        ctx.request_repaint();
    } else {
        for_names(ctx, []);
    }
}

/// These names are about to be shown: letters no font here has are looked for in the system's, in the background.
pub fn for_names<'a>(ctx: &egui::Context, names: impl IntoIterator<Item = &'a str>) {
    static LOOKED_FOR: std::sync::Mutex<std::collections::BTreeSet<char>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut looked = LOOKED_FOR.lock().unwrap();
    let id = egui::FontId::proportional(14.0);
    let new: Vec<char> = names.into_iter().flat_map(str::chars).filter(|c| !c.is_ascii() && !c.is_whitespace() && looked.len() < 500 && looked.insert(*c)).collect();
    drop(looked);
    let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    waiting.extend(new);
    // before the first picture there are no fonts to ask yet, and asking ends the program: the first picture asks (see waiting)
    if waiting.is_empty() || ctx.cumulative_pass_nr() == 0 {
        return;
    }
    let new = std::mem::take(&mut *waiting);
    drop(waiting);
    let new: Vec<char> = new.into_iter().filter(|c| !ctx.fonts(|f| f.has_glyph(&id, *c))).collect();
    if new.is_empty() {
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut more = false;
        for c in new {
            let Some(f) = system_font(c).or_else(|| cjk_for(c)) else { continue };
            let mut all = OTHERS.lock().unwrap();
            // (one face of the downloaded font has the letters of all of them)
            if f.0 == cjk_download() && all.iter().any(|o| o.0 == f.0) {
                continue;
            }
            if all.len() < MOST_OTHERS && !all.contains(&f) {
                all.push(f);
                more = true;
            }
        }
        if more {
            setup(&ctx);
            ctx.request_repaint();
        }
    });
}

/// The language whose face in the CJK font suits a letter best. None: it isn't one of that font's.
fn cjk_language(c: char) -> Option<&'static str> {
    match c {
        '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{a960}'..='\u{a97f}' | '\u{ac00}'..='\u{d7ff}' => Some("ko"),
        '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff65}'..='\u{ff9f}' => Some("ja"),
        '\u{3100}'..='\u{312f}' | '\u{31a0}'..='\u{31bf}' => Some("zh-TW"),
        '\u{2e80}'..='\u{303f}' | '\u{31c0}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff64}' | '\u{ffa0}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}' => Some("zh-CN"),
        _ => None,
    }
}

/// The downloaded font for a letter the system has none for, downloaded now if it isn't there yet.
fn cjk_for(c: char) -> Option<(std::path::PathBuf, u32)> {
    let face = cjk_index(cjk_language(c)?);
    (cjk_download().exists() || fetch_cjk()).then(|| (cjk_download(), face))
}

/// The system's font that has this letter.
fn system_font(c: char) -> Option<(std::path::PathBuf, u32)> {
    let of = format!(":charset={:x}:color=false:scalable=true", c as u32);
    let run = |program: &str, args: &[&str]| std::process::Command::new(program).args(args).output().ok().filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    // (fc-match answers also when none has it)
    let have = run("fc-list", &[&of, "file"])?;
    let best = run("fc-match", &["-f", "%{file}\t%{index}", &format!("sans-serif{of}")])?;
    let (file, index) = best.split_once('\t')?;
    // (the higher bits name a style of a variable font)
    have.lines().any(|l| l.trim_end().trim_end_matches(':') == file).then(|| (file.into(), index.trim().parse::<u32>().unwrap_or(0) & 0xffff))
}

/// Downloads the CJK font, unless it is there. Whether it is then. (One at a time: who comes second waits for the first.)
fn fetch_cjk() -> bool {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dest = cjk_download();
    if dest.exists() {
        return true;
    }
    let part = dest.with_extension("download");
    if crate::arcade::files::from() {
        let _ = std::fs::create_dir_all(dest.parent().unwrap_or(&dest));
        let got = crate::arcade::files::get(CJK_SHA256, &part, &|| false, &mut |_| {});
        if got.is_ok() && crate::github::sha256_file(&part).ok().as_deref() == Some(CJK_SHA256) {
            let _ = std::fs::rename(&part, &dest);
        }
    }
    if !dest.exists() {
        let e = crate::downloads::Entry { name: CJK_FILE.into(), version: "1".into(), sha256: CJK_SHA256.into(), sources: CJK_URLS.iter().map(|u| u.to_string()).collect(), inside: crate::downloads::Inside::Unknown };
        if let Ok(f) = crate::downloads::fetch_until(&|| false, &|_| {}, &e, dest.parent().unwrap_or(&dest), false, &mut |_| {}) {
            let _ = std::fs::rename(f, &dest);
        }
    }
    dest.exists()
}

/// After Settings' language changes (and at the start): which way it is read, and its fonts, downloading the CJK font for
/// others' text (in the background, once) when the system has none.
pub fn language_changed(ctx: &egui::Context) {
    let lang = crate::i18n::current();
    egui::epaint::text::shaping::set_right_to_left(lang.right_to_left());
    if lang.cjk && cjk_font(lang.code).is_none() {
        let ctx = ctx.clone();
        std::thread::spawn(move || if fetch_cjk() {
            setup(&ctx);
            ctx.request_repaint();
        });
    }
    setup(ctx);
    ctx.request_repaint();
}

fn definitions() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    for (code, regular, bold) in NOTO.into_iter().chain([NAMES]) {
        fonts.font_data.insert(format!("{code}-regular"), Arc::new(egui::FontData::from_static(regular)));
        fonts.font_data.insert(format!("{code}-bold"), Arc::new(egui::FontData::from_static(bold)));
    }
    let lang = crate::i18n::current();
    // after Noto's: a run of characters comes from the first font that has them all
    let mut fallback_extra = Vec::new();
    if lang.cjk {
        if let Some((path, index)) = cjk_font(lang.code) {
            if let Ok(data) = std::fs::read(&path) {
                let mut fd = egui::FontData::from_owned(data);
                fd.index = index;
                fonts.font_data.insert("cjk".into(), Arc::new(fd));
                fallback_extra.push("cjk".to_string());
            }
        }
    }
    for (n, (path, index)) in OTHERS.lock().unwrap().iter().enumerate() {
        if let Ok(data) = std::fs::read(path) {
            let mut fd = egui::FontData::from_owned(data);
            fd.index = *index;
            fonts.font_data.insert(format!("names-{n}"), Arc::new(fd));
            fallback_extra.push(format!("names-{n}"));
        }
    }
    let with_noto = |mut chain: Vec<String>, weight: &str| {
        chain.extend(noto().iter().map(|f| format!("{}-{weight}", f.0)));
        chain.extend(fallback_extra.iter().cloned());
        chain
    };
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let [body, medium, strong, title] = WEIGHTS;
    for (family, (name, data)) in [(FontFamily::Proportional, body), (FontFamily::Name(ROLE_MEDIUM.into()), medium),
                                   (FontFamily::Name(ROLE_STRONG.into()), strong), (FontFamily::Name(ROLE_TITLE.into()), title)] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(data)));
        let weight = if name == body.0 { "regular" } else { "bold" };
        let mut chain = vec![name.to_string(), format!("{}-{weight}", NAMES.0)];
        chain.extend(fallback.iter().cloned());
        let mut chain = with_noto(chain, weight);
        // (it has √ and other signs that none of them has)
        chain.push("Hack".into());
        fonts.families.insert(family, chain);
    }
    // egui's monospace stays
    let mut mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    mono.push(format!("{}-regular", NAMES.0));
    fonts.families.insert(FontFamily::Monospace, with_noto(mono, "regular"));
    fonts
}

pub fn setup(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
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
    /// A large title's weight.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The library that was kept is read before the first picture, and its names may have any letters.
    #[test]
    fn names_from_before_the_first_picture() {
        let ctx = egui::Context::default();
        for_names(&ctx, ["Caf\u{e9} Racer\u{2122}"]);
        assert_eq!(*WAITING.lock().unwrap(), ['\u{e9}', '\u{2122}']);
        for _ in 0..2 {
            let _ = ctx.run(Default::default(), waiting);
        }
        assert!(WAITING.lock().unwrap().is_empty());
        for_names(&ctx, ["\u{17d}ofie"]);
        assert!(WAITING.lock().unwrap().is_empty());
    }

    /// scripts/crate-licenses.py goes by this too.
    #[test]
    fn ubuntu_light_is_left_out() {
        let fonts = definitions();
        assert!(!fonts.font_data.keys().chain(fonts.families.values().flatten()).any(|n| n.contains("Ubuntu")));
        // the first of each has the letters, and every font named is there
        for (family, names) in &fonts.families {
            assert!(names.iter().all(|n| fonts.font_data.contains_key(n)), "{family:?}");
            let first = ab_glyph::FontRef::try_from_slice(&fonts.font_data[&names[0]].font).unwrap();
            assert!(ab_glyph::Font::glyph_id(&first, 'a').0 != 0, "{family:?}");
            // names and titles may have any of these
            for c in "∂∆∏∑∕∙√∫µ¬†‡₹Ωλ".chars() {
                let has = |n: &String| ab_glyph::Font::glyph_id(&ab_glyph::FontRef::try_from_slice(&fonts.font_data[n].font).unwrap(), c).0 != 0;
                assert!(names.iter().any(has), "{c} {family:?}");
            }
        }
    }

    #[test]
    fn letters_of_names() {
        use ab_glyph::Font;
        for font in [NAMES.1, NAMES.2] {
            let font = ab_glyph::FontRef::try_from_slice(font).unwrap();
            assert_eq!("Ελλάδα ἀρχή ăęőșț Ђѓѫ µ†₹₿".chars().filter(|c| *c != ' ' && font.glyph_id(*c).0 == 0).collect::<String>(), "");
        }
        assert_eq!(['넉', 'ᄀ', 'ゲ', 'ｱ', '遊', '𠮷', 'ㄅ', '！'].map(cjk_language), [Some("ko"), Some("ko"), Some("ja"), Some("ja"), Some("zh-CN"), Some("zh-CN"), Some("zh-TW"), Some("zh-CN")]);
        assert!(['a', 'é', 'Ω', 'Ж', 'ก', 'ا', 'ह'].iter().all(|c| cjk_language(*c).is_none()));
    }

    #[test]
    fn every_translation_can_be_drawn() {
        use ab_glyph::Font;
        let own = |data: &'static [u8]| ab_glyph::FontRef::try_from_slice(data).unwrap();
        let shared = egui::FontDefinitions::default();
        let shared: Vec<_> = shared.families[&FontFamily::Proportional].iter().map(|n| ab_glyph::FontVec::try_from_vec(shared.font_data[n].font.to_vec()).unwrap()).collect();
        let mut lacking = Vec::new();
        for l in crate::i18n::LANGUAGES {
            for (role, onest) in WEIGHTS {
                let onest = own(onest);
                let noto = NOTO.iter().find(|f| f.0 == l.code).map(|f| own(if role == WEIGHTS[0].0 { f.1 } else { f.2 }));
                let has = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2069}') || onest.glyph_id(c).0 != 0
                    || noto.as_ref().is_some_and(|f| f.glyph_id(c).0 != 0) || shared.iter().any(|f| f.glyph_id(c).0 != 0);
                let chars: std::collections::BTreeSet<char> = crate::i18n::texts(l).chain([l.name]).flat_map(str::chars).filter(|c| !has(*c)).collect();
                if !chars.is_empty() {
                    lacking.push(format!("{} {role}: {}", l.code, chars.iter().collect::<String>()));
                }
            }
        }
        assert!(lacking.is_empty(), "no built-in font has these (run scripts/fonts.py):\n{}", lacking.join("\n"));
    }
    /// Text laid out as in the window, no wider than `most`, in at most so many rows.
    fn laid_out(text: &str, most: f32, rows: usize) -> Arc<egui::Galley> {
        thread_local! {
            static FONTS: egui::epaint::text::Fonts = egui::epaint::text::Fonts::new(1.0, 4096, definitions());
        }
        let mut job = egui::text::LayoutJob::simple(text.into(), egui::FontId::proportional(14.0), egui::Color32::WHITE, most);
        job.wrap.max_rows = rows;
        FONTS.with(|f| f.layout_job(job))
    }

    #[test]
    fn letters_that_belong_together() {
        // broken between words, though Thai has no spaces, and never before a mark
        let thai = "เกมนี้ต้องการไฟล์เพิ่มเติมก่อนที่จะเริ่มเล่นได้โปรดรอสักครู่";
        let g = laid_out(thai, 120.0, usize::MAX);
        assert!(g.rows.len() > 2 && g.rows.iter().all(|r| r.rect.width() <= 120.0));
        assert_eq!(g.rows.iter().map(|r| r.text()).collect::<String>(), thai);
        assert!(g.rows.iter().all(|r| !matches!(r.glyphs[0].chr, 'ั' | 'ิ'..='ฺ' | '็'..='๎' | 'ะ' | 'า')));
        assert!(g.rows.iter().any(|r| r.text().ends_with("เกมนี้ต้องการ") || r.text().ends_with("ไฟล์")), "{:?}", g.rows.iter().map(|r| r.text()).collect::<Vec<_>>());
        // cut off after a whole letter
        for (text, most) in [("हिन्दी में खेल की फ़ाइलें", 60.0), (thai, 80.0), ("ملفات اللعبة في هذا المجلد", 70.0)] {
            let g = laid_out(text, most, 1);
            let shown = g.rows[0].text();
            assert!(g.elided && g.rect.width() <= most && shown.ends_with('…'), "{shown}");
            use unicode_segmentation::UnicodeSegmentation;
            assert!(text.grapheme_indices(true).any(|(i, _)| i == shown.len() - '…'.len_utf8()), "{shown}");
        }
        // the cursor goes past a letter with its marks
        let g = laid_out("कि ที่ a", f32::INFINITY, 1);
        let mut at = g.begin();
        let mut stops = vec![0];
        while at.ccursor.index < 8 && stops.len() < 20 {
            at = g.cursor_right_one_character(&at);
            stops.push(at.ccursor.index);
        }
        assert_eq!(stops, [0, 2, 3, 6, 7, 8]);
        for i in &stops {
            let pos = g.pos_from_ccursor(egui::text::CCursor::new(*i));
            assert_eq!(g.cursor_from_pos(pos.center().to_vec2()).ccursor.index, *i);
        }
    }

    #[test]
    fn right_to_left_text() {
        // (Arabic in an interface that goes from left to right: a game's name)
        let g = laid_out("لعبة /home/x 12", f32::INFINITY, 1);
        let x = |c: char| g.rows[0].glyphs.iter().find(|g| g.chr == c).unwrap().pos.x;
        assert!(x('ل') > x('ع') && x('ع') > x('/') && x('/') < x('h') && x('h') < x('x') && x('x') < x('1') && x('1') < x('2'));
        // joined: narrower than its letters are alone
        let alone: f32 = "لعبة".chars().map(|c| laid_out(&c.to_string(), f32::INFINITY, 1).rect.width()).sum();
        assert!(laid_out("لعبة", f32::INFINITY, 1).rect.width() < alone * 0.9);
        // a vowel sign goes on its letter, which still joins the next
        for (word, plain) in [("تُلعب", "تلعب"), ("لم تُلعب قط", "لم تلعب قط")] {
            assert_eq!(laid_out(word, f32::INFINITY, 1).rect.width(), laid_out(plain, f32::INFINITY, 1).rect.width(), "{word}");
        }
        // what is left out is at the end, the left one
        let g = laid_out("ملفات اللعبة في هذا المجلد", 70.0, 1);
        let last = g.rows[0].glyphs.last().unwrap();
        assert!(last.chr == '…' && g.rows[0].glyphs.iter().all(|g| g.pos.x >= last.pos.x));
        // each place of the cursor is found again
        let g = laid_out("لعبة ab", f32::INFINITY, 1);
        for i in [0, 1, 2, 3, 6] {
            let pos = g.pos_from_ccursor(egui::text::CCursor::new(i));
            let found = g.cursor_from_pos(pos.center().to_vec2()).ccursor;
            assert_eq!(g.pos_from_ccursor(found).center().x, pos.center().x, "{i}");
        }
    }
}
