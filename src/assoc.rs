//! File types and URI schemes the apps' manifests declare, and which app opens each: registered with the desktop (a
//! shared-mime-info type for an extension nothing knows, a launcher entry, the default application), so opening a
//! file or link starts the app with it (`pogue --run <app> --open <file>`).
use crate::apps::App;
use crate::manifest;
use crate::settings::State;
use crate::{paths, util};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// One app (version) that opens a file type or scheme.
#[derive(Clone, Debug)]
pub struct Decl {
    pub app_id: String,
    pub label: String,
}

/// A file type (key ".mcpack") or scheme (key "minecraft:") and the apps that open it, newest version first.
#[derive(Clone, Debug, Default)]
pub struct Handled {
    pub description: String,
    pub decls: Vec<Decl>,
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub key: String,
    pub owner_label: String,
    pub new_id: String,
    pub new_label: String,
}

pub fn is_scheme(key: &str) -> bool {
    key.ends_with(':')
}

pub fn manifest_xml(app: &App) -> Option<String> {
    [app.source.clone(), Some(app.app_dir.clone())].into_iter().flatten()
        .find_map(|d| std::fs::read_to_string(d.join("AppxManifest.xml")).ok())
}

/// "1.21.11401.0" as numbers, to order versions.
pub fn version_key(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// What every app opens, from its manifest. `label` names an app (version) for people.
pub fn collect(apps: &[App], label: &dyn Fn(&App) -> String) -> BTreeMap<String, Handled> {
    let mut sorted: Vec<&App> = apps.iter().filter(|a| !a.broken()).collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(version_key(a.version.as_deref().unwrap_or(""))));
    let mut out: BTreeMap<String, Handled> = BTreeMap::new();
    for a in sorted {
        let Some(xml) = manifest_xml(a) else { continue };
        let mut add = |key: String, description: String| {
            let h = out.entry(key).or_default();
            if h.description.is_empty() {
                h.description = description;
            }
            if !h.decls.iter().any(|d| d.app_id == a.id()) {
                h.decls.push(Decl { app_id: a.id(), label: label(a) });
            }
        };
        for fa in manifest::file_associations(&xml) {
            let d = if fa.display_name.is_empty() { fa.name.clone() } else { fa.display_name.clone() };
            let d = if fa.info_tip.is_empty() { d } else { format!("{d}: {}", fa.info_tip) };
            for e in fa.extensions {
                add(e, d.clone());
            }
        }
        for p in manifest::protocols(&xml) {
            add(format!("{p}:"), t!("link").into());
        }
    }
    out
}

/// Extensions the desktop already knows (a shared-mime-info glob), with their type.
fn system_globs() -> BTreeMap<String, String> {
    let mut dirs: Vec<PathBuf> = vec![paths::data_home().join("mime")];
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(data_dirs.split(':').filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("mime")));
    let mut out = BTreeMap::new();
    for d in dirs {
        let Ok(text) = std::fs::read_to_string(d.join("globs2")) else { continue };
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut p = line.splitn(4, ':');
            let (_, Some(mime), Some(glob)) = (p.next(), p.next(), p.next()) else { continue };
            if let Some(ext) = glob.strip_prefix("*.") {
                if !mime.starts_with("application/x-uwp-") && !ext.contains(['*', '?', '[', '.']) {
                    out.entry(format!(".{}", ext.to_lowercase())).or_insert_with(|| mime.to_string());
                }
            }
        }
    }
    out
}

/// The URI schemes some installed application already handles, from the desktop's mime caches and default lists.
fn system_schemes() -> BTreeSet<String> {
    let mut files: Vec<PathBuf> = vec![paths::config_home().join("mimeapps.list"), paths::data_home().join("applications/mimeinfo.cache"),
                                       paths::data_home().join("applications/mimeapps.list")];
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for d in data_dirs.split(':').filter(|d| !d.is_empty()) {
        files.push(PathBuf::from(d).join("applications/mimeinfo.cache"));
    }
    let mut out = BTreeSet::new();
    for f in files {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                if let Some(s) = k.trim().strip_prefix("x-scheme-handler/") {
                    if v.split(';').any(|a| !a.trim().is_empty() && !a.starts_with(OPEN_PREFIX)) {
                        out.insert(s.to_lowercase());
                    }
                }
            }
        }
    }
    out
}

/// What the desktop opens already: extensions with their type, and schemes.
pub struct Known {
    globs: BTreeMap<String, String>,
    schemes: BTreeSet<String>,
}

impl Known {
    pub fn load() -> Known {
        Known { globs: system_globs(), schemes: system_schemes() }
    }
    /// Does the desktop open this file type or scheme with something already?
    pub fn knows(&self, key: &str) -> bool {
        if is_scheme(key) { self.schemes.contains(key.trim_end_matches(':')) } else { self.globs.contains_key(key) }
    }
}

/// Keep the owners right after the apps changed. A file type nothing else opens goes to its newest version; one a new
/// app (version) also declares is returned, for the user to decide. File types the desktop knows (.txt, .mp3) are never
/// taken without being asked: choose them in Settings.
pub fn reconcile(state: &mut State, handled: &BTreeMap<String, Handled>, ids: &BTreeSet<String>, known: &Known) -> Vec<Conflict> {
    let first = state.assoc_seen.is_empty();
    state.file_owners.retain(|_, o| o.is_empty() || ids.contains(o));
    let mut conflicts = Vec::new();
    for (key, h) in handled {
        let owner = state.file_owners.get(key).cloned();
        match owner.as_deref() {
            None => {
                if !known.knows(key) {
                    if let Some(d) = h.decls.first() {
                        state.file_owners.insert(key.clone(), d.app_id.clone());
                    }
                }
            }
            Some("") => {}
            Some(o) if !first => {
                let owner_label = h.decls.iter().find(|d| d.app_id == o).map(|d| d.label.clone());
                if let (Some(d), Some(owner_label)) = (h.decls.iter().find(|d| d.app_id != o && !state.assoc_seen.contains(&d.app_id)), owner_label) {
                    conflicts.push(Conflict { key: key.clone(), owner_label, new_id: d.app_id.clone(), new_label: d.label.clone() });
                }
            }
            Some(_) => {}
        }
    }
    state.assoc_seen = ids.clone();
    conflicts
}

const OPEN_PREFIX: &str = "pogue-open-";

fn desktop_name(app_id: &str) -> String {
    format!("{OPEN_PREFIX}{}.desktop", app_id.replace('@', "--"))
}

fn mime_of(key: &str, globs: &BTreeMap<String, String>) -> String {
    if is_scheme(key) {
        format!("x-scheme-handler/{}", key.trim_end_matches(':'))
    } else {
        globs.get(key).cloned().unwrap_or_else(|| format!("application/x-uwp-{}", key.trim_start_matches('.')))
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}


/// The file types only an app of the library knows. (Pogue's own are in selfinstall::mime_file.)
pub fn mime_file() -> PathBuf {
    paths::data_home().join("mime/packages/pogue-apps.xml")
}

/// A type or scheme that can stand in the desktop's files as it is.
fn is_plain(key: &str) -> bool {
    !key.contains(|c: char| c.is_whitespace() || c.is_control() || ";=[]/\\*?".contains(c))
}

/// Write the desktop's side: launcher entries, the file types nothing knew, and the default applications. With
/// `enabled` false everything this made is taken away.
pub fn apply(owners: &BTreeMap<String, String>, apps: &[App], handled: &BTreeMap<String, Handled>, enabled: bool) {
    let apps_dir = paths::applications();
    let mime_dir = paths::data_home().join("mime");
    let xml_file = mime_file();
    // what is written now: only what differs from the last time touches the desktop (its caches are slow to rebuild)
    let mut desired: BTreeMap<String, String> = BTreeMap::new();
    let mut changed = false;
    let globs = system_globs();
    let mut by_app: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    if enabled {
        for (key, id) in owners.iter().filter(|(k, id)| !id.is_empty() && is_plain(k) && handled.contains_key(*k)) {
            by_app.entry(id.as_str()).or_default().push(key.as_str());
        }
    }
    let exe = crate::selfinstall::exec_quote(&paths::launcher_exe().to_string_lossy());
    let mut defaults: Vec<(String, String)> = Vec::new();
    let mut own_types: BTreeMap<String, String> = BTreeMap::new();
    let _ = std::fs::create_dir_all(&apps_dir);
    for (id, keys) in &by_app {
        let Some(app) = apps.iter().find(|a| a.id() == *id) else { continue };
        let mimes: Vec<String> = keys.iter().map(|k| mime_of(k, &globs)).collect();
        for (k, m) in keys.iter().zip(&mimes) {
            if m.starts_with("application/x-uwp-") {
                own_types.insert(m.clone(), handled.get(*k).map(|h| h.description.clone()).unwrap_or_default());
            }
            defaults.push((desktop_name(id), m.clone()));
        }
        let name = match app.version.as_deref() {
            Some(v) => format!("{} {v}", app.title()),
            None => app.title().to_string(),
        }.replace(['\r', '\n'], " ");
        let icon = app.icon.as_ref().map(|i| format!("Icon={}\n", i.display())).unwrap_or_default();
        let entry = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exe} --run {id} --open %U\nNoDisplay=true\nTerminal=false\n{icon}MimeType={};\n",
                            mimes.join(";"));
        desired.insert(desktop_name(id), entry);
    }
    // launcher entries: write the changed, remove the ones that are no longer wanted
    if let Ok(rd) = std::fs::read_dir(&apps_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with(OPEN_PREFIX) && !desired.contains_key(&n) {
                let _ = std::fs::remove_file(e.path());
                changed = true;
            }
        }
    }
    for (n, entry) in &desired {
        changed |= util::write_if_changed(&apps_dir.join(n), entry.as_bytes()).unwrap_or(false);
    }
    // the file types nothing knew
    let mime_changed;
    if own_types.is_empty() {
        mime_changed = std::fs::remove_file(&xml_file).is_ok();
    } else {
        let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n");
        for (mime, desc) in &own_types {
            let ext = mime.trim_start_matches("application/x-uwp-");
            x += &format!("  <mime-type type=\"{}\">\n    <comment>{}</comment>\n    <glob pattern=\"*.{}\"/>\n  </mime-type>\n", xml_escape(mime),
                          xml_escape(if desc.is_empty() { ext } else { desc }), xml_escape(ext));
        }
        x += "</mime-info>\n";
        mime_changed = util::write_if_changed(&xml_file, x.as_bytes()).unwrap_or(false);
    }
    if mime_changed {
        let _ = std::process::Command::new("update-mime-database").arg(&mime_dir).output();
    }
    if changed || mime_changed {
        let _ = std::process::Command::new("update-desktop-database").arg(&apps_dir).output();
    }
    // the default applications, in one edit of mimeapps.list
    let entries: Vec<(String, String)> = defaults.into_iter().map(|(d, m)| (m, d)).collect();
    crate::selfinstall::set_default_entries(&entries, Some(OPEN_PREFIX));
}

/// What `--open` was given (a path, a file:// link or a URI) as the app should get it: a file's path, or the link.
pub fn open_target(arg: &str) -> String {
    open_path(arg.as_ref()).to_string_lossy().to_string()
}

/// The same for a file, whose name may not be UTF-8.
pub fn open_path(arg: &std::ffi::OsStr) -> PathBuf {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let Some(rest) = arg.as_bytes().strip_prefix(b"file://") else { return PathBuf::from(arg) };
    let b = rest.strip_prefix(b"localhost").unwrap_or(rest);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let coded = b.get(i + 1..i + 3).filter(|h| b[i] == b'%' && h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| std::str::from_utf8(h).ok());
        if let Some(v) = coded.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_that_can_be_written() {
        assert!([".mcpack", "ms-xbl-3d8b930f:", ".7z", ".c++", "a.b-c_d:"].iter().all(|k| is_plain(k)));
        assert!(![".a b", "a:\ntext/html=b.desktop", ".a;b", "a=b:", "[x]", ".*"].iter().any(|k| is_plain(k)));
        assert_ne!(mime_file(), crate::selfinstall::mime_file());
    }

    #[test]
    fn targets() {
        assert_eq!(open_target("file:///home/a/My%20World.mcworld"), "/home/a/My World.mcworld");
        assert_eq!(open_target("minecraft://x"), "minecraft://x");
        assert_eq!(open_target("file:///a/100%/%zz%C3%A9"), "/a/100%/%zz\u{e9}");
        assert_eq!(open_path("file:///a/%FF.apk".as_ref()).into_os_string().as_encoded_bytes(), b"/a/\xff.apk");
        assert_eq!(open_target("/tmp/a.mcpack"), "/tmp/a.mcpack");
        assert!(version_key("1.21.11401.0") > version_key("1.9.0"));
    }
}
