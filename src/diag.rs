//! What a crash report carries besides its text (crash_report.rs): the system (graphics drivers, the desktop session,
//! the machine, controllers), the game (how its last run ended, its last good run, the runner, its settings in Pogue,
//! its package, the folders it's in) and its files (checked against the package's block map, and listed with their
//! sizes and SHA-256), and its whole log, compressed. The user's home folder and name are taken out of everything.
use crate::apps::App;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// ----------------------------------------------------------------------------------------------------- the home folder

/// Text with the user's home folder written `~` and their name (in Wine's C:\users\<name>) `<user>`.
pub fn scrub(s: &str) -> String {
    let home = crate::paths::home().to_string_lossy().trim_end_matches('/').to_string();
    let user = std::env::var("USER").ok().filter(|u| u.len() > 1)
        .or_else(|| Path::new(&home).file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default();
    scrub_with(s, &home, &user)
}

fn scrub_with(s: &str, home: &str, user: &str) -> String {
    let mut out = s.to_string();
    if home.len() > 1 {
        let back = home.replace('/', "\\");
        for (from, to) in [(home.to_string(), "~".to_string()), (back.clone(), "~".into()), (back.replace('\\', "\\\\"), "~".into())] {
            out = out.replace(&from, &to);
        }
    }
    if !user.is_empty() {
        for sep in ["\\", "\\\\", "/"] {
            for u in [user.to_string(), user.to_lowercase()] {
                // (removable disks are mounted under the player's name)
                for users in ["users", "Users", "media"] {
                    out = out.replace(&format!("{users}{sep}{u}"), &format!("{users}{sep}<user>"));
                }
            }
        }
    }
    out
}

fn scrub_path(p: &Path) -> String {
    scrub(&p.to_string_lossy())
}

// ------------------------------------------------------------------------------------------------------------ system

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
}

/// Whether Wine can open windows: wine-pogue draws through X11, so a Wayland session needs Xwayland. The X display
/// (DISPLAY), and whether the Xwayland program is installed, for problem reports.
pub fn x11_display() -> (bool, String) {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let xwayland = ["/usr/bin/Xwayland", "/usr/local/bin/Xwayland"].iter().any(|p| std::path::Path::new(p).exists())
        || std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("Xwayland").exists()));
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let ok = !display.is_empty();
    let text = match (ok, wayland, xwayland) {
        (true, true, _) => format!("{display} (Xwayland)"),
        (true, false, _) => display,
        (false, _, true) => "none (Xwayland is installed but not running)".to_string(),
        (false, _, false) => "none (Xwayland is not installed)".to_string(),
    };
    (ok, text)
}

/// The OS's name (PRETTY_NAME).
pub fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release").ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|s| s.trim_matches('"').to_string())))
        .unwrap_or_default()
}

/// Each GPU vulkaninfo lists: its name, type, vendor, driver and Vulkan version.
pub fn gpus() -> Vec<BTreeMap<String, String>> {
    let Some(text) = output("vulkaninfo", &["--summary"]) else { return Vec::new() };
    let mut out: Vec<BTreeMap<String, String>> = Vec::new();
    let mut in_devices = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("Devices:") {
            in_devices = true;
            continue;
        }
        if !in_devices {
            continue;
        }
        if t.starts_with("GPU") && t.ends_with(':') {
            out.push(BTreeMap::new());
        } else if let (Some(gpu), Some((k, v))) = (out.last_mut(), t.split_once('=')) {
            let k = k.trim();
            let keep = ["deviceName", "deviceType", "vendorID", "deviceID", "driverID", "driverName", "driverInfo", "driverVersion", "apiVersion"];
            if keep.contains(&k) {
                let v = v.trim().trim_start_matches("PHYSICAL_DEVICE_TYPE_").trim_start_matches("DRIVER_ID_");
                gpu.insert(k.to_string(), v.to_string());
            }
        }
    }
    // llvmpipe (Mesa's software renderer) is listed on every machine: only worth saying when it's all there is
    if out.iter().any(|g| g.get("deviceType").map(|t| t != "CPU").unwrap_or(true)) {
        out.retain(|g| g.get("deviceType").map(|t| t != "CPU").unwrap_or(true));
    }
    out
}

/// A GPU's driver for people: "Mesa 26.2.4", "NVIDIA 620.73.04".
pub fn driver_of(g: &BTreeMap<String, String>) -> String {
    let name = g.get("driverName").cloned().unwrap_or_default();
    let info = g.get("driverInfo").cloned().unwrap_or_default();
    match (name.is_empty(), info.is_empty()) {
        (_, true) => name,
        (true, _) => info,
        _ if info.contains("Mesa") => format!("{name} ({info})"),
        _ => format!("{name} {info}"),
    }
}

/// The display controllers lspci lists (when vulkaninfo isn't installed, or for the ones without a Vulkan driver).
fn lspci() -> Vec<String> {
    output("lspci", &[]).map(|t| t.lines().filter(|l| l.contains("VGA") || l.contains("3D controller") || l.contains("Display controller"))
        .map(|l| l.split_once(' ').map(|(_, r)| r).unwrap_or(l).to_string()).collect()).unwrap_or_default()
}

/// Game controllers the kernel sees: input devices with a gamepad's south button (A).
pub fn controllers() -> Vec<Value> {
    let text = read("/proc/bus/input/devices");
    let mut out = Vec::new();
    for dev in text.split("\n\n") {
        let mut name = String::new();
        let mut ids = String::new();
        let mut keys: Vec<u64> = Vec::new();
        let mut virt = false;
        for l in dev.lines() {
            if let Some(n) = l.strip_prefix("N: Name=") {
                name = n.trim_matches('"').to_string();
            } else if let Some(i) = l.strip_prefix("I: ") {
                let f: BTreeMap<&str, &str> = i.split_whitespace().filter_map(|p| p.split_once('=')).collect();
                ids = format!("{}:{} (bus {})", f.get("Vendor").unwrap_or(&""), f.get("Product").unwrap_or(&""), f.get("Bus").unwrap_or(&""));
            } else if let Some(k) = l.strip_prefix("B: KEY=") {
                // 64-bit words, the highest first
                keys = k.split_whitespace().rev().map(|w| u64::from_str_radix(w, 16).unwrap_or(0)).collect();
            } else if let Some(s) = l.strip_prefix("S: Sysfs=") {
                virt = s.contains("/virtual/");
            }
        }
        let has = |code: usize| keys.get(code / 64).map(|w| w >> (code % 64) & 1 == 1).unwrap_or(false);
        if has(0x130) && !name.is_empty() {
            out.push(json!({ "name": name, "ids": ids, "virtual": virt }));
        }
    }
    out
}

fn meminfo() -> BTreeMap<String, u64> {
    read("/proc/meminfo").lines().filter_map(|l| {
        let (k, v) = l.split_once(':')?;
        Some((k.to_string(), v.split_whitespace().next()?.parse::<u64>().ok()? / 1024))
    }).collect()
}

fn virtual_machine() -> String {
    if let Some(v) = output("systemd-detect-virt", &[]) {
        return v.trim().to_string();
    }
    let p = read("/sys/class/dmi/id/product_name").to_lowercase();
    ["virtualbox", "vmware", "kvm", "qemu", "hyper-v", "virtual machine"].iter().find(|v| p.contains(*v)).map(|v| v.to_string())
        .unwrap_or_else(|| "none".into())
}

/// What kind of computer this is: a handheld (named when it's one we know), a laptop, a desktop ... From the firmware's
/// (DMI) names and chassis type.
pub fn device() -> Value {
    let vendor = read("/sys/class/dmi/id/sys_vendor");
    let product = read("/sys/class/dmi/id/product_name");
    let family = read("/sys/class/dmi/id/product_family");
    let version = read("/sys/class/dmi/id/product_version");
    let board = read("/sys/class/dmi/id/board_name");
    let chassis: u32 = read("/sys/class/dmi/id/chassis_type").parse().unwrap_or(0);
    let all = format!("{vendor} {product} {family} {version} {board}").to_lowercase();
    let handheld = match () {
        _ if product == "Jupiter" => Some("Steam Deck (LCD)"),
        _ if product == "Galileo" => Some("Steam Deck (OLED)"),
        _ if all.contains("rc72la") || all.contains("ally x") => Some("ROG Ally X"),
        _ if all.contains("rc71l") || all.contains("rog ally") => Some("ROG Ally"),
        _ if all.contains("legion go s") => Some("Legion Go S"),
        _ if all.contains("legion go") || product == "83E1" => Some("Legion Go"),
        _ if all.contains("claw") && vendor.to_lowercase().contains("micro-star") => Some("MSI Claw"),
        _ if vendor.to_lowercase().starts_with("aya") => Some("AYANEO"),
        _ if vendor == "GPD" => Some("GPD"),
        _ if vendor.to_lowercase().contains("one-netbook") || all.contains("onexplayer") => Some("OneXPlayer"),
        _ if all.contains("zotac gaming zone") => Some("ZOTAC Zone"),
        _ => None,
    };
    let kind = match (handheld, chassis) {
        (Some(_), _) => "handheld",
        (_, 8 | 9 | 10 | 14) => "laptop",
        (_, 30 | 31 | 32) => "tablet",
        (_, 3..=7 | 15 | 16 | 24) => "desktop",
        (_, 13) => "all-in-one",
        (_, 35 | 36) => "mini PC",
        _ if virtual_machine() != "none" => "virtual machine",
        _ => "unknown",
    };
    json!({ "kind": kind, "handheld": handheld, "vendor": vendor, "product": product, "family": family, "chassis_type": chassis })
}

/// The screens X sees (Pogue's window is on X, Xwayland in a Wayland session): each connected output's mode, refresh
/// rate and whether it is the primary one.
pub fn screens() -> Vec<Value> {
    let Some(text) = output("xrandr", &["--current"]) else { return Vec::new() };
    let mut out: Vec<Value> = Vec::new();
    for line in text.lines() {
        if !line.starts_with(' ') {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.get(1) == Some(&"connected") {
                let primary = f.get(2) == Some(&"primary");
                let geometry = f.iter().find(|w| w.contains('x') && w.contains('+')).map(|g| g.split('+').next().unwrap_or("").to_string());
                let mm: Vec<&str> = f.iter().filter(|w| w.ends_with("mm")).copied().collect();
                out.push(json!({ "output": f[0], "primary": primary, "size": geometry, "physical": mm.join(" x "), "refresh": Value::Null }));
            }
        } else if let Some(last) = out.last_mut() {
            // the mode in use is marked '*'
            if last["refresh"].is_null() {
                if let Some(rate) = line.split_whitespace().find(|w| w.contains('*')) {
                    last["refresh"] = json!(rate.trim_end_matches(['*', '+']).parse::<f32>().ok());
                }
            }
        }
    }
    out
}

/// The display scaling the desktop applies, for problem reports: Xft.dpi, GNOME's and KDE's scale settings, and the
/// lines of xdpyinfo that give the X screen's size and resolution and whether DRI3 is there.
pub fn display_scale() -> Value {
    let xft = output("xrdb", &["-query"]).and_then(|t| t.lines().find_map(|l| l.strip_prefix("Xft.dpi:").map(|v| v.trim().to_string())));
    let gs = |key: &str| output("gsettings", &["get", "org.gnome.desktop.interface", key]).map(|v| v.trim().to_string());
    let xdpyinfo = output("xdpyinfo", &[]).map(|t| {
        t.lines().map(str::trim).filter(|l| l.starts_with("dimensions:") || l.starts_with("resolution:") || l.contains("DRI3") || l.contains("Present"))
            .collect::<Vec<_>>().join("; ")
    });
    json!({
        "xft_dpi": xft,
        "gnome_scaling_factor": gs("scaling-factor"),
        "gnome_text_scaling_factor": gs("text-scaling-factor"),
        "gdk_scale": env("GDK_SCALE"), "gdk_dpi_scale": env("GDK_DPI_SCALE"), "qt_scale_factor": env("QT_SCALE_FACTOR"),
        "kde_scale": env("KDE_SCALE"),
        "xdpyinfo": xdpyinfo,
    })
}

/// The first line a program prints for --version (on stdout or stderr), or None when it isn't installed.
fn version_of(cmd: &str, arg: &str) -> Option<String> {
    let o = Command::new(cmd).arg(arg).stdin(Stdio::null()).output().ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    // without terminal colours (gamescope's), the first line with a version number in it
    let plain: String = {
        let mut out = String::new();
        let mut esc = false;
        for c in text.chars() {
            match (esc, c) {
                (false, '\u{1b}') => esc = true,
                (true, c) if c.is_ascii_alphabetic() => esc = false,
                (true, _) => {}
                (false, c) => out.push(c),
            }
        }
        out
    };
    plain.lines().map(str::trim).find(|l| l.chars().any(|c| c.is_ascii_digit()))
        .map(|l| l.rsplit("] ").next().unwrap_or(l).trim().chars().take(120).collect())
}

/// An ARM64 processor, whose /proc/cpuinfo has only numbers: lscpu's name for it, or the kind of computer alone.
fn arm_cpu() -> String {
    let names = Command::new("lscpu").env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.trim().strip_prefix("Model name:").map(|n| n.trim().to_string()))
            .filter(|n| !n.is_empty() && n != "-").collect::<Vec<_>>()).unwrap_or_default();
    format!("{} {}", crate::arch::Arch::HERE.label(), names.join(" + ")).trim().to_string()
}

/// A shared library's version from the file its soname points to ("libSDL2-2.0.so.0" -> "2.32.10" ...).
fn library_version(soname: &str) -> Option<String> {
    let kind = match crate::arch::Arch::HERE { crate::arch::Arch::X86_64 => "x86-64", crate::arch::Arch::Aarch64 => "AArch64" };
    let text = output("ldconfig", &["-p"]).or_else(|| output("/sbin/ldconfig", &["-p"]))?;
    let path = text.lines().filter(|l| l.contains(soname) && l.contains(kind)).find_map(|l| l.split("=> ").nth(1))?.trim().to_string();
    let real = std::fs::canonicalize(&path).ok()?;
    let name = real.file_name()?.to_string_lossy().to_string();
    Some(name.split(".so.").nth(1).unwrap_or(&name).to_string())
}

/// The versions of what games depend on: the kernel, the graphics drivers, Vulkan, Xwayland, gamescope, PipeWire, SDL,
/// glibc, the desktop, MangoHud, GameMode, umu.
pub fn versions() -> Value {
    let vulkan = output("vulkaninfo", &["--summary"]).and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("Vulkan Instance Version:").map(|v| v.trim().to_string())));
    let mesa = gpus().iter().filter_map(|g| g.get("driverInfo")).find(|i| i.contains("Mesa")).cloned();
    json!({
        "kernel": read("/proc/sys/kernel/osrelease"),
        "mesa": mesa,
        "nvidia": read("/proc/driver/nvidia/version").lines().next().map(|l| l.split("  ").filter(|p| !p.trim().is_empty()).nth(1).unwrap_or(l).trim().to_string()),
        "vulkan_loader": vulkan,
        "xwayland": version_of("Xwayland", "-version"),
        "xwayland_installed": x11_display().1 != "none (Xwayland is not installed)" || Path::new("/usr/bin/Xwayland").exists(),
        "gamescope": version_of("gamescope", "--version"),
        "pipewire": version_of("pipewire", "--version"),
        "pulseaudio": version_of("pactl", "--version"),
        "sdl2": library_version("libSDL2-2.0.so.0"),
        "sdl3": library_version("libSDL3.so.0"),
        "glibc": version_of("ldd", "--version"),
        "plasma": version_of("plasmashell", "--version"),
        "gnome": version_of("gnome-shell", "--version"),
        "mangohud": version_of("mangohud", "--version"),
        "gamemode": version_of("gamemoded", "--version"),
        "umu": version_of("umu-run", "--version"),
        "steam": Path::new(&format!("{}/.steam/root", crate::paths::home().display())).exists(),
    })
}

/// /etc/os-release in full: NAME, VERSION_ID, ID_LIKE, VARIANT, BUILD_ID (SteamOS's image) ...
pub fn os_release() -> Value {
    let mut m = serde_json::Map::new();
    for l in std::fs::read_to_string("/etc/os-release").unwrap_or_default().lines() {
        if let Some((k, v)) = l.split_once('=') {
            if !k.ends_with("_URL") {
                m.insert(k.to_string(), json!(v.trim_matches('"')));
            }
        }
    }
    Value::Object(m)
}

/// The system's languages (LANGUAGE, LANG, LC_MESSAGES) and Pogue's own (Settings, or the system's).
pub fn languages() -> Value {
    json!({
        "lang": env("LANG"), "language": env("LANGUAGE"), "lc_messages": env("LC_MESSAGES"),
        "system": crate::i18n::os_language(),
        "pogue": crate::i18n::current().code,
        "pogue_setting": crate::settings::Settings::load().language,
    })
}

/// The system: the OS, the machine, the graphics drivers, the desktop session, controllers.
pub fn system() -> Value {
    let gpus = gpus();
    let mem = meminfo();
    let cpu = read("/proc/cpuinfo").lines().find_map(|l| l.strip_prefix("model name").and_then(|r| r.split_once(':')).map(|(_, v)| v.trim().to_string()))
        .unwrap_or_else(arm_cpu);
    let product = format!("{} {}", read("/sys/class/dmi/id/sys_vendor"), read("/sys/class/dmi/id/product_name")).trim().to_string();
    // the library window runs on XWayland and keeps the Wayland display aside (main.rs): the session is Wayland still
    let wayland = !env("WAYLAND_DISPLAY").is_empty() || !env("UWP_GUI_SAVED_WAYLAND_DISPLAY").is_empty();
    let timezone = std::fs::read_link("/etc/localtime").ok().map(|p| p.to_string_lossy().split("zoneinfo/").last().unwrap_or("").to_string())
        .filter(|s| !s.is_empty()).unwrap_or_else(|| read("/etc/timezone"));
    let locale = [env("LC_ALL"), env("LANG")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    json!({
        "os": os_name(),
        "kernel": read("/proc/sys/kernel/osrelease"),
        "machine": product,
        "virtual_machine": virtual_machine(),
        "cpu": cpu,
        "cores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "ram_mb": mem.get("MemTotal"),
        "ram_available_mb": mem.get("MemAvailable"),
        "swap_mb": mem.get("SwapTotal"),
        "gpus": gpus,
        "display_controllers": lspci(),
        "nvidia_kernel_driver": read("/proc/driver/nvidia/version").lines().next().unwrap_or("").to_string(),
        "session_type": env("XDG_SESSION_TYPE"),
        "wayland": wayland,
        "x11": !env("DISPLAY").is_empty(),
        "desktop": env("XDG_CURRENT_DESKTOP"),
        "desktop_session": env("DESKTOP_SESSION"),
        "gamescope": !env("GAMESCOPE_WAYLAND_DISPLAY").is_empty() || env("XDG_CURRENT_DESKTOP").eq_ignore_ascii_case("gamescope"),
        "steam_deck": env("SteamDeck") == "1" || ["Jupiter", "Galileo"].contains(&read("/sys/class/dmi/id/product_name").as_str()),
        "flatpak": Path::new("/.flatpak-info").exists(),
        "locale": locale,
        "timezone": timezone,
        "controllers": controllers(),
        "device": device(),
        "screens": screens(),
        "display_scale": display_scale(),
        "versions": versions(),
        "os_release": os_release(),
        "languages": languages(),
        "x11_display": x11_display().1,
    })
}

// -------------------------------------------------------------------------------------------------------------- game

/// A file system's options, without those that say whose it is or where it comes from (a share's user, a server's address).
fn plain_options(all: &str) -> String {
    all.split(',').filter(|o| o.split_once('=').is_none_or(|(k, _)| ["vers", "compress", "errors"].contains(&k))).collect::<Vec<_>>().join(",")
}

/// The first `head` and the last `tail` bytes of a file (all of them in the first when it is no longer than both), and its size.
pub fn read_ends(p: &Path, head: usize, tail: usize) -> std::io::Result<(Vec<u8>, Option<Vec<u8>>, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = crate::play::open_log(p)?;
    let size = f.metadata()?.len();
    let most = (head + tail) as u64;
    let mut a = Vec::new();
    f.by_ref().take(if size > most { head as u64 } else { most }).read_to_end(&mut a)?;
    if size <= most {
        return Ok((a, None, size));
    }
    let mut b = Vec::new();
    f.seek(SeekFrom::Start(size - tail as u64))?;
    f.take(tail as u64).read_to_end(&mut b)?;
    Ok((a, Some(b), size))
}

/// The filesystem `p` is on: its type, mount options and free space.
pub fn folder(p: &Path) -> Value {
    let real = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut best: Option<(usize, Value)> = None;
    for line in read("/proc/self/mountinfo").lines() {
        let (left, right) = match line.split_once(" - ") { Some(x) => x, None => continue };
        let l: Vec<&str> = left.split_whitespace().collect();
        let r: Vec<&str> = right.split_whitespace().collect();
        if l.len() < 6 || r.len() < 3 {
            continue;
        }
        let mount = l[4].replace("\\040", " ");
        if real.starts_with(&mount) && best.as_ref().map(|(n, _)| mount.len() >= *n).unwrap_or(true) {
            best = Some((mount.len(), json!({ "fs": r[0], "mount_options": l[5], "fs_options": plain_options(r[2]) })));
        }
    }
    let mut v = best.map(|(_, v)| v).unwrap_or_else(|| json!({}));
    if let Ok(c) = std::ffi::CString::new(real.to_string_lossy().as_bytes()) {
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0 {
            v["free_mb"] = json!(st.f_bavail as u64 * st.f_frsize as u64 / 1048576);
            v["size_mb"] = json!(st.f_blocks as u64 * st.f_frsize as u64 / 1048576);
        }
    }
    v["path"] = json!(scrub_path(p));
    v["exists"] = json!(p.exists());
    v
}

fn env_names(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.trim().trim_start_matches("export ").split_once('=').map(|(k, _)| k.trim().to_string()))
        .filter(|k| !k.is_empty() && !k.starts_with('#')).collect()
}

fn runner(rt: &crate::runtime::Runtime) -> Value {
    json!({
        "kind": rt.kind.map(|k| k.key()).unwrap_or("own folder"),
        "version": rt.wine_version().unwrap_or_default(),
        "folder": scrub_path(&rt.dir),
        "checkout": rt.dev.is_some(),
        "web": rt.has_web(),
        "has_32bit": rt.has_32bit(),
    })
}

/// The app's manifest: its identity, the Windows it was made for, what it depends on, and whether the frameworks are here.
fn package(app: &App) -> Value {
    let Some(xml) = crate::assoc::manifest_xml(app).map(|x| crate::manifest::strip_comments(&x)) else { return json!({ "manifest": false }) };
    let attr = |tag: &str, a: &str| crate::util::xml_attr(&xml, tag, a).unwrap_or_default();
    let frameworks = crate::paths::uwp_data().join("frameworks");
    let have: Vec<String> = std::fs::read_dir(&frameworks).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    let mut deps = Vec::new();
    let mut rest = xml.as_str();
    while let Some(i) = rest.find("<PackageDependency") {
        rest = &rest[i..];
        let end = rest.find('>').unwrap_or(rest.len());
        let el = &rest[..end];
        let get = |a: &str| el.split(&format!("{a}=\"")).nth(1).and_then(|r| r.split('"').next()).unwrap_or("").to_string();
        let name = get("Name");
        let here: Vec<&String> = have.iter().filter(|h| h.starts_with(&name)).collect();
        deps.push(json!({ "name": name, "min_version": get("MinVersion"), "installed": here }));
        rest = &rest[end..];
    }
    let dir = app.source.clone().unwrap_or_else(|| app.app_dir.clone());
    json!({
        "manifest": true,
        "name": attr("Identity", "Name"),
        "version": attr("Identity", "Version"),
        "architecture": attr("Identity", "ProcessorArchitecture"),
        "publisher": attr("Identity", "Publisher"),
        "target": attr("TargetDeviceFamily", "Name"),
        "min_windows": attr("TargetDeviceFamily", "MinVersion"),
        "max_tested": attr("TargetDeviceFamily", "MaxVersionTested"),
        "executable": attr("Application", "Executable"),
        "entry_point": attr("Application", "EntryPoint"),
        "dependencies": deps,
        "signature": dir.join("AppxSignature.p7x").exists(),
        "block_map": dir.join("AppxBlockMap.xml").exists(),
        "kept_as_version": app.slot,
    })
}

/// The game: how its last run ended, its last good run, the runner, its settings in Pogue, its package and folders.
pub fn game(app: &App) -> Value {
    let settings = crate::settings::Settings::load();
    let rec = crate::play::record(&app.play_key());
    let signal = rec.last_exit.filter(|e| *e > 128 && *e < 160).map(|e| e - 128);
    let last_run = json!({
        "exit": rec.last_exit,
        "signal": signal,
        "seconds": rec.last_seconds,
        "backtrace": rec.last_crash.as_ref().map(|c| c.exists()).unwrap_or(false),
        "stopped": rec.last_stopped,
        "error": rec.last_error.as_deref().map(|e| scrub(&crate::i18n::to_english(e))),
        "sessions": rec.sessions,
        "play_seconds": rec.seconds,
    });
    let mut v = json!({
        "id": crate::settings::State::load().game_ids.get(&app.id()).cloned().unwrap_or_default(),
        "last_run": last_run,
        "last_good": rec.last_good,
    });
    match &app.other {
        None => {
            let o = crate::apps::AppOptions::load_with_defaults(&app.settings_file, false, false);
            v["kind"] = json!("uwp");
            v["runner"] = runner(&crate::play::runner_for(&settings, app));
            v["settings"] = uwp_settings(app, &o);
            v["package"] = package(app);
            v["folder"] = folder(app.source.as_deref().unwrap_or(&app.app_dir));
            v["prefix"] = folder(&app.prefix);
        }
        Some(g) => {
            v["kind"] = json!(g.label());
            if let Some(w) = g.is_windows().then(|| crate::wingames::load(g.native_id())).flatten() {
                v["runner"] = match crate::runners::effective(&w) {
                    crate::wingames::Runner::Umu => json!({ "kind": "umu-run (Proton)" }),
                    crate::wingames::Runner::Other(f) => json!({ "kind": f.name(), "version": f.version() }),
                    crate::wingames::Runner::WinePogue | crate::wingames::Runner::Default => runner(&crate::runtime::Runtime::current(&settings)),
                };
                v["settings"] = json!({
                    "mangohud": w.mangohud, "gamemode": w.gamemode, "dxvk_hud": w.dxvk_hud, "env": env_names(&w.env),
                    "program": scrub_path(&w.exe), "arguments": scrub(&w.args), "workdir": w.workdir.as_deref().map(scrub_path),
                    "type": w.kind().label(), "program_type": format!("{:?}", crate::peicon::kind(&w.exe)),
                });
                v["prefix"] = folder(&w.prefix);
                if let Some(f) = crate::runners::chosen(&w).or_else(|| crate::runners::effective(&w).family()) {
                    v["chosen_runner"] = json!(f.name());
                    v["runner_prefix"] = folder(&crate::runners::prefix::runs_in(&w));
                }
            }
            if g.source == crate::others::Source::Android {
                v["runner"] = json!({ "kind": "waydroid-pogue", "version": crate::android::version(), "parts": crate::android::parts() });
                v["settings"] = json!({ "options": crate::android::Options::load(g.native_id()) });
            }
            if let Some(c) = crate::consoles::Console::of(g.source) {
                v["runner"] = json!({ "kind": c.runner().program(), "version": c.version() });
                let o = crate::consoles::Options::load(c, g.native_id());
                v["settings"] = console_settings(c, g.native_id(), &o, &settings);
            }
            if let Some(d) = &g.dir {
                v["folder"] = folder(d);
            }
        }
    }
    v
}

/// A console game's settings, as reports carry them: the switches, patches and settings in force, everything chosen for
/// the game (`options`) and what the list of known games says of its patches.
fn console_settings(c: crate::consoles::Console, id: &str, o: &crate::consoles::Options, s: &crate::settings::Settings) -> Value {
    // (whatever was typed or read from a file in them)
    let scrubbed = |v: Value| serde_json::from_str(&scrub(&v.to_string())).unwrap_or(Value::Null);
    scrubbed(json!({
        "windowed": o.windowed,
        "patches": o.patches,
        "set": c.runner().settings(&c.in_force(o, c.setting_size(s), None)),
        "options": o,
        "listed_patches": crate::knownapps::listed_patches(&crate::knownapps::load(), c, id),
    }))
}

/// A Store app's settings in Pogue, as reports carry them (environment variables by name only).
pub fn uwp_settings(app: &App, o: &crate::apps::AppOptions) -> Value {
    json!({
        "windowed": o.windowed, "mangohud": o.mangohud, "gamemode": o.gamemode, "dxvk_hud": o.dxvk_hud,
        "offline": o.offline, "net": o.net.map(crate::netlimit::Net::key), "block_net": o.block_net(), "block_ads": o.block_ads, "runner": o.runner.map(|k| k.key()), "exe": o.exe, "pointer": o.pointer.key(),
        "env": env_names(&o.extra), "addons_added": o.dlc.lines().filter(|l| !l.trim().is_empty()).count(),
        "addons_off": o.dlc_off.len(), "own_prefix": app.own_prefix,
    })
}

/// The name the player gave the game in Pogue ("" when they kept its own).
pub fn custom_title(app: &App) -> String {
    crate::settings::State::load().renamed.get(&app.name).cloned().unwrap_or_default()
}

/// The program the game starts (a Store app's chosen or manifest program; a Windows, 3.x or DOS game's program).
pub fn main_program(app: &App) -> Option<PathBuf> {
    match &app.other {
        None => {
            let o = crate::apps::AppOptions::load_with_defaults(&app.settings_file, false, false);
            let exe = o.exe.filter(|e| !e.trim().is_empty()).or_else(|| {
                let xml = std::fs::read_to_string(app.app_dir.join("AppxManifest.xml")).ok()?;
                crate::util::xml_attr(&crate::manifest::strip_comments(&xml), "Application", "Executable")
            })?;
            crate::util::find_case_insensitive(&app.app_dir, &exe.replace('\\', "/"))
        }
        Some(g) => g.is_windows().then(|| crate::wingames::load(g.native_id())).flatten().map(|w| w.exe),
    }
}

/// The game's program and its SHA-256, which says exactly which build of the game it is: `{name, size, sha256}`
/// (the name relative to the game's folder when it's inside it), or null when there's none to read.
pub fn program(app: &App) -> Value {
    let Some(exe) = main_program(app).filter(|p| p.is_file()) else { return Value::Null };
    let Some((sha, _)) = hash_file(&exe) else { return Value::Null };
    let root = match &app.other {
        None => Some(app.app_dir.clone()),
        Some(g) => g.dir.clone(),
    };
    let name = root.as_deref().and_then(|r| exe.strip_prefix(r).ok()).map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| scrub_path(&exe));
    json!({ "name": name, "size": exe.metadata().map(|m| m.len()).unwrap_or(0), "sha256": sha })
}

// ------------------------------------------------------------------------------------------------------------- files

const LISTED: [&str; 5] = ["dll", "exe", "winmd", "xml", "json"];
const MAX_LISTED: usize = 2000;
const MAX_HASHED: u64 = 2 << 30;
const MAX_NAMED: usize = 200;

/// A file the package's block map lists: its size, the SHA-256 of each 64 KB block, and whether those are of its
/// encrypted form (an .eappx's: only its size can be checked).
#[derive(Debug, PartialEq)]
struct Mapped {
    size: u64,
    blocks: Vec<String>,
    encrypted: bool,
}

/// The files the package's block map lists, by path (as Windows writes it, lowercased). Its elements may have a namespace
/// prefix (`<b2:File>`).
fn block_map(xml: &str) -> BTreeMap<String, Mapped> {
    let mut out = BTreeMap::new();
    let attr = |el: &str, a: &str| el.split(&format!(" {a}=\"")).nth(1).and_then(|r| r.split('"').next()).map(unescape);
    let mut current: Option<(String, Mapped)> = None;
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(end) = rest.find('>') else { break };
        let el = &rest[..end];
        rest = &rest[end + 1..];
        let closing = el.starts_with('/');
        let name = el.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let local = name.rsplit(':').next().unwrap_or(name);
        let el = format!(" {}", el.split_once(char::is_whitespace).map(|(_, r)| r).unwrap_or(""));
        match (local, closing) {
            ("File", false) => {
                if let Some((n, m)) = current.take() {
                    out.insert(n, m);
                }
                if let (Some(n), Some(size)) = (attr(&el, "Name"), attr(&el, "Size").and_then(|s| s.parse().ok())) {
                    let m = Mapped { size, blocks: Vec::new(), encrypted: attr(&el, "Encrypted").map(|e| e == "true").unwrap_or(false) };
                    current = Some((n.replace('/', "\\").to_lowercase(), m));
                }
            }
            ("File", true) => {
                if let Some((n, m)) = current.take() {
                    out.insert(n, m);
                }
            }
            ("Block", false) => {
                if let (Some((_, m)), Some(h)) = (current.as_mut(), attr(&el, "Hash")) {
                    m.blocks.push(h);
                }
            }
            _ => {}
        }
    }
    if let Some((n, m)) = current {
        out.insert(n, m);
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The whole file's SHA-256 (hex) and each 64 KB block's (base64, as block maps write them).
fn hash_file(p: &Path) -> Option<(String, Vec<String>)> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let mut whole = Sha256::new();
    let mut blocks = Vec::new();
    let mut buf = vec![0u8; 65536];
    loop {
        let mut n = 0;
        while n < buf.len() {
            match f.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(_) => return None,
            }
        }
        if n == 0 {
            break;
        }
        whole.update(&buf[..n]);
        blocks.push(base64(&Sha256::digest(&buf[..n])));
        if n < buf.len() {
            break;
        }
    }
    Some((hex(&whole.finalize()), blocks))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Every file under `dir` (not following links), as paths relative to it, Windows style.
fn walk(dir: &Path) -> Vec<(String, PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                let rel = p.strip_prefix(dir).unwrap_or(&p).to_string_lossy().replace('/', "\\");
                out.push((rel, p.clone(), e.metadata().map(|m| m.len()).unwrap_or(0)));
            }
            if out.len() > 200_000 {
                return out;
            }
        }
    }
    out.sort();
    out
}

/// The game's files: for a UWP app, checked against its block map (every file there, each one's size; the programs,
/// libraries and data files block by block), with what was changed, is missing or was added; and the programs,
/// libraries and data files listed with their sizes and SHA-256. Other launchers' games aren't looked at.
pub fn files(app: &App) -> Value {
    let dir = match &app.other {
        None => app.source.clone().unwrap_or_else(|| app.app_dir.clone()),
        Some(g) if g.is_windows() => match &g.dir {
            Some(d) => d.clone(),
            None => return json!({ "status": "not checked" }),
        },
        Some(_) => return json!({ "status": "not checked" }),
    };
    // a Windows game installed straight into a home folder or the root: far too much to look through
    if dir.components().count() <= 3 || dir == crate::paths::home() {
        return json!({ "status": "not checked", "root": scrub_path(&dir) });
    }
    let map = std::fs::read_to_string(dir.join("AppxBlockMap.xml")).ok().map(|x| block_map(&x));
    let all = walk(&dir);
    let present: HashSet<String> = all.iter().map(|(r, _, _)| r.to_lowercase()).collect();
    let (mut changed, mut added, mut list) = (Vec::new(), Vec::new(), Vec::new());
    let (mut hashed, mut truncated) = (0u64, false);
    for (rel, path, size) in &all {
        let lower = rel.to_lowercase();
        let listed = path.extension().map(|e| LISTED.iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false);
        let expected = map.as_ref().and_then(|m| m.get(&lower));
        // the package's own signature files aren't in its block map
        let own = ["appxblockmap.xml", "appxsignature.p7x", "[content_types].xml"].contains(&lower.as_str()) || lower.starts_with("appxmetadata\\");
        if let Some(Mapped { size: want, .. }) = expected {
            if want != size {
                changed.push(json!({ "name": rel, "why": format!("size {size}, the block map says {want}") }));
            }
        } else if map.is_some() && listed && !own {
            added.push(rel.clone());
        }
        if !listed {
            continue;
        }
        if list.len() >= MAX_LISTED || hashed + size > MAX_HASHED {
            truncated = true;
            continue;
        }
        hashed += size;
        let Some((sha, blocks)) = hash_file(path) else { continue };
        if let Some(m) = expected {
            if m.size == *size && !m.encrypted && !m.blocks.is_empty() && m.blocks != blocks {
                changed.push(json!({ "name": rel, "why": "its contents differ from the block map" }));
            }
        }
        list.push(json!({ "name": rel, "size": size, "sha256": sha }));
    }
    let missing: Vec<&String> = map.as_ref().map(|m| m.keys().filter(|k| !present.contains(*k)).collect()).unwrap_or_default();
    let status = match &map {
        None if app.other.is_none() => "no block map",
        None => "no block map (not a package)",
        Some(_) if changed.is_empty() && missing.is_empty() && added.is_empty() => "unchanged",
        Some(_) => "changed",
    };
    json!({
        "status": status,
        "root": scrub_path(&dir),
        "signature": dir.join("AppxSignature.p7x").exists(),
        "files_in_folder": all.len(),
        "files_in_block_map": map.as_ref().map(|m| m.len()),
        // an .eappx's block map hashes the encrypted files: only their sizes were compared
        "encrypted_block_map": map.as_ref().map(|m| m.values().any(|f| f.encrypted)),
        "changed_count": changed.len(), "missing_count": missing.len(), "added_count": added.len(),
        "changed": changed.into_iter().take(MAX_NAMED).collect::<Vec<_>>(),
        "missing": missing.into_iter().take(MAX_NAMED).collect::<Vec<_>>(),
        "added": added.into_iter().take(MAX_NAMED).collect::<Vec<_>>(),
        "list": list,
        "list_truncated": truncated,
    })
}

// --------------------------------------------------------------------------------------------------------------- log

/// The log, home folder taken out, gzip-compressed and in base64, cut to its first `head` and last `tail` bytes when it's
/// longer (with a line saying how much was cut): (the base64, its size before compressing, whether it was cut).
pub fn log_gz(log: &Path, head: usize, tail: usize) -> Option<(String, usize, bool)> {
    use std::io::Write;
    let (first, last, size) = read_ends(log, head, tail).ok()?;
    let cut = last.is_some();
    let text = match last {
        Some(last) => format!("{}\n\n[... {} MB of the log cut here ...]\n\n{}", String::from_utf8_lossy(&first), (size as usize - head - tail) / 1048576,
                              String::from_utf8_lossy(&last)),
        None => String::from_utf8_lossy(&first).to_string(),
    };
    let text = scrub(&text);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(text.as_bytes()).ok()?;
    Some((base64(&gz.finish().ok()?), size as usize, cut))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_and_name_taken_out() {
        let s = "Z:\\home\\alex\\Games\\x.exe /home/alex/.local/share/pogue C:\\users\\alex\\AppData C:\\\\users\\\\alex";
        assert_eq!(scrub_with(s, "/home/alex", "alex"), "Z:~\\Games\\x.exe ~/.local/share/pogue C:\\users\\<user>\\AppData C:\\\\users\\\\<user>");
    }

    #[test]
    fn a_console_games_settings_are_all_there() {
        use crate::consoles::{Console, Options};
        let o = Options { windowed: true, no_patches: ["Made up".to_string()].into(), resolution: 2, ..Default::default() };
        let v = console_settings(Console::Xbox360, "made-up", &o, &Default::default());
        assert!(v["windowed"] == true && v["patches"].is_array() && v["set"].is_array() && v["listed_patches"].is_object());
        assert_eq!((&v["options"]["resolution"], &v["options"]["no_patches"][0]), (&2.into(), &"Made up".into()));
    }

    #[test]
    fn mounts_say_nothing_of_the_player() {
        assert_eq!(scrub_with("/run/media/alex/Games/x /media/alex/y Z:\\run\\media\\alex\\Games", "/home/alex", "alex"),
                   "/run/media/<user>/Games/x /media/<user>/y Z:\\run\\media\\<user>\\Games");
        assert_eq!(plain_options("rw,vers=3.1.1,username=alex,domain=HOME,addr=192.0.2.7,compress=zstd:1,soft,lowerdir=/a"), "rw,vers=3.1.1,compress=zstd:1,soft");
    }

    #[test]
    fn a_long_file_is_read_at_its_ends() {
        let f = std::env::temp_dir().join(format!("pogue-ends-{}", std::process::id()));
        std::fs::write(&f, b"abc\xffdefgh").unwrap();
        assert_eq!(read_ends(&f, 5, 4).unwrap(), (b"abc\xffdefgh".to_vec(), None, 9));
        assert_eq!(read_ends(&f, 2, 3).unwrap(), (b"ab".to_vec(), Some(b"fgh".to_vec()), 9));
        assert_eq!(read_ends(&f, 0, 2).unwrap(), (vec![], Some(b"gh".to_vec()), 9));
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn base64_like_block_maps() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        // the SHA-256 of an empty block, as AppxBlockMap.xml writes hashes
        assert_eq!(base64(&Sha256::digest(b"")), "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=");
    }

    #[test]
    fn block_maps_read() {
        let xml = r#"<BlockMap HashMethod="x"><File Name="Bin\Game.exe" Size="70000" LfhSize="40"><Block Hash="AAA=" Size="100"/><Block Hash="BBB="/></File><File Name="empty.txt" Size="0" LfhSize="39"/><File Name="a &amp; b.dll" Size="5" LfhSize="1"><Block Hash="CCC="/></File></BlockMap>"#;
        let m = block_map(xml);
        assert_eq!(m["bin\\game.exe"], Mapped { size: 70000, blocks: vec!["AAA=".into(), "BBB=".into()], encrypted: false });
        assert_eq!(m["empty.txt"], Mapped { size: 0, blocks: vec![], encrypted: false });
        assert_eq!(m["a & b.dll"].blocks, vec!["CCC=".to_string()]);
        // an .eappx's, with a namespace prefix
        let m = block_map(r#"<b2:BlockMap><b2:File Name="x.dll" Id="1" Size="3" Encrypted="true"><b2:Block Hash="Q="/></b2:File></b2:BlockMap>"#);
        assert_eq!(m["x.dll"], Mapped { size: 3, blocks: vec!["Q=".into()], encrypted: true });
    }

    #[test]
    fn files_checked_against_the_block_map() {
        let dir = std::env::temp_dir().join(format!("pogue-diag-{}", std::process::id())).join("pkg");
        std::fs::create_dir_all(dir.join("Bin")).unwrap();
        std::fs::write(dir.join("Bin/Game.exe"), b"good").unwrap();
        std::fs::write(dir.join("data.xml"), b"<x/>").unwrap();
        std::fs::write(dir.join("crack.dll"), b"bad").unwrap();
        let block = |d: &[u8]| base64(&Sha256::digest(d));
        std::fs::write(dir.join("AppxBlockMap.xml"), format!(
            r#"<BlockMap><File Name="Bin\Game.exe" Size="4"><Block Hash="{}"/></File><File Name="data.xml" Size="4"><Block Hash="{}"/></File><File Name="gone.pak" Size="9"><Block Hash="x"/></File></BlockMap>"#,
            block(b"good"), block(b"<y/>"))).unwrap();
        let app = App { source: Some(dir.clone()), ..Default::default() };
        let f = files(&app);
        assert_eq!(f["status"], "changed");
        assert_eq!(f["changed"][0]["name"], "data.xml");
        assert_eq!(f["missing"][0], "gone.pak");
        assert_eq!(f["added"][0], "crack.dll");
        assert_eq!(f["list"].as_array().unwrap().len(), 4);
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}
