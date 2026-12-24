//! `pogue --arcade-setup FILE`: a new computer that is set up by a script. The file, made by the owner's desk (Pogue Manager), says
//! which desk it belongs to; from its next login on, Pogue is there in arcade mode, is added to that desk by itself, and gets
//! what games run on, the games and the settings from it.
use super::Config;
use crate::selfinstall;
use pogue_arcade_protocol::setup::{self, NoSetup};
use std::path::PathBuf;

/// What a script can tell apart.
const DONE: i32 = 0;
const WRONG: i32 = 2;
const OWNED: i32 = 3;
const NOT_SAVED: i32 = 4;

#[derive(Debug, PartialEq)]
struct Asked {
    file: PathBuf,
    name: Option<String>,
    desk: Option<String>,
}

impl Asked {
    fn of(args: Vec<String>) -> Option<Asked> {
        let (mut file, mut name, mut desk) = (None, None, None);
        let mut args = args.into_iter();
        while let Some(a) = args.next() {
            let to = match a.as_str() {
                "--name" => &mut name,
                "--desk" => &mut desk,
                a if a.starts_with("--") || file.is_some() => return None,
                _ => {
                    file = Some(PathBuf::from(a));
                    continue;
                }
            };
            *to = Some(args.next().filter(|v| !v.trim().is_empty())?);
        }
        Some(Asked { file: file?, name, desk })
    }
}

pub fn main(args: Vec<String>) -> i32 {
    let (status, line) = match Asked::of(args) {
        Some(a) => run(&a),
        None => (WRONG, "usage: pogue --arcade-setup FILE [--name NAME] [--desk CHECK]".into()), // not translated: for scripts
    };
    if status == DONE { println!("{line}") } else { eprintln!("{line}") }
    status
}

// not translated: all of it is for scripts and their logs
fn run(a: &Asked) -> (i32, String) {
    // (an owner who set it up here by hand, and has no desk)
    if super::code().is_set() && !super::has_desk() {
        return (OWNED, "This computer has an owner's code already. pogue --arcade-reset forgets it.".into());
    }
    let taken = match setup::take(&super::station_dir(), &a.file, a.desk.as_deref()) {
        Ok(s) => Some(s),
        Err(NoSetup::HasOwner { same: true }) => None,
        Err(NoSetup::NotAFile) => return (WRONG, format!("{} isn't a setup file of Pogue Manager.", a.file.display())),
        Err(NoSetup::OtherDesk) => return (WRONG, "The setup file is from another desk than the one that was named.".into()),
        Err(NoSetup::HasOwner { same: false }) => return (OWNED, "This computer belongs to another desk already. pogue --arcade-reset makes it free.".into()),
        Err(NoSetup::Disk(e)) => return (NOT_SAVED, format!("The setup couldn't be saved (is Pogue open?): {e}")),
    };
    let saved = (|| {
        if let Some(n) = &a.name {
            Config { name: n.trim().into(), ..Config::load() }.save()?;
        }
        // (one that is in use has done all of this)
        if taken.is_some() || !Config::load().on {
            selfinstall::install_newest()?;
            super::turn_on(None)?;
        }
        Ok::<_, String>(())
    })();
    match (saved, taken) {
        (Err(e), _) => (NOT_SAVED, format!("The setup couldn't be saved: {e}")),
        (_, None) => (DONE, "This computer belongs to this desk already.".into()),
        (_, Some(s)) => (DONE, format!("Pogue opens at the next login and joins {} ({}).", s.desk, s.check)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_is_asked() {
        let of = |s: &str| Asked::of(s.split('|').map(String::from).collect());
        assert_eq!(of("a b.json|--name|PC 4|--desk|7K2M"), Some(Asked { file: "a b.json".into(), name: Some("PC 4".into()), desk: Some("7K2M".into()) }));
        assert_eq!(of("--name|PC 4|a"), Some(Asked { file: "a".into(), name: Some("PC 4".into()), desk: None }));
        for bad in ["", "--name|PC", "a|b", "a|--name", "a|--name| ", "a|--other|x"] {
            assert!(bad.is_empty() || of(bad).is_none(), "{bad}");
        }
    }
}
