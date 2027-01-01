//! From the names before Pogue 0.5, once: Pogue was wine-uwp-gui and wine-pogue was wine-uwp. Their folders move to
//! the new names (~/.local/share/pogue, ~/.config/pogue, ~/.local/share/wine-pogue) and the old names are left as
//! links to them, for launchers, tools and older builds that still name them. Menu entries, game launchers, file
//! associations and Steam shortcuts are renamed and pointed at Pogue's binary as it is called now; links and paths
//! inside the folders that named the old ones are rewritten. Steam's shortcuts wait while Steam runs.
use crate::{paths, selfinstall, steam, util, uwp};
use std::path::{Path, PathBuf};

const OLD_GUI: &str = "wine-uwp-gui";
const OLD_UWP: &str = "wine-uwp";
/// In Pogue's data folder once the move is done (and `steam` once Steam's shortcuts are).
const DONE: &str = ".migrated-from-0.4";

pub fn run() {
    let done = paths::gui_data().join(DONE);
    let state = std::fs::read_to_string(&done).unwrap_or_default();
    // the folders first: the steps below make Pogue's data folder, and an old one isn't moved onto one that exists
    if state.is_empty() {
        move_all();
        let _ = std::fs::create_dir_all(paths::gui_data());
        let _ = std::fs::write(&done, "moved\n");
    }
    fix_script_launchers();
    move_uwp_prefix();
    if state.contains("steam") {
        return;
    }
    if steam::migrate_shortcuts() {
        let _ = std::fs::write(&done, "moved\nsteam\n");
    }
}

/// Launchers made by wine-pogue's player scripts (setup-prefix.sh, before pogue15 left only the runners) start
/// scripts/run-app.sh, which is gone: they start the app with Pogue instead. Once; a marker file records it.
fn fix_script_launchers() {
    use std::os::unix::fs::PermissionsExt;
    let done = paths::gui_data().join("script-launchers.done");
    if done.exists() {
        return;
    }
    for dir in [paths::applications(), uwp::desktop_dir()] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let fixed = fix_script_launcher_text(&text);
            if fixed != text && util::write_atomic(&p, fixed.as_bytes()).is_ok() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
            }
        }
    }
    let _ = std::fs::create_dir_all(paths::gui_data());
    let _ = std::fs::write(&done, "");
}

/// A launcher's text with `Exec=".../scripts/run-app.sh" "<package>"` made `Exec=<pogue> --run "<package>"`.
fn fix_script_launcher_text(text: &str) -> String {
    let exe = crate::selfinstall::exec_quote(&paths::launcher_exe().to_string_lossy());
    let mut out = String::new();
    for line in text.lines() {
        let mut l = line.to_string();
        if let Some(cmd) = line.strip_prefix("Exec=") {
            let (first, rest) = match cmd.strip_prefix('"').and_then(|q| q.find('"').map(|end| (&q[..end], &q[end + 1..]))) {
                Some(x) => x,
                None => cmd.split_at(cmd.find(' ').unwrap_or(cmd.len())),
            };
            if first.ends_with("/scripts/run-app.sh") && !rest.trim().is_empty() {
                l = format!("Exec={exe} --run{rest}");
            }
        }
        out += &l;
        out.push('\n');
    }
    out
}

/// The folders' old and new paths, as text with a trailing slash, for rewriting paths that name them.
fn renames() -> Vec<(String, String)> {
    let data = paths::data_home();
    let mut r = vec![(slash(&data.join(OLD_GUI)), slash(&paths::gui_data())), (slash(&paths::config_home().join(OLD_GUI)), slash(&paths::gui_config()))];
    if std::env::var_os("UWP_DATA_DIR").is_none() {
        r.push((slash(&data.join(OLD_UWP)), slash(&paths::uwp_data())));
    }
    r
}

fn slash(p: &Path) -> String {
    format!("{}/", p.display())
}

fn move_all() {
    let data = paths::data_home();
    let moved_gui = move_dir(&data.join(OLD_GUI), &paths::gui_data());
    move_dir(&paths::config_home().join(OLD_GUI), &paths::gui_config());
    if std::env::var_os("UWP_DATA_DIR").is_none() {
        move_dir(&data.join(OLD_UWP), &paths::uwp_data());
    }
    // caches: Pogue's is moved without a link; wine-uwp's web script cache is made again under wine-pogue
    let cache = paths::cache_home();
    if cache.join(OLD_GUI).is_dir() && !paths::gui_cache().exists() {
        let _ = std::fs::rename(cache.join(OLD_GUI), paths::gui_cache());
    }
    let _ = std::fs::remove_dir_all(cache.join(OLD_UWP).join("js"));
    let _ = std::fs::remove_dir(cache.join(OLD_UWP));

    // the binary older versions installed: renamed, with a link by its old name for whatever still starts that
    let bin = paths::gui_data().join("bin");
    let old_exe = bin.join(OLD_GUI);
    if old_exe.is_file() && !old_exe.is_symlink() && !paths::installed_exe().exists() && std::fs::rename(&old_exe, paths::installed_exe()).is_ok() {
        let _ = std::os::unix::fs::symlink("pogue", &old_exe);
    }
    let _ = moved_gui;

    let renames = renames();
    for dir in [paths::gui_data(), paths::gui_config(), paths::uwp_data()] {
        fix_tree(&dir, &renames);
    }
    fix_desktop(&renames);
}

/// The UWP apps' prefix joins Pogue's other prefixes (prefixes/uwp), with a link at its old place in wine-pogue's
/// data folder for its scripts, launchers and app links that name it. A rename: a running wineserver keeps going.
fn move_uwp_prefix() {
    if std::env::var_os("UWP_PREFIX").is_some() || std::env::var_os("UWP_DATA_DIR").is_some() {
        return;
    }
    let new = paths::uwp_prefix();
    if let Some(parent) = new.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    move_dir(&paths::uwp_data().join("prefix"), &new);
}

/// Move `old` to `new` and leave a link to it at `old` (relative, as both are in one folder). Nothing happens when
/// `old` isn't a folder of its own or `new` is there already.
fn move_dir(old: &Path, new: &Path) -> bool {
    if !old.is_dir() || old.is_symlink() || new.exists() {
        return false;
    }
    if std::fs::rename(old, new).is_err() {
        return false;
    }
    let target = if old.parent() == new.parent() { PathBuf::from(new.file_name().unwrap_or_default()) } else { new.to_path_buf() };
    let _ = std::os::unix::fs::symlink(target, old);
    true
}

/// Rewrite what names the old folders under `dir`: symbolic links (the prefixes' app data folders, kept versions)
/// and Pogue's own JSON files (settings, state, games' records). Downloaded runners are skipped.
fn fix_tree(dir: &Path, renames: &[(String, String)]) {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                let Ok(t) = std::fs::read_link(&p) else { continue };
                let ts = t.to_string_lossy().to_string();
                if let Some(nt) = replace_prefix(&ts, renames) {
                    let _ = std::fs::remove_file(&p);
                    let _ = std::os::unix::fs::symlink(nt, &p);
                }
            } else if ft.is_dir() {
                if d == paths::gui_data() && e.file_name() == "runners" {
                    continue;
                }
                stack.push(p);
            } else if ft.is_file() && p.extension().map(|x| x == "json").unwrap_or(false) {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    let new = replace_all(&text, renames);
                    if new != text {
                        let _ = util::write_atomic(&p, new.as_bytes());
                    }
                }
            }
        }
    }
}

fn replace_prefix(s: &str, renames: &[(String, String)]) -> Option<String> {
    renames.iter().find(|(o, _)| s.starts_with(o.as_str())).map(|(o, n)| format!("{n}{}", &s[o.len()..]))
}

fn replace_all(s: &str, renames: &[(String, String)]) -> String {
    let mut out = s.to_string();
    for (o, n) in renames {
        out = out.replace(o.as_str(), n);
    }
    out
}

/// The new name of a desktop entry of Pogue's or wine-uwp's, by its old one.
fn new_desktop_name(name: &str) -> Option<String> {
    if !name.ends_with(".desktop") {
        return None;
    }
    if name == "wine-uwp-gui.desktop" {
        Some("pogue.desktop".into())
    } else if let Some(rest) = name.strip_prefix("wine-uwp-gui-") {
        Some(format!("pogue-{rest}")) // pogue-open-<app>, pogue-<game>
    } else if let Some(rest) = name.strip_prefix("wine-uwp-") {
        Some(format!("wine-pogue-{rest}"))
    } else if name.starts_with("wine-pogue-") || name.starts_with("pogue-") {
        Some(name.to_string()) // renamed by wine-pogue's scripts, or already new: only what it names
    } else {
        None
    }
}

/// A desktop entry's text with Pogue's binary as it is called now and the folders' new paths.
fn fix_desktop_text(text: &str, renames: &[(String, String)]) -> String {
    let exe = crate::selfinstall::exec_quote(&paths::launcher_exe().to_string_lossy());
    let mut out = String::new();
    for line in text.lines() {
        let mut l = replace_all(line, renames);
        if let Some(cmd) = l.strip_prefix("Exec=") {
            let (first, rest) = if let Some(q) = cmd.strip_prefix('"') {
                match q.find('"') {
                    Some(end) => (&q[..end], &q[end + 1..]),
                    None => (q, ""),
                }
            } else {
                cmd.split_at(cmd.find(' ').unwrap_or(cmd.len()))
            };
            let name = Path::new(first).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if name.starts_with(OLD_GUI) {
                l = format!("Exec={exe}{rest}");
            }
        }
        l = l.replace("(UWP app, run with wine-uwp)", "(UWP app, run with wine-pogue)").replace("StartupWMClass=wine-uwp-gui", "StartupWMClass=pogue");
        out += &l;
        out.push('\n');
    }
    out
}

fn fix_desktop(renames: &[(String, String)]) {
    use std::os::unix::fs::PermissionsExt;
    let apps = paths::applications();
    let had_menu_entry = apps.join("wine-uwp-gui.desktop").is_file();
    for dir in [apps.clone(), uwp::desktop_dir()] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(new_name) = new_desktop_name(&name) else { continue };
            let p = e.path();
            if name == "wine-uwp-gui.desktop" {
                let _ = std::fs::remove_file(&p); // written again below, as pogue.desktop
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let fixed = fix_desktop_text(&text, renames);
            let to = dir.join(&new_name);
            if to != p && to.exists() {
                let _ = std::fs::remove_file(&p);
                continue;
            }
            if to != p || fixed != text {
                if util::write_atomic(&to, fixed.as_bytes()).is_ok() {
                    let _ = std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755));
                    if to != p {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
    }
    // the file associations' defaults name the entries
    for f in [paths::config_home().join("mimeapps.list"), apps.join("mimeapps.list")] {
        if let Ok(text) = std::fs::read_to_string(&f) {
            let new = text.replace("wine-uwp-gui", "pogue").replace("=wine-uwp-", "=wine-pogue-").replace(";wine-uwp-", ";wine-pogue-");
            if new != text {
                let _ = util::write_atomic(&f, new.as_bytes());
            }
        }
    }
    // the package file types and their icon
    let mime = paths::data_home().join("mime/packages");
    if let Ok(text) = std::fs::read_to_string(mime.join("wine-uwp-gui.xml")) {
        if !selfinstall::mime_file().exists() {
            let _ = util::write_atomic(&selfinstall::mime_file(), text.replace("\"wine-uwp-gui\"", "\"pogue\"").as_bytes());
        }
        let _ = std::fs::remove_file(mime.join("wine-uwp-gui.xml"));
    }
    let _ = std::fs::remove_file(paths::data_home().join("icons/hicolor/256x256/apps/wine-uwp-gui.png"));
    if had_menu_entry && paths::installed_exe().exists() {
        let _ = selfinstall::write_menu_entry(&paths::installed_exe());
    }
    selfinstall::refresh_caches();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_names() {
        assert_eq!(new_desktop_name("wine-uwp-gui.desktop").as_deref(), Some("pogue.desktop"));
        assert_eq!(new_desktop_name("wine-uwp-gui-open-Microsoft.Dakota.desktop").as_deref(), Some("pogue-open-Microsoft.Dakota.desktop"));
        assert_eq!(new_desktop_name("wine-uwp-gui-halo-wars.desktop").as_deref(), Some("pogue-halo-wars.desktop"));
        assert_eq!(new_desktop_name("wine-uwp-Microsoft.Dakota.desktop").as_deref(), Some("wine-pogue-Microsoft.Dakota.desktop"));
        assert_eq!(new_desktop_name("wine-pogue-Microsoft.Dakota.desktop").as_deref(), Some("wine-pogue-Microsoft.Dakota.desktop"));
        assert_eq!(new_desktop_name("firefox.desktop"), None);
        assert_eq!(new_desktop_name("wine-uwp todo.txt"), None);
    }

    #[test]
    fn desktop_text() {
        let r = vec![("/home/u/.local/share/wine-uwp/".to_string(), "/home/u/.local/share/wine-pogue/".to_string())];
        let t = "[Desktop Entry]\nName=Spark\nComment=Spark (UWP app, run with wine-uwp)\n\
                 Exec=\"/home/u/src/wine-uwp-gui/app/wine-uwp-gui-x86_64\" --run \"Microsoft.Dakota\"\n\
                 Icon=/home/u/.local/share/wine-uwp/icons/Microsoft.Dakota.png\n";
        let f = fix_desktop_text(t, &r);
        let exe = crate::selfinstall::exec_quote(&paths::launcher_exe().to_string_lossy());
        assert!(f.contains(&format!("Exec={exe} --run \"Microsoft.Dakota\"\n")), "{f}");
        assert!(f.contains("Icon=/home/u/.local/share/wine-pogue/icons/Microsoft.Dakota.png"));
        assert!(f.contains("(UWP app, run with wine-pogue)"));
        // a launcher of the removed player scripts (run-app.sh) keeps its command through the rename, then starts Pogue
        let s = "Exec=\"/home/u/src/wine-uwp/scripts/run-app.sh\" \"X\"\n";
        assert_eq!(fix_desktop_text(s, &r), s);
        assert_eq!(fix_script_launcher_text(s), format!("Exec={exe} --run \"X\"\n"));
        let plain = "Exec=/home/u/.local/share/wine-uwp-gui/bin/wine-uwp-gui --run X\n";
        assert_eq!(fix_desktop_text(plain, &r), format!("Exec={exe} --run X\n"));
    }
}
