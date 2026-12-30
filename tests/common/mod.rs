//! What several tests use.

#[allow(dead_code)]
pub mod releases;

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

/// `c` finds a network share at `at` whose computer doesn't answer: whoever touches it waits until they are killed.
/// False: no such thing can be made here.
#[allow(dead_code)]
pub fn dead_share(c: &mut std::process::Command, at: &std::path::Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let (at, users, groups) = (CString::new(at.as_os_str().as_bytes()).unwrap(), format!("{uid} {uid} 1"), format!("{gid} {gid} 1"));
    let make = move || -> std::io::Result<()> {
        let is = |r: i32| if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(r) };
        unsafe {
            is(libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS))?;
            std::fs::write("/proc/self/setgroups", "deny")?;
            std::fs::write("/proc/self/uid_map", &users)?;
            std::fs::write("/proc/self/gid_map", &groups)?;
            // (left open for as long as anybody in there runs, and never read from)
            let fd = is(libc::open(c"/dev/fuse".as_ptr(), libc::O_RDWR))?;
            let how = CString::new(format!("fd={fd},rootmode=40000,user_id={uid},group_id={gid}")).unwrap();
            is(libc::mount(c"nowhere".as_ptr(), at.as_ptr(), c"fuse".as_ptr(), libc::MS_NOSUID | libc::MS_NODEV, how.as_ptr().cast()))?;
        }
        Ok(())
    };
    let mut can = std::process::Command::new("true");
    unsafe {
        can.pre_exec(make.clone());
        c.pre_exec(make);
    }
    let can = can.status().is_ok_and(|s| s.success());
    if !can {
        eprintln!("(not tried: no share that doesn't answer can be made here)");
    }
    can
}
