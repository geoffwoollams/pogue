<p align="center"><img src="docs/icon.png" width="128" alt=""></p>

<h1 align="center">Pogue Launcher</h1>

<p align="center"><i>Formerly UWP Launcher</i></p>

A game library for **UWP (Microsoft Store) apps and games on Linux**, run with [wine-uwp](https://github.com/geoffwoollams/wine-uwp). It downloads and updates wine-uwp's runner for you, sets apps up from package files, folders or install discs, and starts them with their play time kept.

![Pogue's library](docs/screenshot.png)

- **One file, no installer.** Download `wine-uwp-gui-x86_64` from the [releases](https://github.com/geoffwoollams/wine-uwp-gui/releases), make it executable and run it. It offers to put itself in your applications menu under **Games** (beside Lutris and Heroic) and to open `.appx`, `.msix` and bundle files. Nothing needs root, and it runs on any x86-64 distribution with glibc 2.29 or later. wine-uwp itself needs a 2025-or-newer distribution and a Vulkan GPU.
- **wine-uwp's runners.** Pogue runs games on the same wine-uwp runners Lutris and Heroic use, downloaded from wine-uwp's releases and checked against their SHA-256: the **standard** one (`wine-uwp-runner`: 64-bit and 32-bit games, no Wine Gecko), the one **with web views** (`wine-uwp-runner-gecko`: Wine Gecko for in-game web pages, the casual games' ads, WebView and WebView2) and a **64-bit-only** one (`wine-uwp-runner-64only`, the smallest). A new user downloads only the standard one. Settings choose the default and download or remove the others; each game can use another in its Options (Runner). A game that would show web pages (the Microsoft casual games, or one whose XAML pages or WinRT metadata name WebView or WebView2, or that depends on WebView2) is offered the one with web views, once. Everything else wine-uwp's command-line scripts did (the prefix, unpacking packages, frameworks, version slots, launchers, the start itself and its log) Pogue does itself, with the runner's own helper, `uwptool.py`.
- **Everything stays up to date by itself.** On start, Pogue brings the runners it has to a new wine-uwp release and installs a new version of itself, then restarts into it. While that runs the window shows the progress and takes no input, so nothing can start on a half-updated Wine; an update waits for running games to close. Starting a game from a menu launcher or Steam updates the same way first (checked at most once an hour), then starts the game. Either can be switched to asking first in Settings.
- **The library**: every app set up, with its icon and artwork, play time and last played, in a grid or a list, searchable and sortable.
- **Games from other launchers** (off until ticked in Settings, one by one): what **Steam**, **Lutris**, **Heroic** (Epic, GOG, Amazon and its own) and **Bottles** have installed shows in the library by itself, with their artwork, read from the launchers' own files each time the library is and every half minute, so installing or uninstalling there shows here without importing anything. Play starts the game through its launcher without the launcher's window (`steam -silent`, `lutris lutris:rungameid/…`, `heroic --no-gui`, `bottles-cli run`); Pogue follows the game's processes, so play time counts, Stop works, and its window stays behind the game as for any other. Uninstall hands over to the launcher (Steam's own uninstall), or the game can be hidden. A game Lutris lists that was set up here from its prefix shows once, as the UWP app.
- **Windows games and apps** (not UWP): from their **installer** (`.exe`, `.msi`: it runs in a Wine prefix of its own under `~/Games/<game>`, and the game is found from the shortcuts and folders it added), an **install disc** (the ISO's installer, as for UWP games), the **folder** a game is installed in (inside an existing prefix it runs there), or the game's **program** itself. They run on wine-uwp's Wine with its DXVK and vkd3d-proton (Direct3D 10 to 12 on Vulkan), or with Proton through umu-run when it's installed (Lutris has it), with their icon taken from the program, play time, logs, MangoHud, GameMode, arguments and environment variables. Removing one can delete the prefix Pogue made for it. Drop an installer, a program or a game's folder on the window, or use **+ Install**.
- **The sidebar**: the selected app's artwork, title, publisher, version, install size, saves size, play time, Play/Stop, its folders, the last log and crash backtrace, and a "Copy problem report" for bug reports.
- **Install** from a package file (`.appx`, `.msix`, `.appxbundle`, `.msixbundle`), an unpacked package folder, an **ISO** (mounted without root; its installer runs in a prefix of its own under `~/Games/<game>`, and what it installed is found from new package folders or its shortcuts, skipping uninstallers), or from **games already on this PC** (Lutris prefixes, `~/Games/UWP`). Drag and drop works too.
- **Versions**: several versions of one app (Minecraft, say) side by side, each its own library entry with **its own prefix, saves, settings and logs**, set up once and ready to play. Installing a release of a game you already have asks whether to update one of its versions (keeping its saves) or add a new one. Versions kept apart the old way (switched between in the sidebar) are moved into versions of their own automatically.
- **File types and links**: the file types and links an app declares (Minecraft's `.mcpack`/`.mcworld` files and `minecraft://` links, say) open in it from your file manager and browser. File types your desktop already knows are never taken without asking. Settings lists each one with the version that opens it, and can turn this off. The desktop is only touched when something changed, so starting is quick on KDE too. Needs wine-uwp 11.23-uwp9 or later.
- **Per-app options**, per version: the runner (the default, or another one), windowed mode, frame rate, offline (the app is told there's no connection), blocking the network (nothing beyond this computer is reachable), MangoHud, GameMode, your own environment variables, and extra add-ons (DLC) on top of the ones wine-uwp's defaults for the app list. They live in the app's settings file in `~/.local/share/wine-uwp/apps/`, read before every start, so menu launchers and Steam use them too.
- **Missing frameworks**: the set-up downloads the public ones (VC++ runtime, .NET Native 2.2, WinUI 2.8). What only a Windows PC has is named on the app with an import button (`mrt100.dll` too with wine-uwp before 11.23-uwp12, whose Wine has its own).
- **Launchers and Steam**: a menu and desktop launcher per app, and **Add to Steam** as a non-Steam game with the app's artwork (for Big Picture and Steam Deck-style use; the native Steam, closed while adding).
- **Export as standalone**: copies a game (or one version of it), with or without its saves and settings and with the network blocked or not, into a folder that runs without Pogue or wine-uwp installed, for moving it to another computer or keeping a copy apart. The folder holds `start.sh`, `game.conf` (its options, add-ons and fixes, in one file you can edit), the game's icon, `prefix/` (only this game: its files, the frameworks it uses, its saves and settings) and `wine-uwp/` (the runner the game uses, with its licences; a game set to the 64-bit-only or the standard runner carries no Wine Gecko). Wine's 32-bit side (about 1.5 GB) is left out when the game has no 32-bit programs. Nothing in it is a symlink, and it carries nothing about your computer: Documents and the like are empty folders, the Windows user is `player` (`WINE_USER` in game.conf) whoever runs it, and what Wine writes into the registry about the computer it runs on (its font list with your home folder's paths, the user and host name) is taken out at export and again by `start.sh` before and after each run. In game.conf, `OFFLINE=1` only tells the game there's no connection; `BLOCK_NET=1` really cuts it off. Run `./start.sh` to play, `./start.sh --add-launcher` for a menu entry. The first start makes `prefix/dosdevices/`, Wine's drive letters, as symlinks (`c:` to the prefix's `drive_c`, `z:` to `/`): delete that folder before copying the game anywhere else (Wine makes it again on the next start). The other computer needs a Vulkan driver and a 2025-or-newer distribution; play time isn't counted outside Pogue.
- **Export to .appx**: packs a game (or one version of it) back into one unsigned `.appx`, laid out as MakeAppx makes them, with the frameworks it uses (VC++ runtime, .NET Native, WinUI) and `mrt100.dll` inside in `redist/`, so it sets up again with no downloads.
- **Keyboard and controller**: everything works without a mouse. The arrows, Page Up/Down, Home and End move through the library, Enter plays, Space or Shift+F10 opens the game menu, typing or Ctrl+F searches, and Ctrl with − and + (or the mouse wheel) makes the grid's cards smaller or larger, Ctrl+0 their usual size (also the buttons and slider beside the search). A controller (read from the system's joystick devices, only while the window has the focus) moves with the D-pad or left stick, A chooses, B goes back, X, Y or Start open the game menu, Select switches fullscreen, and the shoulder buttons (or triggers) make the cards smaller or larger. The **game menu** holds everything the sidebar does, and is the right-click menu too.
- **Fullscreen**: a button at the top right (or F11). While Pogue is fullscreen, games started from it start fullscreen too (a setting); it stays behind a running game and comes back to the front when the game closes, or minimises instead if you choose that in Settings.
- **Uninstall**: removes what was made for the app (its links in the prefix, the copy unpacked from a package file, its launchers); its saves only if you tick it, and the game's own install prefix only if you tick that too (never the shared one).
- **Light and dark**: it follows the desktop, or a choice in Settings. Each game takes its colour from its logo: the library's background fades from the selected game's colour, with its artwork softly blurred behind (it can be turned off), and cards and rows carry a hint of their own. The wine-uwp version of the default runner shows at the bottom right.

## Command line

```
wine-uwp-gui [FILE...]           open the library; package files, folders and ISOs given are offered for install
wine-uwp-gui --run PACKAGE-NAME  start an app set up with wine-uwp, keeping its play time (or a game from
                                 elsewhere by its id: steam:<appid>, lutris:<slug>, heroic:…, bottles:…, win:<id>)
             [--open FILE|LINK]  ... and pass it a file or link to open
wine-uwp-gui --install-self      add Pogue to the applications menu and open package files with it
wine-uwp-gui --uninstall-self    remove it from the menu again (games and wine-uwp stay)
wine-uwp-gui --update-wine-uwp   install or update the wine-uwp runners now, in the terminal
wine-uwp-gui --export PACKAGE-NAME[@VERSION] FOLDER [--no-saves] [--block-net | --allow-net]
                                 export an app as standalone into FOLDER/<title>/
wine-uwp-gui --export-appx PACKAGE-NAME[@VERSION] FILE.appx [--no-frameworks]
                                 pack an app into an .appx, with its frameworks in redist/ unless told not to
```

Launchers and Steam shortcuts run `wine-uwp-gui --run <package>`, so play time counts however a game is started. If a game fails to start from a launcher, a small window says why and opens its log.

## Where things are

| Path | What |
|---|---|
| `~/.local/share/wine-uwp-gui/bin/wine-uwp-gui` | the installed binary |
| `~/.local/share/wine-uwp-gui/runners/` | the wine-uwp runners: `normal/`, `gecko/`, `64only/` (each with its release in `INSTALLED_TAG`), and `dev/` staged from a checkout of your own |
| `~/.local/share/wine-uwp-gui/play/` | play time, per app version (and per game from elsewhere) |
| `~/.local/share/wine-uwp-gui/windows/` | the Windows games set up here: one `<id>.json` each, with its icon |
| `~/.local/share/wine-uwp-gui/logs/` | the logs of Windows games and other launchers' games started from here |
| `~/.local/share/wine-uwp-gui/state.json`, `~/.config/wine-uwp-gui/settings.json` | its state and settings |
| `~/.local/share/wine-uwp/` | wine-uwp's own data: the prefix, saves, logs, frameworks, and each app's record (`apps/<package>.source`) and settings (`apps/<package>.env`). The formats are wine-uwp's own, so its command-line scripts and Lutris or Heroic with the runner see the same apps and frameworks |

To use a wine-uwp of your own for every game instead of the downloaded runners, choose its folder in Settings, or set `WINE_UWP_DIR`: a runner folder (`bin/wine` and `share/wine/uwp`), or a wine-uwp checkout with its own build (`build/wine-root`, `scripts/`). A checkout's build is made into a runner by its own `scripts/make-runner.sh` (in `runners/dev/`, again whenever the build is newer), and its `scripts/uwptool.py` and `apps/` are used straight from the checkout. It is never updated by Pogue. The runners come with wine-uwp 11.23-uwp12 and later.

Coming from an older version (from when it was called UWP Launcher), which kept a copy of wine-uwp's full release and scripts in `~/.local/share/wine-uwp-gui/wine-uwp/`: the first start downloads the standard runner and removes that copy. The prefix, your games, saves and settings stay where they are, so nothing is set up again.

## Licence

GPL 3.0 or later ([LICENSE](LICENSE)). Pogue contains no Microsoft software, doesn't download apps and doesn't bypass licensing: you need to own what you install.

Its typeface, [Inter](https://github.com/rsms/inter) (in `fonts/`, built into the program), is © The Inter Project Authors, under the SIL Open Font License 1.1 ([fonts/OFL.txt](fonts/OFL.txt)).
