//! The list (knownapps.json) as JSON: entries are kept as JSON objects, so fields this editor doesn't know are kept,
//! and written back in one order (id, title, kind ... options) so a change shows as a small diff.
use crate::schema::{self, For, Kind};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The order an entry's fields are written in; any others follow.
const ORDER: &[&str] = &["id", "title", "kind", "exe", "sha256", "releases", "package", "game", "min_pogue", "icon", "cover", "wide", "notes", "options"];

pub struct List {
    pub path: PathBuf,
    pub root: Map<String, Value>,
    /// The file as last saved (or read).
    saved: String,
}

impl List {
    pub fn load(path: &Path) -> Result<List, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{} doesn't read as JSON: {e}", path.display()))?;
        let Value::Object(mut root) = v else { return Err("knownapps.json isn't a JSON object".into()) };
        root.entry("format").or_insert(Value::from(1));
        if !root.get("apps").is_some_and(Value::is_array) {
            root.insert("apps".into(), Value::Array(Vec::new()));
        }
        let mut l = List { path: path.to_path_buf(), root, saved: String::new() };
        l.saved = l.text();
        Ok(l)
    }

    /// A new, empty list.
    pub fn new(path: &Path) -> List {
        let mut root = Map::new();
        root.insert("format".into(), Value::from(1));
        root.insert("apps".into(), Value::Array(Vec::new()));
        List { path: path.to_path_buf(), root, saved: String::new() }
    }

    pub fn dir(&self) -> PathBuf {
        self.path.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    pub fn apps(&self) -> &Vec<Value> {
        self.root.get("apps").and_then(Value::as_array).expect("apps")
    }

    pub fn apps_mut(&mut self) -> &mut Vec<Value> {
        self.root.get_mut("apps").and_then(Value::as_array_mut).expect("apps")
    }

    /// The file's text: pretty JSON, each entry's fields in ORDER.
    pub fn text(&self) -> String {
        let mut root = self.root.clone();
        if let Some(Value::Array(apps)) = root.get_mut("apps") {
            for e in apps.iter_mut() {
                if let Value::Object(m) = e {
                    *m = ordered(m);
                }
            }
        }
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default() + "\n"
    }

    pub fn dirty(&self) -> bool {
        self.text() != self.saved
    }

    pub fn save(&mut self) -> Result<(), String> {
        for e in self.apps_mut() {
            if option(e, "patches").is_some_and(|v| v.as_object().is_some_and(Map::is_empty)) {
                set_option(e, "patches", None);
            }
            update_min_pogue(e);
        }
        let text = self.text();
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &self.path)).map_err(|e| format!("couldn't save: {e}"))?;
        self.saved = text;
        Ok(())
    }

    /// The entry with this id.
    pub fn find(&self, id: &str) -> Option<usize> {
        self.apps().iter().position(|e| str_of(e, "id") == id)
    }

    /// An id from a title not used by another entry.
    pub fn new_id(&self, title: &str, except: Option<usize>) -> String {
        let base = slug(title);
        let base = if base.is_empty() { "game".to_string() } else { base };
        let taken = |id: &str| self.apps().iter().enumerate().any(|(i, e)| Some(i) != except && str_of(e, "id") == id);
        let mut id = base.clone();
        let mut n = 2;
        while taken(&id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// The entry another one already has this program's hash in.
    pub fn hash_owner(&self, sha: &str, except: Option<usize>) -> Option<usize> {
        self.apps().iter().enumerate().position(|(i, e)| Some(i) != except && list_of(e, "sha256").iter().any(|h| h.eq_ignore_ascii_case(sha)))
    }
}

fn ordered(m: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for k in ORDER {
        if let Some(v) = m.get(*k) {
            out.insert(k.to_string(), v.clone());
        }
    }
    for (k, v) in m {
        if !out.contains_key(k) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// "Gauntlet II" -> "gauntlet-ii".
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

pub fn str_of(e: &Value, key: &str) -> String {
    e.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// A string field, taken out when empty.
pub fn set_str(e: &mut Value, key: &str, v: &str) {
    if let Value::Object(m) = e {
        if v.trim().is_empty() {
            m.remove(key);
        } else {
            m.insert(key.into(), Value::String(v.to_string()));
        }
    }
}

pub fn list_of(e: &Value, key: &str) -> Vec<String> {
    e.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
}

pub fn set_list(e: &mut Value, key: &str, v: &[String]) {
    if let Value::Object(m) = e {
        if v.is_empty() {
            m.remove(key);
        } else {
            m.insert(key.into(), Value::Array(v.iter().map(|s| Value::String(s.clone())).collect()));
        }
    }
}

/// What the entry is for: its `kind`, else a Store app when it has packages, else a Windows game.
pub fn kind_of(e: &Value) -> For {
    match str_of(e, "kind").as_str() {
        "store" => For::Store,
        "console" => For::Console,
        "dos" => For::Dos,
        "win3x" => For::Win3x,
        "windows" => For::Windows,
        _ if !list_of(e, "package").is_empty() => For::Store,
        _ if !list_of(e, "game").is_empty() => For::Console,
        // entries without a kind (written by hand): from the options only one kind has
        _ if option(e, "dos").is_some() => For::Dos,
        _ if option(e, "zoom").is_some() || option(e, "keep_size").is_some() => For::Win3x,
        _ if option(e, "controls").is_some() => For::Dos,
        _ => For::Windows,
    }
}

pub fn kind_key(k: For) -> &'static str {
    match k {
        For::Windows => "windows",
        For::Win3x => "win3x",
        For::Dos => "dos",
        For::Store => "store",
        For::Console => "console",
    }
}

pub fn kind_label(k: For) -> &'static str {
    match k {
        For::Windows => "Windows game",
        For::Win3x => "Windows 3.x game",
        For::Dos => "DOS game",
        For::Store => "Store app",
        For::Console => "Console, adventure, Flash or Linux game",
    }
}

/// An option's value ("dos.cycles"), if the entry sets it.
pub fn option(e: &Value, key: &str) -> Option<Value> {
    let mut v = e.get("options")?;
    for k in key.split('.') {
        v = v.get(k)?;
    }
    Some(v.clone())
}

/// Set (Some) or take out (None) an option, taking out what's left empty.
pub fn set_option(e: &mut Value, key: &str, v: Option<Value>) {
    let Value::Object(m) = e else { return };
    let opts = m.entry("options").or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(opts) = opts else { return };
    match key.split_once('.') {
        Some((outer, inner)) => {
            let o = opts.entry(outer.to_string()).or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(o) = o {
                match v {
                    Some(v) => {
                        o.insert(inner.into(), v);
                    }
                    None => {
                        o.remove(inner);
                    }
                }
                if o.is_empty() {
                    opts.remove(outer);
                }
            }
        }
        None => match v {
            Some(v) => {
                opts.insert(key.into(), v);
            }
            None => {
                opts.remove(key);
            }
        },
    }
    if opts.is_empty() {
        m.remove("options");
    }
}

/// The Pogue an entry needs: the newest `since` of the options it sets (none needed for the first Pogue's).
pub fn update_min_pogue(e: &mut Value) {
    let k = kind_of(e);
    let mut need = schema::FIRST_VERSION.to_string();
    for f in schema::FIELDS.iter().filter(|f| f.games.contains(&k)) {
        let set = match f.kind {
            Kind::Controls | Kind::Patches => option(e, f.key).is_some_and(|v| v.as_object().is_some_and(|m| !m.is_empty())),
            _ => option(e, f.key).is_some(),
        };
        if set && version(f.since) > version(&need) {
            need = f.since.to_string();
        }
    }
    let manual = str_of(e, "min_pogue");
    if version(&need) > version(schema::FIRST_VERSION) && version(&need) > version(&manual) {
        set_str(e, "min_pogue", &need);
    }
}

pub fn version(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn sha256_bytes(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A picture of an entry: icon, cover or wide.
pub const SLOTS: &[(&str, &str, &str)] = &[("icon", "Icon", "Square: the library's cards"),
                                           ("cover", "Cover", "2:3: Steam's library, when added to Steam"),
                                           ("wide", "Banner", "460:215: the sidebar's top, blurred behind the library")];

/// The biggest each picture is kept (its longer side), so the repository stays small.
fn max_side(slot: &str) -> u32 {
    match slot {
        "icon" => 512,
        "cover" => 900,
        _ => 1920,
    }
}

/// The colour a picture's plain edges are, as #rrggbb: what a picture drawn on a plain colour sits on. Each side that
/// is (nearly) all one colour counts; the colour of the most such sides wins. None when no side is one colour (a photo
/// to its edges) or the edges are see-through.
pub fn edge_colour(img: &image::DynamicImage) -> Option<String> {
    let img = img.to_rgba8();
    let (w, h) = img.dimensions();
    if w < 2 || h < 2 {
        return None;
    }
    let sides: [Vec<(u32, u32)>; 4] = [(0..w).map(|x| (x, 0)).collect(), (0..w).map(|x| (x, h - 1)).collect(),
                                       (0..h).map(|y| (0, y)).collect(), (0..h).map(|y| (w - 1, y)).collect()];
    // near colours (JPEG's noise) counted as one
    let bucket = |p: [u8; 4]| [p[0] & 0xf8, p[1] & 0xf8, p[2] & 0xf8];
    let mut plain: std::collections::HashMap<[u8; 3], (u32, std::collections::HashMap<[u8; 3], u32>)> = Default::default();
    for side in &sides {
        let mut counts: std::collections::HashMap<[u8; 3], u32> = Default::default();
        for &(x, y) in side {
            let p = img.get_pixel(x, y).0;
            if p[3] >= 128 {
                *counts.entry(bucket(p)).or_default() += 1;
            }
        }
        let Some((common, n)) = counts.into_iter().max_by_key(|c| c.1) else { continue };
        if n * 100 < side.len() as u32 * 85 {
            continue;
        }
        let e = plain.entry(common).or_default();
        e.0 += 1;
        for &(x, y) in side {
            let p = img.get_pixel(x, y).0;
            if p[3] >= 128 && bucket(p) == common {
                *e.1.entry([p[0], p[1], p[2]]).or_default() += 1;
            }
        }
    }
    let (_, (_, exact)) = plain.into_iter().max_by_key(|(_, (sides, exact))| (*sides, exact.values().sum::<u32>()))?;
    let [r, g, b] = exact.into_iter().max_by_key(|c| c.1)?.0;
    // all but black or white (a scan's or an old palette's) is black or white
    Some(match [r, g, b] {
        c if c.iter().all(|&v| v <= 8) => "#000000".to_string(),
        c if c.iter().all(|&v| v >= 247) => "#ffffff".to_string(),
        _ => format!("#{r:02x}{g:02x}{b:02x}"),
    })
}

/// A picture's own shape differs from its slot's (so its background shows).
pub fn needs_background(img: &image::DynamicImage, slot: &str) -> bool {
    crate::schema::art_aspect(slot).is_some_and(|(w, h)| ((img.width() as f32 / img.height().max(1) as f32) - w as f32 / h as f32).abs() > 0.02)
}

/// Put a picture into the list's art folder as an entry's (a PNG, no bigger than it needs to be) and point the entry
/// at it: art/<id>.png, art/<id>-cover.png, art/<id>-wide.png. A picture not of its slot's shape gets the colour of its
/// edge as its background, when it has one; returns it.
pub fn set_art(list: &mut List, i: usize, slot: &str, data: &[u8]) -> Result<Option<String>, String> {
    let img = image::load_from_memory(data).map_err(|e| format!("not a picture this editor can read: {e}"))?;
    let max = max_side(slot);
    let img = if img.width().max(img.height()) > max { img.resize(max, max, image::imageops::FilterType::Lanczos3) } else { img };
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let id = str_of(&list.apps()[i], "id");
    let name = if slot == "icon" { format!("art/{id}.png") } else { format!("art/{id}-{slot}.png") };
    let path = list.dir().join(&name);
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&path, &png).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha = sha256_bytes(&png);
    let e = &mut list.apps_mut()[i];
    let mut art = e.get(slot).and_then(Value::as_object).cloned().unwrap_or_default();
    art.insert("file".into(), Value::String(name));
    art.insert("sha256".into(), Value::String(sha));
    let bg = needs_background(&img, slot).then(|| edge_colour(&img)).flatten();
    match &bg {
        Some(c) => {
            art.insert("background".into(), Value::String(c.clone()));
        }
        None => {
            art.remove("background");
        }
    }
    if let Value::Object(m) = e {
        m.insert(slot.into(), Value::Object(art));
    }
    Ok(bg)
}

/// Entry `from` merged into `into`, which keeps its id and whatever it has: its program hashes and package names
/// gain `from`'s, its releases and options those it lacks (an option `into` sets keeps its value), and a picture or
/// other field it doesn't have comes from `from` (a picture whole, never part of one). Returns what it gained.
pub fn merge(into: &mut Value, from: &Value) -> Vec<String> {
    let before_hashes = list_of(into, "sha256").len();
    let before_packages = list_of(into, "package").len();
    let before_games = list_of(into, "game").len();
    let before_options = flat_options(into).len();
    let had: Vec<&str> = SLOTS.iter().map(|s| s.0).filter(|s| into.get(*s).is_some()).collect();
    if let (Value::Object(a), Value::Object(b)) = (&mut *into, from) {
        fill(a, b, true);
    }
    update_min_pogue(into);
    let mut out = Vec::new();
    let n = list_of(into, "sha256").len() - before_hashes;
    if n > 0 {
        out.push(format!("{n} program hash{}", if n == 1 { "" } else { "es" }));
    }
    let n = list_of(into, "package").len() - before_packages;
    if n > 0 {
        out.push(format!("{n} package name{}", if n == 1 { "" } else { "s" }));
    }
    let n = list_of(into, "game").len() - before_games;
    if n > 0 {
        out.push(format!("{n} game{}", if n == 1 { "" } else { "s" }));
    }
    for (slot, label, _) in SLOTS {
        if !had.contains(slot) && into.get(*slot).is_some() {
            out.push(format!("its {}", label.to_lowercase()));
        }
    }
    let n = flat_options(into).len() - before_options;
    if n > 0 {
        out.push(format!("{n} option{}", if n == 1 { "" } else { "s" }));
    }
    out
}

fn fill(a: &mut Map<String, Value>, b: &Map<String, Value>, top: bool) {
    for (k, v) in b {
        if top && (k == "id" || k == "min_pogue") {
            continue;
        }
        let empty = |v: &Value| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty());
        match (a.get_mut(k), v) {
            (Some(Value::Array(x)), Value::Array(y)) => {
                for item in y {
                    let same = |i: &Value| match (i.as_str(), item.as_str()) {
                        (Some(p), Some(q)) => p.eq_ignore_ascii_case(q),
                        _ => i == item,
                    };
                    if !x.iter().any(same) {
                        x.push(item.clone());
                    }
                }
            }
            // a picture is kept whole: its file, hash and background go together
            (Some(Value::Object(_)), _) if top && SLOTS.iter().any(|s| s.0 == k) => {}
            (Some(Value::Object(x)), Value::Object(y)) => fill(x, y, false),
            (Some(x), _) if !empty(x) => {}
            _ => {
                a.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Something wrong with the list: the entry (if one) and what.
pub struct Problem {
    pub entry: Option<usize>,
    pub text: String,
    /// Pogue would skip the entry, or do something unwanted.
    pub serious: bool,
}

/// Everything wrong with the list, and what was published (`published`: the ids and hashes of the list as last
/// committed, so an id changed after publishing is found).
pub fn check(list: &List, published: &BTreeMap<String, Vec<String>>) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut p = |entry: Option<usize>, serious: bool, text: String| out.push(Problem { entry, text, serious });
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut hashes: BTreeMap<String, usize> = BTreeMap::new();
    let mut packages: BTreeMap<String, usize> = BTreeMap::new();
    for (i, e) in list.apps().iter().enumerate() {
        let id = str_of(e, "id");
        let name = if str_of(e, "title").is_empty() { id.clone() } else { str_of(e, "title") };
        if id.is_empty() {
            p(Some(i), true, format!("{name}: no id (Pogue skips it)"));
        } else if let Some(j) = ids.insert(id.clone(), i) {
            p(Some(i), true, format!("{name}: the same id as entry {} ({id})", j + 1));
        } else if slug(&id) != id {
            p(Some(i), false, format!("{name}: its id \"{id}\" isn't lower-case-with-dashes"));
        }
        if str_of(e, "title").trim().is_empty() && kind_of(e) != For::Store {
            p(Some(i), false, format!("{id}: no name"));
        }
        let shas = list_of(e, "sha256");
        let pkgs = list_of(e, "package");
        if shas.is_empty() && pkgs.is_empty() && list_of(e, "game").is_empty() {
            p(Some(i), true, format!("{name}: nothing to find it by (no program hash, package name or game)"));
        }
        for h in &shas {
            if h.len() != 64 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
                p(Some(i), true, format!("{name}: \"{h}\" isn't a SHA-256"));
            } else if let Some(j) = hashes.insert(h.to_lowercase(), i) {
                p(Some(i), true, format!("{name}: a program hash entry {} has too (Pogue uses the first)", j + 1));
            }
        }
        for pk in &pkgs {
            if let Some(j) = packages.insert(pk.to_lowercase(), i) {
                p(Some(i), true, format!("{name}: package {pk} is entry {}'s too", j + 1));
            }
        }
        // published under another id: games that took its values would start over
        if !id.is_empty() && !published.contains_key(&id) {
            if let Some((old, _)) = published.iter().find(|(_, hs)| hs.iter().any(|h| shas.iter().any(|s| s.eq_ignore_ascii_case(h)))) {
                p(Some(i), false, format!("{name}: published as \"{old}\": a new id makes players' games take its values again from scratch"));
            }
        }
        for (slot, label, _) in SLOTS {
            let Some(a) = e.get(*slot) else { continue };
            let file = str_of(a, "file");
            let sha = str_of(a, "sha256");
            let path = list.dir().join(&file);
            match picture_facts(&path) {
                Some((h, _)) if h != sha.to_lowercase() => p(Some(i), true, format!("{name}: its {label} ({file}) has changed since it was put in: put it in again")),
                Some((_, false)) => p(Some(i), true, format!("{name}: its {label} ({file}) isn't a PNG or JPEG")),
                Some(_) => {}
                None => p(Some(i), true, format!("{name}: its {label} file {file} isn't there")),
            }
            if let Some(bg) = a.get("background").and_then(Value::as_str) {
                if crate::known_art::parse_color(bg).is_none() {
                    p(Some(i), true, format!("{name}: its {label}'s background \"{bg}\" isn't #rrggbb"));
                }
            }
        }
        if let Some(env) = option(e, "env").and_then(|v| v.as_str().map(String::from)) {
            for l in env.lines().filter(|l| !l.trim().is_empty()) {
                match l.split_once('=') {
                    Some((k, _)) if !schema::env_name_safe(k) => p(Some(i), false, format!("{name}: Pogue never takes {} from the list", k.trim())),
                    None => p(Some(i), false, format!("{name}: \"{l}\" isn't NAME=value")),
                    _ => {}
                }
            }
        }
        // options for other kinds of game, and of the wrong kind
        let k = kind_of(e);
        for (key, v) in flat_options(e) {
            match schema::FIELDS.iter().find(|f| f.games.contains(&k) && (f.key == key || (matches!(f.kind, Kind::Controls) && key.starts_with("controls.")))) {
                None => p(Some(i), false, format!("{name}: {key} isn't an option for a {}", kind_label(k).to_lowercase())),
                Some(f) if !value_fits(f.kind, &v) => {
                    // (Pogue reads a console game's options one by one, and leaves out what it can't use)
                    let what = if k == For::Console { "Pogue ignores it" } else { "Pogue skips the whole entry" };
                    p(Some(i), true, format!("{name}: {key} can't be {v} ({what})"))
                }
                _ => {}
            }
        }
        if k == For::Console {
            for text in not_offered(e) {
                p(Some(i), false, format!("{name}: {text}"));
            }
        }
    }
    out
}

/// The consoles an entry's games are on (the part of each name before the ":"), each once.
pub fn consoles_of(e: &Value) -> Vec<&'static schema::Offers> {
    let mut out: Vec<&'static schema::Offers> = Vec::new();
    for game in list_of(e, "game") {
        if let Some(c) = game.split_once(':').and_then(|(key, _)| schema::offers(key.trim())) {
            if !out.iter().any(|x| x.key == c.key) {
                out.push(c);
            }
        }
    }
    out
}

/// What `set`'s lines say of NAME (the last line counts).
pub fn set_line(text: &str, name: &str) -> Option<String> {
    text.lines().filter_map(|l| l.trim().split_once('=')).filter(|l| l.0 == name).last().map(|l| l.1.to_string())
}

/// `set`'s lines with NAME saying `value` (None: not said), every other line as it was.
pub fn with_set_line(text: &str, name: &str, value: Option<&str>) -> String {
    let mine = |l: &str| l.trim().split_once('=').is_some_and(|l| l.0 == name);
    let mut out: Vec<String> = Vec::new();
    let mut put = value.map(|v| format!("{name}={v}"));
    for l in text.lines() {
        if mine(l) {
            out.extend(put.take());
        } else {
            out.push(l.to_string());
        }
    }
    out.extend(put);
    out.join("\n")
}

/// What an entry of a console's game sets that none of its consoles offers (nothing said when its consoles aren't known).
fn not_offered(e: &Value) -> Vec<String> {
    let on = consoles_of(e);
    let mut out = Vec::new();
    if on.is_empty() {
        return out;
    }
    for key in schema::SWITCHES {
        if option(e, key).is_some() && !on.iter().any(|c| c.switches.contains(key)) {
            out.push(format!("none of its consoles has {key}"));
        }
    }
    if option(e, "patches").is_some() && !on.iter().any(|c| c.patches) {
        out.push("none of its consoles has patches".to_string());
    }
    if let Some(r) = option(e, "resolution").and_then(|v| v.as_f64()) {
        if !on.iter().any(|c| c.resolutions.iter().any(|x| x.0 as f64 == r)) {
            out.push(format!("none of its consoles has resolution {r} (a size of `set` is written there)"));
        }
    }
    let set = option(e, "set").and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    for line in set.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let known = line.split_once('=').is_some_and(|(n, v)| on.iter().any(|c| c.choices.iter().any(|x| x.set == n && x.values.iter().any(|y| y.0 == v))));
        if !known {
            out.push(format!("none of its consoles has \"{line}\" among its options"));
        }
    }
    out
}

/// A picture's SHA-256 and whether it is a PNG or JPEG, read again only when its size or time changes (the check
/// runs every frame, and a list has thousands of pictures).
fn picture_facts(path: &Path) -> Option<(String, bool)> {
    use std::sync::Mutex;
    static SEEN: Mutex<BTreeMap<PathBuf, (u64, std::time::SystemTime, String, bool)>> = Mutex::new(BTreeMap::new());
    let m = std::fs::metadata(path).ok()?;
    let stamp = (m.len(), m.modified().ok()?);
    if let Some((len, t, h, ok)) = SEEN.lock().unwrap().get(path) {
        if (*len, *t) == stamp {
            return Some((h.clone(), *ok));
        }
    }
    let d = std::fs::read(path).ok()?;
    let facts = (sha256_bytes(&d), d.starts_with(b"\x89PNG") || d.starts_with(b"\xFF\xD8\xFF"));
    SEEN.lock().unwrap().insert(path.to_path_buf(), (stamp.0, stamp.1, facts.0.clone(), facts.1));
    Some(facts)
}

/// The entry's options as "key" / "dos.key" / "controls.a" -> value.
pub fn flat_options(e: &Value) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let Some(Value::Object(o)) = e.get("options") else { return out };
    for (k, v) in o {
        match v {
            Value::Object(inner) if k == "dos" || k == "controls" => {
                for (ik, iv) in inner {
                    out.push((format!("{k}.{ik}"), iv.clone()));
                }
            }
            _ => out.push((k.clone(), v.clone())),
        }
    }
    out
}

fn value_fits(k: Kind, v: &Value) -> bool {
    match k {
        Kind::Bool => v.is_boolean(),
        Kind::OptBool => v.is_boolean() || v.is_null(),
        Kind::Text | Kind::Env | Kind::Preset { .. } | Kind::Controls => v.is_string(),
        Kind::Choice(c) => v.is_null() || v.as_str().is_some_and(|s| c.iter().any(|x| x.0 == s)),
        Kind::Number { .. } => v.is_number() || v.is_null(),
        Kind::Patches => v.as_object().is_some_and(|m| m.values().all(|p| p.is_boolean()
            || p.as_object().is_some_and(|values| values.values().all(|x| x.is_string() || x.is_number())))),
    }
}

/// The ids and program hashes of the list as last committed in its git repository.
pub fn published(list: &List) -> BTreeMap<String, Vec<String>> {
    let out = std::process::Command::new("git").arg("-C").arg(list.dir()).args(["show", "HEAD:knownapps.json"])
        .stderr(std::process::Stdio::null()).output();
    let Ok(out) = out else { return BTreeMap::new() };
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&out.stdout) else { return BTreeMap::new() };
    root.get("apps").and_then(Value::as_array).map(|a| a.iter().map(|e| (str_of(e, "id"), list_of(e, "sha256"))).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_set_and_taken_out() {
        let mut e = serde_json::json!({ "id": "x" });
        set_option(&mut e, "dos.cycles", Some(Value::from("max")));
        set_option(&mut e, "controls.a", Some(Value::from("space")));
        assert_eq!(option(&e, "dos.cycles"), Some(Value::from("max")));
        set_option(&mut e, "dos.cycles", None);
        set_option(&mut e, "controls.a", None);
        assert!(e.get("options").is_none());
    }

    #[test]
    fn set_lines_are_read_and_written() {
        let text = "odd line\nscreen=sharp\nrumble=off";
        assert_eq!((set_line(text, "screen").as_deref(), set_line(text, "size")), (Some("sharp"), None));
        assert_eq!(with_set_line(text, "screen", Some("smooth")), "odd line\nscreen=smooth\nrumble=off");
        assert_eq!(with_set_line(text, "size", Some("fill")), "odd line\nscreen=sharp\nrumble=off\nsize=fill");
        assert_eq!(with_set_line(text, "screen", None), "odd line\nrumble=off");
        assert_eq!(with_set_line("", "a", Some("1")), "a=1");
    }

    #[test]
    fn a_console_entry_is_checked_against_its_consoles() {
        let e = serde_json::json!({ "id": "x", "game": ["psp:a", "xbox360:b", "PSP:c", "none:d"],
            "options": { "vibration": false, "widescreen": true, "set": "show_fps=on\nodd=1", "resolution": 3, "patches": { "A": true, "B": { "n": "2" } } } });
        assert_eq!(consoles_of(&e).iter().map(|c| c.key).collect::<Vec<_>>(), ["psp", "xbox360"]);
        assert_eq!(not_offered(&e), ["none of its consoles has widescreen", "none of its consoles has \"odd=1\" among its options"]);
        assert!(value_fits(Kind::Patches, &e["options"]["patches"]) && !value_fits(Kind::Patches, &serde_json::json!({ "A": "on" })));
        let mut e = e;
        update_min_pogue(&mut e);
        assert_eq!(str_of(&e, "min_pogue"), "1.0.0");
    }

    #[test]
    fn saving_keeps_what_the_editor_doesnt_know() {
        let dir = std::env::temp_dir().join(format!("known-editor-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("knownapps.json");
        std::fs::write(&path, r#"{"format":1,"apps":[{"id":"t","game":["psp:a"],"new":[1],"options":{"later":{"a":1},"set":"later=1","patches":{}}}]}"#).unwrap();
        let mut l = List::load(&path).unwrap();
        l.save().unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["apps"][0]["new"], serde_json::json!([1]));
        assert_eq!(v["apps"][0]["options"], serde_json::json!({ "later": { "a": 1 }, "set": "later=1" }));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn written_in_order() {
        let dir = std::env::temp_dir().join(format!("known-editor-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("knownapps.json");
        std::fs::write(&path, r#"{"format":1,"apps":[{"options":{"zoom":2},"sha256":["a"],"title":"T","id":"t","extra":1}]}"#).unwrap();
        let l = List::load(&path).unwrap();
        let t = l.text();
        let pos = |k: &str| t.find(&format!("\"{k}\"")).unwrap();
        assert!(pos("id") < pos("title") && pos("title") < pos("sha256") && pos("sha256") < pos("options") && pos("options") < pos("extra"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edges() {
        let mut img = image::RgbaImage::from_pixel(40, 20, image::Rgba([0xa8, 0xa8, 0xa8, 255]));
        for x in 5..35 {
            for y in 3..20 {
                img.put_pixel(x, y, image::Rgba([(x * 7) as u8, (y * 11) as u8, 90, 255]));
            }
        }
        let img = image::DynamicImage::ImageRgba8(img);
        assert_eq!(edge_colour(&img).as_deref(), Some("#a8a8a8"));
        assert!(needs_background(&img, "icon") && needs_background(&img, "cover") && needs_background(&img, "wide"));
        assert!(!needs_background(&image::DynamicImage::new_rgba8(460, 215), "wide"));
        let noisy = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(30, 30, |x, y| image::Rgba([(x * 8) as u8, (y * 8) as u8, 0, 255])));
        assert_eq!(edge_colour(&noisy), None);
        let clear = image::DynamicImage::ImageRgba8(image::RgbaImage::new(30, 30));
        assert_eq!(edge_colour(&clear), None);
    }

    #[test]
    #[ignore]
    fn check_file() {
        let path = std::env::var("KNOWNAPPS").expect("KNOWNAPPS=<knownapps.json>");
        let l = List::load(Path::new(&path)).expect("the list reads");
        let problems = check(&l, &BTreeMap::new());
        for p in &problems {
            println!("{} {}", if p.serious { "SERIOUS" } else { "note" }, p.text);
        }
        assert!(!problems.iter().any(|p| p.serious));
    }

    #[test]
    fn checks() {
        let mut l = List::new(Path::new("/nonexistent/knownapps.json"));
        l.apps_mut().push(serde_json::json!({ "id": "a", "title": "A", "kind": "windows", "sha256": ["ab"], "options": { "zoom": "big", "env": "LD_PRELOAD=x" } }));
        l.apps_mut().push(serde_json::json!({ "id": "a", "title": "B" }));
        let text: Vec<String> = check(&l, &BTreeMap::new()).into_iter().map(|p| p.text).collect();
        let has = |s: &str| text.iter().any(|t| t.contains(s));
        assert!(has("isn't a SHA-256") && has("the same id") && has("nothing to find it by") && has("LD_PRELOAD") && has("zoom isn't an option"));
    }

    #[test]
    fn merges() {
        let mut a: Value = serde_json::json!({"id": "keen", "title": "Keen", "kind": "dos", "sha256": ["AA"],
            "releases": {"aa": "one"}, "icon": {"file": "art/keen.png", "sha256": "1"}, "options": {"cycles": "max"}});
        let b: Value = serde_json::json!({"id": "keen-2", "title": "Keen copy", "kind": "dos", "exe": "KEEN.EXE", "sha256": ["aa", "bb"],
            "releases": {"bb": "two", "aa": "other"}, "icon": {"file": "art/other.png", "sha256": "2", "background": "#000000"},
            "cover": {"file": "art/keen-2-cover.png", "sha256": "3"}, "options": {"cycles": "3000", "windowed": true}});
        let got = merge(&mut a, &b);
        assert_eq!(str_of(&a, "id"), "keen");
        assert_eq!(str_of(&a, "title"), "Keen");
        assert_eq!(str_of(&a, "exe"), "KEEN.EXE");
        assert_eq!(list_of(&a, "sha256"), vec!["AA", "bb"]);
        assert_eq!(a["releases"], serde_json::json!({"aa": "one", "bb": "two"}));
        assert_eq!(a["icon"], serde_json::json!({"file": "art/keen.png", "sha256": "1"}));
        assert_eq!(str_of(&a["cover"], "file"), "art/keen-2-cover.png");
        assert_eq!(option(&a, "cycles"), Some(Value::from("max")));
        assert_eq!(option(&a, "windowed"), Some(Value::from(true)));
        assert_eq!(got, vec!["1 program hash", "its cover", "1 option"]);
    }
}

#[cfg(test)]
mod real_pictures {
    /// The list's own pictures, when there (build.sh test -- --ignored)
    #[test]
    #[ignore]
    fn their_edges() {
        // copies of pogue-data's art/ in Pogue's stuff/ folder (as the build's container sees it)
        let dir = std::path::Path::new("/src/stuff/known-art");
        if !dir.is_dir() {
            return;
        }
        for (f, want) in [("gauntlet-ii.png", "#000000"), ("commander-keen-1.png", "#a8a8a8")] {
            let img = image::open(dir.join(f)).unwrap();
            assert_eq!(super::edge_colour(&img).as_deref(), Some(want), "{f}");
        }
    }
}
