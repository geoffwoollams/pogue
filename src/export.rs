//! "Export as standalone": one app (version) copied into a folder of its own that runs without Pogue or a
//! wine-pogue install, and can be moved or copied to another computer:
//!
//! ```text
//! <Title>/
//!   start.sh     starts the game (src/export/start.sh): what Pogue does to start it, cut down to this one game
//!   game.conf    its options, add-ons and fixes (from the app's defaults, its conf and its settings file)
//!   icon.png
//!   prefix/      a prefix with only this game in it: its files, frameworks, saves and settings
//!   wine-pogue/    Wine (the wine-pogue runner the game uses), its licences and source information
//! ```
//!
//! By default the folder is then packed into one AppImage file (export/appimage.rs) and removed.
//!
//! Nothing in it is a symlink. The package's files and the frameworks C:\UWP\<package> links to are copied in as real
//! files, a version's saves folder (a link to its data slot) as a real folder, and the folders Wine links to the home
//! folder (Documents, Desktop ...) become empty folders. dosdevices/ is left out: Wine makes it again on the first start.
//! Only this game is copied from a shared prefix: other games' folders in C:\UWP, their saves, their registration files
//! and their WinRT classes in system.reg are left out, never copied and deleted. The Windows user becomes WINE_USER
//! ("player"), and start.sh runs Wine as that user on every computer, so the export carries no Linux user name.
//! Wine is told never to update the prefix (.update-timestamp "disable"): it is up to date for the Wine it ships with.
use crate::apps::{App, AppOptions};
use crate::jobs::Ctx;
use crate::netlimit::Net;
use crate::runtime::Runtime;
use crate::util;
use std::collections::{BTreeMap, HashSet};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use games::{run as run_game, Request as GameRequest};

mod appimage;
mod games;
pub(crate) mod userfiles;

const START_SH: &str = include_str!("export/start.sh");
pub const DEFAULT_USER: &str = "player";

/// What an export needs to know about the app and the other apps that share its prefix.
pub struct Request {
    pub app: App,
    pub title: String,
    /// Where the export goes (an AppImage, or a folder, named after the title is made in it).
    pub parent: PathBuf,
    /// The package folders of every other app set up: those inside this app's prefix (another game of a Lutris prefix,
    /// say) are left out.
    pub other_sources: Vec<PathBuf>,
    /// Copy its saves and settings (AppData\Local\Packages\<family>: LocalState and the rest); without them it starts
    /// as if new.
    pub include_saves: bool,
    /// What the copy may reach (BLOCK_NET, LOCAL_NET and INTERNET_ONLY in game.conf), or None to keep the game's own choice.
    pub net: Option<Net>,
    /// One AppImage file rather than a folder.
    pub appimage: bool,
}

/// The shell an app's start runs first, for what a list of variables can't do (wine-pogue's apps/<package>.conf: Minecraft's
/// player name in its options.txt). The runners don't carry these files, so Pogue has its own copies; a wine-pogue
/// checkout's own apps/ wins.
const BUILTIN_CONFS: &[(&str, &str)] = &[
    ("Microsoft.MinecraftUWP", include_str!("fixes/Microsoft.MinecraftUWP.conf")),
    ("Microsoft.MinecraftWindowsBeta", include_str!("fixes/Microsoft.MinecraftWindowsBeta.conf")),
];

/// The packages Pogue has its own copy of a conf for.
pub fn builtin_conf_names() -> impl Iterator<Item = &'static &'static str> {
    BUILTIN_CONFS.iter().map(|(n, _)| n)
}

pub fn conf_text(rt: &Runtime, name: &str) -> Option<String> {
    if rt.dev.is_some() {
        return std::fs::read_to_string(rt.apps_dir().join(format!("{name}.conf"))).ok();
    }
    BUILTIN_CONFS.iter().find(|(n, _)| *n == name).map(|(_, t)| t.to_string())
}

/// All that a copy of a game in DOSBox can be kept to.
pub const WHOLE_OR_NONE: [Net; 2] = [Net::Internet, Net::None];

pub fn whole_or_none() -> String {
    t!("Copies of DOS and Windows 3.x games and old Windows installations can only have the whole network or none. Choose \"{internet}\" or \"{none}\" for the copy.",
       internet = crate::i18n::tr(Net::Internet.label()), none = crate::i18n::tr(Net::None.label()))
}

/// Whether a copy keeps its game to this level: its Wine does that, not Pogue. `native`: a DOS or Windows 3.x game or a whole
/// Windows, whose DOSBox isn't one of Wine's programs; start.sh can only cut that off from the network altogether.
fn can_keep_to(rt: &Runtime, net: Net, native: bool) -> Result<(), String> {
    if native && !WHOLE_OR_NONE.contains(&net) {
        return Err(whole_or_none());
    }
    if matches!(net, Net::Remote | Net::Lan) && !rt.knows_net(net) {
        return Err(t!("This wine-pogue can't limit a game to \"{level}\" by itself, and in a copy Pogue doesn't do it. Update wine-pogue in Settings, or choose another network setting for the copy.", level = crate::i18n::tr(net.label())));
    }
    Ok(())
}

/// What the copy may reach, in game.conf.
fn net_lines(net: Net) -> String {
    let bit = |n: Net| u8::from(net == n);
    format!("BLOCK_NET={}    # really cut it off: no network beyond this computer (LAN games too)\n", bit(Net::None))
        + &format!("LOCAL_NET={}    # only the local network and VPNs: nothing on the internet (BLOCK_NET=1 wins)\n", bit(Net::Lan))
        + &format!("INTERNET_ONLY={} # only the internet: nothing else on this computer, in the local network or in VPNs (the two above win)\n", bit(Net::Remote))
}

/// The variables an app's conf sets (none when it has none).
pub fn conf_vars(rt: &Runtime, name: &str) -> BTreeMap<String, String> {
    conf_text(rt, name).and_then(|t| eval_conf(&t).ok()).unwrap_or_default()
}

/// The variables in wine-pogue's apps/<package>.defaults (none when it has no file). Wine applies them itself, each only
/// when nothing set it before (the conf, the settings file).
pub fn defaults_vars(rt: &Runtime, name: &str) -> BTreeMap<String, String> {
    parse_defaults(&std::fs::read_to_string(rt.apps_dir().join(format!("{name}.defaults"))).unwrap_or_default())
}

/// NAME=value lines, as Wine reads them: no quoting, comments only at the start of a line.
pub fn parse_defaults(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| !k.is_empty() && *k != "WINEDLLOVERRIDES")
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Whether wine-pogue makes the app offline and blocks its network when its settings file doesn't say: its
/// apps/<package>.conf, then its apps/<package>.defaults for what the conf leaves unset (as a start and Wine apply
/// them).
pub fn conf_defaults(conf: &BTreeMap<String, String>, defaults: &BTreeMap<String, String>) -> (bool, bool) {
    let on = |k: &str| conf.get(k).or_else(|| defaults.get(k)).map(|v| !v.is_empty() && v != "0").unwrap_or(false);
    (on("WINE_UWP_OFFLINE"), on("WINE_UWP_BLOCK_NET"))
}

/// An app's options as they apply, wine-pogue's defaults for it included.
pub fn app_options(rt: &Runtime, app: &App) -> AppOptions {
    let (offline, block) = conf_defaults(&conf_vars(rt, &app.name), &defaults_vars(rt, &app.name));
    AppOptions::load_with_defaults(&app.settings_file, offline, block)
}

/// A folder name from a title that works on any file system (FAT and exFAT USB drives too).
pub fn folder_name(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c })
        .collect();
    let s = s.trim().trim_matches('.').trim().to_string();
    if s.is_empty() { "Game".into() } else { s }
}

pub fn run(ctx: &Ctx, rt: &Runtime, req: Request) -> Result<PathBuf, String> {
    let app = &req.app;
    if crate::play::running(&app.play_key()).is_some() {
        return Err(t!("{title} is running: close it first", title = req.title));
    }
    if !rt.installed() {
        return Err(t!("wine-pogue isn't installed").into());
    }
    rt.stage_dev(ctx)?;
    // a version of a game kept beside others is named with its version, so several can be exported side by side
    let label = match (&app.slot, &app.version) {
        (Some(_), Some(v)) => format!("{} {v}", req.title),
        (Some(s), None) => format!("{} {s}", req.title),
        _ => req.title.clone(),
    };
    let name = folder_name(&label);
    let dest = req.parent.join(if req.appimage { format!("{name}.AppImage") } else { name });
    if dest.exists() {
        return Err(if req.appimage {
            t!("{file} already exists: choose another folder, or move it away first", file = dest.display())
        } else {
            t!("{folder} already exists: choose another folder, or move it away first", folder = dest.display())
        });
    }
    let staging = req.parent.join(format!(".{}.exporting", folder_name(&label)));
    let _ = std::fs::remove_dir_all(&staging);
    let plan = Plan::new(rt, &req)?;

    ctx.step(t!("Working out what to copy"));
    let mut count = Copier::counting();
    plan.copy_all(&mut count, &staging).map_err(|e| e.to_string())?;
    let free = free_space(&req.parent);
    ctx.line(format!("{} to copy, {} free", util::human_size(count.total), free.map(util::human_size).unwrap_or_else(|| "?".into())));
    if let Some(free) = free {
        // an AppImage is packed from the finished folder: room for both
        let needed = if req.appimage { count.total.saturating_mul(2) } else { count.total };
        if needed > free {
            return Err(t!("{size} is needed and {folder} has {free} free", size = util::human_size(needed), folder = req.parent.display(), free = util::human_size(free)));
        }
    }

    let result = (|| -> Result<(), String> {
        std::fs::create_dir_all(&staging).map_err(|e| t!("couldn't create {folder}: {e}", folder = staging.display(), e))?;
        let mut copier = Copier::copying(ctx, count.total);
        plan.copy_all(&mut copier, &staging).map_err(|e| e.to_string())?;
        for w in copier.notes.iter().take(20) {
            ctx.line(w.clone());
        }
        ctx.step(t!("Writing start.sh and game.conf"));
        plan.finish(&staging).map_err(|e| e.to_string())?;
        ctx.step(t!("Registering the game in its prefix"));
        plan.register(ctx, &staging)?;
        let left = symlinks_in(&staging);
        if let Some(l) = left.first() {
            return Err(t!("a symlink was left in the export: {file} (a bug in Pogue)", file = l.display()));
        }
        if !req.appimage {
            return std::fs::rename(&staging, &dest).map_err(|e| t!("couldn't rename {folder}: {e}", folder = staging.display(), e));
        }
        ctx.step(t!("Making the AppImage"));
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let stamp = format!("{} {time}", rt.wine_version().unwrap_or_default());
        let meta = appimage::Meta { title: &label, package: &plan.name, stamp: &stamp };
        appimage::add_app_dir_files(&staging, &meta).map_err(|e| t!("couldn't make the AppImage: {e}", e))?;
        appimage::write(ctx, &staging, &dest, count.total)?;
        let _ = std::fs::remove_dir_all(&staging);
        Ok(())
    })();
    if let Err(e) = result {
        ctx.step(t!("Removing the unfinished copy"));
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    Ok(dest)
}

/// Everything decided before copying.
struct Plan {
    name: String,
    prefix: PathBuf,
    app_dir: PathBuf,
    /// The prefix's Windows user folder name (the Linux user name).
    src_user: String,
    /// The home folder, whose paths are left out of the registry.
    home: PathBuf,
    /// Package folders inside the prefix, copied (this one) into C:\UWP\<package> or (others) not at all.
    skip_dirs: HashSet<PathBuf>,
    wine: PathBuf,
    build: PathBuf,
    icon: Option<PathBuf>,
    /// The player's picture (Settings' Player profile): copied to gamerpic.png.
    gamerpic: Option<PathBuf>,
    /// The player's Minecraft skin: copied to skin.png.
    skin: Option<PathBuf>,
    game_conf: String,
    /// Wine's 32-bit side (lib/wine/i386-windows, the prefix's syswow64): only for a game with 32-bit programs.
    needs_32bit: bool,
    rules: userfiles::Rules,
}

impl Plan {
    fn new(rt: &Runtime, req: &Request) -> Result<Plan, String> {
        let app = &req.app;
        if let Some(e) = &app.error {
            return Err(t!("{title} can't be read: {e}", title = req.title, e));
        }
        let family = app.family.clone().ok_or_else(|| t!("the app's package family isn't known").to_string())?;
        let exe = app.executable.clone().ok_or_else(|| t!("the app's executable isn't known").to_string())?;
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let prefix = canon(&app.prefix);
        // drive_c/users/<user>/AppData/Local/Packages/<family>
        let src_user = app.data_dir.ancestors().nth(4).and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| std::env::var("USER").unwrap_or_default());
        let mut skip_dirs = HashSet::new();
        for s in req.other_sources.iter().chain(app.source.iter()) {
            let c = canon(s);
            if c.starts_with(prefix.join("drive_c")) && c != prefix.join("drive_c") {
                skip_dirs.insert(c);
            }
        }
        let settings = crate::settings::Settings::load();
        let conf = conf_text(rt, &app.name);
        let conf_vars = match &conf {
            Some(t) => eval_conf(t)?,
            None => BTreeMap::new(),
        };
        let (offline, block) = conf_defaults(&conf_vars, &defaults_vars(rt, &app.name));
        let mut opts = AppOptions::load_with_defaults(&app.settings_file, offline, block);
        opts.net = req.net.or(opts.net);
        if let Some(n) = opts.net {
            can_keep_to(rt, n, false)?;
        }
        let game_conf = game_conf(&GameInfo {
            title: req.title.clone(),
            package: app.name.clone(),
            exe: opts.exe.clone().unwrap_or(exe),
            version: app.version.clone(),
            wine: rt.wine_version(),
            gamertag: util::clean_gamertag(&settings.gamertag),
            skin: settings.skin_file().map(|_| settings.mc_skin_model),
            xbl_deny: settings.xbl_deny().unwrap_or_default(),
        }, conf.as_deref().unwrap_or(""), &conf_vars, &opts);
        let gamerpic = settings.gamerpic_file();
        let skin = settings.skin_file();
        let icon = [&app.square_image, &app.icon].into_iter().flatten().find(|p| p.is_file()).cloned()
            .or_else(|| crate::covericon::file(app.title(), crate::covericon::Logo::of(app)));
        let needs_32bit = has_32bit_programs(&app.app_dir);
        let mut rules = save_rules(app, &req.title);
        rules.family = family;
        rules.include_saves = req.include_saves;
        rules.whole = app.prefix.starts_with(crate::paths::app_prefixes());
        Ok(Plan {
            name: app.name.clone(),
            prefix,
            app_dir: app.app_dir.clone(),
            src_user,
            home: crate::paths::home(),
            skip_dirs,
            // the runner: its README.txt, SOURCE.txt and licences come along
            wine: rt.root.clone(),
            build: rt.root.clone(),
            icon,
            gamerpic,
            skin,
            game_conf: if needs_32bit { game_conf } else {
                game_conf + "# Wine's 32-bit side is left out: this game has no 32-bit programs (an installer's uninstaller aside).\n"
            },
            needs_32bit,
            rules,
        })
    }

    /// Copy (or count) everything: Wine, then the prefix.
    fn copy_all(&self, c: &mut Copier, out: &Path) -> std::io::Result<()> {
        copy_wine(c, &self.wine, &self.build, self.needs_32bit, &out.join("wine-pogue"))?;
        self.copy_prefix(c, &out.join("prefix"))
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
                let text = String::from_utf8_lossy(&text);
                let text = only_package_classes(&text, &self.name);
                let text = rename_user_in_reg(&without_host_paths(&text, &self.home), &self.src_user, DEFAULT_USER);
                c.contents(text.as_bytes(), &out.join(&n))?;
            } else if t.is_file() && n != ".update-timestamp" {
                c.file(&e.path(), &out.join(&n))?;
            }
            // dosdevices (Wine makes it again), and anything else (a Lutris prefix's own folders) is left out
        }
        // the prefix is up to date for the Wine shipped with it: never update it (wineboot reads "disable")
        c.contents(b"disable\n", &out.join(".update-timestamp"))
    }

    fn copy_drive_c(&self, c: &mut Copier, drive_c: &Path, out: &Path) -> std::io::Result<()> {
        c.mkdir(out)?;
        let own_files = [format!("uwp-{}.reg", self.name), format!("uwp-{}.components", self.name)];
        for e in std::fs::read_dir(drive_c)?.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let path = e.path();
            match n.as_str() {
                "UWP" => {
                    c.mkdir(&out.join("UWP"))?;
                    // the package's files and its frameworks, linked in: copied as they are reached
                    c.follow_tree(&self.app_dir, &out.join("UWP").join(&self.name))?;
                }
                "users" => {
                    c.mkdir(&out.join("users"))?;
                    for u in std::fs::read_dir(&path)?.flatten() {
                        // links (a steamuser pointing at another prefix's user) and other users stay behind
                        let un = u.file_name().to_string_lossy().to_string();
                        let to = out.join("users");
                        if un == self.src_user {
                            userfiles::copy_player(c, &u.path(), &to.join(DEFAULT_USER), &self.rules)?;
                        } else if un.eq_ignore_ascii_case("public") || un.eq_ignore_ascii_case("default") {
                            userfiles::copy_shared(c, &u.path(), &to.join(&un))?;
                        }
                    }
                }
                "crash.txt" => {}
                _ if n.starts_with("uwp-") && (n.ends_with(".reg") || n.ends_with(".components")) => {
                    if own_files.contains(&n) {
                        c.file(&path, &out.join(&n))?;
                    }
                }
                _ => {
                    let skip = &self.skip_dirs;
                    let windows = n.eq_ignore_ascii_case("windows");
                    c.tree(&path, &out.join(&n), &|rel, abs| {
                        if skip.contains(abs) {
                            Act::Skip
                        } else if windows && (rel.as_os_str().eq_ignore_ascii_case("temp")
                            || (!self.needs_32bit && rel.as_os_str().eq_ignore_ascii_case("syswow64"))) {
                            Act::Empty
                        } else {
                            Act::Copy
                        }
                    })?;
                }
            }
        }
        Ok(())
    }

    /// Register the app's classes again in the copied prefix (its uwp-<package>.reg, made by older versions of the set-up, in the
    /// 32-bit view too when there is one), with the copy's own Wine: classes several apps register name whichever was set
    /// up last, which may be another app's folder. Then take out what that run of Wine wrote about this computer.
    fn register(&self, ctx: &Ctx, out: &Path) -> Result<(), String> {
        let prefix = out.join("prefix");
        let reg = format!("C:\\uwp-{}.reg", self.name);
        if !prefix.join("drive_c").join(format!("uwp-{}.reg", self.name)).is_file() {
            return Ok(());
        }
        let bin = out.join("wine-pogue/bin");
        // (as start.sh does)
        let overrides = if crate::runtime::has_web_in(&out.join("wine-pogue")) { "mscoree=d" } else { "mscoree,mshtml=d" };
        let wine = |args: &[&str]| -> Result<(), String> {
            let mut c = Command::new(bin.join("wine"));
            c.args(args)
                .env("WINEPREFIX", &prefix)
                .env("WINEARCH", "win64")
                .env("WINEDEBUG", "-all")
                .env("WINEDLLOVERRIDES", overrides)
                .env("USER", DEFAULT_USER)
                .env("LOGNAME", DEFAULT_USER)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            match c.status() {
                Ok(s) if s.success() => Ok(()),
                Ok(s) => Err(t!("registering {name} in the copy failed (regedit: {s})", name = self.name, s)),
                Err(e) => Err(t!("couldn't run the copy's Wine: {e}", e)),
            }
        };
        wine(&["regedit", "/S", &reg])?;
        if prefix.join("drive_c/windows/syswow64/regedit.exe").is_file() {
            wine(&["C:\\windows\\syswow64\\regedit.exe", "/S", &reg])?;
        }
        let _ = Command::new(bin.join("wineserver")).arg("-w").env("WINEPREFIX", &prefix).status();
        let _ = std::fs::remove_dir_all(prefix.join("dosdevices"));
        for f in ["system.reg", "user.reg", "userdef.reg"] {
            let p = prefix.join(f);
            if let Ok(text) = std::fs::read_to_string(&p) {
                let clean = without_host_paths(&text, &self.home);
                if clean != text {
                    std::fs::write(&p, clean).map_err(|e| t!("couldn't write {file}: {e}", file = p.display(), e))?;
                }
            }
        }
        ctx.line(format!("Registered {} in the copy's prefix", self.name));
        Ok(())
    }

    fn finish(&self, out: &Path) -> std::io::Result<()> {
        let start = out.join("start.sh");
        std::fs::write(&start, START_SH)?;
        std::fs::set_permissions(&start, std::fs::Permissions::from_mode(0o755))?;
        std::fs::write(out.join("game.conf"), &self.game_conf)?;
        if let Some(i) = &self.icon {
            let _ = std::fs::copy(i, out.join("icon.png"));
        }
        if let Some(p) = &self.gamerpic {
            let _ = std::fs::copy(p, out.join("gamerpic.png"));
        }
        if let Some(p) = &self.skin {
            let _ = std::fs::copy(p, out.join("skin.png"));
        }
        Ok(())
    }
}

/// Wine to run it, without what only building needs (headers, man pages, import libraries, the compilers), without what
/// updates wine-pogue and without the convenience links in bin/ (regedit, winecfg ...: all `wine`).
fn copy_wine(c: &mut Copier, wine: &Path, build: &Path, needs_32bit: bool, out: &Path) -> std::io::Result<()> {
    const DEV_TOOLS: [&str; 11] = ["widl", "winebuild", "winecpp", "winedump", "wineg++", "winegcc", "winemaker", "wmc", "wrc", "function_grep.pl", "wine-pogue"];
    c.mkdir(out)?;
    c.mkdir(&out.join("bin"))?;
    for e in std::fs::read_dir(wine.join("bin"))?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if e.file_type()?.is_file() && !DEV_TOOLS.contains(&n.as_str()) {
            c.file(&e.path(), &out.join("bin").join(&n))?;
        }
    }
    let no_dev = |rel: &Path, _: &Path| {
        if rel.extension().map(|x| x == "a").unwrap_or(false) { Act::Skip } else { Act::Copy }
    };
    let no32 = !needs_32bit;
    c.tree(&wine.join("lib"), &out.join("lib"), &|rel, abs| {
        if no32 && (rel == Path::new("wine/i386-windows") || rel == Path::new("wine/i386-unix")) { Act::Skip } else { no_dev(rel, abs) }
    })?;
    let share = wine.join("share");
    c.mkdir(&out.join("share"))?;
    for e in std::fs::read_dir(&share)?.flatten() {
        let n = e.file_name();
        if n != "man" && n != "applications" {
            c.tree(&e.path(), &out.join("share").join(&n), &|_, _| Act::Copy)?;
        }
    }
    for f in ["VERSION", "SOURCE.txt", "README.txt"] {
        if build.join(f).is_file() {
            c.file(&build.join(f), &out.join(f))?;
        }
    }
    if build.join("licenses").is_dir() {
        c.tree(&build.join("licenses"), &out.join("licenses"), &|_, _| Act::Copy)?;
    }
    Ok(())
}

/// What to do with an entry met while copying a tree.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Copy,
    /// Copy what it points to, if it is a link.
    Follow,
    /// An empty folder in its place.
    Empty,
    Skip,
}

impl Act {
    /// This when `yes`, else Copy.
    fn when(self, yes: bool) -> Act {
        if yes { self } else { Act::Copy }
    }
}

/// Copies files, or (counting) only adds their sizes up. Never makes a symlink.
struct Copier<'a> {
    ctx: Option<&'a Ctx>,
    counting: bool,
    total: u64,
    done: u64,
    last_report: u64,
    notes: Vec<String>,
}

impl<'a> Copier<'a> {
    fn counting() -> Copier<'static> {
        Copier { ctx: None, counting: true, total: 0, done: 0, last_report: 0, notes: Vec::new() }
    }
    fn copying(ctx: &'a Ctx, total: u64) -> Copier<'a> {
        Copier { ctx: Some(ctx), counting: false, total, done: 0, last_report: 0, notes: Vec::new() }
    }

    fn mkdir(&mut self, p: &Path) -> std::io::Result<()> {
        if self.counting { Ok(()) } else { std::fs::create_dir_all(p) }
    }

    fn contents(&mut self, data: &[u8], to: &Path) -> std::io::Result<()> {
        if self.counting {
            self.total += data.len() as u64;
            return Ok(());
        }
        std::fs::write(to, data)?;
        self.advance(data.len() as u64);
        Ok(())
    }

    /// A regular file (a link is followed), keeping its permissions.
    fn file(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        let len = std::fs::metadata(from)?.len();
        if self.counting {
            self.total += len;
            return Ok(());
        }
        if let Some(ctx) = self.ctx {
            if len > 256 << 20 {
                ctx.line(format!("Copying {} ({})", from.file_name().unwrap_or_default().to_string_lossy(), util::human_size(len)));
            }
        }
        // copy_file_range: a reflink, taking no extra space, on btrfs and XFS
        std::fs::copy(from, to).map_err(|e| std::io::Error::new(e.kind(), t!("couldn't copy {file}: {e}", file = from.display(), e)))?;
        self.advance(len);
        Ok(())
    }

    fn advance(&mut self, n: u64) {
        self.done += n;
        if let Some(ctx) = self.ctx {
            if self.done - self.last_report > 32 << 20 || self.done == self.total {
                self.last_report = self.done;
                if self.total > 0 {
                    ctx.progress(Some((self.done as f64 / self.total as f64).min(1.0) as f32));
                }
            }
        }
    }

    /// A tree with every link followed: a package folder of links (C:\UWP\<package>), or a version's saves.
    fn follow_tree(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        let mut seen = HashSet::new();
        self.walk(from, to, Path::new(""), &|_, _| Act::Follow, &mut seen)
    }

    /// A tree, deciding what to do with each entry (by its path relative to `from`). Links not followed are replaced by
    /// what they point to when that is a file, and by an empty folder when it is a folder: Wine's links to the home
    /// folder's Documents, Desktop and so on become folders of their own.
    fn tree(&mut self, from: &Path, to: &Path, act: &dyn Fn(&Path, &Path) -> Act) -> std::io::Result<()> {
        let mut seen = HashSet::new();
        match act(Path::new(""), from) {
            Act::Skip => Ok(()),
            Act::Empty => self.mkdir(to),
            _ => self.walk(from, to, Path::new(""), act, &mut seen),
        }
    }

    fn walk(&mut self, from: &Path, to: &Path, rel: &Path, act: &dyn Fn(&Path, &Path) -> Act, seen: &mut HashSet<(u64, u64)>) -> std::io::Result<()> {
        let lmeta = std::fs::symlink_metadata(from)?;
        let decision = if rel.as_os_str().is_empty() { Act::Follow } else { act(rel, from) };
        match decision {
            Act::Skip => return Ok(()),
            Act::Empty => return self.mkdir(to),
            _ => {}
        }
        let meta = if lmeta.file_type().is_symlink() {
            match std::fs::metadata(from) {
                Ok(m) => m,
                Err(_) => {
                    self.notes.push(format!("left out {}: a link to something that's gone", from.display()));
                    return Ok(());
                }
            }
        } else {
            lmeta.clone()
        };
        if meta.is_file() {
            return self.file(from, to);
        }
        if !meta.is_dir() {
            return Ok(()); // sockets, devices, fifos
        }
        if lmeta.file_type().is_symlink() && decision != Act::Follow {
            return self.mkdir(to);
        }
        let key = (meta.dev(), meta.ino());
        if !seen.insert(key) {
            self.notes.push(format!("left out {}: a link back into a folder above it", from.display()));
            return Ok(());
        }
        self.mkdir(to)?;
        if !self.counting {
            let _ = std::fs::set_permissions(to, std::fs::Permissions::from_mode(meta.permissions().mode() | 0o700));
        }
        let mut entries: Vec<_> = std::fs::read_dir(from)
            .map_err(|e| std::io::Error::new(e.kind(), t!("couldn't read {file}: {e}", file = from.display(), e)))?
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let n = e.file_name();
            self.walk(&e.path(), &to.join(&n), &rel.join(&n), act, seen)?;
        }
        seen.remove(&key);
        Ok(())
    }
}

/// Where an app may keep its own files, beyond its package's folders (a desktop app packaged for the Store writes to
/// Documents and AppData like any program).
fn save_rules(app: &App, title: &str) -> userfiles::Rules {
    let mut names = vec![title.to_string(), app.name.rsplit('.').next().unwrap_or("").to_string()];
    if let Some(exe) = &app.executable {
        names.extend(Path::new(&exe.replace('\\', "/")).file_stem().map(|s| s.to_string_lossy().to_string()));
    }
    let mut keys: Vec<String> = names.iter().map(|n| crate::saves::norm(n)).filter(|n| n.len() >= 3 && !["app", "game"].contains(&n.as_str())).collect();
    keys.sort();
    keys.dedup();
    // Minecraft keeps its worlds in folders its names don't give
    let folders = match app.name.as_str() {
        "Microsoft.MinecraftUWP" => vec!["AppData/Roaming/Minecraft Bedrock"],
        "Microsoft.MinecraftWindowsBeta" => vec!["AppData/Roaming/Minecraft Bedrock Preview"],
        _ => Vec::new(),
    };
    let company = app.publisher.iter().map(|p| crate::saves::norm(p)).filter(|p| p.len() >= 3).collect();
    userfiles::Rules { keys, company, folders, app_dir: app.app_dir.clone(), ..Default::default() }
}

/// Does the package (C:\UWP\<package>, links followed) have a 32-bit (x86) program? Uninstallers don't count: the
/// Inno Setup unins000.exe a disc's installer leaves beside a 64-bit game never runs in it.
fn has_32bit_programs(app_dir: &Path) -> bool {
    let mut stack = vec![app_dir.to_path_buf()];
    let mut seen = HashSet::new();
    while let Some(d) = stack.pop() {
        let Ok(m) = std::fs::metadata(&d) else { continue };
        if !seen.insert((m.dev(), m.ino())) {
            continue;
        }
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let Ok(m) = std::fs::metadata(&p) else { continue };
            if m.is_dir() {
                stack.push(p);
            } else if name.ends_with(".exe") && !name.starts_with("unins") && !name.contains("uninstall")
                && crate::iso::pe_is_32bit(&p) {
                return true;
            }
        }
    }
    false
}

fn free_space(p: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

fn symlinks_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_symlink() => out.push(e.path()),
                Ok(t) if t.is_dir() => stack.push(e.path()),
                _ => {}
            }
        }
    }
    out
}

/// system.reg with the WinRT classes of other packages left out: older versions of the set-up registered each app's under
/// Software\Wine\WindowsRuntime\Packages\<package> (in Wow6432Node too, for x86 apps). Values naming a file of another
/// package (C:\UWP\<other>\...) go too: a COM class several apps carry (the Xbox Live SDK's) is registered to the
/// one set up last, a folder the export doesn't have; Plan::register registers this app's own again.
fn only_package_classes(reg: &str, name: &str) -> String {
    const MARK: &str = "\\\\WindowsRuntime\\\\Packages\\\\";
    const UWP: &str = "C:\\\\UWP\\\\";
    let other_package_file = |line: &str| {
        (line.starts_with('"') || line.starts_with('@'))
            && line.match_indices(UWP).any(|(i, _)| {
                let pkg = line[i + UWP.len()..].split(['\\', '"']).next().unwrap_or("");
                !pkg.is_empty() && !pkg.eq_ignore_ascii_case(name)
            })
    };
    let mut out = String::with_capacity(reg.len());
    let mut keep = true;
    for line in reg.split_inclusive('\n') {
        if line.starts_with('[') {
            keep = match line.find(MARK) {
                Some(i) => {
                    let rest = &line[i + MARK.len()..];
                    let pkg = rest.split(|c| c == '\\' || c == ']').next().unwrap_or("");
                    pkg.eq_ignore_ascii_case(name)
                }
                None => true,
            };
        }
        if keep && !other_package_file(line) {
            out.push_str(line);
        }
    }
    out
}

/// A registry file without what Wine keeps about this computer, which it makes again when it starts: the
/// [Volatile Environment] (the Linux user and host name), its font list (paths to every font on the computer, ~/.fonts
/// too), values naming files in the home folder (menu entries made for file types, the installer cache in
/// ~/.cache/wine), and the host name. start.sh does the same before and after each run.
fn without_host_paths(reg: &str, home: &Path) -> String {
    let home = home.to_string_lossy().trim_end_matches('/').to_string();
    if home.is_empty() {
        return reg.to_string();
    }
    let needle = format!("Z:{}", home.replace('/', "\\\\"));
    let names_home = |line: &str| {
        line.match_indices(&needle).any(|(i, _)| {
            let rest = &line[i + needle.len()..];
            rest.starts_with("\\\\") || rest.starts_with('"')
        })
    };
    let mut out = String::with_capacity(reg.len());
    let (mut keep, mut fonts) = (true, false);
    for line in reg.split_inclusive('\n') {
        if line.starts_with('[') {
            let key = line.rsplit_once(']').map(|(k, _)| k).unwrap_or(line);
            keep = key != "[Volatile Environment";
            fonts = key.ends_with("\\\\Fonts") || key.ends_with("\\\\External Fonts");
        }
        if !keep || (line.starts_with('"') && (names_home(line) || (fonts && line.contains("Z:\\\\")))) {
            continue;
        }
        if line.starts_with("\"ComputerName\"=\"") {
            out.push_str("\"ComputerName\"=\"UWP-GAME\"\n");
        } else if line.starts_with("\"Hostname\"=\"") {
            out.push_str("\"Hostname\"=\"uwp-game\"\n");
        } else {
            out.push_str(line);
        }
    }
    out
}

/// A registry file with the paths to C:\users\<from> made C:\users\<to> (they are written out in only a few values,
/// "Personal" for one: the rest use %USERPROFILE%).
pub(crate) fn rename_user_in_reg(reg: &str, from: &str, to: &str) -> String {
    if from.is_empty() || from == to {
        return reg.to_string();
    }
    reg.replace(&format!("\\\\users\\\\{from}\\\\"), &format!("\\\\users\\\\{to}\\\\"))
        .replace(&format!("\\\\users\\\\{from}\""), &format!("\\\\users\\\\{to}\""))
}

/// The variables wine-pogue's apps/<package>.conf sets, found by running it the way a start does, in an empty
/// environment: WINEDLLOVERRIDES it adds to comes out with "@WINEDLLOVERRIDES@" where the value it added to was.
fn eval_conf(conf: &str) -> Result<BTreeMap<String, String>, String> {
    // (what is there before and after, with a line of its own between them that no variable can be)
    let script = r#"env -0; printf '\n\0'; eval "$1" >/dev/null 2>&1 </dev/null; env -0"#;
    let out = Command::new("bash")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/nonexistent")
        .env("USER", DEFAULT_USER)
        .env("PREFIX", "/nonexistent")
        .env("WINEDLLOVERRIDES", "@WINEDLLOVERRIDES@")
        .args(["-c", script, "bash"])
        .arg(conf)
        .stdin(Stdio::null()).stderr(Stdio::null())
        .output().map_err(|e| t!("couldn't read {file}: {e}", file = "game.conf", e))?;
    let (mut b, mut a, mut over) = (BTreeMap::new(), BTreeMap::new(), false);
    for kv in out.stdout.split(|b| *b == 0) {
        over |= kv == b"\n";
        if let Some((k, v)) = String::from_utf8_lossy(kv).split_once('=') {
            if over { &mut a } else { &mut b }.insert(k.to_string(), v.to_string());
        }
    }
    Ok(a.into_iter().filter(|(k, v)| b.get(k) != Some(v) && !matches!(k.as_str(), "_" | "SHLVL" | "PWD" | "OLDPWD")).collect())
}

/// The statements of a conf file that aren't `export NAME=...` (with their comments): what game_fixes runs. Empty when
/// it only sets variables.
fn conf_code(conf: &str) -> String {
    let mut stmts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in conf.lines() {
        cur.push_str(line);
        if line.ends_with('\\') {
            cur.push('\n');
            continue;
        }
        stmts.push(std::mem::take(&mut cur));
    }
    if !cur.is_empty() {
        stmts.push(cur);
    }
    let is_export = |s: &str| {
        let t = s.trim_start();
        t.strip_prefix("export ").map(|r| {
            let name: String = r.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            !name.is_empty() && r[name.len()..].starts_with('=')
        }).unwrap_or(false)
    };
    let has_code = stmts.iter().any(|s| { let t = s.trim(); !t.is_empty() && !t.starts_with('#') && !is_export(s) });
    if !has_code {
        return String::new();
    }
    stmts.into_iter().filter(|s| !is_export(s)).collect::<Vec<_>>().join("\n").trim().to_string()
}

struct GameInfo {
    title: String,
    package: String,
    exe: String,
    version: Option<String>,
    wine: Option<String>,
    /// Pogue's player profile settings: the gamertag (when the game's own options set none) and the privileges taken away.
    gamertag: String,
    xbl_deny: String,
    /// The arm model of the player's Minecraft skin, when there is one (skin.png).
    skin: Option<crate::skin::Model>,
}

/// A value for game.conf: in single quotes, or double quotes keeping `$WINEDLLOVERRIDES` where the conf added to it.
fn conf_value(v: &str) -> String {
    if v.contains("@WINEDLLOVERRIDES@") {
        let esc = v.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
        format!("\"{}\"", esc.replace("@WINEDLLOVERRIDES@", "$WINEDLLOVERRIDES"))
    } else {
        util::shell_quote(v)
    }
}

/// The first line of a game.conf.
fn conf_title(title: &str) -> String {
    let title: String = title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    format!("# {title} — a standalone copy made by Pogue {}.\n", crate::selfinstall::VERSION)
}

fn game_conf(info: &GameInfo, conf: &str, conf_vars: &BTreeMap<String, String>, opts: &AppOptions) -> String {
    let bit = |b: bool| if b { "1" } else { "0" };
    let mut dlc: Vec<String> = Vec::new();
    let mut add_dlc = |list: &str| {
        for e in list.split(|c| c == ';' || c == '\n').map(str::trim).filter(|e| !e.is_empty()) {
            if !dlc.iter().any(|d| d == e) {
                dlc.push(e.to_string());
            }
        }
    };
    add_dlc(conf_vars.get("WINE_APP_STORE_PACKAGES").map(String::as_str).unwrap_or(""));
    // the Store's free add-ons not turned off, and the ones typed in that the catalogue doesn't say are paid (dlc.rs)
    add_dlc(&crate::dlc::extra_entries(crate::dlc::cached(&info.package).as_ref(), &opts.dlc, &opts.dlc_off).join(";"));
    let (offline, block_net) = (opts.offline, opts.block_net());
    let mut gamertag = info.gamertag.clone();
    // the rest: the conf's variables, then the app's own (which win, as the settings file is read last)
    let mut vars: Vec<(String, String)> = Vec::new();
    let mut set = |k: &str, v: String| {
        vars.retain(|(kk, _)| kk != k);
        vars.push((k.to_string(), v));
    };
    for (k, v) in conf_vars {
        if !matches!(k.as_str(), "WINE_APP_STORE_PACKAGES" | "WINE_UWP_OFFLINE" | "WINE_UWP_BLOCK_NET" | "WINE_UWP_NET" | "WINE_UWP_BLOCK_ADS" | "USER" | "PREFIX" | "HOME" | "PATH")
            && !(k == "WINEDLLOVERRIDES" && v == "@WINEDLLOVERRIDES@") {
            set(k, conf_value(v));
        }
    }
    for line in opts.extra.lines() {
        let Some((k, v)) = line.trim().split_once('=') else { continue };
        let k = k.trim().trim_start_matches("export ").trim();
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        if k == "WINE_UWP_GAMERTAG" {
            gamertag = v.trim().to_string();
        } else {
            set(k, util::shell_quote(v.trim()));
        }
    }
    let code = conf_code(conf);

    let mut o = String::new();
    o += &conf_title(&info.title);
    o += "# start.sh reads this file each time it starts the game. It is a bash file: NAME=value lines, # starts a comment.\n\n";
    o += "# ---- Player ----\n";
    o += "# The Windows user the game runs as (its saves are in prefix/drive_c/users/<this>). It is the same on every computer,\n";
    o += "# whoever runs it. Letters, digits, dots, dashes and underscores; start.sh renames the folder when it is changed.\n";
    o += &format!("WINE_USER={DEFAULT_USER}\n");
    o += "# The player name games show (the offline Xbox user, Minecraft's LAN name). Empty: WINE_USER.\n";
    o += &format!("GAMERTAG={}\n", util::shell_quote(&gamertag));
    o += "# The player's picture games show: a PNG or JPEG in this folder. Empty: none.\n";
    o += "GAMERPIC=gamerpic.png\n";
    o += "# The player's Minecraft skin, a PNG in this folder (64x64, 64x32 or 128x128), and its arms: classic or slim.\n";
    o += "# Empty: none.\n";
    o += &format!("MC_SKIN={}\n", if info.skin.is_some() { "skin.png" } else { "" });
    o += &format!("MC_SKIN_MODEL={}\n", info.skin.map_or("", |m| m.key()));
    o += "# Parental controls: Xbox Live privileges taken away, space-separated (254 multiplayer, 203 parties, 252 205 206\n";
    o += "# chat, 235 video chat, 247 content other players made, 245 214 219 purchases, 255 197 friends, 249 profiles,\n";
    o += "# 211 220 190 198 199 sharing and broadcasting). Empty: everything allowed.\n";
    o += &format!("XBL_DENY={}\n\n", util::shell_quote(&info.xbl_deny));
    o += "# ---- Options (1 = on, 0 = off) ----\n";
    o += &format!("WINDOWED={}     # start in a window rather than full screen\n", bit(opts.windowed));
    o += &format!("FPS_HUD={}      # DXVK's frame rate counter\n", bit(opts.dxvk_hud));
    o += &format!("OFFLINE={}      # tell the game there's no internet connection (it can still connect)\n", bit(offline));
    o += &net_lines(if block_net { Net::None } else { opts.net.unwrap_or_default() });
    o += &format!("BLOCK_ADS={}    # ad servers can't be reached, so the game's ads don't load\n", bit(opts.block_ads));
    o += &format!("PHONE={}        # phone window (Windows 10 Mobile's status bar, portrait); empty: on for phone apps only\n",
                  opts.phone.map(|p| bit(p).to_string()).unwrap_or_default());
    o += &format!("POINTER={}     # the mouse pointer: idle (hidden until the mouse moves), shown or hidden\n", opts.pointer.key());
    o += &format!("MANGOHUD={}     # the MangoHud overlay, when MangoHud is installed\n", bit(opts.mangohud));
    o += &format!("GAMEMODE={}     # GameMode, when it is installed\n\n", bit(opts.gamemode));
    o += "# ---- Add-ons (DLC) ----\n";
    o += "# Free add-ons reported as owned, one per line: 'StoreId:InAppOfferToken:Kind' (Kind: Durable or Consumable).\n";
    o += "DLC=(\n";
    for d in &dlc {
        o += &format!("    {}\n", util::shell_quote(d));
    }
    o += ")\n\n";
    o += "# ---- Environment ----\n";
    o += "# Variables for Wine and the game: what wine-pogue sets for this game, and your own. Add more as export NAME=value.\n";
    for (k, v) in &vars {
        o += &format!("export {k}={v}\n");
    }
    o += "\n";
    if !code.is_empty() {
        o += "# ---- Fixes ----\n";
        o += "# Run just before the game starts ($PREFIX is the prefix folder, $USER is WINE_USER).\n";
        o += "game_fixes() {\n";
        for l in code.lines() {
            o += &format!("    {l}\n");
        }
        o += "}\n\n";
    }
    o += "# ---- About this game (don't change) ----\n";
    o += &format!("TITLE={}\n", util::shell_quote(&info.title));
    o += &format!("PACKAGE={}\n", util::shell_quote(&info.package));
    o += &format!("EXE={}\n", util::shell_quote(&info.exe));
    if let Some(v) = &info.version {
        o += &format!("VERSION={}\n", util::shell_quote(v));
    }
    if let Some(w) = &info.wine {
        o += &format!("WINE_UWP={}\n", util::shell_quote(w));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("Gears of War 4"), "Gears of War 4");
        assert_eq!(folder_name("Halo: Spartan / Assault?"), "Halo- Spartan - Assault-");
        assert_eq!(folder_name(" .. "), "Game");
    }

    #[test]
    fn registry_keeps_only_this_package() {
        let reg = "WINE REGISTRY Version 2\n\n[Software\\\\Wine\\\\WindowsRuntime\\\\Packages\\\\A.Game\\\\ActivatableClassId\\\\X] 1\n\"DllPath\"=\"a.dll\"\n\n\
                   [Software\\\\Wine\\\\WindowsRuntime\\\\Packages\\\\B.Game\\\\ActivatableClassId\\\\Y] 1\n\"DllPath\"=\"b.dll\"\n\n\
                   [Software\\\\Wow6432Node\\\\Wine\\\\WindowsRuntime\\\\Packages\\\\B.Game] 1\n\n\
                   [Software\\\\Microsoft\\\\Other] 1\n\"V\"=\"1\"\n\n\
                   [Software\\\\Classes\\\\CLSID\\\\{1}\\\\InprocServer32] 1\n@=\"C:\\\\UWP\\\\B.Game\\\\Microsoft.Xbox.dll\"\n\"ThreadingModel\"=\"Both\"\n\n\
                   [Software\\\\Classes\\\\CLSID\\\\{2}\\\\InprocServer32] 1\n@=\"C:\\\\UWP\\\\A.Game\\\\own.dll\"\n";
        let out = only_package_classes(reg, "A.Game");
        assert!(!out.contains("Microsoft.Xbox.dll") && out.contains("ThreadingModel") && out.contains("own.dll"));
        assert!(out.contains("a.dll"));
        assert!(!out.contains("b.dll") && !out.contains("B.Game"));
        assert!(out.contains("Microsoft\\\\Other") && out.contains("\"V\"=\"1\""));
    }

    #[test]
    fn registry_without_host_paths() {
        let reg = "[Volatile Environment] 1\n\"USERNAME\"=\"alex\"\n\n[Software\\\\Wine\\\\Fonts\\\\External Fonts] 1\n\"DejaVu\"=\"Z:\\\\usr\\\\share\\\\fonts\\\\d.ttf\"\n\n[System\\\\ComputerName] 1\n\"ComputerName\"=\"MYPC\"\n\n[Software\\\\Other] 1\n\"Roboto\"=\"Z:\\\\home\\\\alex\\\\.fonts\\\\r.ttf\"\n\"Arial\"=\"arial.ttf\"\n\"Other\"=\"Z:\\\\home\\\\alexander\\\\x\"\n\"Src\"=\"\\\\\\\\?\\\\Z:\\\\home\\\\alex\\\\.cache\\\\wine\\\\\"\n";
        let out = without_host_paths(reg, Path::new("/home/alex"));
        assert!(!out.contains("USERNAME") && !out.contains("Volatile"));
        assert!(!out.contains("d.ttf") && !out.contains("MYPC") && out.contains("\"ComputerName\"=\"UWP-GAME\""));
        assert!(!out.contains("r.ttf") && !out.contains(".cache"));
        assert!(out.contains("arial.ttf") && out.contains("alexander") && out.contains("[Software"));
    }

    #[test]
    fn detects_32bit_programs() {
        let d = std::env::temp_dir().join(format!("export-pe-{}", std::process::id()));
        std::fs::create_dir_all(d.join("bin")).unwrap();
        let pe = |path: &Path, machine: u16| {
            let mut b = vec![0u8; 0x100];
            b[..2].copy_from_slice(b"MZ");
            b[0x3c] = 0x80;
            b[0x80..0x84].copy_from_slice(b"PE\0\0");
            b[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
            std::fs::write(path, b).unwrap();
        };
        pe(&d.join("bin/Game.exe"), 0x8664);
        pe(&d.join("unins000.exe"), 0x14c);
        assert!(!has_32bit_programs(&d));
        pe(&d.join("bin/Helper.EXE"), 0x14c);
        assert!(has_32bit_programs(&d));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn registry_user_renamed() {
        let reg = "\"Personal\"=\"C:\\\\users\\\\alex\\\\Documents\"\n\"Home\"=\"C:\\\\users\\\\alex\"\n\"Other\"=\"C:\\\\users\\\\alexander\\\\x\"\n";
        let out = rename_user_in_reg(reg, "alex", "player");
        assert!(out.contains("C:\\\\users\\\\player\\\\Documents"));
        assert!(out.contains("\"C:\\\\users\\\\player\""));
        assert!(out.contains("alexander"));
    }

    #[test]
    fn conf_code_only_when_more_than_variables() {
        assert_eq!(conf_code("# a comment\nexport A=\"${A-1}\"\nexport B=\"${B:-\\\nx;\\\ny}\"\n"), "");
        let mc = "# name\nmc=\"$PREFIX/x\"\nif [ -f \"$mc\" ]; then\n    sed -i s/a/b/ \"$mc\"\nfi\nexport WINE_X=1\n";
        let code = conf_code(mc);
        assert!(code.contains("mc=") && code.contains("fi") && code.contains("# name"));
        assert!(!code.contains("WINE_X"));
    }

    #[test]
    fn a_title_is_one_line_of_the_conf() {
        assert_eq!(conf_title("a\nb\r\0c").lines().count(), 1);
        assert!(conf_title("Göteborg 2").starts_with("# Göteborg 2 — "));
    }

    #[test]
    fn conf_evaluated() {
        let v = eval_conf("export WINEDLLOVERRIDES=\"${WINEDLLOVERRIDES};msvcr110=n,b\"\nexport WINE_APP_STORE_PACKAGES=\"${WINE_APP_STORE_PACKAGES:-\\\n9A:One:Durable;\\\n9B:Two:Durable}\"\nexport WINE_UWP_OFFLINE=\"${WINE_UWP_OFFLINE-1}\"\nlocal_only=1\n").unwrap();
        assert_eq!(eval_conf("export LINES=\"a\nb=c\"").unwrap(), BTreeMap::from([("LINES".to_string(), "a\nb=c".to_string())]));
        assert_eq!(v.get("WINEDLLOVERRIDES").unwrap(), "@WINEDLLOVERRIDES@;msvcr110=n,b");
        assert_eq!(v.get("WINE_APP_STORE_PACKAGES").unwrap(), "9A:One:Durable;9B:Two:Durable");
        assert!(!v.contains_key("local_only"));
        let opts = AppOptions { dlc: "9C:Three:Durable\n9A:One:Durable".into(), extra: "WINE_UWP_GAMERTAG=Me\nFOO=it's".into(), windowed: true,
                                offline: conf_defaults(&v, &BTreeMap::new()).0, ..Default::default() };
        let info = GameInfo { title: "T".into(), package: "P".into(), exe: "a\\b.exe".into(), version: None, wine: None,
                              gamertag: "Pogue".into(), xbl_deny: "254 252".into(), skin: Some(crate::skin::Model::Slim) };
        let c = game_conf(&info, "", &v, &opts);
        assert!(c.contains("DLC=(\n    '9A:One:Durable'\n    '9B:Two:Durable'\n    '9C:Three:Durable'\n)"));
        assert!(c.contains("export WINEDLLOVERRIDES=\"$WINEDLLOVERRIDES;msvcr110=n,b\""));
        assert!(c.contains("OFFLINE=1") && c.contains("WINDOWED=1") && c.contains("GAMERTAG='Me'"));
        assert!(c.contains("GAMERPIC=gamerpic.png") && c.contains("XBL_DENY='254 252'"));
        assert!(c.contains("MC_SKIN=skin.png\nMC_SKIN_MODEL=slim\n"));
        assert!(game_conf(&info, "", &v, &AppOptions::default()).contains("GAMERTAG='Pogue'"));
        assert!(c.contains("export FOO='it'\\''s'") && c.contains("EXE='a\\b.exe'"));
        assert!(!c.contains("game_fixes"));
        assert!(c.contains("BLOCK_NET=0") && c.contains("LOCAL_NET=0"));
        let lan = game_conf(&info, "", &v, &AppOptions { net: Some(Net::Lan), ..Default::default() });
        assert!(lan.contains("BLOCK_NET=0") && lan.contains("LOCAL_NET=1"));
        let none = game_conf(&info, "", &v, &AppOptions { net: Some(Net::None), ..Default::default() });
        assert!(none.contains("BLOCK_NET=1") && none.contains("LOCAL_NET=0"));
        let remote = game_conf(&info, "", &v, &AppOptions { net: Some(Net::Remote), ..Default::default() });
        assert!(remote.contains("BLOCK_NET=0") && remote.contains("LOCAL_NET=0") && remote.contains("INTERNET_ONLY=1") && none.contains("INTERNET_ONLY=0"));
    }

    #[test]
    fn defaults_file_counts() {
        let d = parse_defaults("# Minesweeper\nWINE_UWP_OFFLINE=0\r\nWINE_UWP_BLOCK_NET=1\nWINEDLLOVERRIDES=x=n\n=bad\n");
        assert!(!d.contains_key("WINEDLLOVERRIDES") && d.len() == 2);
        assert_eq!(conf_defaults(&BTreeMap::new(), &d), (false, true));
        // the conf comes first: a start reads it before Wine reads the defaults
        let conf: BTreeMap<String, String> = [("WINE_UWP_BLOCK_NET".to_string(), "0".to_string())].into();
        assert_eq!(conf_defaults(&conf, &d), (false, false));
        // so the option a user turns off is written out, not left to the defaults file
        let f = std::env::temp_dir().join(format!("defaults-opts-{}.env", std::process::id()));
        let (offline, block) = conf_defaults(&BTreeMap::new(), &d);
        let mut o = AppOptions::load_with_defaults(&f, offline, block);
        assert!(o.block_net());
        o.set_block_net(false);
        o.save(&f).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        std::fs::remove_file(&f).unwrap();
        assert!(text.contains("WINE_UWP_BLOCK_NET=0"));
    }

    #[test]
    fn copies_without_symlinks() {
        let root = std::env::temp_dir().join(format!("export-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let pkg = root.join("package");
        let slot = root.join("slot-data");
        let prefix = root.join("prefix");
        let dc = prefix.join("drive_c");
        let user = dc.join("users/me");
        for d in [home.join("Documents"), pkg.join("Assets"), slot.join("LocalState"), dc.join("UWP/A.Game"), dc.join("UWP/B.Game"),
                  user.join("AppData/Local/Packages/B.Game_x"), user.join("AppData/Local/Temp"), dc.join("windows/system32"), dc.join("Games/Other")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(home.join("Documents/private.txt"), "no").unwrap();
        std::fs::write(pkg.join("AppxManifest.xml"), "m").unwrap();
        std::fs::write(pkg.join("Assets/logo.png"), "png").unwrap();
        std::fs::write(slot.join("LocalState/save.dat"), "save").unwrap();
        std::fs::write(dc.join("windows/system32/dxgi.dll"), "dll").unwrap();
        std::fs::create_dir_all(dc.join("windows/syswow64")).unwrap();
        std::fs::write(dc.join("windows/syswow64/kernel32.dll"), "dll32").unwrap();
        std::fs::write(dc.join("Games/Other/big.bin"), "other").unwrap();
        std::fs::write(user.join("AppData/Local/Temp/junk"), "j").unwrap();
        std::fs::write(dc.join("uwp-A.Game.reg"), "a").unwrap();
        std::fs::write(dc.join("uwp-B.Game.reg"), "b").unwrap();
        std::os::unix::fs::symlink(pkg.join("AppxManifest.xml"), dc.join("UWP/A.Game/AppxManifest.xml")).unwrap();
        std::os::unix::fs::symlink(pkg.join("Assets"), dc.join("UWP/A.Game/Assets")).unwrap();
        std::os::unix::fs::symlink(&slot, user.join("AppData/Local/Packages/A.Game_x")).unwrap();
        std::os::unix::fs::symlink(home.join("Documents"), user.join("Documents")).unwrap();
        std::os::unix::fs::symlink("/", prefix.join("z-link")).unwrap();
        // the player's own files, another game's, and a second user linked to the first: none of them go
        for f in ["Pictures/Camera Roll/me.mp4", "Documents2/letter.txt", "AppData/Roaming/Other Game/save", "AppData/Roaming/AGame/save",
                  "AppData/Roaming/Packages/B.Game_x/s", "AppData/Roaming/Packages/A.Game_x/s", "AppData/Local/wine-pogue/titlestorage/u/scids/1111/a",
                  "AppData/Local/wine-pogue/titlestorage/u/scids/2222/b"] {
            std::fs::create_dir_all(user.join(f).parent().unwrap()).unwrap();
            std::fs::write(user.join(f), "x").unwrap();
        }
        std::fs::write(pkg.join("xboxservices.config"), "{\"PrimaryServiceConfigId\":\"1111\"}").unwrap();
        std::os::unix::fs::symlink(pkg.join("xboxservices.config"), dc.join("UWP/A.Game/xboxservices.config")).unwrap();
        std::os::unix::fs::symlink(&user, dc.join("users/steamuser")).unwrap();
        std::fs::write(prefix.join("user.reg"), "\"Personal\"=\"C:\\\\users\\\\me\\\\Documents\"\n").unwrap();

        let plan = Plan {
            name: "A.Game".into(), prefix: prefix.clone(), app_dir: dc.join("UWP/A.Game"),
            src_user: "me".into(), home: home.clone(), skip_dirs: [dc.join("Games/Other")].into_iter().collect(),
            wine: PathBuf::new(), build: PathBuf::new(), icon: None, gamerpic: None, skin: None, game_conf: String::new(), needs_32bit: false,
            rules: userfiles::Rules { family: "A.Game_x".into(), keys: vec!["agame".into()], app_dir: dc.join("UWP/A.Game"), include_saves: true, ..Default::default() },
        };
        let out = root.join("out");
        let mut count = Copier::counting();
        plan.copy_prefix(&mut count, &out).unwrap();
        assert!(!out.exists(), "counting writes nothing");
        let (tx, _rx) = std::sync::mpsc::channel();
        let ctx = Ctx::for_test(tx);
        let mut c = Copier::copying(&ctx, count.total);
        plan.copy_prefix(&mut c, &out).unwrap();
        assert_eq!(c.done, count.total);
        let odc = out.join("drive_c");
        assert!(symlinks_in(&out).is_empty());
        assert_eq!(std::fs::read_to_string(odc.join("UWP/A.Game/Assets/logo.png")).unwrap(), "png");
        assert!(!odc.join("UWP/B.Game").exists());
        assert_eq!(std::fs::read_to_string(odc.join("users/player/AppData/Local/Packages/A.Game_x/LocalState/save.dat")).unwrap(), "save");
        assert!(!odc.join("users/player/AppData/Local/Packages/B.Game_x").exists());
        assert!(odc.join("users/player/Documents").is_dir() && std::fs::read_dir(odc.join("users/player/Documents")).unwrap().next().is_none());
        assert!(!odc.join("users/player/AppData/Local/Temp/junk").exists());
        let p = odc.join("users/player");
        for kept in ["AppData/Roaming/AGame/save", "AppData/Roaming/Packages/A.Game_x/s", "AppData/Local/wine-pogue/titlestorage/u/scids/1111/a"] {
            assert!(p.join(kept).is_file(), "{kept}");
        }
        for gone in ["Pictures/Camera Roll", "Documents2/letter.txt", "AppData/Roaming/Other Game", "AppData/Roaming/Packages/B.Game_x",
                     "AppData/Local/wine-pogue/titlestorage/u/scids/2222"] {
            assert!(!p.join(gone).exists(), "{gone}");
        }
        assert!(!odc.join("users/steamuser").exists());
        assert!(!odc.join("Games/Other").exists());
        assert!(odc.join("uwp-A.Game.reg").exists() && !odc.join("uwp-B.Game.reg").exists());
        assert!(odc.join("windows/system32/dxgi.dll").exists());
        assert!(odc.join("windows/syswow64").is_dir() && !odc.join("windows/syswow64/kernel32.dll").exists());
        assert!(std::fs::read_to_string(out.join("user.reg")).unwrap().contains("users\\\\player\\\\Documents"));
        assert_eq!(std::fs::read_to_string(out.join(".update-timestamp")).unwrap(), "disable\n");

        // without saves: the app's data folder is there, empty
        let out2 = root.join("out-nosaves");
        let plan2 = Plan { rules: userfiles::Rules { include_saves: false, ..plan.rules }, ..plan };
        let mut c2 = Copier::copying(&ctx, 0);
        plan2.copy_prefix(&mut c2, &out2).unwrap();
        let fam = out2.join("drive_c/users/player/AppData/Local/Packages/A.Game_x");
        assert!(fam.is_dir() && std::fs::read_dir(&fam).unwrap().next().is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
