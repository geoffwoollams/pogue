//! What the other launchers have, read from their own files: for removing a game it doesn't matter whether the library shows
//! them, nor whether they could start the game now.
use super::world::{named_in, trail, World};
use crate::others::{self, Source};
use crate::{paths, steam, yaml};
use serde_json::Value;
use std::path::{Path, PathBuf};

impl World {
    /// `mine`: prefixes of the game being removed, which a launcher set up.
    pub(super) fn launchers(&mut self, mine: &[PathBuf], named: &dyn Fn(&str, &str) -> String) {
        let is_mine = |p: &Path| mine.contains(&trail(p).1);
        let all: Vec<String> = Source::LAUNCHERS.iter().map(|s| s.key().to_string()).collect();
        for g in others::scan_launchers(&all) {
            if g.prefix.as_ref().is_some_and(|p| is_mine(p)) {
                continue;
            }
            let title = named(&g.id, &g.title);
            if let Some(d) = &g.dir {
                self.uses(&title, d, true);
            }
            if let Some(p) = &g.prefix {
                self.uses_prefix(&title, p, false);
                self.prefixes.push((title, p.clone()));
            }
        }
        self.steam();
        self.lutris(&is_mine);
        self.heroic(&is_mine);
        self.bottles();
    }

    fn names(&mut self, title: &str, text: &str, prefix: Option<&Path>) {
        for p in named_in(text, prefix) {
            self.uses(title, &p, false);
        }
    }

    fn steam(&mut self) {
        for (root, _) in others::steam_roots() {
            self.realm("Steam", &root);
            for list in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
                let Some(text) = self.read(&root.join(list)) else { continue };
                let text = String::from_utf8_lossy(&text).to_string();
                self.unsure |= !text.to_lowercase().contains("libraryfolders");
                for p in named_in(&text, None) {
                    self.realm("Steam", &p.join("steamapps"));
                }
            }
            for user in self.list(&root.join("userdata")) {
                let config = user.join("config");
                // the games added to it by hand (not those that start Pogue)
                if let Some(data) = self.read(&config.join("shortcuts.vdf")).filter(|d| !d.is_empty()) {
                    match steam::parse(&data) {
                        Ok(top) => self.shortcuts(&steam::Value::Map(top)),
                        Err(_) => self.unsure = true,
                    }
                }
                if let Some(text) = self.read(&config.join("localconfig.vdf")) {
                    let text = String::from_utf8_lossy(&text).to_string();
                    for l in text.lines().filter(|l| l.to_lowercase().contains("launchoptions")) {
                        self.names("Steam", &l.replace("\\\"", "\""), None);
                    }
                }
            }
        }
    }

    fn shortcuts(&mut self, v: &steam::Value) {
        let steam::Value::Map(m) = v else { return };
        let text = |k: &str| m.iter().find_map(|(n, v)| match v {
            steam::Value::Str(s) if n.eq_ignore_ascii_case(k) => Some(s.as_str()),
            _ => None,
        }).unwrap_or_default();
        if !steam::is_pogue_exe(text("Exe")) {
            for k in ["Exe", "StartDir", "LaunchOptions"] {
                self.names(if text("AppName").is_empty() { "Steam" } else { text("AppName") }, text(k), None);
            }
        }
        m.iter().for_each(|(_, v)| self.shortcuts(v));
    }

    fn lutris(&mut self, is_mine: &dyn Fn(&Path) -> bool) {
        let flat = paths::home().join(".var/app/net.lutris.Lutris");
        for d in [paths::desktop_data_home().join("lutris/games"), paths::desktop_config_home().join("lutris/games"), flat.join("data/lutris/games"), flat.join("config/lutris/games")] {
            for f in self.list(&d).into_iter().filter(|p| p.extension().is_some_and(|e| e == "yml")) {
                let Some(text) = self.read(&f) else { continue };
                let text = String::from_utf8_lossy(&text).to_string();
                let y = yaml::parse(&text);
                let title = y.text(&["name"]).unwrap_or_else(|| "Lutris".into());
                let prefix = y.text(&["game", "prefix"]).map(PathBuf::from).filter(|p| p.is_absolute());
                if prefix.as_ref().is_some_and(|p| is_mine(p)) {
                    continue;
                }
                if let Some(p) = &prefix {
                    self.uses_prefix(&title, p, true);
                }
                let from = y.text(&["game", "working_dir"]).map(PathBuf::from).or(prefix.clone());
                for k in ["exe", "main_file"] {
                    if let Some(e) = y.text(&["game", k]).filter(|e| !e.starts_with(['~', '$']) && !e.contains(":\\")) {
                        self.uses(&title, &from.clone().unwrap_or_default().join(e), false);
                    }
                }
                self.names(&title, &text, prefix.as_deref());
            }
        }
    }

    fn heroic(&mut self, is_mine: &dyn Fn(&Path) -> bool) {
        let legendary = paths::desktop_config_home().join("legendary/installed.json");
        let mut files = vec![legendary];
        for root in [paths::desktop_config_home().join("heroic"), paths::home().join(".var/app/com.heroicgameslauncher.hgl/config/heroic")] {
            files.extend(["legendaryConfig/legendary/installed.json", "gog_store/installed.json", "nile_config/nile/installed.json", "sideload_apps/library.json"].map(|f| root.join(f)));
            files.extend(self.list(&root.join("GamesConfig")).into_iter().filter(|p| p.extension().is_some_and(|e| e == "json")));
        }
        for f in files {
            if let Some(v) = self.read_json(&f) {
                self.heroic_says(&v, "Heroic", is_mine);
            }
        }
    }

    fn heroic_says(&mut self, v: &Value, title: &str, is_mine: &dyn Fn(&Path) -> bool) {
        let title = v.get("title").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).unwrap_or(title);
        match v {
            Value::Array(a) => a.iter().for_each(|v| self.heroic_says(v, title, is_mine)),
            Value::Object(o) => {
                if o.get("winePrefix").and_then(|p| p.as_str()).is_some_and(|p| is_mine(Path::new(p)) || is_mine(&Path::new(p).join("pfx"))) {
                    return;
                }
                for (k, v) in o {
                    match v.as_str() {
                        Some(p) if ["install_path", "path", "folder_name"].contains(&k.as_str()) && p.starts_with('/') => self.uses(title, Path::new(p), true),
                        Some(p) if k == "winePrefix" && p.starts_with('/') => {
                            self.uses_prefix(title, Path::new(p), true);
                            self.uses_prefix(title, &Path::new(p).join("pfx"), false);
                        }
                        Some(t) => self.names(title, t, None),
                        None => self.heroic_says(v, title, is_mine),
                    }
                }
            }
            Value::String(t) => self.names(title, t, None),
            _ => {}
        }
    }

    fn bottles(&mut self) {
        for root in [paths::desktop_data_home().join("bottles"), paths::home().join(".var/app/com.usebottles.bottles/data/bottles")] {
            self.realm("Bottles", &root);
            for b in self.list(&root.join("bottles")) {
                if let Some(text) = self.read(&b.join("bottle.yml")) {
                    self.names("Bottles", &String::from_utf8_lossy(&text), Some(&b));
                }
            }
        }
    }
}
