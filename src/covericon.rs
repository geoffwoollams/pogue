//! The icon of a game without a picture, for where the cover Pogue draws for it (ui/cover.rs) can't be: the taskbar, the menu of
//! applications, a game's own menu. The cover's colour, with the logo of what runs the game.
//!
//! The logos are the runners' own, made into PNGs by scripts/logos.sh.
use crate::apps::App;
use crate::others::Source;
use crate::wingames::GameKind;
use crate::{icon, paths, util};
use std::path::{Path, PathBuf};

/// What runs a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Logo {
    Wine,
    DosboxX,
    Waydroid,
    Xenia,
    Xbox,
    Psx,
    Ps2,
    Ps3,
    Dolphin,
    Ppsspp,
    Flycast,
    Melonds,
    Retro,
    Scummvm,
    Ruffle,
    Linux,
}

macro_rules! png {
    ($name:literal) => {
        include_bytes!(concat!("../assets/logos/", $name, ".png")).as_slice()
    };
}

impl Logo {
    #[cfg(test)]
    const ALL: [Logo; 16] = [Logo::Wine, Logo::DosboxX, Logo::Waydroid, Logo::Xenia, Logo::Xbox, Logo::Psx, Logo::Ps2, Logo::Ps3,
                             Logo::Dolphin, Logo::Ppsspp, Logo::Flycast, Logo::Melonds, Logo::Retro, Logo::Scummvm, Logo::Ruffle, Logo::Linux];

    pub fn of(a: &App) -> Logo {
        match &a.other {
            Some(g) => Logo::of_game(g.source, g.kind),
            None => Logo::Wine,
        }
    }

    fn of_game(s: Source, kind: Option<GameKind>) -> Logo {
        // a DOS game, or a whole Windows: DOSBox-X runs them
        if s == Source::Windows && matches!(kind, Some(GameKind::Dos | GameKind::Os(_))) { Logo::DosboxX } else { Logo::of_source(s) }
    }

    fn of_source(s: Source) -> Logo {
        match s {
            Source::Steam | Source::Lutris | Source::Heroic | Source::Bottles | Source::Windows => Logo::Wine,
            Source::Android => Logo::Waydroid,
            Source::Xbox360 => Logo::Xenia,
            Source::Xbox => Logo::Xbox,
            Source::Psx => Logo::Psx,
            Source::Ps2 => Logo::Ps2,
            Source::Ps3 => Logo::Ps3,
            Source::Nintendo => Logo::Dolphin,
            Source::Psp => Logo::Ppsspp,
            Source::Dreamcast => Logo::Flycast,
            Source::Nds => Logo::Melonds,
            Source::Cartridge => Logo::Retro,
            Source::Adventure => Logo::Scummvm,
            Source::Flash => Logo::Ruffle,
            Source::Linux => Logo::Linux,
        }
    }

    /// A game another computer tells of: its kind (windows, dos, console, …) and, for a console's, which console.
    pub fn of_kind(kind: &str, console: Option<&str>) -> Logo {
        match kind {
            "dos" => Logo::DosboxX,
            "console" => console.and_then(Source::from_key).map_or(Logo::Wine, Logo::of_source),
            k => Source::from_key(k).map_or(Logo::Wine, Logo::of_source),
        }
    }

    pub fn png(self) -> &'static [u8] {
        match self {
            Logo::Wine => png!("wine"),
            Logo::DosboxX => png!("dosbox-x"),
            Logo::Waydroid => png!("waydroid"),
            Logo::Xenia => png!("xenia"),
            Logo::Xbox => png!("xbox"),
            Logo::Psx => png!("psx"),
            Logo::Ps2 => png!("ps2"),
            Logo::Ps3 => png!("ps3"),
            Logo::Dolphin => png!("dolphin"),
            Logo::Ppsspp => png!("ppsspp"),
            Logo::Flycast => png!("flycast"),
            Logo::Melonds => png!("melonds"),
            Logo::Retro => png!("retro"),
            Logo::Scummvm => png!("scummvm"),
            Logo::Ruffle => png!("ruffle"),
            Logo::Linux => png!("linux"),
        }
    }
}

/// Deep colours that go together, each easy to read white on.
pub const COLOURS: [[u8; 3]; 12] = [
    [0x9C, 0x4A, 0x26], // rust
    [0x8E, 0x39, 0x34], // brick
    [0x94, 0x38, 0x52], // rose
    [0x7C, 0x3B, 0x72], // plum
    [0x62, 0x45, 0x90], // violet
    [0x45, 0x4C, 0x94], // indigo
    [0x2E, 0x5A, 0x9C], // blue
    [0x1F, 0x62, 0x80], // sea
    [0x1D, 0x68, 0x68], // teal
    [0x2C, 0x6A, 0x50], // green
    [0x5A, 0x62, 0x2A], // olive
    [0x85, 0x55, 0x1C], // ochre
];

/// A game's colour, the same on every start and computer (FNV-1a of its title).
pub fn colour(title: &str) -> [u8; 3] {
    let hash = title.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    COLOURS[((hash ^ (hash >> 32)) % COLOURS.len() as u64) as usize]
}

/// The logo's side, of the icon's.
const LOGO: f32 = 0.78;

fn draw(colour: [u8; 3], logo: Logo) -> Option<Vec<u8>> {
    let size = icon::SIZE;
    let mut out = image::RgbaImage::from_fn(size, size, |x, y| {
        let edge = icon::rounded_rect(x as f32 + 0.5, y as f32 + 0.5, 4.0, 4.0, size as f32 - 4.0, size as f32 - 4.0, size as f32 * 0.16);
        let [r, g, b] = colour;
        image::Rgba([r, g, b, (icon::cover(edge) * 255.0).round() as u8])
    });
    let side = (size as f32 * LOGO).round() as u32;
    let picture = image::load_from_memory(logo.png()).ok()?.into_rgba8();
    let picture = image::imageops::resize(&picture, side, side, image::imageops::FilterType::CatmullRom);
    let at = i64::from((size - side) / 2);
    image::imageops::overlay(&mut out, &picture, at, at);
    Some(icon::encode(out.into_raw()))
}

/// The icon's file, made when it isn't there. Games of one colour that the same program runs share it.
pub fn file(title: &str, logo: Logo) -> Option<PathBuf> {
    let [r, g, b] = colour(title);
    let file = paths::gui_data().join("covers").join(format!("{}-{r:02x}{g:02x}{b:02x}.png", format!("{logo:?}").to_lowercase()));
    if !file.is_file() {
        util::write_atomic(&file, &draw([r, g, b], logo)?).ok()?;
    }
    Some(file)
}

/// The icon of the game with this id. `title`: what it is called, for one whose own name isn't kept.
pub fn of_id(id: &str, title: &str) -> Option<PathBuf> {
    let (source, native) = id.split_once(':').and_then(|(s, n)| Some((Source::from_key(s)?, n))).unwrap_or((Source::Steam, ""));
    // (the cover's colour goes by the game's own name, also once the player gave it another)
    let (own, kind) = match source {
        Source::Windows => crate::wingames::load(native).map_or((None, None), |g| (Some(g.title.clone()), Some(g.kind()))),
        s => (crate::consoles::Console::of(s).and_then(|c| c.known(native)).map(|k| k.name), None),
    };
    file(own.as_deref().unwrap_or(title), Logo::of_game(source, kind))
}

/// A game's picture when there is one, else its icon from here.
pub fn or_own(picture: Option<&Path>, id: &str, title: &str) -> Option<PathBuf> {
    picture.filter(|p| p.is_file()).map(Path::to_path_buf).or_else(|| of_id(id, title))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(source: Option<Source>, kind: Option<GameKind>) -> App {
        let game = source.map(|source| {
            let mut g = crate::others::from_wingame(&Default::default());
            (g.source, g.kind) = (source, kind);
            Box::new(g)
        });
        App { name: "kites".into(), other: game, ..Default::default() }
    }

    #[test]
    fn logo_of_what_runs_it() {
        assert_eq!(Logo::of(&app(None, None)), Logo::Wine);
        assert_eq!(Logo::of(&app(Some(Source::Windows), Some(GameKind::Windows))), Logo::Wine);
        assert_eq!(Logo::of(&app(Some(Source::Windows), Some(GameKind::Win3x))), Logo::Wine);
        assert_eq!(Logo::of(&app(Some(Source::Windows), Some(GameKind::Dos))), Logo::DosboxX);
        assert_eq!(Logo::of(&app(Some(Source::Windows), Some(GameKind::Os(crate::guestos::OsVersion::Win95)))), Logo::DosboxX);
        assert_eq!(Logo::of(&app(Some(Source::Steam), None)), Logo::Wine);
        assert_eq!(Logo::of(&app(Some(Source::Android), None)), Logo::Waydroid);
        // every console has its own runner's
        let consoles: std::collections::HashSet<Logo> = crate::consoles::Console::ALL.iter().map(|c| Logo::of(&app(Some(c.source()), None))).collect();
        assert_eq!(consoles.len(), crate::consoles::Console::ALL.len());
        assert!(!consoles.contains(&Logo::Wine));
        assert_eq!(Logo::of_kind("console", Some("ps2")), Logo::Ps2);
        assert_eq!(Logo::of_kind("console", Some("gamecube")), Logo::Dolphin);
        assert_eq!(Logo::of_kind("dos", None), Logo::DosboxX);
        assert_eq!(Logo::of_kind("android", None), Logo::Waydroid);
        assert_eq!(Logo::of_kind("store", None), Logo::Wine);
        for logo in Logo::ALL {
            let img = image::load_from_memory(logo.png()).unwrap().into_rgba8();
            assert!(img.width() == 256 && img.get_pixel(0, 0).0[3] == 0, "{logo:?}");
        }
    }

    #[test]
    fn an_icon_has_the_covers_colour_and_the_logo() {
        let [r, g, b] = colour("Kites");
        let img = image::load_from_memory(&draw([r, g, b], Logo::Ps2).unwrap()).unwrap().into_rgba8();
        assert_eq!((img.width(), img.get_pixel(0, 0).0[3]), (icon::SIZE, 0));
        assert_eq!(img.get_pixel(14, icon::SIZE / 2).0, [r, g, b, 255]);
        assert!(img.pixels().filter(|p| p.0[3] == 255 && p.0[..3] != [r, g, b]).count() > 5000);
        assert_ne!(draw([r, g, b], Logo::Ps2), draw([r, g, b], Logo::Psx));
    }

    #[test]
    fn a_game_without_a_picture_has_one_made() {
        let made = of_id("ps2:nothing-like-it", "Kites").unwrap();
        assert_eq!(made.file_name().unwrap(), "ps2-5a622a.png");
        assert_eq!(or_own(None, "ps2:nothing-like-it", "Kites"), Some(made.clone()));
        assert_eq!(or_own(Some(&made), "psx:another", "Another"), Some(made));
    }
}
