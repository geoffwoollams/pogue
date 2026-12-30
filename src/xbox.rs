//! Original Xbox games (disc images and game folders), run by xbox-pogue. What is the same for every console is in
//! consoles.rs.
//!
//! `downloads_xbox.txt` in xbox-pogue's repository lists the program. Its patches come with it, and it takes the ones
//! a player puts into `data/patches/` too.
use crate::consoles::{error_code, extras, last_line, title_key, Console, Extra, Known, Options, Part, Runner, RUNTIME};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct XboxPogue;

/// The languages the console has.
const LANGUAGES: [&str; 9] = ["en", "ja", "de", "fr", "es", "it", "ko", "zh", "pt"];

impl Runner for XboxPogue {
    fn program(&self) -> &'static str {
        "xbox-pogue"
    }
    fn data_var(&self) -> &'static str {
        "XBOX_POGUE_DATA"
    }
    fn list_url(&self) -> &'static str {
        "https://raw.githubusercontent.com/geoffwoollams/xbox-pogue/main/downloads_xbox.txt"
    }
    fn list_var(&self) -> &'static str {
        "POGUE_TEST_XBOX_LIST"
    }
    fn parts(&self) -> &'static [Part] {
        const PARTS: [Part; 1] = [Part { name: RUNTIME, size: 4_000_000, into: "runtime", only: None, optional: false, given: None }];
        &PARTS
    }
    fn may_not_be_out(&self) -> bool {
        true
    }

    /// By the code in what it printed; its own message for one Pogue doesn't know.
    fn why(&self, said: &str) -> String {
        let console = Console::Xbox.name();
        let code = error_code(said);
        match code.as_deref().unwrap_or("") {
            "no-file" => t!("its files aren't where they were").into(),
            "no-permission" => t!("its files can't be read: check their permissions").into(),
            "no-game" | "not-a-game" | "xbox-360" => t!("no {console} game was found in it", console),
            "incomplete" => t!("its files are damaged or incomplete").into(),
            "already-running" => t!("another {console} game is running: close it first", console),
            "data-folder" => t!("the folder for its saves can't be written to").into(),
            "no-window" => t!("it couldn't open a window").into(),
            "no-graphics" => t!("the graphics card can't run it: {console} games need Vulkan", console),
            "processor" => t!("this computer's processor can't run {console} games", console),
            "controllers-failed" => t!("the controllers can't be read").into(),
            "crashed" => t!("the game crashed").into(),
            "not-responding" => t!("the game stopped responding").into(),
            _ => last_line(self.program(), said).to_string(),
        }
    }

    /// Two copies of a game (two editions, or programs without a number of their own) are two games. One whose files
    /// were moved is the same.
    fn keep(&self, all: &mut BTreeMap<String, Known>, k: Known) -> String {
        let first = title_key(&k);
        let id = all.iter().find(|(_, o)| o.path == k.path).map(|(id, _)| id.clone()).unwrap_or_else(|| {
            let free = |id: &String| all.get(id).is_none_or(|o| !o.path.exists() && o.version == k.version);
            std::iter::once(first.clone()).chain((2..).map(|n| format!("{first}-{n}"))).find(free).unwrap_or(first)
        });
        all.insert(id.clone(), k);
        id
    }

    fn settings(&self, o: &Options) -> Vec<String> {
        let mut s = Vec::new();
        if o.resolution > 0 && self.resolutions().iter().any(|r| r.0 == o.resolution) {
            s.push(format!("resolution={}", o.resolution));
        }
        for (on, setting) in [(o.widescreen, "widescreen=on"), (o.fast_loading, "fast_loading=on"), (o.frame_rate, "show_fps=on"), (!o.vibration, "rumble=off")] {
            if on {
                s.push(setting.to_string());
            }
        }
        // (Pogue's language may not be the desktop's)
        let language = crate::i18n::current().code.split('-').next().unwrap_or("en");
        // (it has none of these)
        let language = if ["hi", "ar", "id", "vi", "th"].contains(&language) { "en" } else { language };
        s.extend(LANGUAGES.contains(&language).then(|| format!("language={language}")));
        s
    }
    fn resolutions(&self) -> &'static [(u8, &'static str)] {
        &[(0, n!("Automatic")), (1, n!("Console's own, 480p (fastest)")), (2, "2x (960p)"), (3, "3x (1440p)"), (4, "4x (1920p)"), (5, "5x (2400p)")]
    }

    fn patches_of(&self, k: &Known) -> Option<Vec<OsString>> {
        Some(vec![k.path.clone().into()])
    }
    fn strict_patches(&self) -> bool {
        true
    }
    /// (its hard disk says which console it is, and `patches` itself what each ran with)
    fn linked(&self) -> &'static [&'static str] {
        &["patches/mods", "patches/cheats"]
    }
    fn copied(&self) -> &'static [&'static str] {
        &["shaders"]
    }

    fn extras(&self, c: Console, place: &Path) -> Result<Vec<Extra>, String> {
        extras::anywhere(c, place)
    }
    fn takes_update(&self, c: Console, k: &Known, e: &Extra) -> Option<extras::Takes> {
        extras::fits(c, k, e)
    }
    fn start_with(&self, c: Console, k: &Known, _: &Options) -> Result<Vec<OsString>, String> {
        Ok(extras::given(c, k))
    }
    fn takes_in(&self, place: &Path) -> bool {
        extras::is_dlc(place)
    }
    fn is_place_of(&self, place: &Path, id: &str) -> bool {
        extras::is_dlc_of(place, id)
    }
    fn take_in(&self, c: Console, from: &Path, files: &[PathBuf], data: &Path) -> Result<(), String> {
        extras::take_in(c, from, files, data)
    }
    fn installed(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        extras::came_with(data, k)
    }

    fn kept(&self, _: Console, data: &Path, k: &Known) -> Vec<String> {
        let own = self.saves(data, k).into_iter().filter(|p| !p.starts_with(data.join("states")));
        let small = own.filter(|p| !p.starts_with(data.join("hdd/Partition1/TDATA")) || crate::saves::size_and_newest(p).0 <= MOST_TEMPORARY);
        crate::consoles::within(data, small.collect())
    }

    /// Its folders on the console's hard disk, and its saved states.
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        let id = k.title_id.to_lowercase();
        ["hdd/Partition1/UDATA", "hdd/Partition1/TDATA", "states"].iter()
            .flat_map(|d| std::fs::read_dir(data.join(d)).into_iter().flatten().flatten())
            .filter(|f| {
                let name = f.file_name().to_string_lossy().to_lowercase();
                name == id || name.strip_prefix(&id).is_some_and(|v| v.starts_with('.'))
            }).map(|f| f.path()).collect()
    }
}

/// What a game may have among its temporary files that is progress is small: more than this is a cache.
const MOST_TEMPORARY: u64 = 64 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_a_game_did_not_start() {
        let said = |code: &str| format!("some {{ driver says\n{{\n  \"error\": {{\n    \"code\": \"{code}\",\n    \"message\": \"in English\"\n  }}\n}}\nxbox-pogue: in English\n");
        assert_eq!(XboxPogue.why(&said("no-graphics")), "the graphics card can't run it: Xbox games need Vulkan");
        assert_eq!(XboxPogue.why(&said("crashed")), "the game crashed");
        // one this Pogue doesn't know, and nothing at all
        assert_eq!(XboxPogue.why(&said("new-one")), "in English");
        assert_eq!((XboxPogue.why("").as_str(), XboxPogue.why("\"error\" {").as_str()), ("", ""));
    }

    #[test]
    fn two_copies_and_a_moved_one() {
        let d = std::env::temp_dir().join(format!("pogue-xbox-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let game = |file: &str, version: u32| {
            std::fs::write(d.join(file), "").unwrap();
            Known { path: d.join(file), name: "Game".into(), title_id: "4D530003".into(), version: Some(version), ..Default::default() }
        };
        let mut all = BTreeMap::new();
        assert_eq!(XboxPogue.keep(&mut all, game("a.iso", 1)), "4d530003");
        assert_eq!(XboxPogue.keep(&mut all, game("a.iso", 1)), "4d530003");
        assert_eq!(XboxPogue.keep(&mut all, game("b.iso", 2)), "4d530003-2");
        std::fs::remove_file(d.join("b.iso")).unwrap();
        assert_eq!(XboxPogue.keep(&mut all, game("c.iso", 2)), "4d530003-2");
        assert_eq!(all.values().map(|k| k.path.clone()).collect::<Vec<_>>(), [d.join("a.iso"), d.join("c.iso")]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn options_as_the_runner_takes_them() {
        assert_eq!(XboxPogue.settings(&Options::default()), ["language=en"]);
        let o = Options { resolution: 3, widescreen: true, fast_loading: true, frame_rate: true, vibration: false, sharp: true, ..Default::default() };
        assert_eq!(XboxPogue.settings(&o), ["resolution=3", "widescreen=on", "fast_loading=on", "show_fps=on", "rumble=off", "language=en"]);
    }

    #[test]
    fn saves_are_a_games_own() {
        let d = std::env::temp_dir().join(format!("pogue-xbox-saves-{}", std::process::id()));
        for f in ["hdd/Partition1/UDATA/4d530003", "hdd/Partition1/UDATA/4d530004", "states/4D530003.1", "states/4D5300031"] {
            std::fs::create_dir_all(d.join(f)).unwrap();
        }
        let k = Known { title_id: "4D530003".into(), ..Default::default() };
        assert_eq!(XboxPogue.saves(&d, &k), [d.join("hdd/Partition1/UDATA/4d530003"), d.join("states/4D530003.1")]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
