//! DOS games: which program of a folder starts one, and those that come as the image of a whole DOS hard disk.
use crate::disc::fat::{Entry, Fat};
use crate::jobs::Ctx;
use crate::peicon::{kind, ExeKind};
use crate::{removal, wingames};
use std::path::{Path, PathBuf};

/// No batch file is longer.
const LONGEST: u64 = 64 << 10;
const DEEPEST: u32 = 12;
const MOST: u32 = 100_000;
/// Batch files read to find out about one folder, and lines of them.
const FILES: usize = 60;
const LINES: usize = 3000;

/// What the batch files of a folder start. Each is read once, however often others go to it, and only so many of them: they can
/// be written so that following them never ends.
#[derive(Default)]
struct Batches {
    /// None: it can't be followed. (Also while it is read: one that comes back to itself.)
    seen: std::collections::HashMap<PathBuf, Option<Starts>>,
    lines: usize,
}

/// The program a batch file is there to start, with its arguments, if it starts any.
type Starts = Option<(PathBuf, String)>;

/// What a line of a batch file starts, with its arguments: nothing for DOS's own commands that start none.
fn command(line: &str) -> Option<(String, String)> {
    let line = line.trim().trim_start_matches('@').trim_start();
    // (where its words go is nothing to the program)
    let mut line = line.split(['>', '<', '|']).next().unwrap_or_default().trim();
    // (a loop: a line may name these any number of times)
    loop {
        let (first, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let next = match first.to_lowercase().as_str() {
            "" | "rem" | "echo" | "echo." | "set" | "path" | "prompt" | "cls" | "pause" | "if" | "goto" | "for" | "shift" | "exit" | "ver" | "break" => return None,
            "call" => rest,
            // (these load a program high, and may be told where)
            "lh" | "loadhigh" | "loadfix" => rest.trim_start_matches(|c: char| c != ' ' && rest.starts_with('/')),
            f if f.starts_with(':') => return None,
            _ => return Some((first.to_string(), rest.split_whitespace().filter(|w| !w.starts_with('%')).collect::<Vec<_>>().join(" "))),
        };
        line = next.trim_start().trim_start_matches('@').trim_start();
    }
}

/// The folder a line goes to: "CD GAME", "cd\GAME\ONE".
fn goes_to(line: &str) -> Option<&str> {
    let line = line.trim().trim_start_matches('@').trim();
    let head = line.get(..2).filter(|h| h.eq_ignore_ascii_case("cd"))?;
    let rest = &line[head.len()..];
    rest.starts_with([' ', '\t', '\\', '.']).then(|| rest.trim())
}

/// The program that DOS starts for this word in a folder with these names.
fn program<'a>(names: &'a [String], word: &str) -> Option<&'a String> {
    let is = |n: &str| names.iter().find(|x| x.eq_ignore_ascii_case(n));
    let ext = |e: &str| word.to_lowercase().ends_with(e);
    if word.contains(['\\', '/', ':']) {
        return None;
    }
    if [".com", ".exe", ".bat"].iter().any(|e| ext(e)) { is(word) } else { [".com", ".exe", ".bat"].iter().find_map(|e| is(&format!("{word}{e}"))) }
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    all.sort();
    all
}

fn is_batch(name: &str) -> bool {
    name.to_lowercase().ends_with(".bat")
}

impl Batches {
    /// The one program a batch file in this folder is there to start, with its arguments. Nothing is run to find out. None: it asks
    /// something or goes to several places, so that it can't be followed.
    fn started_by(&mut self, dir: &Path, batch: &str, deep: u32) -> Option<Starts> {
        let p = dir.join(batch);
        if let Some(known) = self.seen.get(&p) {
            return known.clone();
        }
        if deep == 0 || self.seen.len() >= FILES {
            return None;
        }
        self.seen.insert(p.clone(), None);
        let r = self.read(dir, batch, deep);
        self.seen.insert(p, r.clone());
        r
    }

    fn read(&mut self, dir: &Path, batch: &str, deep: u32) -> Option<Starts> {
        let p = dir.join(batch);
        if p.metadata().ok()?.len() > LONGEST {
            return None;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&p).ok()?).replace('\x1a', "\n");
        self.lines += text.lines().count();
        if self.lines > LINES || text.lines().any(|l| ["if ", "goto ", "choice"].iter().any(|w| l.trim().trim_start_matches('@').to_lowercase().starts_with(w))) {
            return None;
        }
        let (mut at, mut names, mut all) = (dir.to_path_buf(), names_in(dir), Vec::new());
        for l in text.lines() {
            if let Some(to) = goes_to(l) {
                // (into a folder of the game's, and back)
                at = if to == ".." { at.parent()?.to_path_buf() } else if to.contains(['\\', '/']) { return None } else {
                    // (DOS stays where it is when there is no such folder)
                    std::fs::read_dir(&at).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(to))).unwrap_or(at)
                };
                names = names_in(&at);
                continue;
            }
            if !at.starts_with(dir) {
                continue;
            }
            let Some((word, args)) = command(l) else { continue };
            // (a DOS extender that isn't there: the game's program is what it was to run)
            let (word, args) = if program(&names, &word).is_none() && wingames::is_helper(Path::new(&word)) {
                args.split_once(' ').map_or((args.clone(), String::new()), |(w, a)| (w.into(), a.trim().into()))
            } else {
                (word, args)
            };
            // (what isn't in the game's folder is a tool of the computer it was made for)
            let Some(name) = program(&names, &word).filter(|n| at != dir || !n.eq_ignore_ascii_case(batch)) else { continue };
            if is_batch(name) {
                all.extend(self.started_by(&at, name, deep - 1)?);
            } else {
                all.push((at.join(name), args));
            }
        }
        all.retain(|(p, args)| kind(p) == ExeKind::Dos && (!wingames::is_helper(p) || !args.is_empty()));
        // (one started again after another is a driver, which goes from memory then)
        let twice: Vec<PathBuf> = all.iter().enumerate().filter(|(i, a)| all[..*i].iter().any(|b| b.0 == a.0) && all[..*i].last().is_some_and(|b| b.0 != a.0)).map(|(_, a)| a.0.clone()).collect();
        if all.iter().any(|a| !twice.contains(&a.0)) {
            all.retain(|a| !twice.contains(&a.0));
        }
        // (of several, the one with the game's name; else the last that isn't a film before or after it)
        let paths: Vec<PathBuf> = all.iter().map(|a| a.0.clone()).collect();
        let named = named_as(dir, &paths).and_then(|p| paths.iter().position(|x| *x == p));
        let film = |p: &Path| ["intro", "opening", "closing", "title", "ending", "credits", "logo"].iter().any(|w| p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase().contains(w)));
        let which = named.or_else(|| paths.iter().rposition(|p| !film(p))).or(paths.len().checked_sub(1));
        Some(which.map(|n| all.swap_remove(n)))
    }

    /// The program that starts the DOS game in a folder, as a batch file made to start it says.
    fn made_for_it(&mut self, dir: &Path) -> Starts {
        let names = names_in(dir);
        let title = dir.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        ["rungame", "runme", "run", "play", "start", "go", title.as_str()].iter().find_map(|n| {
            let b = names.iter().find(|x| x.eq_ignore_ascii_case(&format!("{n}.bat")))?;
            self.started_by(dir, b, 4).flatten()
        })
    }

    /// The same by any batch files there, if all of them start one program.
    fn any(&mut self, dir: &Path) -> Starts {
        let other = |n: &String| ["inst", "setup", "readme", "help", "config", "cheat", "cht", "demo", "sound", "order"].iter().any(|w| n.to_lowercase().contains(w));
        let mut first: Starts = None;
        for b in names_in(dir).into_iter().filter(|n| is_batch(n) && !other(n)) {
            let Some(s) = self.started_by(dir, &b, 4).flatten() else { continue };
            if first.as_ref().is_some_and(|f| f.0 != s.0) {
                return None;
            }
            first.get_or_insert(s);
        }
        first
    }
}

/// The program that can only be the game among these of a folder with DOS programs.
pub fn clear(dir: &Path, all: &[PathBuf]) -> Option<PathBuf> {
    let mut b = Batches::default();
    // (this one was made for nothing but to start it: when it can't be followed, no other knows better, but its name may)
    let own = names_in(dir).into_iter().find(|n| n.eq_ignore_ascii_case("rungame.bat"));
    if own.is_some_and(|n| b.started_by(dir, &n, 4).flatten().is_none()) {
        return named_as(dir, all);
    }
    b.made_for_it(dir).map(|s| s.0).or_else(|| named_as(dir, all)).or_else(|| b.any(dir).map(|s| s.0))
}

/// What such a program is started with.
pub fn arguments(dir: &Path, exe: &Path) -> String {
    let mut b = Batches::default();
    b.made_for_it(dir).or_else(|| b.any(dir)).filter(|s| s.0 == exe).map(|s| s.1).unwrap_or_default()
}

/// The program that has the game's name, or its first letters: "Kites of War" is KITES.EXE, KITESWAR.EXE or KOW.EXE. None if
/// two could be it.
fn named_as(dir: &Path, all: &[PathBuf]) -> Option<PathBuf> {
    let small = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let title = wingames::title_from_folder(dir);
    let words: Vec<String> = title.split(|c: char| !c.is_alphanumeric()).map(small).filter(|w| !w.is_empty()).collect();
    let (whole, bare): (String, Vec<&String>) = (words.concat(), words.iter().filter(|w| !["the", "a", "an"].contains(&w.as_str())).collect());
    let letters = |all: &[&String]| all.iter().map(|w| if w.chars().all(|c| c.is_ascii_digit()) { w.to_string() } else { w.chars().take(1).collect() }).collect::<String>();
    let main: Vec<&String> = bare.iter().copied().filter(|w| !["of", "and", "in", "to", "for"].contains(&w.as_str())).collect();
    let stem = |p: &Path| small(&p.file_stem().unwrap_or_default().to_string_lossy());
    let cut = |s: &str| s.chars().take(8).collect::<String>();
    // (from the surest on: a name of eight letters is all DOS had)
    let bare_whole = bare.iter().map(|w| w.as_str()).collect::<String>();
    let rules: [&dyn Fn(&str) -> bool; 5] = [
        &|s| s == whole || s == bare_whole,
        &|s| s.len() == 8 && (s == cut(&whole) || s == cut(&bare_whole)),
        &|s| s.len() > 1 && (s == letters(&bare) || s == letters(&main)),
        &|s| s.len() > 3 && bare.first().is_some_and(|w| w.as_str() == s),
        &|s| s.len() > 3 && main.iter().any(|w| w.as_str() == s),
    ];
    for is in rules {
        let fit: Vec<&PathBuf> = all.iter().filter(|p| is(&stem(p))).collect();
        match fit[..] {
            [] => continue,
            [one] => return Some(one.clone()),
            // (DOS takes the .com of two that have one name)
            [a, b] if stem(a) == stem(b) && a.parent() == b.parent() => return [a, b].into_iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("com"))).cloned(),
            _ => return None,
        }
    }
    None
}

/// Folders of a DOS hard disk that are no game's, and those of the usual disk that is made for a MiSTer.
const SYSTEM: [&str; 5] = ["DOS", "SYSTEM~1", "RECYCLED", "RECYCLER", "$RECYCLE.BIN"];
const MISTER: [&str; 3] = ["MISTER", "DRIVERS", "UTIL"];
/// The programs that are in those: DOS's own, and the usual small tools beside them.
const TOOLS: &str = " ANSI APPEND ASSIGN ATTRIB AUTOEXEC AUTOTYPE BACKUP CHKDSK CHKSTATE CHOICE CO COMMAND COMP CPIDOS CTMOUSE CWSDPMI D DBLSPACE DEBUG DEFRAG DELOLDOS DELTREE DELZ \
DF DISKCOMP DISKCOPY DOS32A DOS32ANG DOS4GW DOSHELP DOSKEY DOSLFN DOSSHELL DOSSWAP DRVSPACE ED EDIT EDLIN EMM386 EXE2BIN EXPAND EXTRACT FASTHELP FASTOPEN FC FDISK FIND FORMAT \
GRAFTABL GRAPHICS GWBASIC HELP HIMEMX HIRAM IMGSET INSTALLC INTERLNK INTERSVR JEMM386 JEMMEX JOIN KEYB KEYPRESS LABEL LINK LOADFIX LOADHI MEM MEMMAKER MIRROR MISTERFS MODE MONOUMB MORE \
MOUSE MOVE MPUCTL MSAV MSAVHELP MSBACKDB MSBACKDR MSBACKFB MSBACKFR MSBACKUP MSCDEX MSD MWAV MWBACKUP MWUNDEL NLSFUNC POWER PRINT QBASIC RECOVER REPLACE RESTORE RUNGAME SB SBCTL \
SBMPU401 SC SCANDISK SD SETUP SETVER SHARE SHSUCDX SIZER SMARTDRV SMARTMON SORT SS START STUB32A STUB32C SUBST SVER SYS SYSCTL TREE TRUENAME UNDELETE UNFORMAT UNIVBE UNZIP VSAFE \
WINA20 XCOPY XCOPY32 XMSDSK ";
/// Files at the top of one that are DOS's own.
const SYSTEM_FILES: [&str; 11] = ["IO.SYS", "MSDOS.SYS", "IBMBIO.COM", "IBMDOS.COM", "COMMAND.COM", "DRVSPACE.BIN", "DBLSPACE.BIN", "BOOTLOG.TXT", "BOOTLOG.PRV", "386SPART.PAR", "WINA20.386"];

/// Where the game is on a disk that DOS starts from: the folder its AUTOEXEC.BAT ends in.
fn game_on(disk: &mut Fat) -> Option<Vec<String>> {
    disk.find(&["COMMAND.COM"])?;
    let auto = disk.find(&["AUTOEXEC.BAT"])?;
    let text = String::from_utf8_lossy(&disk.read(&auto, LONGEST)?).replace('\x1a', "\n");
    let mut at: Vec<String> = Vec::new();
    let mut found: Option<Vec<String>> = None;
    for l in text.lines() {
        if let Some(to) = goes_to(l) {
            if to.starts_with('\\') {
                at.clear();
            }
            for part in to.split('\\').map(str::trim).filter(|p| !p.is_empty() && *p != ".") {
                if part == ".." { at.pop(); } else { at.push(part.to_string()); }
            }
        } else if !at.is_empty() && !SYSTEM.iter().chain(&MISTER).any(|s| at[0].eq_ignore_ascii_case(s)) && command(l).is_some_and(|(w, _)| !w.contains([':', '\\'])) {
            found = Some(at.clone());
        }
    }
    found.filter(|path| disk.find(&path.iter().map(String::as_str).collect::<Vec<_>>()).is_some_and(|e| e.dir))
}

/// Whether nothing in a folder of DOS's own is anything else: no other program, and no folder.
fn has_only_tools(disk: &mut Fat, dir: &Entry) -> bool {
    disk.whole_list(Some(dir)).is_some_and(|all| all.iter().filter(|e| e.name != "." && e.name != "..").all(|e| {
        let name = e.name.to_uppercase();
        let program = name.strip_suffix(".EXE").or(name.strip_suffix(".COM")).or(name.strip_suffix(".BAT"));
        !e.dir && program.is_none_or(|p| TOOLS.contains(&format!(" {p} ")))
    }))
}

/// What is on such a disk beside DOS itself.
fn not_dos(disk: &mut Fat) -> Option<Vec<Entry>> {
    let all = disk.whole_list(None)?;
    let is = |e: &Entry, l: &[&str]| l.iter().any(|s| e.name.eq_ignore_ascii_case(s));
    let mister = all.iter().any(|e| e.dir && is(e, &MISTER[..1]));
    let own = |disk: &mut Fat, e: &Entry| is(e, &SYSTEM[1..]) || (is(e, &SYSTEM[..1]) || mister && is(e, &MISTER)) && has_only_tools(disk, e);
    Some(all.into_iter().filter(|e| if e.dir { !own(disk, e) } else {
        // (nor what a program that ran there has left)
        !is(e, &SYSTEM_FILES) && !e.name.to_uppercase().ends_with(".TMP") && !e.name.to_uppercase().ends_with(".SWP") && !e.name.to_uppercase().starts_with("AUTOEXEC.") && !e.name.to_uppercase().starts_with("CONFIG.")
    }).collect())
}

fn is_image(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["vhd", "img", "ima", "hdd"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// The hard disk with DOS and one game among what is in a folder: none if there are two.
pub fn disk_in(dir: &Path) -> Option<PathBuf> {
    let images = removal::all_in(dir).unwrap_or_default().into_iter().map(|f| dir.join(f)).filter(|f| is_image(f) && f.symlink_metadata().is_ok_and(|m| m.is_file()));
    let mut all = images.filter(|f| crate::guestos::detect_image(f).is_none() && Fat::open(f).is_some_and(|mut d| game_on(&mut d).is_some()));
    let first = all.next()?;
    all.next().is_none().then_some(first)
}

/// Copy the game on such a disk into a new folder, and say whether it is all that is on it beside DOS. If there is more, all
/// of that is copied: which of it the game needs can't be told.
pub fn take_out(ctx: &Ctx, image: &Path, to: &Path) -> Result<bool, String> {
    let bad = || t!("{file} is damaged, or locked with a password", file = image.file_name().unwrap_or_default().to_string_lossy()).to_string();
    let mut disk = Fat::open(image).ok_or_else(bad)?;
    let path = game_on(&mut disk).ok_or_else(bad)?;
    let all = not_dos(&mut disk).ok_or_else(bad)?;
    // (the folder with the game, and nothing beside it on the way there)
    let mut level = all.clone();
    let mut game = None;
    for part in &path {
        game = match &level[..] {
            [one] if one.dir && one.name.eq_ignore_ascii_case(part) => Some(one.clone()),
            _ => None,
        };
        let Some(g) = &game else { break };
        level = disk.whole_list(Some(g)).ok_or_else(bad)?;
    }
    // (more than the disk can hold comes only from a damaged one)
    let mut left = (MOST, image.metadata().map_err(|e| e.to_string())?.len());
    let alone = game.is_some();
    copy(ctx, &mut disk, if alone { level } else { all }, to, DEEPEST, &mut left, &bad)?;
    Ok(alone)
}

fn copy(ctx: &Ctx, disk: &mut Fat, all: Vec<Entry>, to: &Path, deep: u32, left: &mut (u32, u64), bad: &dyn Fn() -> String) -> Result<(), String> {
    std::fs::create_dir(to).map_err(|e| crate::archives::plain(&e, to))?;
    if deep == 0 {
        return Err(bad());
    }
    let mut names = std::collections::HashSet::new();
    for e in all {
        left.0 = left.0.checked_sub(1).ok_or_else(bad)?;
        // (two of one name, or one that DOS can't write: damaged)
        if e.name == ".." || e.name.chars().any(char::is_control) || !names.insert(e.name.to_lowercase()) {
            return Err(bad());
        }
        let at = to.join(&e.name);
        if e.dir {
            let its = disk.whole_list(Some(&e)).ok_or_else(bad)?;
            copy(ctx, disk, its, &at, deep - 1, left, bad)?;
            continue;
        }
        left.1 = left.1.checked_sub(e.size).ok_or_else(bad)?;
        let plain = |e: std::io::Error| crate::archives::plain(&e, &at);
        let mut f = std::fs::File::options().write(true).create_new(true).open(&at).map_err(plain)?;
        disk.copy(&e, &mut f, &|| ctx.cancelled()).ok_or_else(bad)?.map_err(plain)?;
        if ctx.cancelled() {
            return Err(t!("cancelled").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disc::fat::testimg;

    fn made_for_it(d: &Path) -> Starts {
        Batches::default().made_for_it(d)
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pogue-dosgame-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const DOS: &[u8] = b"MZ program, long enough to be one: .................................";

    #[test]
    fn a_line_of_thousands_of_loaders() {
        let line = format!("{}KITES /fast", "lh call loadfix ".repeat(50_000));
        assert_eq!(command(&line), Some(("KITES".into(), "/fast".into())));
        assert_eq!(command(&"lh ".repeat(50_000)), None);
    }

    #[test]
    fn what_batch_files_start() {
        let d = folder("batch");
        for f in ["KITES.EXE", "INTRO.EXE", "OPENING.EXE", "DOS32A.EXE", "SETUP.EXE", "OTHER.COM"] {
            std::fs::write(d.join(f), DOS).unwrap();
        }
        for (batch, want) in [
            ("@echo off\r\nsysctl.exe SYS 90Mhz L1+ > NUL\r\nKITES.EXE\r\n\x1a", Some(("KITES.EXE", ""))),
            ("@echo off\nINTRO\nkites /fast %1 %2 > nul\nsysctl SYS\n", Some(("KITES.EXE", "/fast"))),
            ("DOS32A KITES", Some(("DOS32A.EXE", "KITES"))),
            // (the game's name is what its folder is called: here it says nothing)
            ("INTRO\nOTHER -a\nOPENING.EXE", Some(("OTHER.COM", "-a"))),
            ("LH /L:0 OTHER", Some(("OTHER.COM", ""))),
            ("DOS4GW KITES /fast", Some(("KITES.EXE", "/fast"))),
            ("OTHER\nKITES -x\nOTHER u", Some(("KITES.EXE", "-x"))),
            ("REM KITES\necho KITES\n", None),
            ("choice /c:am\nif errorlevel 2 goto b\nKITES\n:b\nOTHER", None),
            ("CD NOWHERE\nLOADFIX KITES", Some(("KITES.EXE", ""))),
            ("CD \\ELSE\nKITES", None),
            ("SETUP", None),
            ("RUNGAME", None),
            ("C:\\ELSE\\KITES", None),
        ] {
            std::fs::write(d.join("RUNGAME.BAT"), batch).unwrap();
            assert_eq!(made_for_it(&d), want.map(|(p, a)| (d.join(p), a.to_string())), "{batch}");
        }
        let named = d.join("Kites");
        std::fs::create_dir(&named).unwrap();
        for f in ["KITES.EXE", "TOOL.EXE"] {
            std::fs::write(named.join(f), DOS).unwrap();
        }
        std::fs::write(named.join("RUNME.BAT"), "KITES -b\nTOOL").unwrap();
        assert_eq!(made_for_it(&named), Some((named.join("KITES.EXE"), "-b".into())));
        // one that starts another, also in a circle
        std::fs::write(d.join("RUNGAME.BAT"), "call GAME.BAT").unwrap();
        std::fs::write(d.join("GAME.BAT"), "KITES").unwrap();
        assert_eq!(made_for_it(&d), Some((d.join("KITES.EXE"), String::new())));
        // in a folder of the game's, and back
        std::fs::create_dir(d.join("ENG")).unwrap();
        std::fs::write(d.join("ENG/MORE.EXE"), DOS).unwrap();
        std::fs::write(d.join("GAME.BAT"), "cd eng\nMORE -x\ncd ..\n").unwrap();
        assert_eq!(made_for_it(&d), Some((d.join("ENG/MORE.EXE"), "-x".into())));
        // any other, if there is one answer
        std::fs::rename(d.join("GAME.BAT"), d.join("K.BAT")).unwrap();
        std::fs::remove_file(d.join("RUNGAME.BAT")).unwrap();
        assert_eq!((made_for_it(&d), clear(&d, &[])), (None, Some(d.join("ENG/MORE.EXE"))));
        assert_eq!(arguments(&d, &d.join("ENG/MORE.EXE")), "-x");
        std::fs::write(d.join("L.BAT"), "KITES").unwrap();
        assert_eq!(clear(&d, &[]), None);
        std::fs::write(d.join("GO.BAT"), "KITES").unwrap();
        assert_eq!(clear(&d, &[]), Some(d.join("KITES.EXE")));
        std::fs::write(d.join("RUNGAME.BAT"), "GAME").unwrap();
        assert_eq!(clear(&d, &[]), None);
        std::fs::write(d.join("GAME.BAT"), "RUNGAME").unwrap();
        std::fs::remove_file(d.join("GO.BAT")).unwrap();
        assert_eq!(made_for_it(&d), None);
        // one that starts nothing changes nothing, also twice
        std::fs::write(d.join("L.BAT"), "SET A=1").unwrap();
        std::fs::write(d.join("GO.BAT"), "CALL L\nKITES\nCALL L").unwrap();
        assert_eq!(made_for_it(&d), Some((d.join("KITES.EXE"), String::new())));
        // each going to the next many times
        for (f, next) in [("GO", "A"), ("A", "B"), ("B", "C"), ("C", "KITES")] {
            std::fs::write(d.join(format!("{f}.BAT")), format!("{next}\r\n").repeat(700)).unwrap();
        }
        assert_eq!(made_for_it(&d), Some((d.join("KITES.EXE"), String::new())));
        // too much of it is given up
        std::fs::write(d.join("GO.BAT"), "A\r\n".repeat(4000)).unwrap();
        assert_eq!(made_for_it(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn programs_with_the_games_name() {
        let is = |title: &str, all: &[&str]| named_as(&Path::new("/x").join(title), &all.iter().map(PathBuf::from).collect::<Vec<_>>()).map(|p| p.to_string_lossy().to_string());
        assert_eq!(is("Kites", &["SOUND.EXE", "KITES.EXE"]).as_deref(), Some("KITES.EXE"));
        assert_eq!(is("The Kites of War", &["SOUND.EXE", "KOW.EXE"]).as_deref(), Some("KOW.EXE"));
        assert_eq!(is("Kites of War", &["SOUND.EXE", "KW.EXE"]).as_deref(), Some("KW.EXE"));
        assert_eq!(is("Kites of War", &["SOUND.EXE", "KITESOFW.EXE"]).as_deref(), Some("KITESOFW.EXE"));
        assert_eq!(is("Kites 2", &["SOUND.EXE", "K2.EXE"]).as_deref(), Some("K2.EXE"));
        assert_eq!(is("Kites of War", &["SOUND.EXE", "KITES.EXE", "WAR.EXE"]).as_deref(), Some("KITES.EXE"));
        assert_eq!(is("Kites", &["KITES.EXE", "KITES.COM"]).as_deref(), Some("KITES.COM"));
        assert_eq!(is("Kites", &["ONE/KITES.EXE", "TWO/KITES.EXE"]), None);
        assert_eq!(is("War of Kites", &["SOUND.EXE", "KITES.EXE"]).as_deref(), Some("KITES.EXE"));
        assert_eq!(is("Kites", &["ONE.EXE", "TWO.EXE"]), None);
    }

    #[test]
    fn a_disk_with_dos_and_a_game() {
        let d = folder("disk");
        let auto = b"@ECHO OFF\r\nLH C:\\DOS\\MOUSE\r\nSET PATH=C:\\DOS\r\nCD KITES\r\nRUNGAME\r\n";
        let files: Vec<(&str, &[u8])> = vec![("COMMAND.COM", b"x"), ("AUTOEXEC.BAT", auto), ("DOS/MOUSE.COM", b"x"), ("KITES/RUNGAME.BAT", b"sysctl\r\nKITES\r\n"), ("KITES/KITES.EXE", DOS),
                                             ("KITES/SETUP.EXE", DOS), ("KITES/DATA/1.DAT", b"one"), ("KITES/EMPTY.SAV", b"")];
        for mbr in [true, false] {
            std::fs::write(d.join("a.vhd"), testimg::build(&files, mbr, true)).unwrap();
            assert_eq!(disk_in(&d), Some(d.join("a.vhd")));
            let to = d.join(format!("Kites {mbr}"));
            take_out(&Ctx::quiet(), &d.join("a.vhd"), &to).unwrap();
            assert_eq!(std::fs::read(to.join("DATA/1.DAT")).unwrap(), b"one");
            assert!(to.join("EMPTY.SAV").is_file() && !to.join("DOS").exists() && !to.join("COMMAND.COM").exists());
            assert_eq!(made_for_it(&to), Some((to.join("KITES.EXE"), String::new())));
        }
        // DOS's own folder with its programs is no game's; with another one in it all of the disk is wanted
        for (more, alone) in [("DOS/FORMAT.COM", true), ("DOS/COUNTRY.TXT", true), ("DOS/BOATS/BOATS.EXE", false), ("DOS/BOATS.EXE", false)] {
            let mut files = files.clone();
            files.push((more, DOS));
            std::fs::write(d.join("a.vhd"), testimg::build(&files, true, true)).unwrap();
            let to = d.join(more.replace('/', " "));
            assert_eq!(take_out(&Ctx::quiet(), &d.join("a.vhd"), &to), Ok(alone), "{more}");
            assert_eq!((to.join("KITES.EXE").is_file(), to.join(more).is_file()), (alone, !alone), "{more}");
        }
        // two of them, one with DOS alone, and no disk at all
        std::fs::copy(d.join("a.vhd"), d.join("b.vhd")).unwrap();
        assert_eq!(disk_in(&d), None);
        std::fs::write(d.join("b.vhd"), testimg::build(&[("COMMAND.COM", b"x"), ("AUTOEXEC.BAT", b"PROMPT $P$G\r\n")], true, true)).unwrap();
        assert_eq!(disk_in(&d), Some(d.join("a.vhd")));
        std::fs::write(d.join("a.vhd"), b"nothing").unwrap();
        assert_eq!(disk_in(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
