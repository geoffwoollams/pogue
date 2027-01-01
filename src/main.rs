//! Pogue: a game library for UWP (Microsoft Store) apps run with wine-pogue.
#[macro_use]
mod i18n;
mod autostart;
mod background;
mod trash;
mod tray;
mod daily;
mod analytics;
mod android;
mod apps;
mod arcade;
mod arch;
mod archives;
mod appx;
mod bundle;
mod consoles;
mod controllers;
mod copies;
mod instances;
#[cfg(feature = "dev")]
mod dev;
mod delta;
mod deps;
mod diag;
mod downloads;
mod disc;
mod dosboot;
mod dosgame;
mod dlc;
mod export;
mod extras;
mod guestos;
mod history;
mod guestsetup;
mod nthive;
mod netlimit;
mod focus;
mod folders;
mod gamepad;
mod gameicon;
mod gamesdir;
mod github;
mod given;
mod icon;
mod incoming;
mod install;
mod ipc;
mod iso;
mod manifest;
mod assoc;
mod jobs;
mod knownapps;
#[allow(dead_code)] // the labels and choices are the editor's (tools/known-editor)
mod knownapps_schema;
mod known_art;
mod crash_report;
mod licenses;
mod links;
mod lnk;
mod migrate;
mod minimised;
mod net;
mod open_android;
mod others;
mod padkeys;
mod paths;
mod peicon;
mod play;
mod playable;
mod playstation;
mod procs;
mod quiet;
mod reach;
mod removal;
mod ps2;
mod ps3;
mod psx;
mod run_mode;
mod runners;
mod runtime;
mod saves;
mod selfinstall;
mod settings;
mod share;
mod skin;
mod setup;
mod sizes;
mod location;
mod tiles;
mod vcredist;
mod standard;
mod steam;
mod ui;
mod updates;
mod util;
mod uwp;
mod wingames;
mod xbox;
mod xbox360;
mod xml;
mod yaml;

use std::path::PathBuf;

const HELP: &str = "Pogue — install and play UWP apps and games with wine-pogue

Usage:
  pogue [FILE...]              open the library; package files, folders, ISOs, Android games
                               (.apk, .xapk, .apks, .apkm), Xbox and PlayStation games given are offered for install
  pogue --run PACKAGE-NAME     start an app set up with wine-pogue, keeping its play time (what launchers and
                               Steam shortcuts run); or a game from elsewhere by its id (steam:<appid>,
                               lutris:<slug>, heroic:..., bottles:..., win:<id>,
                               android:<package>, xbox:<title id>,
                               xbox360:<title id>, psx:, ps2: or ps3:<serial>)
  pogue --run ID --controller CONTROLLER [--player 2] [--windowed]
                               the same with a controller that always reaches this start of the game, and no other,
                               whichever window is in front: its id or name, or keyboard for none. A name that isn't
                               plugged in lists those that are. --player 2: the game once more beside itself, with
                               saves of its own, where what it runs on can do that. --windowed: not full screen
  pogue pogue://run/ID         play a game by its ID (shown in its details; pogue://show/ID selects it instead)
  pogue --stop PACKAGE-NAME    stop a game started with --run, as the library's Stop does: it is killed if it
                               hasn't closed after 10 seconds
  pogue --ctrl-alt-del win:ID  press Ctrl+Alt+Del in a running whole Windows (Windows NT's logon asks for it)
  pogue --wine PROGRAM [ARGS]  run a Windows program (.exe, .msi, .lnk, .bat) with wine-pogue's Wine in the
                               prefix ~/.local/share/pogue/prefixes/default (what the desktop runs when wine-pogue
                               opens Windows programs: Settings, Files and links)
  pogue --android FILE         play an Android game's file (.apk, .xapk, .apks, .apkm) without the library's window: it is
                               added to the library, or updated, first (what a double click in a file manager runs)
  pogue --install-self         add Pogue to the applications menu (Games) and open package files with it
  pogue --uninstall-self       remove it from the menu again (games and wine-pogue stay)
  pogue --update-wine-pogue    install or update the wine-pogue runners now, in the terminal
  pogue --fetch-frameworks     set up Pogue's prefixes (prefixes/default and prefixes/retro) and download every
                               runtime and framework package wine-pogue knows of now, in the terminal (Pogue does
                               this once by itself after wine-pogue is first installed)
  pogue --export PACKAGE-NAME[@VERSION] FOLDER [--appimage] [--no-saves] [--block-net | --local-net | --internet-only | --allow-net]
                               copy an app into FOLDER/<title>/ to run without Pogue (start.sh, game.conf;
                               --appimage: into FOLDER/<title>.AppImage instead),
                               with its saves unless --no-saves, the network as the app has it unless told
  pogue --export-appx PACKAGE-NAME[@VERSION] FILE.appx [--no-frameworks]
                               pack an app into one unsigned .appx again, with the frameworks it uses in redist/
  pogue --known-entry PROGRAM  print a knownapps.json entry for a Windows, Windows 3.x or DOS game's program (with
                               the name and options it has here when it is set up here), for Pogue's list of games
  pogue --known-games          print every game set up here (Store apps too) with its name and options as the list
                               writes them, as JSON: what the list's editor imports
  pogue --bundle FILE.pogue GAME...
                               save games set up here as a .pogue bundle (their files, names, pictures, options and
                               controller layouts), to add to Pogue on another computer by opening it there. GAME:
                               a Store app's package name, win:<id> for a Windows, Windows 3.x or DOS game, or
                               psx:<id> and the like for a console's
                               (pogue --known-games lists them)
  pogue --bundle --for-stations FILE.pogue GAME...
                               the same for the computers of Pogue Manager: a game with a prefix of its own goes with
                               the whole of it, and nothing of yours does (saves, names, sign-ins, folders). With
                               lines like: progress 0.42
  pogue --console-files        print the BIOS files here that can go there, as JSON
  pogue --games-for-stations   print the games here that can go there, as JSON
  pogue --desk-state           print what Pogue Manager on this computer has to know of this Pogue, as JSON
  pogue --desk-lists           print the lists of downloads that are here, with their checksums, as JSON
  pogue --own-prefixes         turn on that each app added from now on gets its own prefix
  pogue --take-files FOLDER    put in place what games run on, from a folder that Pogue Manager made; what is here
                               already stays
  pogue --take-game FILE.pogue add a bundle's games without anybody's saves; one that is here already stays
  pogue --quit                 close Pogue, also when it waits for invites without its window (games go on), and wait
                               until it is gone: exit status 1 if it is still there after 20 seconds
  pogue --arcade-setup FILE [--name NAME] [--desk CHECK]
                               set this computer up for arcade mode with a setup file of Pogue Manager: Pogue is
                               installed, starts at the next login, and gets everything from there by itself.
                               NAME: what the computer is called there. CHECK: take the file only if it is from
                               the desk with these letters and digits. Ends with 0 when it is done, or was before;
                               2: the file or CHECK is wrong; 3: the computer has another owner; 4: it couldn't be saved
  pogue --arcade-reset         turn arcade mode off and forget its code and the desks it is paired with (for an owner who
                               forgot the code)
  pogue licenses               print the licences of Pogue and of everything in it
  pogue --version
";

/// What Pogue was started with, as text. (A file's name may not be: that is `given`.)
struct Args {
    os: std::env::ArgsOs,
    /// The last one, as it is.
    given: std::ffi::OsString,
}

impl Iterator for Args {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        self.given = self.os.next()?;
        Some(self.given.to_string_lossy().to_string())
    }
}

fn args() -> Args {
    Args { os: std::env::args_os(), given: Default::default() }
}

fn main() {
    #[cfg(feature = "dev")]
    {
        dev::enter();
        if args().nth(1).as_deref() == Some("--dev") {
            std::process::exit(dev::main(args().skip(2).collect()));
        }
    }
    if args().skip(1).eq(["licenses"]) {
        std::process::exit(licenses::show());
    }
    ipc::take_over();
    let mut first = args().skip(1);
    if first.next().as_deref() == Some("--share-screens") {
        // several console games at once, started by the library: its windows and nothing else of Pogue's
        std::process::exit(share::main(first.next().as_deref().unwrap_or("-")));
    }
    match args().nth(1).as_deref() {
        Some("--arcade-new") => std::process::exit(arcade::updates::supervise()),
        Some("--make-ready") => std::process::exit(arcade::ahead::run(&args().nth(2).unwrap_or_default(), &args().nth(3).unwrap_or_default())),
        Some("--graphics-cards") => std::process::exit(arcade::shaders::print_cards()),
        Some("--test-layer") => std::process::exit(arcade::layer::try_out()),
        Some(a) if a.starts_with("--") && a != "--test-arcade" => {}
        _ => arcade::updates::at_start(),
    }
    if !args().skip(1).any(|a| a == "--version" || a == "-V" || a == "--help" || a == "-h") {
        #[cfg(feature = "dev")]
        dev::make_folders();
        migrate::run();
        given::move_here();
    }
    i18n::set(arcade::language_or(settings::Settings::load().language.as_deref()).as_deref());
    let mut args = args();
    args.next();
    let mut files = Vec::new();
    let mut select = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--run" => {
                let Some(pkg) = args.next() else {
                    eprintln!("--run needs a package name");
                    std::process::exit(2);
                };
                // --open takes every file after it (the desktop's %U: a selection opened together, which an app such
                // as Media Player plays as a queue); wine-pogue gets them one per line
                let (mut from_gui, mut opening, mut open) = (false, false, Vec::new());
                let mut asked = controllers::Asked { player: 1, ..Default::default() };
                while let Some(a) = args.next() {
                    match a.as_str() {
                        "--from-gui" => {
                            from_gui = true;
                            opening = false;
                        }
                        "--open" => opening = true,
                        "--windowed" if !opening => asked.windowed = true,
                        "--controller" | "--player" if !opening => {
                            let v = args.next().filter(|v| !v.is_empty());
                            match (a.as_str(), v) {
                                ("--controller", Some(v)) => asked.controller = Some(v),
                                ("--player", Some(v)) if v.parse().is_ok_and(|n| (1..=instances::MOST).contains(&n)) => asked.player = v.parse().unwrap_or(1),
                                _ => {
                                    eprintln!("usage: pogue --run <id> [--controller <id or name>] [--player 2] [--windowed]");
                                    std::process::exit(2);
                                }
                            }
                        }
                        _ if opening => open.push(assoc::open_target(&a)),
                        _ => {}
                    }
                }
                let open = if open.is_empty() { None } else { Some(open.join("\n")) };
                controllers::enter(asked);
                let exit = run_mode::main(&pkg, from_gui, open);
                netlimit::over(Some(std::time::Duration::from_secs(20)));
                std::process::exit(exit);
            }
            "--wine" => {
                // the desktop opened a Windows program with wine-pogue (Settings: wine-pogue is the desktop's Wine)
                let Some(file) = args.next() else {
                    eprintln!("usage: pogue --wine <program> [arguments]");
                    std::process::exit(2);
                };
                std::process::exit(run_mode::open_with_wine(std::path::Path::new(&file), args.collect()));
            }
            "--android" => {
                // the desktop opened an Android game's file
                let exit = open_android::main(args.os.collect());
                netlimit::over(Some(std::time::Duration::from_secs(20)));
                std::process::exit(exit);
            }
            "--arcade-session" => std::process::exit(arcade::session::run()),
            // for scripts: what the owner's settings do about the system's rule, asking for a password unless it is root
            "--arcade-allow" => match arcade::layer::allow() {
                Ok(said) => {
                    println!("{said}");
                    return;
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            },
            "--arcade-setup" => std::process::exit(arcade::setup::main(args.collect())),
            "--arcade-reset" => {
                match arcade::reset() {
                    Ok(()) => println!("Arcade mode is off, and its code and desks are forgotten. Start Pogue again; a code can be chosen in Settings, under Advanced."),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--version" | "-V" => {
                #[cfg(feature = "dev")]
                println!("{} {} ({})", paths::PROGRAM, selfinstall::VERSION, dev::build());
                #[cfg(not(feature = "dev"))]
                println!("pogue {}", selfinstall::VERSION);
                return;
            }
            "--known-entry" => {
                let Some(what) = args.next() else {
                    eprintln!("usage: pogue --known-entry <game id | program>");
                    std::process::exit(2);
                };
                match knownapps::entry_for(&what) {
                    Ok(json) => println!("{json}"),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--games-for-stations" => {
                not_a_station();
                println!("{}", games_for_stations());
                return;
            }
            "--console-files" => {
                println!("{}", arcade::own::to_give());
                return;
            }
            "--desk-state" => {
                println!("{}", arcade::desk::state());
                return;
            }
            "--desk-lists" => {
                println!("{}", arcade::desk::listed());
                return;
            }
            "--own-prefixes" => std::process::exit(ended(arcade::desk::own_prefixes())),
            "--take-files" | "--take-game" => {
                let Some(from) = args.next() else {
                    eprintln!("usage: pogue --take-files FOLDER | --take-game FILE.pogue");
                    std::process::exit(2);
                };
                if a == "--take-files" {
                    std::process::exit(ended(arcade::desk::take_files(from.as_ref())));
                }
                println!("{}", arcade::desk::said(arcade::desk::take_game(from.as_ref())));
                return;
            }
            "--known-games" => {
                let rt = runtime::Runtime::current(&settings::Settings::load());
                println!("{}", knownapps::games_for_list(&rt));
                return;
            }
            "--help" | "-h" => {
                print!("{HELP}");
                return;
            }
            "--focus" => {
                // bring a running game's window to the front, as the library's Focus does
                let Some(key) = args.next() else {
                    eprintln!("usage: pogue --focus <package name>");
                    std::process::exit(2);
                };
                if !play::focus(&key) {
                    eprintln!("{key} isn't running, or no window of it could be brought to the front");
                    std::process::exit(1);
                }
                return;
            }
            "--stop" => {
                // stop a game as the library's Stop does (and kill it if it doesn't close), then return
                let Some(key) = args.next() else {
                    eprintln!("usage: pogue --stop <package name>");
                    std::process::exit(2);
                };
                if !play::stop_and_wait(&key) {
                    eprintln!("{key} isn't running");
                    std::process::exit(1);
                }
                return;
            }
            "--ctrl-alt-del" => {
                let Some(key) = args.next() else {
                    eprintln!("usage: pogue --ctrl-alt-del win:<id>");
                    std::process::exit(2);
                };
                if !play::is_booted_windows(&key) {
                    eprintln!("{key} isn't a running whole Windows");
                    std::process::exit(1);
                }
                play::ctrl_alt_del(&key);
                return;
            }
            "--install-self" => {
                match selfinstall::install() {
                    Ok(()) => println!("Pogue is installed: {}", paths::installed_exe().display()),
                    Err(e) => {
                        eprintln!("error: {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--uninstall-self" => {
                if let Err(e) = selfinstall::uninstall() {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
                println!("Pogue is removed from the menu");
                #[cfg(feature = "dev")]
                println!("{}", dev::what_stays());
                return;
            }
            "--unpack-disc" => {
                // for testing: unpack a disc image into DIR with Pogue's own reader
                let (Some(image), Some(dir)) = (args.next(), args.next()) else { std::process::exit(2) };
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("unpack", move |ctx| { // not translated: a job run in the terminal (CLI), its title never shown
                    let (label, fs) = disc::unpack(ctx, std::path::Path::new(&image), std::path::Path::new(&dir))?;
                    Ok(format!("{label}: {fs}"))
                });
                std::process::exit(job_in_terminal(jobs));
            }
            "--inspect-iso" => {
                // for testing: mount an ISO, print what is on it, unmount
                let Some(f) = args.next() else { std::process::exit(2) };
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("inspect", move |ctx| { // not translated: a job run in the terminal (CLI), its title never shown
                    let i = iso::inspect(ctx, std::path::Path::new(&f))?;
                    let r = format!("mounted at {} ({:?}); label {}; packages {:?}; folders {:?}; installers {:?}",
                                    i.mount.dir.display(), i.mount.kind, i.label,
                                    i.packages.iter().map(|p| &p.1.name).collect::<Vec<_>>(),
                                    i.folders.iter().map(|p| &p.1.name).collect::<Vec<_>>(), i.installers);
                    iso::unmount(&i.mount);
                    Ok(r)
                });
                loop {
                    let (_, fin) = jobs.poll();
                    if let Some((_, r)) = fin.into_iter().next() {
                        println!("{r:?}");
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            "--test-location" => {
                // for testing: find the location as Pogue does at start (or search for a place), printing it
                let r = match args.next() {
                    Some(q) => location::search(&q).map(|v| format!("{v:#?}")),
                    None => location::detect().map(|l| format!("{l:#?}\nWINE_UWP_LOCATION={}", l.env())),
                };
                match r {
                    Ok(t) => println!("{t}"),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--test-tile-fetch" => {
                // for testing: fetch a tile's (or badge's) periodic URI as the library does, printing what came
                let Some(url) = args.next() else { std::process::exit(2) };
                match tiles::fetch_xml(&url) {
                    Some(f) => println!("tag={:?} expires={:?}\n{}", f.tag, f.expires, f.xml),
                    None => std::process::exit(1),
                }
                return;
            }
            "--list-games" => {
                // for testing: the games other launchers have (and the Windows games set up here), as the library sees them
                // (`all`: and those only extra content is here for)
                let all = args.next().is_some_and(|a| a == "all");
                for g in others::scan(&settings::Settings::load().sources_on).into_iter().filter(|g| all || g.extras.is_empty()) {
                    println!("{}\t{}\t{}\ticon={}\tprefix={}\tlaunch={:?}", g.id, g.title,
                             g.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default(),
                             g.icon.as_ref().map(|d| d.display().to_string()).unwrap_or_default(),
                             g.prefix.as_ref().map(|d| d.display().to_string()).unwrap_or_default(), g.launch);
                }
                return;
            }
            "--test-android-setup" => {
                // for testing: download and put in place what Android games need, from POGUE_TEST_ANDROID_LIST
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", android::set_up); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-android-outdated" => {
                // for testing: whether the update check finds something to do for Android games
                println!("{:?}", android::outdated()); // not translated: a testing command's output
                return;
            }
            "--test-android-install" => {
                // for testing: install Android games as dropping them on the library does
                let files: Vec<PathBuf> = args.by_ref().map(PathBuf::from).collect();
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| android::install(ctx, &files, true)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-android-remove" => {
                // for testing: uninstall an Android game (android:<package>) as the library's Uninstall does
                // (--keep: without its saves)
                let Some(id) = args.next() else { std::process::exit(2) };
                let saves = args.next().as_deref() != Some("--keep");
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| android::uninstall(ctx, &id, &id, saves)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            a if test_console(a, "setup").is_some() => {
                // for testing: download and put in place what a console's games need, from POGUE_TEST_XBOX360_LIST,
                // POGUE_TEST_PS2_LIST ...
                let console = test_console(a, "setup").unwrap();
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| console.set_up(ctx)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-uwptool" => {
                // for testing: wine-pogue's helper as Pogue starts it
                let rt = runtime::Runtime::current(&settings::Settings::load());
                std::process::exit(rt.python().args(args).status().ok().and_then(|s| s.code()).unwrap_or(1));
            }
            "--test-get" => {
                // for testing: a file from the owner's desk, by its checksum
                let to = std::env::temp_dir().join(format!("pogue-got-{}", std::process::id()));
                let got = arcade::files::get(&args.next().unwrap_or_default(), &to, &|| false, &mut |_| {});
                let _ = std::fs::remove_file(to);
                eprintln!("{got:?}");
                std::process::exit(got.is_err() as i32);
            }
            "--test-unbundle" => {
                // for testing: set up every game of a bundle here
                let path = PathBuf::from(args.next().unwrap_or_default());
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("Adding the games", move |ctx| { // not translated: a test's
                    let games = bundle::read(&path)?.games.iter().map(|g| (g.id.clone(), g.title.clone())).collect();
                    bundle::import(ctx, &rt, bundle::Import { path, games, launcher: false, set_up: Vec::new() })
                });
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-arcade" => {
                // for testing: arcade mode without a window (its code), taking orders from standard input
                std::process::exit(arcade::in_terminal(args.next().as_deref()));
            }
            a if test_console(a, "add").is_some() => {
                // for testing: add a console's games as dropping them on the library does
                let console = test_console(a, "add").unwrap();
                let places: Vec<PathBuf> = args.by_ref().map(PathBuf::from).collect();
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| console.add(ctx, &places, true)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            a if test_console(a, "remove").is_some() => {
                // for testing: remove a console's game (its title id) with its saves and what it installed, as the library's Remove does
                let r = test_console(a, "remove").unwrap().remove(&args.next().unwrap_or_default(), true, true, &util::delete);
                std::process::exit(match r.map(|left| left.join("; ")) {
                    Ok(left) if left.is_empty() => 0,
                    Ok(e) | Err(e) => { eprintln!("{e}"); 1 }
                });
            }
            #[cfg(debug_assertions)]
            a if test_console(a, "without").is_some() => {
                // for testing: a game may start without the extra content that is away, as the player's answer does
                let c = test_console(a, "without").unwrap();
                if let Some(k) = c.known(&args.next().unwrap_or_default()) {
                    c.go_without_extras(&k);
                }
                return;
            }
            #[cfg(debug_assertions)]
            a if test_console(a, "notes").is_some() => {
                // for testing: what the library says about a game
                for n in test_console(a, "notes").unwrap().notes(&args.next().unwrap_or_default()) {
                    println!("{n}");
                }
                return;
            }
            "--test-consoles" => {
                // for testing: which consoles' games are at each of these places
                for p in args.by_ref().map(PathBuf::from) {
                    let t = std::time::Instant::now();
                    println!("{:?}\t{:.1} ms\t{}", consoles::detect::look(&p), t.elapsed().as_secs_f64() * 1000.0, p.display());
                }
                return;
            }
            "--test-folders" => {
                // for testing: the folders with games are looked through and added from, as with the window open, until the input
                // ends. A line says what each has: its folder, how many games, what can be installed, what couldn't be added.
                let s = settings::Settings::load();
                let rt = runtime::Runtime::current(&s);
                gamesdir::make(&s.games_dir());
                let (tx, rx) = std::sync::mpsc::channel();
                let roots = s.library_folders.iter().cloned().chain(s.watch_games_folder.then(|| s.games_dir()));
                let all: Vec<folders::Watched> = roots.filter_map(|r| {
                    let tx = tx.clone();
                    folders::Watched::new(r, move |root, status| drop(tx.send((root, status)))).ok()
                }).collect();
                std::thread::spawn(|| {
                    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                    std::process::exit(0);
                });
                let mut given = std::collections::HashSet::new();
                for (root, s) in rx {
                    println!("{}", serde_json::json!({ "root": root, "here": s.here, "count": s.count, "install": s.install, "failed": s.failed, "missing": s.missing }));
                    for (p, key) in s.games {
                        if given.insert(p.clone()) {
                            folders::add(&rt, &key, &[p], &mut |t, new| {
                                println!("{}", serde_json::json!({ "added": new, "place": t.place, "failed": t.failed }));
                                all.iter().for_each(|w| w.took(t.clone()));
                            });
                        }
                    }
                }
                return;
            }
            #[cfg(debug_assertions)]
            "--test-playable" => {
                // for testing: which games can't be played and why, as with the window
                // open, until the input ends. A line for every change.
                let s = settings::Settings::load();
                let (tx, rx) = std::sync::mpsc::channel();
                playable::start(move || { let _ = tx.send(()); });
                let _all: Vec<folders::Watched> = s.library_folders.iter().filter_map(|r| folders::Watched::new(r.clone(), |_, _| ()).ok()).collect();
                playable::follow(s.library_folders.clone(), Vec::new());
                std::thread::spawn(|| {
                    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                    std::process::exit(0);
                });
                let mut said = None;
                loop {
                    let all: std::collections::BTreeMap<String, Option<playable::Why>> = others::scan(&[]).iter().map(|g| (g.id.clone(), playable::why(&others::to_app(g)))).collect();
                    if said.as_ref() != Some(&all) {
                        println!("{}", serde_json::json!(all));
                        said = Some(all);
                    }
                    let _ = rx.recv_timeout(std::time::Duration::from_millis(300));
                    playable::follow(s.library_folders.clone(), Vec::new());
                }
            }
            #[cfg(debug_assertions)]
            "--test-xbox360-part" => {
                // for testing: games that an earlier Pogue had as one are parted, as when the library is read. Says whether any were.
                println!("{}", xbox360::part_games());
                return;
            }
            #[cfg(debug_assertions)]
            "--test-icons" => {
                // for testing: games without an icon get their program's, as when the library is read. Says which did.
                let mut others = others::scan(&settings::Settings::load().sources_on);
                others.retain(|g| g.source != others::Source::Windows);
                println!("{}", serde_json::json!({ "filled": gameicon::fill(), "others": others.iter().map(|g| (&g.id, &g.icon)).collect::<Vec<_>>() }));
                return;
            }
            #[cfg(debug_assertions)]
            "--test-archives" => {
                // for testing: archives are dropped
                let mut all: std::collections::VecDeque<PathBuf> = args.map(PathBuf::from).collect();
                if !all.iter().all(|p| incoming::takes(p)) {
                    println!("asks"); // not translated: a testing command's output
                    std::process::exit(0);
                }
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| incoming::take(ctx, &rt, &mut || all.pop_front(), &|p, open| println!("done {} {open:?}", p.display()))); // not translated: a testing command
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-unpack" => {
                // for testing: install an archive from a folder with games, as its Install does
                let Some(p) = args.next().map(PathBuf::from) else { std::process::exit(2) };
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| { // not translated: a job run in the terminal (CLI), its title never shown
                    let dir = archives::unpack(ctx, &p)?;
                    let added = folders::add_unpacked(ctx, &rt, &dir, folders::console_of(&p).unwrap_or("-"))?; // not translated: a testing command
                    Ok(format!("{}\n{added:?}", dir.display())) // not translated: a testing command's output
                });
                std::process::exit(job_in_terminal(jobs));
            }
            #[cfg(debug_assertions)]
            "--test-win-add" => {
                // for testing: set a Windows program up as a game in PREFIX (made if needed), as the add dialog does
                let (Some(exe), Some(prefix), Some(title)) = (args.next(), args.next(), args.next()) else { std::process::exit(2) };
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let g = wingames::WinGame { id: wingames::new_id(&title), title, exe: exe.into(), prefix: prefix.into(), created_prefix: true, ..Default::default() };
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| wingames::add(ctx, &rt, &g, false)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            #[cfg(debug_assertions)]
            "--test-app-add" => {
                // for testing: set a package folder or file up, without downloading what it needs ("download" after it: with)
                let Some(path) = args.next() else { std::process::exit(2) };
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let how = uwp::Setup { path: path.into(), own_prefix: true, download: args.next().is_some_and(|a| a == "download"), ..Default::default() };
                if how.download {
                    let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                    jobs.queue("test", move |ctx| uwp::setup(ctx, &rt, &uwp::Data::main(), &how).map(|s| format!("{s:?}"))); // not translated: a job run in the terminal
                    std::process::exit(job_in_terminal(jobs));
                }
                match uwp::setup(&jobs::Ctx::quiet(), &rt, &uwp::Data::main(), &how) {
                    Ok(s) => println!("{s:?}"),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            #[cfg(debug_assertions)]
            "--test-net" => {
                // for testing: "remote", "lan" or "none", then a program and its arguments, started with no more of the network than that
                let (Some(net), Some(program)) = (args.next().and_then(|k| netlimit::Net::from_key(&k)), args.next()) else { std::process::exit(2) };
                let mut c = std::process::Command::new(program);
                c.args(args);
                match netlimit::spawn(c, net).and_then(|mut c| c.wait()) {
                    Ok(s) => std::process::exit(s.code().unwrap_or_else(|| 128 + std::os::unix::process::ExitStatusExt::signal(&s).unwrap_or(0))),
                    Err(e) => {
                        eprintln!("pogue: {e}");
                        std::process::exit(127);
                    }
                }
            }
            #[cfg(debug_assertions)]
            "--test-runner" => {
                // for testing: "get", "remove" or "update" (what there is a newer one of) for one of the other runners
                let (Some(what), f) = (args.next(), args.next().and_then(|k| runners::Family::from_key(&k))) else { std::process::exit(2) };
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| match (what.as_str(), f) { // not translated: a job run in the terminal (CLI), its title never shown
                    ("get", Some(f)) => runners::set_up(ctx, f),
                    ("remove", Some(f)) => runners::remove(f),
                    _ => {
                        let all = runners::outdated()?;
                        println!("newer: {all:?}");
                        all.into_iter().try_for_each(|f| runners::set_up(ctx, f).map(|_| ()))?;
                        Ok(String::new())
                    }
                });
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-win-install" => {
                // for testing: run a Windows installer in PREFIX (made if needed) as the add dialog's Installer does,
                // and print the programs it installed
                let (Some(installer), Some(prefix)) = (args.next(), args.next()) else { std::process::exit(2) };
                let runner = match args.next() {
                    None => wingames::Runner::Default,
                    Some(k) => runners::Family::from_key(&k).map_or(wingames::Runner::WinePogue, wingames::Runner::Other),
                };
                let (runner, began_on) = runners::begins_on(runner, std::path::Path::new(&installer));
                println!("began on: {began_on:?}");
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| { // not translated: a job run in the terminal (CLI), its title never shown
                    let found = wingames::run_installer(ctx, &rt, std::path::Path::new(&installer), std::path::Path::new(&prefix),
                                                         runner)?;
                    for p in found {
                        println!("found: {} ({}) {}", p.name, p.how, p.exe.display());
                    }
                    Ok(String::new())
                });
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-os-add" => {
                // for testing: add the Windows installation in a folder or disk image to the library, as its add dialog
                // does (prints what was found)
                let Some(path) = args.next().map(PathBuf::from) else { std::process::exit(2) };
                let found = match guestos::detect_folder(&path) {
                    Some(guestos::Detected::Found(f)) => Some(f),
                    Some(guestos::Detected::NeedsImage(v, d)) => {
                        eprintln!("{} in {}: needs its disk image", v.label(), d.display());
                        std::process::exit(1);
                    }
                    None => guestos::detect_image(&path),
                };
                let Some(found) = found else {
                    // its setup media: added to install (the product key from POGUE_TEST_KEY)
                    let Some(media) = guestsetup::detect_media(&path) else {
                        eprintln!("no Windows installation or setup media in {}", path.display());
                        std::process::exit(1);
                    };
                    let title = args.next().unwrap_or_else(|| format!("{} setup", media.version.label()));
                    println!("{} setup media: {:?}", media.version.label(), media.kind);
                    let id = wingames::new_id(&title);
                    let (mut os, install) = guestsetup::plan_install(&media, &id);
                    os.install = Some(install);
                    let g = wingames::WinGame { id, title, exe: os.disk.clone(), prefix: paths::retro_prefix(),
                                                kind: Some(wingames::GameKind::Os(media.version)), os: Some(os), ..Default::default() };
                    let disks = match &media.kind { guestsetup::MediaKind::Disks(d) => d.clone(), _ => Vec::new() };
                    let answers = guestsetup::answer_file(&media, "Tester", &std::env::var("POGUE_TEST_KEY").unwrap_or_default());
                    let rt = runtime::Runtime::current(&settings::Settings::load());
                    let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                    jobs.queue("test", move |ctx| wingames::add_os_install(ctx, &rt, &g, false, &disks, &answers)); // not translated: a job run in the terminal (CLI), its title never shown
                    std::process::exit(job_in_terminal(jobs));
                };
                let title = args.next().unwrap_or_else(|| guestos::title(&found));
                println!("{} ({}) in {}, Windows folder {}: \"{title}\"", found.version.label(), found.version.key(), found.disk.display(), found.windir);
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let g = wingames::os_game(&found, &title);
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| wingames::add(ctx, &rt, &g, false)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-os-tune" => {
                // for testing: tune a whole Windows in the library for Pogue, as its Tune for Pogue button does
                let Some(id) = args.next() else { std::process::exit(2) };
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| wingames::tune_os(ctx, &rt, &id)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            "--exe-icon" => {
                // for testing: save a Windows program's icon as a PNG (the DOS games' one for a DOS program, Wine's for a Windows 3.x one without), print its kind and title
                let (Some(exe), Some(out)) = (args.next(), args.next()) else { std::process::exit(2) };
                let (exe, out) = (std::path::Path::new(&exe), std::path::Path::new(&out));
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let saved = wingames::save_icon(&rt, exe, out);
                println!("{:?}\t{}\ticon={}", peicon::kind(exe), wingames::title_from_exe(exe),
                         match saved {
                             Some(wingames::IconFrom::Own) => "own",
                             Some(wingames::IconFrom::Wine) => "Wine's",
                             Some(wingames::IconFrom::Dos) => "DOS",
                             None => "none",
                         });
                std::process::exit(if saved.is_some() { 0 } else { 1 });
            }
            "--test-analytics" => {
                // for testing: print what analytics would send now (whether or not they are on)
                println!("{}", serde_json::to_string_pretty(&analytics::body()).unwrap_or_default());
                return;
            }
            "--test-report" => {
                // for testing: print what a crash report on a game (its app id) would send, with its last log
                let Some(id) = args.next() else { std::process::exit(2) };
                let settings = settings::Settings::load();
                let rt = runtime::Runtime::current(&settings);
                let app = match others::source_of(&id) {
                    Some(_) => others::find(&id).map(|g| others::to_app(&g)),
                    None => apps::load(&rt).unwrap_or_default().into_iter().find(|a| a.id() == id),
                };
                let Some(app) = app else { eprintln!("no game {id}"); std::process::exit(1) };
                let log = args.next().map(PathBuf::from).or_else(|| play::record(&app.play_key()).last_log).unwrap_or_default();
                let t = std::time::Instant::now();
                let v = crash_report::preview(&app, &rt.wine_version().unwrap_or_default(), &log);
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                eprintln!("({} ms)", t.elapsed().as_millis());
                return;
            }
            "--write-icon" => {
                let Some(f) = args.next() else { std::process::exit(2) };
                std::fs::write(&f, icon::png()).expect("write icon");
                return;
            }
            "--test-iso-install" => {
                // for testing: inspect an ISO, run its first installer in PREFIX, print what was found
                let (Some(f), Some(prefix)) = (args.next(), args.next()) else { std::process::exit(2) };
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("test", move |ctx| { // not translated: a job run in the terminal (CLI), its title never shown
                    let i = iso::inspect(ctx, std::path::Path::new(&f))?;
                    ctx.line(format!("packages on the disc: {:?}; folders: {:?}; installers: {:?}",
                                     i.packages.iter().map(|p| &p.1.name).collect::<Vec<_>>(),
                                     i.folders.iter().map(|p| &p.1.name).collect::<Vec<_>>(), i.installers));
                    let exe = i.installers.first().cloned().ok_or("no installer")?;
                    iso::run_installer(ctx, &rt, &i, &exe, std::path::Path::new(&prefix), "Test", false)
                });
                loop {
                    let (ui, fin) = jobs.poll();
                    for e in ui {
                        if let (_, jobs::UiEvent::IsoInstalled(inst)) = e {
                            for c in inst.candidates {
                                println!("FOUND {} {} at {} (from {})", c.info.name, c.info.version, c.dir.display(), c.how);
                            }
                        }
                    }
                    if let Some((_, r)) = fin.into_iter().next() {
                        for l in &jobs.list[0].lines { println!("  {l}"); }
                        println!("{r:?}");
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            "--test-migrate" => {
                // for testing: move the old-style versions of every app to versions of their own, printing the output
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let apps = apps::load(&rt).unwrap_or_default();
                let todo: Vec<_> = apps.iter().filter(|a| a.home.is_none() && a.versions.len() > 1)
                    .flat_map(|a| a.versions.iter().filter(|v| !v.active && v.available).map(|v| (a.name.clone(), v.slot.clone(), v.source.clone()))).collect();
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("migrate", move |ctx| { // not translated: a job run in the terminal (CLI), its title never shown
                    for (n, s, src) in todo {
                        ctx.line(format!("== {n} {s}"));
                        if let Err(e) = install::migrate_version(ctx, &rt, &n, &s, &src) { ctx.line(format!("FAILED: {e}")); }
                    }
                    Ok("done".into())
                });
                loop {
                    let (_, fin) = jobs.poll();
                    if let Some((_, r)) = fin.into_iter().next() {
                        for l in &jobs.list[0].lines { println!("  {l}"); }
                        println!("{r:?}");
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            "--test-setup" => {
                // for testing: set a package file or folder up as the library's Install does, printing the output
                let Some(f) = args.next() else { std::process::exit(2) };
                let flags: Vec<String> = args.by_ref().collect();
                let launcher = flags.iter().any(|f| f == "--launcher");
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let path = std::fs::canonicalize(&f).unwrap_or_else(|_| PathBuf::from(&f));
                // --version: kept ready beside the version set up already, as the library's "keep both"
                let (slot, home) = match flags.iter().any(|f| f == "--version") {
                    true => {
                        let i = install::inspect_package_file(&path).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
                        install::new_version(&i.name, &i.version)
                    }
                    false => (flags.iter().position(|f| f == "--slot").and_then(|i| flags.get(i + 1).cloned()), None),
                };
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("setup", move |ctx| install::setup(ctx, &rt, &path, "", slot, home, launcher, None)); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            "--quit" => {
                if !ipc::quit() {
                    eprintln!("Pogue is still running");
                    std::process::exit(1);
                }
                return;
            }
            "--background" => std::process::exit(background::run()),
            // (background.rs starts it)
            quiet::ARG => std::process::exit(quiet::main(&args.next().unwrap_or_default())),
            // (the desktop starts it: autostart.rs)
            "--at-login" => {
                let s = settings::Settings::load();
                if s.login_quiet && background::stays(&s) {
                    background::become_(&["--background".into()]);
                }
            }
            "--test-remove" => {
                // for testing: remove an app as the library's Uninstall does (--data: its saves too)
                let Some(name) = args.next() else { std::process::exit(2) };
                let data = args.next().as_deref() == Some("--data");
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue("remove", move |ctx| uwp::remove(ctx, &rt, &uwp::Data::main(), &name, data.then_some(&util::delete), false, &mut Vec::new())); // not translated: a job run in the terminal (CLI), its title never shown
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-remove-game" => {
                // for testing: what the window for removing a game offers, and with --go, what its Remove does with these boxes
                // ticked (files, saves, extras, installed)
                let Some(id) = args.next() else { std::process::exit(2) };
                let on: Vec<String> = args.by_ref().collect();
                let rt = runtime::Runtime::current(&settings::Settings::load());
                // (a version of a Store app: its name@the version)
                // (or, with whole= before it, one that has a prefix of its own)
                let (id, slot) = match id.strip_prefix("whole=") {
                    Some(whole) => (whole.to_string(), None),
                    None => id.split_once('@').map_or((id.clone(), None), |(i, s)| (i.to_string(), Some(s.to_string()))),
                };
                let app = wingames::as_written(|| others::find(&id)).map(|g| others::to_app(&g)).or_else(|| apps::load(&rt).ok()?.into_iter().find(|a| a.id() == id || slot.is_some() && a.name == id));
                let Some(app) = app else { std::process::exit(3) };
                let offer = removal::offer(&app, slot.as_deref());
                println!("{offer:?}"); // not translated: a testing command's output
                if on.iter().any(|a| a == "--go") {
                    let is = |what: &str| on.iter().any(|a| a == what);
                    if is("--wait") {
                        // (as a window that is open for a while)
                        let _ = std::io::stdin().read_line(&mut String::new());
                    }
                    let ticked = removal::Ticked { files: is("files"), saves: is("saves"), extras: is("extras"), installed: is("installed") };
                    let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                    jobs.queue("test", move |ctx| removal::run(ctx, &rt, &app, slot.as_deref(), app.title(), ticked, &offer, false)); // not translated: a job run in the terminal (CLI), its title never shown
                    std::process::exit(job_in_terminal(jobs));
                }
                return;
            }
            "--test-assets" => {
                // for testing (scripts/package-release.sh): the files of the releases this Pogue updates itself and wine-pogue from
                println!("{} {}", selfinstall::ASSET, runtime::ASSET);
                return;
            }
            "--test-install-runner" => {
                // for testing: install the runner from a release whose assets are at BASE-URL/<asset name>
                let (Some(base), Some(tag)) = (args.next(), args.next()) else { std::process::exit(2) };
                let asset = |n: String| github::Asset { browser_download_url: format!("{base}/{n}"), name: n, size: 0 };
                let rel = github::Release { tag_name: tag, body: None, draft: false, prerelease: false,
                                            assets: vec![asset(runtime::ASSET.into()), asset(format!("{}.sha256", runtime::ASSET))] };
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                if std::env::var_os("POGUE_TEST_BACKGROUND").is_some() {
                    jobs.spawn("install", move |ctx| runtime::install_in_background(ctx, &rel));
                } else {
                    jobs.queue("install", move |ctx| runtime::install(ctx, &rel)); // not translated: a job run in the terminal (CLI), its title never shown
                }
                std::process::exit(job_in_terminal(jobs));
            }
            "--test-stage-dev" => {
                // for testing: make the runner of the wine-pogue checkout in WINE_UWP_DIR again if its build is newer, in
                // the background (as the library does) with POGUE_TEST_BACKGROUND set
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                if std::env::var_os("POGUE_TEST_BACKGROUND").is_some() {
                    jobs.spawn("stage", move |ctx| rt.stage_dev_in_background(ctx).map(|_| "staged".into()));
                } else {
                    jobs.queue("stage", move |ctx| rt.stage_dev(ctx).map(|_| "staged".into())); // not translated: a job run in the terminal (CLI), its title never shown
                }
                std::process::exit(job_in_terminal(jobs));
            }
            "--update-wine-pogue" | "--update-wine-uwp" => std::process::exit(update_runtime_cli()),
            "--fetch-frameworks" => {
                let rt = runtime::Runtime::current(&settings::Settings::load());
                let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
                jobs.queue(setup::JOB_TITLE, move |ctx| setup::fetch_frameworks(ctx, &rt));
                std::process::exit(job_in_terminal(jobs));
            }
            #[cfg(debug_assertions)]
            "--net-test-receive" => std::process::exit(net::cli::receive(&args.by_ref().collect::<Vec<_>>())),
            #[cfg(debug_assertions)]
            "--net-test-send" => std::process::exit(net::cli::send(&args.by_ref().collect::<Vec<_>>())),
            #[cfg(debug_assertions)]
            "--net-test-play" => std::process::exit(net::cli::play()),
            "--export" => {
                let rest: Vec<String> = args.by_ref().collect();
                let (flags, pos): (Vec<&String>, Vec<&String>) = rest.iter().partition(|a| a.starts_with("--"));
                let (saves, mut block) = (!flags.iter().any(|f| *f == "--no-saves"), None);
                for f in &flags {
                    match f.as_str() {
                        "--no-saves" | "--appimage" => {}
                        "--block-net" => block = Some(netlimit::Net::None),
                        "--local-net" => block = Some(netlimit::Net::Lan),
                        "--internet-only" => block = Some(netlimit::Net::Remote),
                        "--allow-net" => block = Some(netlimit::Net::Internet),
                        _ => {
                            eprintln!("unknown option {f}");
                            std::process::exit(2);
                        }
                    }
                }
                let [id, dir] = pos.as_slice() else {
                    eprintln!("usage: pogue --export PACKAGE-NAME[@VERSION] FOLDER [--appimage] [--no-saves] [--block-net | --local-net | --internet-only | --allow-net]");
                    std::process::exit(2);
                };
                let appimage = flags.iter().any(|f| *f == "--appimage");
                std::process::exit(export_cli(id, &PathBuf::from(dir), saves, block, appimage));
            }
            "--export-appx" => {
                let rest: Vec<String> = args.by_ref().collect();
                let (flags, pos): (Vec<&String>, Vec<&String>) = rest.iter().partition(|a| a.starts_with("--"));
                if let Some(f) = flags.iter().find(|f| f.as_str() != "--no-frameworks") {
                    eprintln!("unknown option {f}");
                    std::process::exit(2);
                }
                let [id, file] = pos.as_slice() else {
                    eprintln!("usage: pogue --export-appx PACKAGE-NAME[@VERSION] FILE.appx [--no-frameworks]");
                    std::process::exit(2);
                };
                std::process::exit(export_appx_cli(id, &PathBuf::from(file), flags.is_empty()));
            }
            "--bundle" => {
                let mut rest: Vec<String> = args.by_ref().collect();
                let stations = rest.first().is_some_and(|a| a == "--for-stations");
                rest.drain(..stations as usize);
                if stations {
                    not_a_station();
                }
                let Some((file, ids)) = rest.split_first().filter(|(_, ids)| !ids.is_empty()) else {
                    eprintln!("usage: pogue --bundle [--for-stations] FILE.pogue GAME...");
                    std::process::exit(2);
                };
                std::process::exit(bundle_cli(&PathBuf::from(file), ids, stations));
            }
            "--install" => files.extend(args.next().is_some().then(|| PathBuf::from(&args.given))),
            s if s.starts_with("file://") => files.push(assoc::open_path(&args.given)),
            s if s.to_ascii_lowercase().starts_with("pogue:") => match links::parse(s) {
                // a game's link: pogue://run/<id> plays it, pogue://show/<id> (or pogue://<id>) selects it in the library
                Some(links::Link::Run(id)) => match links::app_id(&id) {
                    Some(key) => std::process::exit(run_mode::main(&key, false, None)),
                    None => {
                        run_mode::show_error(t!("No game is called {id}", id), t!("The link names a game Pogue doesn't have (any more). \
                                                     Open Pogue to see your games.").into(), None, None, None);
                        std::process::exit(1);
                    }
                },
                Some(links::Link::Show(id)) => select = links::app_id(&id).or(Some(id)),
                None => {
                    eprintln!("not a Pogue link: {s}");
                    std::process::exit(2);
                }
            },
            s if s.starts_with('-') => {
                eprintln!("unknown option {s}\n\n{HELP}");
                std::process::exit(2);
            }
            _ => files.push(PathBuf::from(&args.given)),
        }
    }
    // the library always runs as the installed copy: another copy installs or updates it and starts it instead
    let fresh = selfinstall::handoff() == selfinstall::Installed::Fresh;
    // winit has no file drag and drop on Wayland (only on X11): the library window runs through XWayland, as Wine
    // does. UWP_GUI_WAYLAND=1 keeps it native. Programs it starts get WAYLAND_DISPLAY back (util::restore_env).
    if std::env::var_os("UWP_GUI_WAYLAND").is_none() && std::env::var_os("DISPLAY").is_some() {
        if let Some(w) = std::env::var_os("WAYLAND_DISPLAY") {
            std::env::set_var("UWP_GUI_SAVED_WAYLAND_DISPLAY", w);
            std::env::remove_var("WAYLAND_DISPLAY");
        }
    }
    let files: Vec<PathBuf> = files.into_iter().map(|f| std::fs::canonicalize(&f).unwrap_or(f)).collect();
    focus::keep_start();
    if !ipc::took_over() && ipc::forward(&files, select.as_deref()) {
        focus::started();
        return;
    }
    if let Err(e) = ui::run(files, select, fresh) {
        eprintln!("Pogue couldn't open its window: {e}");
        std::process::exit(1);
    }
    let stays = ui::STAY.load(std::sync::atomic::Ordering::SeqCst);
    match ipc::late(stays) {
        // (started again while the window was closing)
        Some(Ok(args)) => background::become_(&args),
        Some(Err(())) => return,
        None => {}
    }
    if stays {
        background::become_(&["--background".into()]);
    }
}

/// --update-wine-pogue: the runner installed or brought up to date, with the output on the terminal.
fn update_runtime_cli() -> i32 {
    let settings = settings::Settings::load();
    if let Some(d) = runtime::custom_dir(&settings) {
        eprintln!("error: wine-pogue is a folder of your own ({}): update it yourself", d.display());
        return 1;
    }
    if net::signed::rules() {
        let _ = net::signed::fresh(true);
    }
    let rel = match runtime::newest_release() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if !runtime::outdated(&rel) {
        match runtime::Runtime::current(&settings).wine_version() {
            Some(v) => println!("wine-pogue {v} is installed, and the latest release, {}, has nothing newer", rel.tag_name),
            None => {
                eprintln!("error: wine-{} has no {} to download", rel.tag_name, runtime::ASSET);
                return 1;
            }
        }
        return 0;
    }
    let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
    jobs.queue(format!("wine-{}", rel.tag_name), move |ctx| {
        let done = runtime::install(ctx, &rel)?;
        if paths::managed_runtime().exists() {
            ctx.line(runtime::remove_old_managed(ctx)?);
        }
        Ok(done)
    });
    job_in_terminal(jobs)
}

/// --export: an app (version) copied into an AppImage or a folder of its own, with the output on the terminal.
fn export_cli(id: &str, parent: &std::path::Path, include_saves: bool, net: Option<netlimit::Net>, appimage: bool) -> i32 {
    let rt = runtime::Runtime::current(&settings::Settings::load());
    let apps = match apps::load(&rt) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    // a game Pogue installed itself (the id in windows/, with or without its "win:")
    if let Some(game) = wingames::load(id.strip_prefix("win:").unwrap_or(id)) {
        if appimage {
            eprintln!("error: only Store apps can be an AppImage");
            return 2;
        }
        let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
        let title = game.title.clone();
        let req = export::GameRequest { game, title: title.clone(), parent, include_saves, net };
        jobs.queue(format!("Exporting {title}"), move |ctx| export::run_game(ctx, &rt, req).map(|d| format!("Exported to {}", d.display())));
        return job_in_terminal(jobs);
    }
    // PACKAGE-NAME is the first version; PACKAGE-NAME@VERSION a version slot
    let Some(app) = apps.iter().find(|a| a.id() == id).or_else(|| apps.iter().find(|a| a.name == id && a.home.is_none())).cloned() else {
        eprintln!("error: no app {id} is set up (the names are the package names in the library's game details)");
        return 1;
    };
    // (as it begins in the library too)
    let own = export::app_options(&rt, &app);
    let net = net.or(Some(netlimit::Net::of(own.net, own.net_suggested(), netlimit::On::WinePogue)));
    let title = settings::State::load().renamed.get(&app.name).cloned().unwrap_or_else(|| app.title().to_string());
    let other_sources = apps.iter().filter(|o| o.id() != app.id())
        .flat_map(|o| o.source.iter().cloned().chain(o.versions.iter().map(|v| v.source.clone())))
        .collect();
    let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
    let req = export::Request { app, title: title.clone(), parent, other_sources, include_saves, net, appimage };
    jobs.queue(format!("Exporting {title}"), move |ctx| export::run(ctx, &rt, req).map(|d| format!("Exported to {}", d.display())));
    job_in_terminal(jobs)
}

/// --export-appx: an app (version) packed into an .appx file, with the output on the terminal.
fn export_appx_cli(id: &str, dest: &std::path::Path, frameworks: bool) -> i32 {
    let rt = runtime::Runtime::current(&settings::Settings::load());
    let apps = match apps::load(&rt) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let Some(app) = apps.iter().find(|a| a.id() == id).or_else(|| apps.iter().find(|a| a.name == id && a.home.is_none())).cloned() else {
        eprintln!("error: no app {id} is set up (the names are the package names in the library's game details)");
        return 1;
    };
    let dest = if dest.is_dir() { dest.join(appx::file_name(&app)) } else { dest.to_path_buf() };
    let title = settings::State::load().renamed.get(&app.name).cloned().unwrap_or_else(|| app.title().to_string());
    let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
    let req = appx::Request { app, title: title.clone(), dest, frameworks };
    jobs.queue(format!("Packing {title}"), move |ctx| appx::run(ctx, req).map(|d| format!("Saved {}", d.display())));
    job_in_terminal(jobs)
}

/// The desk's games are those of a Pogue in regular mode: ends the program at a station.
fn not_a_station() {
    if arcade::is_on() {
        eprintln!("error: this computer is a station");
        std::process::exit(1);
    }
}

fn ended(r: Result<(), String>) -> i32 {
    r.map_or_else(|e| { eprintln!("error: {e}"); 1 }, |()| 0)
}

/// The games here, for the owner of arcade mode's stations to choose from: whether each can go there, and whether all of it does.
fn games_for_stations() -> String {
    let library = net::lobby::library();
    playable::wait_for(&library);
    let all: Vec<serde_json::Value> = library.iter().filter(|a| playable::why(a).is_none()).filter_map(|a| {
        let (whole, why) = bundle::for_stations(a)?;
        let cover = [&a.square_image, &a.wide_image, &a.icon].into_iter().flatten().find(|f| f.is_file());
        Some(serde_json::json!({ "id": a.id(), "title": arcade::contents::title(a), "kind": arcade::contents::kind(a), "size": bundle::size(a),
                                 "changed": bundle::changed(a),
                                 "cover": cover, "whole": whole, "why": why }))
    }).collect();
    serde_json::to_string_pretty(&all).unwrap_or_default()
}

fn bundle_cli(dest: &std::path::Path, ids: &[String], stations: bool) -> i32 {
    let rt = runtime::Runtime::current(&settings::Settings::load());
    let installed = if rt.installed() { apps::load(&rt).unwrap_or_default() } else { Vec::new() };
    let mut picked = Vec::new();
    for id in ids {
        let app = match others::source_of(id) {
            Some(_) => others::find(id).map(|g| others::to_app(&g)),
            None => installed.iter().find(|a| a.id() == *id).or_else(|| installed.iter().find(|a| a.name == *id && a.home.is_none())).cloned(),
        };
        match app.filter(bundle::can_export) {
            Some(a) => picked.push(a),
            None => {
                eprintln!("error: no game {id} is set up here that can go in a bundle (pogue --known-games lists them)");
                return 1;
            }
        }
    }
    let dest = if dest.extension().is_some_and(|e| e == bundle::EXTENSION) { dest.to_path_buf() } else { dest.with_extension(bundle::EXTENSION) };
    let options = if stations { bundle::Options::STATIONS } else { bundle::Options::BUNDLE };
    let mut jobs = jobs::Jobs::new(std::sync::Arc::new(|| {}));
    jobs.queue("Saving the bundle", move |ctx| bundle::export(ctx, &rt, &picked, &dest, options)); // not translated: a job run in the terminal (CLI), its title never shown
    watch_job(jobs, stations)
}

/// The console a test's option is for: `--test-xbox-add`, `--test-ps2-setup` ...
fn test_console(option: &str, what: &str) -> Option<consoles::Console> {
    consoles::Console::ALL.into_iter().find(|c| option == format!("--test-{}-{what}", c.source().key()))
}

/// Wait for the one job queued, printing its output.
fn job_in_terminal(jobs: jobs::Jobs) -> i32 {
    watch_job(jobs, false)
}

/// `progress`: how far it is, too, for a program that waits for it.
fn watch_job(mut jobs: jobs::Jobs, progress: bool) -> i32 {
    let mut shown = 0;
    let mut far = 0;
    loop {
        let (_, finished) = jobs.poll();
        if let Some(j) = jobs.list.first() {
            for l in &j.lines[shown.min(j.lines.len())..] {
                println!("{l}");
            }
            shown = j.lines.len();
            let now = (j.progress.unwrap_or(0.0) * 100.0) as i32;
            if progress && now > far {
                far = now;
                println!("progress {:.2}", now as f32 / 100.0);
            }
        }
        if let Some((_, r)) = finished.into_iter().next() {
            for w in jobs.list.first().map(|j| j.warnings.as_slice()).unwrap_or_default() {
                eprintln!("{w}");
            }
            return match r {
                Ok(m) => {
                    if progress {
                        println!("progress 1.00");
                    }
                    println!("{m}");
                    0
                }
                Err(e) => { eprintln!("error: {e}"); 1 }
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
