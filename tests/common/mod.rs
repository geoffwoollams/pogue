//! What several tests use.

/// A path or text with the places the Pogue under test has: PogueDev's are others (src/paths.rs).
#[allow(dead_code)]
pub fn ours(text: &str) -> String {
    if !cfg!(feature = "dev") || text.contains("pogue-dev") || text.contains("PogueDev") {
        return text.into();
    }
    if text == ".local/share" {
        return ".local/share/pogue-dev".into();
    }
    let mut t = text.to_string();
    for (from, to) in [(".local/share/pogue", ".local/share/pogue-dev/pogue"), (".local/share/wine-pogue", ".local/share/pogue-dev/wine-pogue"),
        (".local/share/waydroid-pogue", ".local/share/pogue-dev/waydroid-pogue"), (".local/share/applications", ".local/share/pogue-dev/applications"),
        (".config/pogue", ".config/pogue-dev/pogue"), (".cache/pogue", ".cache/pogue-dev/pogue"), (".cache/wine", ".cache/pogue-dev/wine"), ("Games/Pogue", "Games/PogueDev"), ("disk/G/Pogue", "disk/G/PogueDev"),
        ("pogue.sock", "pogue-dev.sock"), ("pogue-lobby.json", "pogue-dev-lobby.json"), ("pogue/bin/pogue", "pogue/bin/PogueDev")] {
        t = t.replace(from, to);
    }
    t
}

/// Where a game that is played may be, given a place in the home folder: PogueDev plays those in its own folders.
#[allow(dead_code)]
pub fn playable(place: &str) -> String {
    if cfg!(feature = "dev") { format!(".local/share/pogue-dev/{place}") } else { place.into() }
}

/// A folder that was empty when it was chosen for games, which PogueDev notes in it.
#[allow(dead_code)]
pub fn chosen(dir: &std::path::Path) {
    if cfg!(feature = "dev") {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(".pogue-dev"), "pogue-dev").unwrap();
    }
}
