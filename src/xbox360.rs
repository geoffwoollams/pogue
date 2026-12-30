//! Xbox 360 games (disc images, game folders and packages), run by xenia-pogue. What is the same for every console is in
//! consoles.rs.
//!
//! `downloads_xenia.txt` in xenia-pogue's repository lists the program and `patches`: the game patches xenia's community
//! keeps (a higher frame rate, no motion blur ...), from their own repository.
use crate::consoles::{last_line, title_key, Console, Known, Options, Part, Runner, RUNTIME};
use crate::jobs::Ctx;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct XeniaPogue;

/// Where what no player owns is, and in a game's folder there its extra content and its updates.
const EVERYBODYS: &str = "content/0000000000000000";
const EXTRA: &str = "00000002";
const UPDATE: &str = "000B0000";

/// Extra content or an update, as the runner describes it.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Extra {
    title_id: String,
    name: String,
    /// The game's name, when it says that.
    game: String,
}

impl Extra {
    /// What to say once it is installed.
    fn added(&self, all: &BTreeMap<String, Known>) -> String {
        let name = if self.name.trim().is_empty() { &self.title_id } else { &self.name };
        if let Some(k) = all.values().find(|k| k.title_id.eq_ignore_ascii_case(&self.title_id)) {
            return t!("{name} is added to {title}", name, title = k.name);
        }
        let title = if self.game.trim().is_empty() { &self.title_id } else { &self.game };
        t!("{name} is installed, but its game isn't in your library yet: {title}", name, title)
    }
}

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
            l if l.starts_with("it couldn't be installed: ") => t!("it couldn't be installed: it may be damaged, or the disk full").into(),
            l if l.starts_with("the file is damaged or incomplete: ") => t!("its files are damaged or incomplete").into(),
            "the game could not be started" => t!("the game couldn't be started: its files may be damaged or incomplete").into(),
            "the game's files are missing" => t!("its files aren't where they were").into(),
            "no Xbox 360 game was found there" => t!("no {console} game was found in it", console),
            "the graphics card or the sound could not be used" => t!("the graphics card can't run it: {console} games need Vulkan", console),
            other => other.to_string(),
        }
    }

    /// Extra content and updates, where there is no game beside them: they are installed for theirs.
    fn take(&self, ctx: &Ctx, c: Console, place: &Path) -> Option<Result<String, String>> {
        let content = |what: &str| {
            let mut cmd = c.command();
            cmd.args(["content", what]).arg(place);
            cmd
        };
        // (an older one doesn't know the command)
        let found: Vec<Extra> = c.ask(&mut content("list")).ok()?;
        if found.is_empty() || c.info(place).is_ok_and(|games| !games.is_empty()) {
            return None;
        }
        ctx.step(t!("Installing {name}", name = place.file_name().unwrap_or_default().to_string_lossy()));
        let mut install = content("install");
        install.arg("--progress");
        let done: Result<Vec<Extra>, String> = c.ask_with_progress(ctx, &mut install);
        ctx.progress(None);
        Some(done.map(|all| {
            let games = c.games();
            all.iter().map(|e| e.added(&games)).collect::<Vec<_>>().join("\n")
        }))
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

    /// Its updates and extra content: a game only reads them.
    fn fill(&self, main: &Path, own: &Path, k: &Known) -> std::io::Result<()> {
        let from = main.join(EVERYBODYS);
        for game in folders_of(&from, k) {
            let to = own.join(EVERYBODYS).join(game.file_name().unwrap_or_default());
            for kind in entries(&game).iter().filter(|f| f.file_name().is_some_and(|n| [EXTRA, UPDATE].iter().any(|t| n.eq_ignore_ascii_case(t)))) {
                crate::instances::renew(kind, &to.join(kind.file_name().unwrap_or_default()), |_| true)?;
            }
        }
        Ok(())
    }

    /// The saves only: what was downloaded for the game is beside them.
    fn kept(&self, _: Console, data: &Path, k: &Known) -> Vec<String> {
        crate::consoles::within(data, self.saves(data, k).into_iter().map(|d| if d.ends_with("00000001") { d } else { d.join("00000001") }).filter(|d| d.is_dir()).collect())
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

    /// Its updates and extra content, as gone with the game only when the player wants that.
    fn installed(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        folders_of(&data.join(EVERYBODYS), k).into_iter()
            .flat_map(|g| ["", "Headers"].into_iter().flat_map(move |h| { let g = g.clone(); [EXTRA, UPDATE].map(|t| g.join(h).join(t)) }))
            .filter(|f| f.is_dir()).collect()
    }

    /// A folder for each player, with one for each game in it. What no player owns is there too, without its updates and
    /// extra content: they aren't progress.
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        let nobodys = data.join(EVERYBODYS);
        entries(&data.join("content")).into_iter().flat_map(|player| {
            let games = folders_of(&player, k);
            if player != nobodys {
                return games;
            }
            games.iter().flat_map(|g| entries(g)).filter(|f| f.file_name().is_some_and(|n| ![EXTRA, UPDATE, "Headers"].iter().any(|o| n.eq_ignore_ascii_case(o)))).collect()
        }).collect()
    }
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

/// The game's folders in a player's.
fn folders_of(player: &Path, k: &Known) -> Vec<PathBuf> {
    entries(player).into_iter().filter(|g| g.file_name().is_some_and(|n| n.eq_ignore_ascii_case(&k.title_id))).collect()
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
        assert_eq!(XeniaPogue.why("xenia-pogue: the file is damaged or incomplete: /g/extra"), "its files are damaged or incomplete");
        assert!(XeniaPogue.why("xenia-pogue: it couldn't be installed: No space left on device").contains("the disk full"));
    }

    #[test]
    fn saves_are_not_extra_content() {
        let d = std::env::temp_dir().join(format!("pogue-xbox360-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["E030000000000001/425307DB/00000001/save", "E030000000000001/000000B0/00000001/save", "0000000000000000/425307db/00000001/save",
            "0000000000000000/425307db/00000002/extra", "0000000000000000/425307db/000B0000/update", "0000000000000000/425307db/Headers/00000002/extra.header"] {
            std::fs::create_dir_all(d.join("content").join(f)).unwrap();
        }
        let k = Known { title_id: "425307DB".into(), ..Default::default() };
        let seen = |mut all: Vec<PathBuf>| { all.sort(); crate::consoles::within(&d.join("content"), all) };
        assert_eq!(seen(XeniaPogue.saves(&d, &k)), ["0000000000000000/425307db/00000001", "E030000000000001/425307DB"]);
        assert_eq!(seen(XeniaPogue.installed(&d, &k)), ["00000002", "000B0000", "Headers/00000002"].map(|f| format!("0000000000000000/425307db/{f}")));
        // another player's console has the content too, and none of the saves
        let own = d.join("own");
        for f in ["00000001/save", "00000002/extra"] {
            std::fs::write(d.join("content/0000000000000000/425307db").join(f).join("x"), "x").unwrap();
        }
        XeniaPogue.fill(&d, &own, &k).unwrap();
        assert!(own.join("content/0000000000000000/425307db/00000002/extra/x").is_file());
        assert!(!own.join("content/0000000000000000/425307db/00000001").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
