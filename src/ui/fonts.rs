//! The app's typeface, Inter (SIL Open Font License, fonts/OFL.txt), built in, in a weight for each role: body text,
//! buttons and game names, emphasised text, and large titles. Symbols and other scripts come from egui's own fonts.
//!
//! Chinese, Japanese and Korean need a font of their own, Noto Sans CJK (also OFL): the system's when it has one (most
//! desktops do), else downloaded once into Pogue's data folder (`CJK_URLS`, checked against `CJK_SHA256`). Until then a
//! CJK language shows in English (i18n.rs's text can't be read in boxes). It is loaded only when the language needs it.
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

/// Noto Sans CJK Regular, a collection: Japanese, Korean and Simplified Chinese are its first, second and third faces.
const CJK_FILE: &str = "NotoSansCJK-Regular.ttc";
/// Where to download it: pogue-data's copy (the Debian/Ubuntu fonts-noto-cjk 20240730 file).
pub const CJK_URLS: &[&str] = &["https://github.com/geoffwoollams/pogue-data/releases/download/fonts-1/NotoSansCJK-Regular.ttc"];
pub const CJK_SHA256: &str = "b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a";

fn cjk_index(code: &str) -> u32 {
    match code {
        "ja" => 0,
        "ko" => 1,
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

/// The fonts for words drawn without egui: the interface's own, and one for the language shown that it hasn't the letters of.
pub fn plain() -> Vec<(Vec<u8>, u32)> {
    let l = crate::i18n::current();
    let more = l.cjk.then(|| cjk_font(l.code)).flatten().and_then(|(f, n)| Some((std::fs::read(f).ok()?, n)));
    let others = OTHERS.lock().unwrap().clone().into_iter().filter_map(|(f, n)| Some((std::fs::read(f).ok()?, n)));
    [(MEDIUM.to_vec(), 0)].into_iter().chain(more).chain(others).collect()
}

/// Fonts of the system for the letters of people's names, which may be in any script.
static OTHERS: std::sync::Mutex<Vec<(std::path::PathBuf, u32)>> = std::sync::Mutex::new(Vec::new());
const MOST_OTHERS: usize = 4;

/// People's names are about to be shown: letters no font here has are looked for in the system's, in the background.
pub fn for_names<'a>(ctx: &egui::Context, names: impl IntoIterator<Item = &'a str>) {
    static LOOKED_FOR: std::sync::Mutex<std::collections::BTreeSet<char>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut looked = LOOKED_FOR.lock().unwrap();
    let id = egui::FontId::proportional(14.0);
    let new: Vec<char> = names.into_iter().flat_map(str::chars).filter(|c| !c.is_ascii() && !c.is_whitespace() && looked.len() < 500 && looked.insert(*c)).collect();
    drop(looked);
    let new: Vec<char> = new.into_iter().filter(|c| !ctx.fonts(|f| f.has_glyph(&id, *c))).collect();
    if new.is_empty() {
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut more = false;
        for c in new {
            let Some(f) = system_font(c) else { continue };
            let mut all = OTHERS.lock().unwrap();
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

/// Whether the language shown can be drawn: not a CJK one without its font.
pub fn readable() -> bool {
    let l = crate::i18n::current();
    !l.cjk || cjk_font(l.code).is_some()
}

static CJK_FETCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// After Settings' language changes (and at the start): load the fonts it needs, downloading the CJK font (in the
/// background, once) when the system has none; English is shown until it is ready.
pub fn language_changed(ctx: &egui::Context) {
    let lang = crate::i18n::current();
    if lang.cjk && cjk_font(lang.code).is_none() {
        // shown in English meanwhile
        crate::i18n::show_english(true);
        if !CJK_FETCHING.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let dest = cjk_download();
                let part = dest.with_extension("download");
                if crate::arcade::files::from() {
                    let _ = std::fs::create_dir_all(dest.parent().unwrap_or(&dest));
                    let got = crate::arcade::files::get(CJK_SHA256, &part, &|| false, &mut |_| {});
                    if got.is_ok() && crate::github::sha256_file(&part).ok().as_deref() == Some(CJK_SHA256) {
                        let _ = std::fs::rename(&part, &dest);
                    }
                }
                for url in CJK_URLS.iter().filter(|_| !dest.exists()) {
                    if crate::github::download(url, &part, |_, _| {}).is_ok()
                        && crate::github::sha256_file(&part).ok().as_deref() == Some(CJK_SHA256)
                        && std::fs::rename(&part, &dest).is_ok() {
                        break;
                    }
                    let _ = std::fs::remove_file(&part);
                }
                CJK_FETCHING.store(false, std::sync::atomic::Ordering::SeqCst);
                if dest.exists() {
                    crate::i18n::show_english(false);
                    setup(&ctx);
                    ctx.request_repaint();
                }
            });
        }
    } else {
        crate::i18n::show_english(false);
    }
    setup(ctx);
    ctx.request_repaint();
}

pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // the CJK language's font, after egui's own (Inter first, then symbols, then this)
    let lang = crate::i18n::current();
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
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let [body, medium, strong, title] = WEIGHTS;
    for (family, (name, data)) in [(FontFamily::Proportional, body), (FontFamily::Name(ROLE_MEDIUM.into()), medium),
                                   (FontFamily::Name(ROLE_STRONG.into()), strong), (FontFamily::Name(ROLE_TITLE.into()), title)] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(data)));
        let mut chain = vec![name.to_string()];
        chain.extend(fallback.iter().cloned());
        chain.extend(fallback_extra.iter().cloned());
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
