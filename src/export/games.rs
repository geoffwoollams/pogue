//! "Export as standalone" for the games Pogue installs itself: Windows, Windows 3.x and DOS games, and whole Windows
//! installations. The folder is as a Store app's (export.rs), with `game/` for files that aren't in the prefix, `cd/`
//! or `disc/` for its discs and `wine-data/` for DOSBox-X; game.conf says KIND=game, and has the variables Pogue starts
//! the game with.
use super::{can_keep_to, copy_wine, net_lines, userfiles, Act, Copier, DEFAULT_USER, START_SH};
use crate::jobs::Ctx;
use crate::netlimit::{Net, On};
use crate::runtime::Runtime;
use crate::util;
use crate::wingames::{GameKind, Runner, WinGame};
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Request {
    pub game: WinGame,
    pub title: String,
    pub parent: PathBuf,
    pub include_saves: bool,
    /// What the copy may reach, or None for what the game may here.
    pub net: Option<Net>,
}

pub fn run(ctx: &Ctx, rt: &Runtime, req: Request) -> Result<PathBuf, String> {
    let g = &req.game;
    if crate::play::running(&format!("win:{}", g.id)).is_some() {
        return Err(t!("{title} is running: close it first", title = req.title));
    }
    if !rt.installed() {
        return Err(t!("wine-pogue isn't installed").into());
    }
    rt.stage_dev(ctx)?;
    let dest = req.parent.join(super::folder_name(&req.title));
    if dest.exists() {
        return Err(t!("{folder} already exists: choose another folder, or move it away first", folder = dest.display()));
    }
    let staging = req.parent.join(format!(".{}.exporting", super::folder_name(&req.title)));
    let _ = std::fs::remove_dir_all(&staging);
    // what a start puts into the prefix (Wine Mono, Visual Basic ...), for a game that hasn't been started yet
    if g.kind() == GameKind::Windows && g.exe.is_file() {
        if g.runner.on_ours() {
            crate::runtime::wait_for_prefix(&g.prefix);
            crate::vcredist::install_for(rt, &g.exe, &g.prefix, &g.directx);
        }
        if crate::vcredist::wants_mono(&g.exe) && !crate::vcredist::has_mono(&g.prefix) {
            ctx.warning(t!("{title} needs Wine Mono (.NET), which isn't in its prefix: the copy may not start", title = req.title));
        }
    }
    let plan = Plan::new(ctx, rt, &req)?;

    ctx.step(t!("Working out what to copy"));
    let mut count = Copier::counting();
    plan.copy_all(&mut count, &staging).map_err(|e| e.to_string())?;
    let free = super::free_space(&req.parent);
    ctx.line(format!("{} to copy, {} free", util::human_size(count.total), free.map(util::human_size).unwrap_or_else(|| "?".into())));
    if let Some(free) = free.filter(|f| count.total > *f) {
        return Err(t!("{size} is needed and {folder} has {free} free", size = util::human_size(count.total), folder = req.parent.display(), free = util::human_size(free)));
    }

    let result = (|| -> Result<(), String> {
        std::fs::create_dir_all(&staging).map_err(|e| t!("couldn't create {folder}: {e}", folder = staging.display(), e))?;
        let mut copier = Copier::copying(ctx, count.total);
        plan.copy_all(&mut copier, &staging).map_err(|e| e.to_string())?;
        for w in copier.notes.iter().take(20) {
            ctx.line(w.clone());
        }
        ctx.step(t!("Writing start.sh and game.conf"));
        plan.finish(ctx, rt, &staging)?;
        std::fs::rename(&staging, &dest).map_err(|e| t!("couldn't rename {folder}: {e}", folder = staging.display(), e))
    })();
    if let Err(e) = result {
        ctx.step(t!("Removing the unfinished copy"));
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    Ok(dest)
}

/// What is copied from outside the prefix: a folder (every link followed) or a file, and where in the export.
struct Extra {
    from: PathBuf,
    to: PathBuf,
}

struct Plan {
    prefix: PathBuf,
    src_user: String,
    home: PathBuf,
    /// Other games' folders in the prefix.
    skip_dirs: HashSet<PathBuf>,
    wine: PathBuf,
    needs_32bit: bool,
    rules: userfiles::Rules,
    extras: Vec<Extra>,
    /// The game's disc, unpacked into disc/ for its CD drive.
    disc: Option<PathBuf>,
    icon: PathBuf,
    conf: String,
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Whether a folder is one of the user's own, which a game's program lying in it mustn't take along.
fn personal(dir: &Path, home: &Path) -> bool {
    home.starts_with(dir) || crate::gamesdir::shared_of(&crate::settings::Settings::load()).iter().any(|d| d == dir) || ["Desktop", "Documents", "Downloads", "Games", "Music", "Pictures", "Videos"].iter().any(|d| dir == home.join(d))
}

/// The files a .cue sheet names, beside it.
fn cue_files(cue: &Path) -> Vec<PathBuf> {
    let text = std::fs::read(cue).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let dir = cue.parent().unwrap_or(Path::new("."));
    text.lines().filter_map(crate::disc::cue_file).filter_map(|name| {
        let below = util::find_case_insensitive(dir, &name).filter(|f| f.is_file() && !name.split(['/', '\\']).any(|p| p == ".."));
        below.or_else(|| crate::disc::find_in(dir, &name))
    }).collect()
}

/// A value for game.conf. Paths into the export (below `HERE_MARK`) follow the folder wherever it is.
const HERE_MARK: &str = "@HERE@/";

fn value(v: &str) -> String {
    if !v.contains(HERE_MARK) {
        return util::shell_quote(v);
    }
    let esc = v.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
    format!("\"{}\"", esc.replace(HERE_MARK, "$HERE/"))
}

impl Plan {
    fn new(ctx: &Ctx, rt: &Runtime, req: &Request) -> Result<Plan, String> {
        let g = &req.game;
        let home = crate::paths::home();
        let prefix = canon(&g.prefix);
        let drive_c = prefix.join("drive_c");
        if !drive_c.is_dir() {
            return Err(t!("{file} isn't there any more: was the game moved or uninstalled?", file = g.prefix.display()));
        }
        let kind = g.kind();
        let guest = g.guest_os();
        if let Some((_, os)) = guest {
            if os.install.is_some() {
                return Err(t!("{title} is still being installed: finish that first", title = req.title));
            }
            if crate::dosboot::is_win386(os) && os.dos.is_some() {
                return Err(t!("Windows/386 in 386 mode can't be exported").into());
            }
        }
        if g.runner == Runner::Umu {
            ctx.warning(t!("{title} runs with Proton here: the copy runs it with wine-pogue's Wine", title = req.title));
        } else if let Some(f) = crate::runners::effective(&g).family() {
            ctx.warning(t!("{title} runs with {runner} here: the copy runs it with wine-pogue's Wine", title = req.title, runner = f.name()));
        }
        let net = req.net.unwrap_or_else(|| Net::of(g.net, None, On::of_game(g)));
        let native = kind != GameKind::Windows;
        can_keep_to(rt, net, native)?;
        let src_user = crate::saves::user_dir(&prefix).and_then(|u| u.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| std::env::var("USER").unwrap_or_default());

        // where a path of this computer's is in the export; None when it isn't part of it
        let in_prefix = |p: &Path| -> Option<String> {
            let rel = canon(p).strip_prefix(&prefix).ok()?.to_string_lossy().to_string();
            Some(format!("prefix/{}", rel.replacen(&format!("drive_c/users/{src_user}/"), &format!("drive_c/users/{DEFAULT_USER}/"), 1)))
        };

        let mut extras: Vec<Extra> = Vec::new();
        let mut disc = None;
        let mut env: Vec<(String, String)>;
        let (exe, workdir, args);
        let install_dir = canon(&g.install_dir());
        if let Some((version, os)) = guest {
            let from = canon(&os.disk);
            if !from.exists() {
                return Err(t!("{file} isn't there any more: was it moved?", file = os.disk.display()));
            }
            let name = if from.is_dir() { PathBuf::from("C") } else { from.file_name().map(PathBuf::from).unwrap_or_else(|| "disk.img".into()) };
            let to = Path::new("game").join(name);
            let mut moved = os.clone();
            moved.disk = PathBuf::from(format!("{HERE_MARK}{}", to.display()));
            env = crate::wingames::boot_env(g, version, &moved, false);
            extras.push(Extra { from, to });
            exe = "prefix/drive_c/windows/syswow64/winevdm.exe".to_string();
            workdir = "game".to_string();
            args = vec!["--boot".to_string()];
        } else {
            let program = canon(&g.exe);
            if !program.is_file() {
                return Err(t!("{file} isn't there any more: was the game moved or uninstalled?", file = g.exe.display()));
            }
            // the game's folder: in the prefix it comes with that, else into game/
            let folder = match in_prefix(&install_dir).filter(|_| install_dir != drive_c) {
                Some(rel) => rel,
                None => {
                    let dir = program.parent().map(Path::to_path_buf).unwrap_or_default();
                    let root = if program.starts_with(&install_dir) { install_dir.clone() } else { dir };
                    let name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "files".into());
                    let to = Path::new("game").join(&name);
                    if personal(&root, &home) {
                        // only the program: the rest of such a folder is the player's
                        let file = PathBuf::from(program.file_name().unwrap_or_default());
                        extras.push(Extra { from: program.clone(), to: to.join(file) });
                    } else {
                        extras.push(Extra { from: root.clone(), to: to.clone() });
                    }
                    to.to_string_lossy().to_string()
                }
            };
            let inside = |p: &Path| -> Option<String> {
                extras.iter().find_map(|e| {
                    let base = if e.from.is_file() { e.from.parent()?.to_path_buf() } else { e.from.clone() };
                    let to = if e.from.is_file() { e.to.parent()?.to_path_buf() } else { e.to.clone() };
                    let rel = canon(p).strip_prefix(&base).ok()?.to_path_buf();
                    Some(if rel.as_os_str().is_empty() { to } else { to.join(rel) }.to_string_lossy().to_string())
                }).or_else(|| in_prefix(p))
            };
            exe = inside(&program).ok_or_else(|| t!("{file} is outside the game's folder", file = program.display()))?;
            workdir = inside(&g.workdir()).unwrap_or(folder);
            args = crate::wingames::split_args(&g.args);

            // discs: a DOS or Windows 3.x game's are copied, a Windows game's is unpacked for its CD drive
            let mut images: Vec<String> = Vec::new();
            for (i, image) in crate::wingames::cd_images(g).into_iter().enumerate() {
                if !image.is_file() {
                    ctx.warning(t!("its disc image {file} isn't there any more", file = image.display()));
                    continue;
                }
                if kind == GameKind::Windows {
                    if i == 0 && crate::disc::read_by_pogue(&image) {
                        disc = Some(image);
                    } else if i == 0 {
                        ctx.warning(t!("its disc {file} can't be taken along: the copy has no CD drive", file = image.display()));
                    }
                    continue;
                }
                let dir = Path::new("cd").join((i + 1).to_string());
                let name = PathBuf::from(image.file_name().unwrap_or_default());
                images.push(format!("{HERE_MARK}{}", dir.join(&name).display()));
                if image.extension().is_some_and(|x| x.eq_ignore_ascii_case("cue")) {
                    for f in cue_files(&image) {
                        let n = PathBuf::from(f.file_name().unwrap_or_default());
                        extras.push(Extra { from: f, to: dir.join(n) });
                    }
                }
                extras.push(Extra { from: image, to: dir.join(name) });
            }
            env = crate::wingames::play_env(g, false, &images);
        }
        if matches!(kind, GameKind::Dos | GameKind::Os(_)) {
            let dosbox = crate::paths::uwp_data().join("dosbox-x");
            if dosbox.is_dir() {
                extras.push(Extra { from: dosbox, to: "wine-data/dosbox-x".into() });
            }
        }
        env.retain(|(k, _)| k != "UWP_DATA_DIR" && k != "WINEPREFIX");

        // other games installed in the same prefix stay behind
        let others: Vec<PathBuf> = crate::wingames::load_all().into_iter().filter(|o| o.id != g.id && canon(&o.prefix) == prefix)
            .map(|o| canon(&o.install_dir())).collect();
        let shared = crate::paths::is_shared_prefix(&prefix);
        let whole = !shared && others.is_empty();
        let skip_dirs = others.into_iter().filter(|d| d.starts_with(&drive_c) && *d != drive_c && !install_dir.starts_with(d)).collect();

        let (keys, company) = crate::saves::keys(g);
        let rules = userfiles::Rules { keys, company, app_dir: install_dir.clone(), include_saves: req.include_saves, whole, ..Default::default() };

        let needs_32bit = kind != GameKind::Windows || crate::iso::pe_is_32bit(&g.exe) || super::has_32bit_programs(&install_dir);
        if needs_32bit && !rt.has_32bit() {
            return Err(t!("{title} is 32-bit, and this wine-pogue runs 64-bit programs only", title = req.title));
        }

        let mut conf = super::conf_title(&req.title);
        conf += "# start.sh reads this file each time it starts the game. It is a bash file: NAME=value lines, # starts a comment.\n\n";
        conf += "# The Windows user the game runs as. Letters, digits, dots, dashes and underscores.\n";
        conf += &format!("WINE_USER={DEFAULT_USER}\n");
        conf += &net_lines(net);
        conf += &format!("MANGOHUD={}     # the MangoHud overlay, when MangoHud is installed\n", u8::from(g.mangohud));
        conf += &format!("GAMEMODE={}     # GameMode, when it is installed\n\n", u8::from(g.gamemode));
        conf += "# ---- Environment ----\n# The game's options, as variables. Add more as export NAME=value.\n";
        for (k, v) in &env {
            conf += &format!("export {k}={}\n", value(v));
        }
        conf += "\n# ---- About this game (don't change) ----\nKIND=game\n";
        conf += &format!("TITLE={}\n", util::shell_quote(&req.title));
        conf += &format!("PACKAGE={}\n", util::shell_quote(&g.id));
        conf += &format!("EXE={}\n", util::shell_quote(&exe));
        conf += &format!("WORKDIR={}\n", util::shell_quote(&workdir));
        conf += &format!("ARGS=({})\n", args.iter().map(|a| util::shell_quote(a)).collect::<Vec<_>>().join(" "));
        if kind == GameKind::Windows && (crate::vcredist::own_dotnet(&g.exe) || crate::vcredist::wants_mono(&g.exe) && crate::vcredist::has_mono(&prefix)) {
            conf += "DOTNET=1\n";
        }
        if disc.is_some() {
            conf += "DISC=disc\n";
        }
        if native {
            conf += "NATIVE=1\n";
        }
        if guest.is_some() {
            conf += "SHUTDOWN_FILE=1\n";
        }

        Ok(Plan { prefix, src_user, home, skip_dirs, wine: rt.root.clone(), needs_32bit, rules, extras, disc, icon: crate::covericon::or_own(Some(&g.icon()), &format!("win:{}", g.id), &g.title).unwrap_or_else(|| g.icon()), conf })
    }

    fn copy_all(&self, c: &mut Copier, out: &Path) -> std::io::Result<()> {
        copy_wine(c, &self.wine, &self.wine, self.needs_32bit, &out.join("wine-pogue"))?;
        self.copy_prefix(c, &out.join("prefix"))?;
        for e in &self.extras {
            let to = out.join(&e.to);
            if let Some(parent) = to.parent() {
                c.mkdir(parent)?;
            }
            c.follow_tree(&e.from, &to)?;
        }
        Ok(())
    }

    fn copy_prefix(&self, c: &mut Copier, out: &Path) -> std::io::Result<()> {
        c.mkdir(out)?;
        for e in std::fs::read_dir(&self.prefix)?.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let t = e.file_type()?;
            if n == "drive_c" {
                self.copy_drive_c(c, &e.path(), &out.join("drive_c"))?;
            } else if t.is_file() && n.ends_with(".reg") {
                let text = std::fs::read(e.path())?;
                let text = super::without_host_paths(&String::from_utf8_lossy(&text), &self.home);
                let text = super::rename_user_in_reg(&text, &self.src_user, DEFAULT_USER);
                c.contents(text.as_bytes(), &out.join(&n))?;
            } else if t.is_file() && n != ".update-timestamp" && n != ".pogue-cd" {
                c.file(&e.path(), &out.join(&n))?;
            }
        }
        c.contents(b"disable\n", &out.join(".update-timestamp"))
    }

    fn copy_drive_c(&self, c: &mut Copier, drive_c: &Path, out: &Path) -> std::io::Result<()> {
        c.mkdir(out)?;
        for e in std::fs::read_dir(drive_c)?.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let path = e.path();
            if n == "users" {
                c.mkdir(&out.join("users"))?;
                for u in std::fs::read_dir(&path)?.flatten() {
                    let un = u.file_name().to_string_lossy().to_string();
                    if un == self.src_user {
                        userfiles::copy_player(c, &u.path(), &out.join("users").join(DEFAULT_USER), &self.rules)?;
                    } else if un.eq_ignore_ascii_case("public") || un.eq_ignore_ascii_case("default") {
                        userfiles::copy_shared(c, &u.path(), &out.join("users").join(&un))?;
                    }
                }
                continue;
            }
            // Store apps' folders and registrations, should this be a prefix that has them
            if n == "UWP" || n == "crash.txt" || (n.starts_with("uwp-") && n.ends_with(".reg")) {
                continue;
            }
            let windows = n.eq_ignore_ascii_case("windows");
            c.tree(&path, &out.join(&n), &|rel, abs| {
                if self.skip_dirs.contains(abs) {
                    Act::Skip
                } else if windows && (rel.as_os_str().eq_ignore_ascii_case("temp")
                    || (!self.needs_32bit && rel.as_os_str().eq_ignore_ascii_case("syswow64"))) {
                    Act::Empty
                } else {
                    Act::Copy
                }
            })?;
        }
        Ok(())
    }

    /// Put DXVK and the disc in, take out what Wine wrote about this computer, and write start.sh and game.conf.
    fn finish(&self, ctx: &Ctx, rt: &Runtime, out: &Path) -> Result<(), String> {
        let fail = |e: std::io::Error| e.to_string();
        let prefix = out.join("prefix");
        crate::wingames::install_d3d(Some(ctx), rt, &prefix)?;
        if let Some(image) = &self.disc {
            ctx.step(t!("Copying its disc"));
            crate::disc::unpack(ctx, image, &out.join("disc")).map_err(|e| t!("couldn't read its disc: {e}", e))?;
            crate::wingames::cd_drive(rt, &prefix);
        }
        let _ = Command::new(rt.wine_bin().join("wineserver")).arg("-w").env("WINEPREFIX", &prefix).status();
        let _ = std::fs::remove_dir_all(prefix.join("dosdevices"));
        for f in ["system.reg", "user.reg", "userdef.reg"] {
            let p = prefix.join(f);
            if let Ok(text) = std::fs::read_to_string(&p) {
                let clean = super::without_host_paths(&text, &self.home);
                if clean != text {
                    std::fs::write(&p, clean).map_err(|e| t!("couldn't write {file}: {e}", file = p.display(), e))?;
                }
            }
        }
        let start = out.join("start.sh");
        std::fs::write(&start, START_SH).map_err(fail)?;
        std::fs::set_permissions(&start, std::fs::Permissions::from_mode(0o755)).map_err(fail)?;
        std::fs::write(out.join("game.conf"), &self.conf).map_err(fail)?;
        if self.icon.is_file() {
            let _ = std::fs::copy(&self.icon, out.join("icon.png"));
        }
        // the disc's files are read-only as unpacked; a game's folder may hold links that pointed outside it
        match super::symlinks_in(out).first() {
            Some(l) => Err(t!("a symlink was left in the export: {file} (a bug in Pogue)", file = l.display())),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cue_brings_only_what_is_beside_it() {
        let d = std::env::temp_dir().join(format!("pogue-cue-{}", std::process::id()));
        std::fs::create_dir_all(d.join("cd")).unwrap();
        std::fs::create_dir_all(d.join("cd/Audio")).unwrap();
        for f in ["other.bin", "cd/Track 1.bin", "cd/two.bin", "cd/Audio/3.wav"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        std::fs::write(d.join("cd/a.cue"), "FILE \"track 1.BIN\" BINARY\nFILE \"../other.bin\" BINARY\nfile two.bin BINARY\nFILE \"audio\\3.WAV\" WAVE\n").unwrap();
        assert_eq!(cue_files(&d.join("cd/a.cue")), [d.join("cd/Track 1.bin"), d.join("cd/two.bin"), d.join("cd/Audio/3.wav")]);
        let _ = std::fs::remove_dir_all(d);
    }
}
