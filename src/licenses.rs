//! `pogue licenses`: Pogue's own licence and those of everything that is in it, which scripts/crate-licenses.py packs.

const PACKED: &[u8] = include_bytes!("../licenses/texts.zst");

/// The first line, which says what Cargo.lock they are for, and the texts.
fn texts() -> (String, String) {
    let all = String::from_utf8(zstd::decode_all(PACKED).unwrap_or_default()).unwrap_or_default();
    let (first, rest) = all.split_once('\n').unwrap_or_default();
    (first.into(), rest.into())
}

pub fn show() -> i32 {
    use std::io::Write;
    // (a pager that was left early is no error)
    let _ = std::io::stdout().lock().write_all(texts().1.as_bytes());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_up_to_date() {
        let read = |f: &str| std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(f)).unwrap();
        let out_of_date = "licenses/texts.zst is out of date: run scripts/crate-licenses.py";
        let (first, all) = texts();
        // (Pogue's own version doesn't count)
        let lock = read("Cargo.lock");
        let (before, own) = lock.split_once("name = \"pogue\"\n").unwrap();
        let own = own.split_once('\n').unwrap().1;
        assert_eq!(first, format!("Cargo.lock {}", crate::github::sha256_of(format!("{before}name = \"pogue\"\n{own}").as_bytes())), "{out_of_date}");
        let mut at = 0;
        for f in ["LICENSE", "NOTICE", "fonts/OFL.txt", "fonts/noto/OFL.txt", "src/export/appimage/LICENSE.type2-runtime"] {
            let text = read(f).lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
            let is = all[at..].find(text.trim_matches('\n'));
            assert!(is.is_some(), "{f}: {out_of_date}");
            // Pogue's own come first
            at = if f == "LICENSE" { is.unwrap() } else { at };
        }
        assert!(all.starts_with("==== LICENSE ====\n") && all.find("==== NOTICE ====") < all.find("==== What is in Pogue"));
        // everything has a text
        let list = all.split_once("numbers of its licences below ====\n\n").unwrap().1.split_once("\n\n====").unwrap().0;
        assert!(list.lines().count() > 100);
        for l in list.lines() {
            let numbers = l.rsplit_once(" [").unwrap().1.trim_end_matches(']');
            assert!(numbers.split(", ").all(|n| n.parse::<u32>().is_ok() && all.contains(&format!("\n==== {n} ====\n"))), "{l}");
        }
    }
}
