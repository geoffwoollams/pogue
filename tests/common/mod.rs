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
