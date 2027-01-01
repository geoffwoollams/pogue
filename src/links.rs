//! Every game's ID, a short name made from its title ("minecraft", "commander-keen-1"), given once and kept (in the
//! state file, by app id) even when the game is renamed, and the pogue:// links that use it: pogue://run/<id> plays the
//! game, pogue://show/<id> (or pogue://<id>) selects it in the library.
use crate::settings::State;
use crate::util;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub enum Link {
    Run(String),
    Show(String),
}

/// A pogue:// link's action and game ID. None for one that holds a line break, a tab or another control character.
pub fn parse(s: &str) -> Option<Link> {
    let (scheme, rest) = s.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("pogue") {
        return None;
    }
    let rest = decode(rest.trim_start_matches('/').trim_end_matches('/'));
    if rest.contains(char::is_control) {
        return None;
    }
    let (verb, id) = match rest.split_once('/') {
        Some((v, i)) => (v.to_ascii_lowercase(), i.to_string()),
        None => ("show".to_string(), rest.clone()),
    };
    if id.is_empty() {
        return None;
    }
    match verb.as_str() {
        "run" | "play" => Some(Link::Run(id)),
        "show" | "select" => Some(Link::Show(id)),
        _ => None,
    }
}

/// The link that plays a game.
pub fn run_link(id: &str) -> String {
    format!("pogue://run/{id}")
}

/// The app id (the package name and version slot, or "win:…", "steam:…") a game ID stands for; an app id itself is
/// taken too.
pub fn app_id(id: &str) -> Option<String> {
    let st = State::load();
    st.game_ids.iter().find(|(_, v)| v.eq_ignore_ascii_case(id)).map(|(k, _)| k.clone())
        .or_else(|| st.game_ids.contains_key(id).then(|| id.to_string()))
}

/// Give each game (app id, title, version) that has no ID one: its title's slug, or with its version when another game
/// has that already (Minecraft's versions), made unique with a number if need be. True if any was given.
pub fn assign(ids: &mut BTreeMap<String, String>, games: &[(String, String, Option<String>)]) -> bool {
    let mut added = false;
    for (app, title, version) in games {
        if ids.contains_key(app) {
            continue;
        }
        let taken = |ids: &BTreeMap<String, String>, s: &str| ids.values().any(|v| v == s);
        let base = match util::slug(title) {
            s if s.is_empty() => "game".to_string(),
            s => s,
        };
        let mut id = base.clone();
        if taken(ids, &id) {
            if let Some(v) = version.as_deref().filter(|v| !v.is_empty()) {
                id = format!("{base}-{}", util::slug(v));
            }
        }
        let mut n = 2;
        let first = id.clone();
        while taken(ids, &id) {
            id = format!("{first}-{n}");
            n += 1;
        }
        ids.insert(app.clone(), id);
        added = true;
    }
    added
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        assert_eq!(parse("pogue://run/minecraft"), Some(Link::Run("minecraft".into())));
        assert_eq!(parse("pogue://show/commander-keen-1/"), Some(Link::Show("commander-keen-1".into())));
        assert_eq!(parse("pogue://kye"), Some(Link::Show("kye".into())));
        assert_eq!(parse("POGUE:run/win%3Akye"), Some(Link::Run("win:kye".into())));
        assert_eq!(parse("pogue://frob/kye"), None);
        assert_eq!(parse("pogue://"), None);
        assert_eq!(parse("http://run/kye"), None);
        for bad in ["pogue://show/kye%0AQUIT", "pogue://run/kye%0d", "pogue://show/kye%09x", "pogue://kye%0AOPEN%09/x", "pogue://run/kye%00", "pogue://run/ky\ne"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn ids() {
        let mut ids = BTreeMap::new();
        let g = |a: &str, t: &str, v: Option<&str>| (a.to_string(), t.to_string(), v.map(str::to_string));
        assert!(assign(&mut ids, &[g("Mc", "Minecraft", Some("1.21.1")), g("Mc@2", "Minecraft", Some("1.19.8")),
                                   g("Mc@3", "Minecraft", Some("1.19.8")), g("win:kye", "Kye", None)]));
        assert_eq!(ids["Mc"], "minecraft");
        assert_eq!(ids["Mc@2"], "minecraft-1-19-8");
        assert_eq!(ids["Mc@3"], "minecraft-1-19-8-2");
        assert_eq!(ids["win:kye"], "kye");
        // kept, even when the title changes
        assert!(!assign(&mut ids, &[g("win:kye", "Kye Deluxe", None)]));
        assert_eq!(ids["win:kye"], "kye");
    }
}
