//! The games set up in Pogue (`pogue --known-games`), to import: one not in the list comes in as a new entry; one
//! already in it (by its program's hash, a Store app by its package) can update its entry with the name and options it
//! has in Pogue. An entry's pictures are never replaced: a game's icon only goes into an entry that has none.
use crate::data::{self, kind_of, kind_label, list_of, str_of, List};
use crate::schema::{self, For, Kind};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A game set up in Pogue.
pub struct PogueGame {
    pub title: String,
    /// The name is one Pogue made up from the program (so never the list's).
    title_auto: bool,
    pub kind: For,
    pub exe: Option<PathBuf>,
    pub sha: Option<String>,
    pub package: Option<String>,
    /// A console's game: what Pogue calls it.
    pub game: Option<String>,
    pub family: Option<String>,
    /// Its options as the list writes them (Pogue leaves out what is its default).
    pub options: Map<String, Value>,
    /// The icon the player chose for it.
    pub icon: Option<PathBuf>,
    /// A Store app's Store ID and the free add-ons the Microsoft Store listed for it.
    pub store_id: Option<String>,
    pub addons: Vec<Value>,
    /// The entry Pogue matched it to, by id.
    known: Option<String>,
    /// The entry it is in the list as, by id.
    pub listed: Option<String>,
    /// What updating that entry would change.
    pub changes: Vec<Change>,
    pub pick: bool,
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Title(String, String),
    /// An option ("dos.cycles", "controls.a"): from, to (None: not set).
    Option(String, Option<Value>, Option<Value>),
    /// The entry has no icon: the one chosen in Pogue goes in.
    Icon,
    /// The free add-ons the Store lists differ from the entry's: their names, the list's and Pogue's.
    Addons(Vec<String>, Vec<String>),
}

impl PogueGame {
    /// Whether there's something to import: a new game, or a listed one that differs.
    pub fn importable(&self) -> bool {
        match &self.listed {
            Some(_) => !self.changes.is_empty(),
            None => self.sha.is_some() || self.package.is_some() || self.game.is_some(),
        }
    }
}

/// The games Pogue has set up, from `pogue --known-games`.
pub fn read(pogue: &Path) -> Result<Vec<PogueGame>, String> {
    let out = std::process::Command::new(pogue).arg("--known-games").stdin(std::process::Stdio::null()).output()
        .map_err(|e| format!("couldn't start {}: {e}", pogue.display()))?;
    let Ok(Value::Array(games)) = serde_json::from_slice::<Value>(&out.stdout) else {
        return Err(format!("{} doesn't list its games: it needs to be a Pogue with --known-games (build it with scripts/build.sh)", pogue.display()));
    };
    Ok(games.iter().map(from_json).collect())
}

fn from_json(g: &Value) -> PogueGame {
    let s = |k: &str| g.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).map(String::from);
    let kind = match s("kind").as_deref() {
        Some("store") => For::Store,
        Some("console") => For::Console,
        Some("dos") => For::Dos,
        Some("win3x") => For::Win3x,
        _ => For::Windows,
    };
    PogueGame {
        title: s("title").unwrap_or_default(), title_auto: g.get("title_auto").and_then(Value::as_bool).unwrap_or(false), kind, exe: s("exe").map(PathBuf::from), sha: s("sha256"), package: s("package"), game: s("game"),
        family: s("family"), options: g.get("options").and_then(Value::as_object).cloned().unwrap_or_default(),
        icon: s("icon").map(PathBuf::from), store_id: s("store_id"),
        addons: g.get("addons").and_then(Value::as_array).cloned().unwrap_or_default(), known: s("known"), listed: None, changes: Vec::new(), pick: false,
    }
}

/// The entry a game is in the list as: by its program's hash or package, else the one Pogue matched it to.
fn entry_of(list: &List, g: &PogueGame) -> Option<usize> {
    let by_key = list.apps().iter().position(|e| match g.kind {
        For::Store => list_of(e, "package").iter().any(|p| [&g.package, &g.family].iter().any(|n| n.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(p)))),
        For::Console => list_of(e, "game").iter().any(|p| g.game.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(p))),
        _ => g.sha.as_ref().is_some_and(|s| list_of(e, "sha256").iter().any(|h| h.eq_ignore_ascii_case(s))),
    });
    by_key.or_else(|| g.known.as_ref().and_then(|id| list.find(id)))
}

/// Find each game's entry, and what importing it there changes.
pub fn match_list(list: &List, games: &mut [PogueGame]) {
    for g in games.iter_mut() {
        let i = entry_of(list, g);
        g.listed = i.map(|i| str_of(&list.apps()[i], "id"));
        g.changes = i.map(|i| changes(&list.apps()[i], g)).unwrap_or_default();
        g.pick = false;
    }
}

/// Whether a flattened key is an option the list sets for this kind of game.
fn listed_key(key: &str, k: For) -> bool {
    schema::FIELDS.iter().any(|f| f.games.contains(&k) && (f.key == key || (matches!(f.kind, Kind::Controls) && key.starts_with("controls."))))
}

/// Options flattened ("dos.cycles", "controls.a"), those this kind of game may set.
fn flat(options: &Map<String, Value>, k: For) -> BTreeMap<String, Value> {
    let e = serde_json::json!({ "options": options });
    data::flat_options(&e).into_iter().filter(|(key, _)| listed_key(key, k)).collect()
}

/// The same value (2 and 2.0 alike).
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// What importing a game into its entry changes: its name (not one Pogue made up, nor a Store app's: Pogue shows the
/// list's), every option
/// the entry may set to the game's, and an icon where the entry has none.
pub fn changes(entry: &Value, g: &PogueGame) -> Vec<Change> {
    let k = kind_of(entry);
    let mut out = Vec::new();
    let title = str_of(entry, "title");
    if k != For::Store && !g.title_auto && !g.title.trim().is_empty() && g.title.trim() != title {
        out.push(Change::Title(title, g.title.trim().to_string()));
    }
    let have = entry.get("options").and_then(Value::as_object).map(|o| flat(o, k)).unwrap_or_default();
    let want = flat(&g.options, k);
    let keys: BTreeSet<&String> = have.keys().chain(want.keys()).collect();
    for key in keys {
        if !same(have.get(key), want.get(key)) {
            out.push(Change::Option(key.clone(), have.get(key).cloned(), want.get(key).cloned()));
        }
    }
    if g.icon.as_ref().is_some_and(|p| p.is_file()) && entry.get("icon").is_none() {
        out.push(Change::Icon);
    }
    // add-ons: Pogue's replace the entry's when they differ (the Store's list being the newer); none in Pogue (the
    // Store didn't answer) never empties the entry
    let ids = |v: &[Value]| v.iter().map(|a| str_of(a, "store_id").to_ascii_uppercase()).collect::<BTreeSet<_>>();
    let have = entry.get("addons").and_then(Value::as_array).cloned().unwrap_or_default();
    if !g.addons.is_empty() && ids(&have) != ids(&g.addons) {
        out.push(Change::Addons(addon_names(&have), addon_names(&g.addons)));
    }
    out
}

fn addon_names(v: &[Value]) -> Vec<String> {
    v.iter().map(|a| Some(str_of(a, "title")).filter(|t| !t.is_empty()).unwrap_or_else(|| str_of(a, "store_id"))).collect()
}

/// Put a game's free add-ons (and Store ID) in its entry.
fn set_addons(e: &mut Value, g: &PogueGame) {
    if g.addons.is_empty() {
        return;
    }
    if let Some(id) = &g.store_id {
        data::set_str(e, "store_id", id);
    }
    e["addons"] = Value::Array(g.addons.clone());
}

/// Import a game: into its entry, or as a new one. The entry's index.
pub fn import(list: &mut List, g: &PogueGame) -> Option<usize> {
    let i = match g.listed.as_ref().and_then(|id| list.find(id)) {
        Some(i) => {
            let e = &mut list.apps_mut()[i];
            for c in &g.changes {
                match c {
                    Change::Title(_, t) => data::set_str(e, "title", t),
                    Change::Option(key, _, v) => data::set_option(e, key, v.clone()),
                    Change::Icon => {}
                    Change::Addons(..) => set_addons(e, g),
                }
            }
            i
        }
        None => {
            let id = list.new_id(&g.title, None);
            let mut e = serde_json::json!({ "id": id, "title": g.title, "kind": data::kind_key(g.kind) });
            match g.kind {
                For::Store => e["package"] = serde_json::json!([g.package.clone()?]),
                For::Console => e["game"] = serde_json::json!([g.game.clone()?]),
                _ => {
                    let exe = g.exe.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    data::set_str(&mut e, "exe", &exe);
                    e["sha256"] = serde_json::json!([g.sha.clone()?]);
                }
            }
            for (key, v) in flat(&g.options, g.kind) {
                data::set_option(&mut e, &key, Some(v));
            }
            set_addons(&mut e, g);
            list.apps_mut().push(e);
            list.apps().len() - 1
        }
    };
    let new = g.listed.is_none();
    if (new || g.changes.contains(&Change::Icon)) && list.apps()[i].get("icon").is_none() {
        if let Some(d) = g.icon.as_ref().and_then(|p| std::fs::read(p).ok()) {
            let _ = data::set_art(list, i, "icon", &d);
        }
    }
    Some(i)
}

/// A change as a line to show.
pub fn describe(c: &Change, k: For) -> String {
    match c {
        Change::Title(a, b) if a.is_empty() => format!("Name: {b}"),
        Change::Title(a, b) => format!("Name: {b} (the list: {a})"),
        Change::Icon => "Icon: the one chosen in Pogue (the entry has none)".into(),
        Change::Addons(from, to) => format!("Free add-ons: {} (the list: {})",
                                            if to.is_empty() { "none".into() } else { to.join(", ") },
                                            if from.is_empty() { "none".into() } else { from.join(", ") }),
        Change::Option(key, from, to) => {
            let label = match key.strip_prefix("controls.") {
                Some(input) => format!("Controller {}", schema::PAD_INPUTS.iter().find(|p| p.0 == input).map(|p| p.1).unwrap_or(input)),
                None => schema::FIELDS.iter().find(|f| f.games.contains(&k) && f.key == key).map(|f| f.label.to_string()).unwrap_or_else(|| key.clone()),
            };
            let show = |v: &Option<Value>| match v {
                None => "not set".to_string(),
                Some(Value::Bool(true)) => "on".into(),
                Some(Value::Bool(false)) => "off".into(),
                Some(Value::Null) => "default".into(),
                Some(Value::String(s)) => s.replace('\n', "; "),
                Some(v) => v.to_string(),
            };
            format!("{label}: {} (the list: {})", show(to), show(from))
        }
    }
}

/// What a game is, for its line.
pub fn label(g: &PogueGame) -> String {
    format!("{} ({})", if g.title.is_empty() { g.package.clone().unwrap_or_default() } else { g.title.clone() }, kind_label(g.kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> List {
        let mut l = List::new(Path::new("/nonexistent/knownapps.json"));
        l.apps_mut().push(serde_json::json!({ "id": "gauntlet-ii", "title": "Gauntlet II", "kind": "dos", "sha256": ["AB"],
            "icon": { "file": "art/gauntlet-ii.png", "sha256": "x" }, "notes": [{ "text": "hi" }],
            "options": { "zoom": 2, "dos": { "cycles": "max", "shader": "none" }, "controls": { "a": "space", "b": "esc" } } }));
        l.apps_mut().push(serde_json::json!({ "id": "minecraft", "title": "Minecraft", "kind": "store", "package": ["Microsoft.MinecraftUWP"],
            "options": { "windowed": true, "phone": false } }));
        l
    }

    fn game(json: Value) -> PogueGame {
        from_json(&json)
    }

    #[test]
    fn listed_games_update_their_entry() {
        let mut l = list();
        let mut games = vec![
            game(serde_json::json!({ "kind": "dos", "title": "Gauntlet 2", "sha256": "ab", "exe": "/g/GAUNTLET.EXE", "icon": "/nonexistent.png",
                "options": { "dos": { "cycles": "max", "windowed": true, "ipx": "server" }, "controls": { "a": "ctrl+alt", "b": "esc" } } })),
            game(serde_json::json!({ "kind": "store", "title": "Minecraft for Windows", "package": "microsoft.minecraftuwp",
                "options": { "windowed": true, "phone": false, "mangohud": true } })),
            game(serde_json::json!({ "kind": "store", "title": "Halo", "package": "Microsoft.Halo", "options": { "pointer": "shown" },
                "store_id": "9HALO", "addons": [{ "store_id": "9MAP", "token": "Map", "kind": "Durable", "title": "Map pack", "price": 0.0, "free": true }] })),
        ];
        let mut auto = game(serde_json::json!({ "kind": "dos", "title": "GAUNTLET", "title_auto": true, "sha256": "ab", "options": {} }));
        match_list(&l, &mut games);
        assert_eq!(games[0].listed.as_deref(), Some("gauntlet-ii"));
        let d: Vec<String> = games[0].changes.iter().map(|c| describe(c, For::Dos)).collect();
        // zoom is no DOS game's option: left as it is; the shader taken out, as Pogue has none; ipx never the list's
        assert_eq!(d, ["Name: Gauntlet 2 (the list: Gauntlet II)", "Controller A (cross): ctrl+alt (the list: space)", "Picture: not set (the list: none)",
                       "Start in a window: on (the list: not set)"]);
        // a Store app's name stays the list's
        assert_eq!(games[1].changes, [Change::Option("mangohud".into(), None, Some(Value::Bool(true)))]);
        assert_eq!(games[2].listed, None);
        // a name Pogue made up never replaces the list's
        match_list(&l, std::slice::from_mut(&mut auto));
        assert!(!auto.changes.iter().any(|c| matches!(c, Change::Title(..))));
        for g in &games {
            import(&mut l, g);
        }
        let e = &l.apps()[0];
        assert_eq!(e["title"], "Gauntlet 2");
        assert_eq!(e["options"], serde_json::json!({ "zoom": 2, "dos": { "cycles": "max", "windowed": true }, "controls": { "a": "ctrl+alt", "b": "esc" } }));
        assert_eq!(e["icon"]["file"], "art/gauntlet-ii.png");
        assert_eq!(e["notes"][0]["text"], "hi");
        assert_eq!(l.apps()[1]["options"]["mangohud"], true);
        assert_eq!(l.apps()[2]["options"], serde_json::json!({ "pointer": "shown" }));
        assert_eq!(l.apps()[2]["store_id"], "9HALO");
        assert_eq!(l.apps()[2]["addons"][0]["title"], "Map pack");
        // imported again: nothing left to change
        match_list(&l, &mut games);
        assert!(games.iter().all(|g| g.changes.is_empty()));
    }
}
