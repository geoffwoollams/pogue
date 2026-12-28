//! Xbox 360 games (disc images, game folders and packages), run by xenia-pogue. What is the same for every console is in
//! consoles.rs.
//!
//! `downloads_xenia.txt` in xenia-pogue's repository lists the program and `patches`: the game patches xenia's community
//! keeps (a higher frame rate, no motion blur ...), from their own repository.
use crate::consoles::{last_line, title_key, Console, Known, Options, Part, Runner, RUNTIME};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct XeniaPogue;

/// Where what no player owns is, and in a game's folder there its extra content and its updates.
const EVERYBODYS: &str = "content/0000000000000000";
const EXTRA: &str = "00000002";
const UPDATE: &str = "000B0000";

impl Runner for XeniaPogue {
    fn program(&self) -> &'static str {
        "xenia-pogue"
    }
    fn data_var(&self) -> &'static str {
        "XENIA_POGUE_DATA"
    }
    fn list_url(&self) -> &'static str {
        "https://raw.githubusercontent.com/geoffwoollams/xenia-pogue/main/downloads_xenia.txt"
    }
    fn list_var(&self) -> &'static str {
        "POGUE_TEST_XBOX360_LIST"
    }
    fn parts(&self) -> &'static [Part] {
        // (of the patches' whole repository, only its folder of patches)
        const PARTS: [Part; 2] = [
            Part { name: RUNTIME, size: 7_000_000, into: "runtime", only: None, optional: false, given: None },
            Part { name: "patches", size: 340_000, into: "data/patches", only: Some(("*/patches/*.patch.toml", 2)), optional: true, given: None },
        ];
        &PARTS
    }

    /// Its last message, which is one of a few or somebody else's.
    fn why(&self, said: &str) -> String {
        let console = Console::Xbox360.name();
        let line = last_line(self.program(), said);
        if let Some(n) = line.strip_prefix("disc ").and_then(|l| l.strip_suffix(" of the game is missing")) {
            return t!("it asks for disc {n}, which isn't in the library: add it to this game by dropping it on Pogue", n);
        }
        match line {
            "the game crashed" => t!("the game crashed").into(),
            "the game could not be started" => t!("the game couldn't be started: its files may be damaged or incomplete").into(),
            "the game's files are missing" => t!("its files aren't where they were").into(),
            "no Xbox 360 game was found there" => t!("no {console} game was found in it", console),
            "the graphics card or the sound could not be used" => t!("the graphics card can't run it: {console} games need Vulkan", console),
            other => other.to_string(),
        }
    }

    /// The discs of one game, dropped one by one, are one game.
    fn keep(&self, all: &mut BTreeMap<String, Known>, mut k: Known) -> String {
        let id = title_key(&k);
        if let Some(before) = all.get(&id).filter(|b| b.path != k.path && b.path.is_file() && b.hash != k.hash) {
            let mut discs = if before.discs.is_empty() { vec![before.path.clone()] } else { before.discs.clone() };
            discs.extend(if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() }.into_iter().filter(|d| !before.discs.contains(d)));
            k = Known { discs, ..before.clone() };
        }
        all.insert(id.clone(), k);
        id
    }

    fn settings(&self, o: &Options) -> Vec<String> {
        let mut s = Vec::new();
        if o.resolution > 0 && self.resolutions().iter().any(|r| r.0 == o.resolution) {
            s.extend(["x", "y"].map(|a| format!("draw_resolution_scale_{a}={}", o.resolution)));
        }
        for (on, setting) in [(o.sharp, "anisotropic_override=5"), (o.frame_rate, "fps_overlay=true"),
                              (!o.vibration, "vibration=false"), (o.full_games, "license_mask=1")] {
            if on {
                s.push(setting.to_string());
            }
        }
        s
    }
    fn resolutions(&self) -> &'static [(u8, &'static str)] {
        &[(0, n!("Automatic")), (1, n!("Console's own, 720p (fastest)")), (2, "2x (1440p)"), (3, "3x (2160p)")]
    }

    fn patches_of(&self, k: &Known) -> Option<Vec<OsString>> {
        (!k.hash.is_empty()).then(|| vec![k.title_id.clone().into(), k.hash.clone().into()])
    }

    fn is_heavy(&self) -> bool {
        true
    }
    fn linked(&self) -> &'static [&'static str] {
        &["patches"]
    }
    fn copied(&self) -> &'static [&'static str] {
        &["cache_host"]
    }
    fn passing(&self) -> &'static [&'static str] {
        &["cache"]
    }

    /// The saves only: what was downloaded for the game is beside them.
    fn kept(&self, _: Console, data: &Path, k: &Known) -> Vec<String> {
        crate::consoles::within(data, self.saves(data, k).into_iter().map(|d| d.join("00000001")).filter(|d| d.is_dir()).collect())
    }

    /// Its updates and extra content. They are everybody's, in the folder of no player.
    fn goes_along(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        fn look(dir: &Path, data: &Path, all: &mut Vec<PathBuf>) {
            for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                match f.file_type() {
                    Ok(t) if t.is_dir() => look(&f.path(), data, all),
                    Ok(t) if t.is_file() => all.extend(f.path().strip_prefix(data).map(Path::to_path_buf)),
                    _ => {}
                }
            }
        }
        let mut all = Vec::new();
        for f in std::fs::read_dir(data.join(EVERYBODYS)).into_iter().flatten().flatten().filter(|f| f.file_name().eq_ignore_ascii_case(&k.title_id)) {
            look(&f.path(), data, &mut all);
        }
        all.retain(|f| self.takes_in(f));
        all
    }
    fn is_place_of(&self, place: &Path, id: &str) -> bool {
        place.strip_prefix(EVERYBODYS).is_ok_and(|r| r.iter().next().is_some_and(|t| t.eq_ignore_ascii_case(id)))
    }
    fn takes_in(&self, place: &Path) -> bool {
        let Ok(rest) = place.strip_prefix(EVERYBODYS) else { return false };
        let parts: Vec<_> = rest.iter().filter_map(|p| p.to_str()).collect();
        let (title, kind) = match parts.as_slice() {
            [title, "Headers", kind, _] | [title, kind, _, ..] => (title, kind),
            _ => return false,
        };
        title.len() == 8 && title.chars().all(|c| c.is_ascii_hexdigit()) && [EXTRA, UPDATE].iter().any(|k| k.eq_ignore_ascii_case(kind))
    }

    /// A folder for each player, with one for each game in it.
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        std::fs::read_dir(data.join("content")).into_iter().flatten().flatten()
            .flat_map(|player| std::fs::read_dir(player.path()).into_iter().flatten().flatten())
            .filter(|g| g.file_name().to_string_lossy().eq_ignore_ascii_case(&k.title_id)).map(|g| g.path()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_as_the_runner_describes_it() {
        let k: Vec<Known> = serde_json::from_str(r#"[{"path":"/g/WET","name":"WET","title_id":"425307DB","media_id":"1","hash":"9A08","icon":null,"discs":[]}]"#).unwrap();
        assert_eq!(XeniaPogue.keep(&mut BTreeMap::new(), k[0].clone()), "425307db");
        assert_eq!(Options::default().patches.len() + XeniaPogue.settings(&Options::default()).len(), 1);
        assert!(XeniaPogue.settings(&serde_json::from_str::<Options>(r#"{"full_games":false}"#).unwrap()).is_empty());
        let o: Options = serde_json::from_str(r#"{"resolution":2,"sharp":true,"frame_rate":true,"vibration":false,"full_games":true}"#).unwrap();
        assert_eq!(XeniaPogue.settings(&o), ["draw_resolution_scale_x=2", "draw_resolution_scale_y=2", "anisotropic_override=5", "fps_overlay=true", "vibration=false", "license_mask=1"]);
        // options kept by a Pogue without these
        assert!(serde_json::from_str::<Options>(r#"{"windowed":true}"#).unwrap().vibration);
        assert_eq!(title_key(&Known { name: "My Game".into(), title_id: "00000000".into(), ..Default::default() }), crate::util::slug("My Game"));
    }

    #[test]
    fn what_it_says_went_wrong() {
        assert_eq!(XeniaPogue.why("i> starting\nxenia-pogue: the game crashed\n"), "the game crashed");
        assert!(XeniaPogue.why("xenia-pogue: disc 2 of the game is missing").contains("disc 2"));
        assert_eq!(XeniaPogue.why("nothing of its own"), "");
    }
}
