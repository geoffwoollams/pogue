//! Pogue in the player's language: the OS language at first, or the one chosen in Settings.
//!
//! Every piece of text Pogue shows goes through `t!` (or `tn!` for text with a count): its English is the key, looked up
//! in the chosen language's catalogue, `i18n/<code>.po`, built in. Text missing there is shown in English. Values go in
//! by name, `t!("Copied {title}'s Store ID.", title = a.title)` (or just `title` when a variable has that name), so a
//! translation can put them in its own order.
//!
//! What is sent to the developer (crash reports, analytics) and written to logs is never translated: build it from
//! plain English strings, not `t!`.
//!
//! `i18n/pogue.pot` lists every string; the tests below fail when it is out of date (`UPDATE_POT=1 cargo test i18n`
//! writes it), when a language lacks a string, or when a translation's {names} differ from the English.
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

pub struct Language {
    /// BCP 47: what Settings keeps, and its file's name in i18n/.
    pub code: &'static str,
    /// Its own name for itself, as the language list shows it.
    pub name: &'static str,
    /// Its name in English (for reports, and beside its own name).
    pub english: &'static str,
    /// Written in Chinese, Japanese or Korean characters: others' text in it needs the whole CJK font (ui/fonts.rs).
    pub cjk: bool,
    po: &'static str,
    plural: fn(u64) -> usize,
}

impl Language {
    /// Read from right to left: the interface is turned round.
    pub fn right_to_left(&self) -> bool {
        self.code == "ar"
    }
}

fn one_other(n: u64) -> usize {
    (n != 1) as usize
}
/// French, Brazilian Portuguese, Māori and Hindi: 0 and 1 are both singular.
fn zero_one_other(n: u64) -> usize {
    (n > 1) as usize
}
fn single(_: u64) -> usize {
    0
}
/// Russian and Ukrainian: 1, 21, 31 …; 2–4, 22–24 …; the rest.
fn slavic(n: u64) -> usize {
    if n % 10 == 1 && n % 100 != 11 {
        0
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        1
    } else {
        2
    }
}
/// Polish: 1; 2–4, 22–24 …; the rest.
fn polish(n: u64) -> usize {
    if n == 1 {
        0
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        1
    } else {
        2
    }
}

/// Arabic: 0; 1; 2; 3–10, 103–110 …; 11–99, 111–199 …; the rest.
fn arabic(n: u64) -> usize {
    match (n, n % 100) {
        (0..=2, _) => n as usize,
        (_, 3..=10) => 3,
        (_, 11..=99) => 4,
        _ => 5,
    }
}

macro_rules! lang {
    ($code:literal, $name:literal, $english:literal, $cjk:literal, $plural:expr) => {
        Language { code: $code, name: $name, english: $english, cjk: $cjk, po: include_str!(concat!("../i18n/", $code, ".po")), plural: $plural }
    };
}

/// English first (the key: its file only holds the plural forms' headers), then as Settings lists them.
pub static LANGUAGES: &[Language] = &[
    Language { code: "en", name: "English", english: "English", cjk: false, po: "", plural: one_other },
    lang!("mi", "Te Reo Māori", "Māori", false, zero_one_other),
    lang!("zh-CN", "简体中文", "Chinese (Simplified)", true, single),
    lang!("zh-TW", "繁體中文", "Chinese (Traditional)", true, single),
    lang!("hi", "हिन्दी", "Hindi", false, zero_one_other),
    lang!("ar", "العربية", "Arabic", false, arabic),
    lang!("fr", "Français", "French", false, zero_one_other),
    lang!("ru", "Русский", "Russian", false, slavic),
    lang!("es", "Español", "Spanish", false, one_other),
    lang!("pt-BR", "Português (Brasil)", "Portuguese (Brazil)", false, zero_one_other),
    lang!("de", "Deutsch", "German", false, one_other),
    lang!("id", "Bahasa Indonesia", "Indonesian", false, single),
    lang!("ja", "日本語", "Japanese", true, single),
    lang!("ko", "한국어", "Korean", true, single),
    lang!("vi", "Tiếng Việt", "Vietnamese", false, single),
    lang!("th", "ไทย", "Thai", false, single),
    lang!("it", "Italiano", "Italian", false, one_other),
    lang!("pl", "Polski", "Polish", false, polish),
    lang!("uk", "Українська", "Ukrainian", false, slavic),
    lang!("tr", "Türkçe", "Turkish", false, one_other),
    lang!("en-x-pirate", "Pirate", "Pirate English", false, one_other),
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static CATALOGUES: OnceLock<Vec<OnceLock<HashMap<String, Vec<String>>>>> = OnceLock::new();

fn catalogue(i: usize) -> &'static HashMap<String, Vec<String>> {
    let all = CATALOGUES.get_or_init(|| LANGUAGES.iter().map(|_| OnceLock::new()).collect());
    all[i].get_or_init(|| parse_po(LANGUAGES[i].po))
}

/// All of a language's text.
#[cfg(test)]
pub fn texts(l: &Language) -> impl Iterator<Item = &'static str> {
    let i = LANGUAGES.iter().position(|x| x.code == l.code).unwrap();
    catalogue(i).values().flatten().map(String::as_str)
}

/// The language shown.
pub fn current() -> &'static Language {
    &LANGUAGES[CURRENT.load(Ordering::Relaxed)]
}

/// Show `code` (None or unknown: the OS language).
pub fn set(code: Option<&str>) {
    let i = code.and_then(index_of).unwrap_or_else(|| os_language().and_then(|c| index_of(&c)).unwrap_or(0));
    CURRENT.store(i, Ordering::Relaxed);
}

fn index_of(code: &str) -> Option<usize> {
    LANGUAGES.iter().position(|l| l.code.eq_ignore_ascii_case(code))
}

/// The best of Pogue's languages for a POSIX locale ("pt_BR.UTF-8", "zh_TW", "de"): the exact one, else the same
/// language in another country (Taiwan's, Hong Kong's and Macau's Chinese gets Traditional, any other Simplified; Portuguese
/// gets Brazil's).
pub fn match_locale(locale: &str) -> Option<&'static str> {
    let l = locale.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    if l.is_empty() || l == "C" || l == "POSIX" {
        return None;
    }
    if let Some(i) = index_of(&l) {
        return Some(LANGUAGES[i].code);
    }
    let mut parts = l.split('-').map(str::to_ascii_lowercase);
    let base = match parts.next().unwrap_or_default().as_str() {
        "zh" => {
            let parts: Vec<String> = parts.collect();
            let has = |of: &[&str]| parts.iter().any(|p| of.contains(&p.as_str()));
            return Some(if has(&["hant"]) || (has(&["tw", "hk", "mo"]) && !has(&["hans"])) { "zh-TW" } else { "zh-CN" });
        }
        // (its old code)
        "in" => "id".to_string(),
        other => other.to_string(),
    };
    LANGUAGES.iter().find(|x| x.code.split('-').next() == Some(&base) && x.code != "en-x-pirate").map(|x| x.code)
}

/// The OS's language (LANGUAGE's first that Pogue has, then LC_ALL, LC_MESSAGES and LANG), if Pogue has it.
pub fn os_language() -> Option<String> {
    if let Ok(list) = std::env::var("LANGUAGE") {
        if let Some(c) = list.split(':').find_map(match_locale) {
            return Some(c.to_string());
        }
    }
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty())
        .and_then(|v| match_locale(&v)).map(String::from)
}

/// The POSIX locale name for a language code, for games' UI language ("pt-BR" → "pt_BR"); None for English and Pirate.
pub fn posix(code: &str) -> Option<String> {
    match code {
        "en" | "en-x-pirate" => None,
        "mi" => Some("mi_NZ".into()),
        c if c.contains('-') => Some(c.replace('-', "_")),
        "fr" => Some("fr_FR".into()),
        "ru" => Some("ru_RU".into()),
        // Latin American Spanish, as Pogue's own (a game with only Spain's Spanish still matches it)
        "es" => Some("es_MX".into()),
        "de" => Some("de_DE".into()),
        "ja" => Some("ja_JP".into()),
        "ko" => Some("ko_KR".into()),
        "it" => Some("it_IT".into()),
        "hi" => Some("hi_IN".into()),
        "ar" => Some("ar_EG".into()),
        "id" => Some("id_ID".into()),
        "vi" => Some("vi_VN".into()),
        "th" => Some("th_TH".into()),
        "pl" => Some("pl_PL".into()),
        "uk" => Some("uk_UA".into()),
        "tr" => Some("tr_TR".into()),
        c => Some(c.into()),
    }
}

/// `s` in the language shown (English when it has none).
pub fn tr(s: &str) -> &str {
    let i = CURRENT.load(Ordering::Relaxed);
    if i == 0 {
        return s;
    }
    match catalogue(i).get(s).and_then(|v| v.first()) {
        Some(t) if !t.is_empty() => t,
        _ => s,
    }
}

/// The form of `one`/`other` for `n` in the language shown.
pub fn tr_n<'a>(n: u64, one: &'a str, other: &'a str) -> &'a str {
    let i = CURRENT.load(Ordering::Relaxed);
    let english = if n == 1 { one } else { other };
    if i == 0 {
        return english;
    }
    let form = (LANGUAGES[i].plural)(n);
    match catalogue(i).get(one).and_then(|v| v.get(form)) {
        Some(t) if !t.is_empty() => t,
        _ => english,
    }
}

/// `s`, text Pogue showed in the language shown (a stored error, a notice), back in English, for what is sent to the
/// developer: the translation it was filled from is found, its {values} taken out (themselves made English: an error
/// inside an error) and put in the English. Text that matches no translation is returned as it is.
pub fn to_english(s: &str) -> String {
    let i = CURRENT.load(Ordering::Relaxed);
    if i == 0 || s.is_empty() {
        return s.to_string();
    }
    to_english_in(catalogue(i), &s.replace(is_direction, ""), 0)
}

fn to_english_in(cat: &HashMap<String, Vec<String>>, s: &str, depth: usize) -> String {
    if depth > 4 {
        return s.to_string();
    }
    // the longest template first: the most specific
    let mut best: Option<(usize, String)> = None;
    for (english, forms) in cat {
        for (k, form) in forms.iter().enumerate() {
            if form.is_empty() || form.len() < best.as_ref().map(|b| b.0).unwrap_or(0) {
                continue;
            }
            let Some(values) = match_template(form, s) else { continue };
            let template = if k == 0 || forms.len() == 1 { english.as_str() } else { english.as_str() };
            let values: Vec<(String, String)> = values.into_iter().map(|(n, v)| (n, to_english_in(cat, &v, depth + 1))).collect();
            let args: Vec<(&str, &dyn std::fmt::Display)> = values.iter().map(|(n, v)| (n.as_str(), v as &dyn std::fmt::Display)).collect();
            best = Some((form.len(), fill_in(template, &args, &|v| v)));
        }
    }
    best.map(|b| b.1).unwrap_or_else(|| s.to_string())
}

/// A template's pieces: literal text and {names}.
fn pieces(t: &str) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    let mut lit = String::new();
    let mut rest = t;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("{{") || rest.starts_with("}}") {
            lit.push(c);
            rest = &rest[2..];
            continue;
        }
        if c == '{' {
            if let Some(e) = rest.find('}') {
                let name = &rest[1..e];
                if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    if !lit.is_empty() {
                        out.push((false, std::mem::take(&mut lit)));
                    }
                    out.push((true, name.to_string()));
                    rest = &rest[e + 1..];
                    continue;
                }
            }
        }
        lit.push(c);
        rest = &rest[c.len_utf8()..];
    }
    if !lit.is_empty() {
        out.push((false, lit));
    }
    out
}

/// The values of `t`'s {names} if `s` is `t` filled in.
fn match_template(t: &str, s: &str) -> Option<Vec<(String, String)>> {
    fn go(p: &[(bool, String)], s: &str, out: &mut Vec<(String, String)>) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some((false, lit)) => s.strip_prefix(lit.as_str()).is_some_and(|r| go(&p[1..], r, out)),
            Some((true, name)) => {
                // a value: as short as lets the rest match (at least one character)
                let mut ends: Vec<usize> = s.char_indices().map(|(i, _)| i).skip(1).collect();
                ends.push(s.len());
                if p.len() == 1 {
                    ends = vec![s.len()];
                }
                for e in ends {
                    if e == 0 {
                        continue;
                    }
                    out.push((name.clone(), s[..e].to_string()));
                    if go(&p[1..], &s[e..], out) {
                        return true;
                    }
                    out.pop();
                }
                false
            }
        }
    }
    let p = pieces(t);
    let mut out = Vec::new();
    go(&p, s, &mut out).then_some(out)
}

/// `s` with each `{name}` replaced by its value (`{{` and `}}` for braces).
pub fn fill(s: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    if current().right_to_left() { right_to_left(&fill_in(s, args, &isolated)) } else { fill_in(s, args, &|v| v) }
}

/// Characters that say how a text of both directions is ordered.
fn is_direction(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{2066}'..='\u{2069}')
}

/// A value inside right-to-left text, in an order of its own where its signs would else go to the wrong end of it.
fn isolated(v: String) -> String {
    let sign = |c: char| !c.is_alphanumeric() && !c.is_whitespace();
    let latin = v.chars().any(|c| c.is_alphabetic() && !right_to_left_letter(c));
    let signs = if v.contains(right_to_left_letter) { v.starts_with(sign) || v.ends_with(sign) } else { v.contains(sign) };
    if latin && signs && !v.contains(is_direction) { format!("\u{2068}{v}\u{2069}") } else { v }
}

fn right_to_left_letter(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// A text of ours that got no letter of the language is still read as the others are.
fn right_to_left(s: &str) -> String {
    let words = s.split_whitespace().count() > 1;
    if words && !s.contains(right_to_left_letter) { format!("\u{200f}{s}") } else { s.to_string() }
}

fn fill_in(s: &str, args: &[(&str, &dyn std::fmt::Display)], value: &dyn Fn(String) -> String) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut rest = s;
    while let Some(p) = rest.find(['{', '}']) {
        out.push_str(&rest[..p]);
        let r = &rest[p..];
        if r.starts_with("{{") || r.starts_with("}}") {
            out.push_str(&r[..1]);
            rest = &r[2..];
            continue;
        }
        if r.starts_with('{') {
            if let Some(end) = r.find('}') {
                let name = &r[1..end];
                if let Some((_, v)) = args.iter().find(|(k, _)| *k == name) {
                    out.push_str(&value(v.to_string()));
                    rest = &r[end + 1..];
                    continue;
                }
            }
        }
        out.push_str(&r[..1]);
        rest = &r[1..];
    }
    out.push_str(rest);
    out
}

/// Text to show, in the player's language: `t!("Play")` (a `&str`), or with values by name,
/// `t!("{n} games", n = count)` / `t!("{title} is running", title)` (a `String`).
#[macro_export]
macro_rules! t {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
    ($s:literal, $($k:ident $(= $v:expr)?),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($s), &[$((stringify!($k), &$crate::t!(@v $k $(= $v)?) as &dyn ::std::fmt::Display)),+])
    };
    (@v $k:ident = $v:expr) => { $v };
    (@v $k:ident) => { $k };
}

/// Text kept in a constant (a table of labels) to translate where it is shown, with `i18n::tr(x)`: `n!` only marks it
/// for i18n/pogue.pot and is the literal itself.
#[macro_export]
macro_rules! n {
    ($s:literal) => {
        $s
    };
}

/// Text with a count, in the right form for it: `tn!(n, "{n} game", "{n} games")`, with more values by name after
/// (`tn!(n, "{n} of {all} on", "{n} of {all} on", all)`). {n} is the count. A `String`.
#[macro_export]
macro_rules! tn {
    ($n:expr, $one:literal, $other:literal $(, $k:ident $(= $v:expr)?)* $(,)?) => {{
        let n = $n as u64;
        $crate::i18n::fill($crate::i18n::tr_n(n, $one, $other), &[("n", &n as &dyn ::std::fmt::Display) $(, (stringify!($k), &$crate::t!(@v $k $(= $v)?) as &dyn ::std::fmt::Display))*])
    }};
}

/// A gettext PO file's entries: msgid → msgstr (or msgstr[0], msgstr[1] … for plurals). Entries are separated by blank
/// lines; fuzzy ones and the header are skipped.
pub fn parse_po(text: &str) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    for block in text.split("\n\n") {
        let (mut id, mut strs, mut fuzzy) = (None::<String>, Vec::<String>::new(), false);
        let mut field = 0u8; // 0 msgid, 1 msgid_plural or msgctxt, 2 msgstr[i]
        let mut idx = 0;
        for line in block.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if line.starts_with("#,") && line.contains("fuzzy") {
                fuzzy = true;
            }
            if line.starts_with('#') {
                continue;
            }
            let (kw, rest) = if line.starts_with('"') { ("", line) } else {
                match line.find(' ') { Some(p) => (&line[..p], line[p..].trim()), None => (line, "") }
            };
            let value = unquote(rest);
            match kw {
                "msgid" => { id = Some(value); field = 0; }
                "msgid_plural" | "msgctxt" => field = 1,
                k if k.starts_with("msgstr") => {
                    idx = k.strip_prefix("msgstr[").and_then(|r| r.strip_suffix(']')).and_then(|n| n.parse().ok()).unwrap_or(0);
                    if strs.len() <= idx {
                        strs.resize(idx + 1, String::new());
                    }
                    strs[idx] = value;
                    field = 2;
                }
                "" => match field {
                    0 => id.get_or_insert_with(String::new).push_str(&value),
                    2 => strs[idx].push_str(&value),
                    _ => {}
                },
                _ => {}
            }
        }
        if let Some(i) = id.filter(|i| !i.is_empty() && !fuzzy) {
            out.insert(i, strs);
        }
    }
    out
}

fn unquote(s: &str) -> String {
    let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    /// A string the source passes to t!/tn!: its English, the plural's English, and where it is.
    #[derive(Default, Clone)]
    pub struct Msg {
        pub plural: Option<String>,
        pub places: Vec<String>,
    }

    /// A Rust string literal starting at `s[0] == '"'`: its value, and the bytes it took.
    fn literal(s: &str) -> Option<(String, usize)> {
        let b = s.as_bytes();
        if b.first() != Some(&b'"') {
            return None;
        }
        let mut out = String::new();
        let mut i = 1;
        let chars: Vec<(usize, char)> = s.char_indices().collect();
        let mut k = 1;
        while k < chars.len() {
            let (_, c) = chars[k];
            match c {
                '"' => return Some((out, chars[k].0 + 1)),
                '\\' => {
                    k += 1;
                    let (_, e) = *chars.get(k)?;
                    match e {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        '0' => out.push('\0'),
                        '\\' | '"' | '\'' => out.push(e),
                        'u' => {
                            let start = chars[k].0 + 2;
                            let end = s[start..].find('}')? + start;
                            out.push(char::from_u32(u32::from_str_radix(&s[start..end], 16).ok()?)?);
                            while chars[k].0 < end {
                                k += 1;
                            }
                        }
                        '\n' => {
                            while k + 1 < chars.len() && chars[k + 1].1.is_whitespace() {
                                k += 1;
                            }
                        }
                        _ => return None,
                    }
                }
                c => out.push(c),
            }
            k += 1;
            i += 1;
        }
        let _ = i;
        None
    }

    /// Every t!/tn! string in src/, by English.
    pub fn extract(src: &Path) -> BTreeMap<String, Msg> {
        let mut out: BTreeMap<String, Msg> = BTreeMap::new();
        let mut files = Vec::new();
        fn walk(d: &Path, files: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, files);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files.push(p);
                }
            }
        }
        walk(src, &mut files);
        files.sort();
        for f in files {
            if f.ends_with("i18n.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&f).unwrap();
            let rel = f.strip_prefix(src.parent().unwrap()).unwrap().display().to_string();
            for (pos, _) in text.match_indices("t!(").chain(text.match_indices("tn!(")).chain(text.match_indices("n!(")) {
                // only the macros themselves, not e.g. "assert!(" or "format!(" (t! is preceded by a non-identifier character)
                let start = if text[pos..].starts_with("tn!(") { pos } else { pos };
                let prev = text[..start].chars().next_back();
                if prev.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let plural = text[start..].starts_with("tn!(");
                let mut rest = &text[start + if plural { 4 } else { 3 }..];
                if plural {
                    // skip the count, up to its comma at depth 0
                    let mut depth = 0;
                    let mut cut = None;
                    for (i, c) in rest.char_indices() {
                        match c {
                            '(' | '[' | '{' => depth += 1,
                            ')' | ']' | '}' => depth -= 1,
                            ',' if depth == 0 => {
                                cut = Some(i + 1);
                                break;
                            }
                            _ => {}
                        }
                    }
                    rest = &rest[cut.unwrap()..];
                }
                let rest_t = rest.trim_start();
                let Some((one, used)) = literal(rest_t) else { continue };
                let line = text[..start].lines().count();
                let place = format!("{rel}:{line}");
                let mut other = None;
                if plural {
                    let r = rest_t[used..].trim_start().strip_prefix(',').unwrap().trim_start();
                    other = Some(literal(r).expect("tn!'s plural must be a literal").0);
                }
                let m = out.entry(one).or_default();
                if other.is_some() {
                    m.plural = other;
                }
                m.places.push(place);
            }
        }
        out
    }

    fn po_quote(s: &str) -> String {
        let esc = s.replace('\\', "\\\\").replace('"', "\\\"").replace('\t', "\\t");
        if !esc.contains('\n') {
            return format!("\"{}\"", esc.replace('\n', "\\n"));
        }
        let mut out = String::from("\"\"");
        let parts: Vec<&str> = esc.split_inclusive('\n').collect();
        for p in parts {
            out.push_str(&format!("\n\"{}\"", p.replace('\n', "\\n")));
        }
        out
    }

    pub fn pot(msgs: &BTreeMap<String, Msg>) -> String {
        let mut o = String::from("# Pogue's text, for translating: i18n/<language>.po. Written by `UPDATE_POT=1 cargo test i18n`.\n\
                                  msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n");
        for (id, m) in msgs {
            for p in &m.places {
                o += &format!("#: {p}\n");
            }
            o += &format!("msgid {}\n", po_quote(id));
            match &m.plural {
                Some(pl) => o += &format!("msgid_plural {}\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n\n", po_quote(pl)),
                None => o += "msgstr \"\"\n\n",
            }
        }
        o
    }

    fn names(s: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut rest = s.replace("{{", "").replace("}}", "");
        while let Some(p) = rest.find('{') {
            let r = &rest[p + 1..];
            match r.find('}') {
                Some(e) if r[..e].chars().all(|c| c.is_alphanumeric() || c == '_') && e > 0 => {
                    out.insert(r[..e].to_string());
                    rest = r[e + 1..].to_string();
                }
                _ => rest = r.to_string(),
            }
        }
        out
    }

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
    }

    #[test]
    fn pot_is_up_to_date() {
        let msgs = extract(&root().join("src"));
        let want = pot(&msgs);
        let path = root().join("i18n/pogue.pot");
        if std::env::var_os("UPDATE_POT").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(have == want, "i18n/pogue.pot is out of date: run UPDATE_POT=1 cargo test i18n, then translate what's new");
    }

    /// Every language has every string, with the same {names}, and the right number of plural forms.
    #[test]
    fn every_language_is_complete() {
        let msgs = extract(&root().join("src"));
        let mut problems = Vec::new();
        for (i, l) in LANGUAGES.iter().enumerate().skip(1) {
            let cat = parse_po(l.po);
            let forms = (0..200u64).map(l.plural).max().unwrap() + 1;
            let mut missing = 0;
            for (id, m) in &msgs {
                let Some(t) = cat.get(id).filter(|t| t.iter().any(|s| !s.is_empty())) else {
                    missing += 1;
                    continue;
                };
                let want = names(id);
                // a plural entry's forms may each use any name of either English form ({n} only in the plural, as in
                // "Its setup disk" / "Its {n} setup disks"), or leave one out where that reads naturally
                let mut allowed = want.clone();
                if let Some(p) = &m.plural {
                    allowed.extend(names(p));
                }
                for s in t {
                    if names(s) != want && !(m.plural.is_some() && names(s).is_subset(&allowed)) {
                        problems.push(format!("{}: {:?} has {:?}, not {:?}", l.code, id, names(s), want));
                    }
                }
                if m.plural.is_some() && t.len() != forms {
                    problems.push(format!("{}: {:?} has {} plural forms, not {forms}", l.code, id, t.len()));
                }
            }
            if missing > 0 {
                problems.push(format!("{}: {missing} of {} strings untranslated", l.code, msgs.len()));
            }
            let _ = i;
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }


    /// Calls that show text: their string literals must go through t!/tn! (or carry `// not translated: <why>` on the
    /// line, for text that isn't shown: a log line, a report, an ID).
    const SHOWS: &[&str] = &["label(", "button(", "small_button(", "on_hover_text(", "on_disabled_hover_text(", "dim(", "heading(",
        "colored_label(", "radio_value(", "radio(", "selectable_value(", "selectable_label(", "checkbox(", "Checkbox::new(", "check(",
        "banner(", "RichText::new(", "Label::new(", "Button::new(", "hint_text(", "queue(", "step(", "CollapsingHeader::new(",
        "with_title(", "menu_button(", "toggle_value(", "notice(", "warn(", "info(", "Err(format!(", "Err(\"", "ok_or(\"", "ok_or_else(|| format!(",
        "map_err(|e| format!(", "ok_or_else(||", "progress(", "set_text(", "set_title("];

    /// Files whose text is never shown, or is sent to the developer in English (crash reports, analytics, diagnostics).
    const NOT_SHOWN: &[&str] = &["src/i18n.rs", "src/crash_report.rs", "src/diag.rs", "src/analytics.rs", "src/knownapps_schema.rs",
                                "src/dev.rs", "src/dev/builds.rs", "src/dev/copy.rs", "src/dev/rehearsal.rs", "src/dev/state.rs", "src/ui/dev.rs"];

    /// Text shown without t!: "file:line: the line".
    pub fn untranslated(src: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut files = Vec::new();
        fn walk(d: &Path, files: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() { walk(&p, files) } else if p.extension().is_some_and(|x| x == "rs") { files.push(p) }
            }
        }
        walk(src, &mut files);
        files.sort();
        for f in files {
            let rel = f.strip_prefix(src.parent().unwrap()).unwrap().display().to_string();
            if NOT_SHOWN.contains(&rel.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(&f).unwrap();
            for (n, line) in text.lines().enumerate() {
                // the tests at the end of a file aren't shown
                if line.trim_start().starts_with("#[cfg(test)]") {
                    break;
                }
                let code = line.trim_start();
                if code.starts_with("//") || line.contains("// not translated") {
                    continue;
                }
                // (what a notice is about isn't shown)
                let mut line = line.to_string();
                for about in ["About::Topic(\"", "About::Of(\"", "About::update(\""] {
                    if let Some((before, after)) = line.split_once(about) {
                        line = format!("{before}{}", after.split_once('"').map_or("", |a| a.1));
                    }
                }
                for call in SHOWS {
                    let Some(p) = line.find(call) else { continue };
                    let after = &line[p + call.len()..];
                    // a literal of words straight in the call, not inside t!(…)/tn!(…)
                    let Some(q) = after.find('"') else { continue };
                    let before = &after[..q];
                    if before.contains("t!(") || before.contains("tn!(") {
                        continue;
                    }
                    let lit = &after[q + 1..];
                    let word = lit.chars().take_while(|c| *c != '"').collect::<String>();
                    if word.chars().filter(|c| c.is_alphabetic()).count() >= 3 && word.chars().next().is_some_and(|c| c.is_alphabetic() || c == '{')
                        && word.contains(|c: char| c.is_ascii_lowercase()) && !word.contains("::") && !word.starts_with("http")
                        && !before.contains("format!(\"{") {
                        out.push(format!("{rel}:{}: {}", n + 1, line.trim()));
                        break;
                    }
                }
            }
        }
        out
    }

    #[test]
    fn shown_text_is_translated() {
        let found = untranslated(&root().join("src"));
        assert!(found.is_empty(), "{} lines show text without t!:\n{}", found.len(), found.join("\n"));
    }

    #[test]
    fn values_in_right_to_left_text() {
        for (v, alone) in [("Room 2: PC", true), ("game.exe", true), ("Halo", false), ("Half Life", false), ("12:30", false), ("لعبة: 2", false), ("لعبة (PC)", true)] {
            assert_eq!(isolated(v.into()) != v, alone, "{v}");
        }
    }
    #[test]
    fn plurals_fill_and_po() {
        assert_eq!(slavic(1), 0);
        assert_eq!(slavic(3), 1);
        assert_eq!(slavic(12), 2);
        assert_eq!(slavic(22), 1);
        assert_eq!(polish(1), 0);
        assert_eq!(polish(21), 2);
        assert_eq!(fill("{a} and {b} {{x}}", &[("a", &1), ("b", &"two")]), "1 and two {x}");
        let po = parse_po("msgid \"\"\nmsgstr \"h\"\n\n#, fuzzy\nmsgid \"x\"\nmsgstr \"y\"\n\nmsgid \"Hi \\\"you\\\"\"\n\"\\n\"\nmsgstr \"Kia ora\"\n\nmsgid \"{n} game\"\nmsgid_plural \"{n} games\"\nmsgstr[0] \"a\"\nmsgstr[1] \"b\"\n");
        assert_eq!(po.get("Hi \"you\"\n").unwrap()[0], "Kia ora");
        assert!(po.get("x").is_none());
        assert_eq!(po.get("{n} game").unwrap(), &vec!["a".to_string(), "b".to_string()]);
        assert_eq!(match_locale("pt_PT.UTF-8"), Some("pt-BR"));
        for (locale, code) in [("zh_TW", "zh-TW"), ("zh_HK.UTF-8", "zh-TW"), ("zh_MO", "zh-TW"), ("zh-Hant", "zh-TW"), ("zh_Hant_SG", "zh-TW"), ("zh_CN", "zh-CN"),
                               ("zh_SG", "zh-CN"), ("zh-Hans-HK", "zh-CN"), ("zh", "zh-CN"), ("ar_EG.UTF-8", "ar"), ("hi_IN", "hi"), ("th_TH", "th"),
                               ("vi_VN", "vi"), ("id_ID", "id"), ("in_ID", "id")] {
            assert_eq!(match_locale(locale), Some(code), "{locale}");
        }
        assert_eq!([0, 1, 2, 3, 10, 11, 99, 100, 102, 103, 111, 200].map(arabic), [0, 1, 2, 3, 3, 4, 4, 5, 5, 3, 4, 5]);
        assert_eq!(match_locale("en_NZ.UTF-8"), Some("en"));
        assert_eq!(match_locale("C"), None);
        let mut cat = HashMap::new();
        cat.insert("couldn't read its disc: {e}".to_string(), vec!["impossible de lire son disque : {e}".to_string()]);
        cat.insert("{file} is missing".to_string(), vec!["{file} est introuvable".to_string()]);
        assert_eq!(to_english_in(&cat, "impossible de lire son disque : a.iso est introuvable", 0), "couldn't read its disc: a.iso is missing");
        assert_eq!(to_english_in(&cat, "autre chose", 0), "autre chose");
    }

    #[test]
    fn extracts_literals() {
        let d = std::env::temp_dir().join(format!("pogue-i18n-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/a.rs"), "let a = t!(\"Play\"); let b = t!(\"Hi {x}\\n\\\n   there\", x); let c = tn!(v.len(), \"{n} game\", \"{n} games\"); assert!(\"no\"); const K: &str = n!(\"Kept\");").unwrap();
        let m = extract(&d.join("src"));
        assert!(m.contains_key("Play"));
        assert!(m.contains_key("Kept"));
        assert!(m.contains_key("Hi {x}\nthere"));
        assert_eq!(m.get("{n} game").unwrap().plural.as_deref(), Some("{n} games"));
        assert_eq!(m.len(), 4);
        let _ = std::fs::remove_dir_all(d);
    }
}
