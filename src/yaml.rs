//! Just enough YAML to read the game files Lutris and Bottles write: block mappings and lists, plain and quoted
//! scalars (folded over several lines, as PyYAML wraps long paths), `|` and `>` blocks, and empty `{}` and `[]`.
//! Anchors, tags and flow collections with something in them are read as plain text.

#[derive(Debug, Clone, PartialEq)]
pub enum Yaml {
    Map(Vec<(String, Yaml)>),
    List(Vec<Yaml>),
    Str(String),
}

impl Yaml {
    pub fn get(&self, key: &str) -> Option<&Yaml> {
        match self {
            Yaml::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    /// A value a few keys down: `y.path(&["game", "exe"])`.
    pub fn path(&self, keys: &[&str]) -> Option<&Yaml> {
        keys.iter().try_fold(self, |y, k| y.get(k))
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Yaml::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
    /// A non-empty string a few keys down.
    pub fn text(&self, keys: &[&str]) -> Option<String> {
        self.path(keys).and_then(Yaml::str).map(str::to_string).filter(|s| !s.is_empty() && s != "~" && s != "null")
    }
    pub fn entries(&self) -> &[(String, Yaml)] {
        match self {
            Yaml::Map(m) => m,
            _ => &[],
        }
    }
}

struct Line<'a> {
    indent: usize,
    text: &'a str,
}

pub fn parse(src: &str) -> Yaml {
    let lines: Vec<Line> = src
        .lines()
        .filter(|l| !l.starts_with("---") && !l.starts_with("..."))
        .map(|l| {
            let t = l.trim_end();
            Line { indent: t.len() - t.trim_start().len(), text: t.trim_start() }
        })
        .collect();
    let mut i = 0;
    block(&lines, &mut i, 0)
}

fn skip_blank(lines: &[Line], i: &mut usize) {
    while *i < lines.len() && (lines[*i].text.is_empty() || lines[*i].text.starts_with('#')) {
        *i += 1;
    }
}

/// A mapping or a list starting at line `i`, whose lines are indented at least `min`.
fn block(lines: &[Line], i: &mut usize, min: usize) -> Yaml {
    skip_blank(lines, i);
    if *i >= lines.len() || lines[*i].indent < min {
        return Yaml::Str(String::new());
    }
    let indent = lines[*i].indent;
    if lines[*i].text == "-" || lines[*i].text.starts_with("- ") {
        let mut items = Vec::new();
        loop {
            skip_blank(lines, i);
            if *i >= lines.len() || lines[*i].indent != indent || !(lines[*i].text == "-" || lines[*i].text.starts_with("- ")) {
                break;
            }
            let rest = lines[*i].text[1..].trim_start();
            if rest.is_empty() {
                *i += 1;
                items.push(block(lines, i, indent + 1));
            } else if key_value(rest).is_some() {
                // "- key: value" starts a mapping whose other keys line up with "key"
                let inner = indent + (lines[*i].text.len() - rest.len());
                items.push(mapping(lines, i, inner, Some(rest)));
            } else {
                items.push(scalar_value(lines, i, rest, indent));
            }
        }
        return Yaml::List(items);
    }
    mapping(lines, i, indent, None)
}

/// "key: value" (the value may be empty), with the key unquoted.
fn key_value(t: &str) -> Option<(String, &str)> {
    let (key, rest) = if t.starts_with('"') || t.starts_with('\'') {
        let q = t.chars().next()?;
        let end = t[1..].find(q)? + 1;
        (unquote(&t[..=end]), &t[end + 1..])
    } else {
        let j = t.find(": ").or_else(|| t.strip_suffix(':').map(|s| s.len()))?;
        (t[..j].trim().to_string(), &t[j..])
    };
    let rest = rest.strip_prefix(':')?;
    if !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    Some((key, rest.trim()))
}

/// The mapping whose keys sit at `indent`. `first` is the text of its first line when that line began with "- ".
fn mapping(lines: &[Line], i: &mut usize, indent: usize, first: Option<&str>) -> Yaml {
    let mut out = Vec::new();
    let mut pending = first;
    loop {
        let text = match pending.take() {
            Some(t) => t,
            None => {
                skip_blank(lines, i);
                if *i >= lines.len() || lines[*i].indent != indent {
                    break;
                }
                let t = lines[*i].text;
                if t.starts_with("- ") || t == "-" {
                    break;
                }
                t
            }
        };
        let Some((key, value)) = key_value(text) else {
            *i += 1;
            continue;
        };
        if value.is_empty() || value.starts_with('#') || value.starts_with('&') {
            *i += 1;
            skip_blank(lines, i);
            // a list may sit at the key's own indentation
            let nested = *i < lines.len()
                && (lines[*i].indent > indent || (lines[*i].indent == indent && (lines[*i].text.starts_with("- ") || lines[*i].text == "-")));
            out.push((key, if nested { block(lines, i, indent) } else { Yaml::Str(String::new()) }));
        } else {
            out.push((key, scalar_value(lines, i, value, indent)));
        }
    }
    Yaml::Map(out)
}

/// A scalar whose first part is `first` (on line `i`), with the lines after it indented more than `indent`.
fn scalar_value(lines: &[Line], i: &mut usize, first: &str, indent: usize) -> Yaml {
    *i += 1;
    let mut more: Vec<&str> = Vec::new();
    while *i < lines.len() && (lines[*i].text.is_empty() || lines[*i].indent > indent) {
        more.push(lines[*i].text);
        *i += 1;
    }
    while more.last() == Some(&"") {
        more.pop();
    }
    let first = first.trim();
    if first == "{}" {
        return Yaml::Map(Vec::new());
    }
    if first == "[]" {
        return Yaml::List(Vec::new());
    }
    if first.starts_with('|') || first.starts_with('>') {
        let sep = if first.starts_with('|') { "\n" } else { " " };
        return Yaml::Str(more.join(sep));
    }
    let mut s = first.to_string();
    for m in more {
        // a blank line in a folded scalar is a line break; otherwise the lines join with a space
        if m.is_empty() { s.push('\n') } else { if !s.ends_with('\n') { s.push(' ') } s.push_str(m) }
    }
    if !(s.starts_with('"') || s.starts_with('\'')) {
        if let Some(j) = s.find(" #") {
            s.truncate(j);
        }
    }
    Yaml::Str(unquote(s.trim()))
}

fn unquote(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return s[1..s.len() - 1].replace("''", "'");
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let mut out = String::new();
        let mut chars = s[1..s.len() - 1].chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('0') => out.push('\0'),
                Some(' ') => out.push(' '),
                Some(other) => out.push(other),
                None => {}
            }
        }
        return out;
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lutris() {
        let y = parse("game:\n  exe: /home/u/Games/max-payne-3/drive_c/Games/Max Payne 3 - Complete Edition/Max\n    Payne 3/MaxPayne3.exe\n  prefix: /home/u/Games/max-payne-3\ngame_slug: max-payne-3\nname: Max Payne 3\nscript:\n  files:\n  - setupfile: N/A:Select the setup file\n  installer:\n  - task:\n      arch: win64\n      prefix: $GAMEDIR\nsystem:\n  env:\n    LC_ALL: ''\nversion: Setup file\n");
        assert_eq!(y.text(&["game", "exe"]).as_deref(), Some("/home/u/Games/max-payne-3/drive_c/Games/Max Payne 3 - Complete Edition/Max Payne 3/MaxPayne3.exe"));
        assert_eq!(y.text(&["name"]).as_deref(), Some("Max Payne 3"));
        assert_eq!(y.text(&["game_slug"]).as_deref(), Some("max-payne-3"));
        assert_eq!(y.path(&["system", "env", "LC_ALL"]), Some(&Yaml::Str(String::new())));
        let Some(Yaml::List(inst)) = y.path(&["script", "installer"]) else { panic!() };
        assert_eq!(inst[0].text(&["task", "arch"]).as_deref(), Some("win64"));
        assert_eq!(y.text(&["version"]).as_deref(), Some("Setup file"));
    }

    #[test]
    fn bottles() {
        let y = parse("Name: Games\nPath: Games\nExternal_Programs:\n  5f1c-aa:\n    arguments: ''\n    executable: Game.exe\n    name: \"My Game\"\n    path: C:\\Games\\My Game\\Game.exe\n  other: {}\nInstalled_Dependencies: []\n");
        let progs = y.get("External_Programs").unwrap();
        assert_eq!(progs.entries().len(), 2);
        assert_eq!(progs.entries()[0].1.text(&["name"]).as_deref(), Some("My Game"));
        assert_eq!(progs.entries()[0].1.text(&["path"]).as_deref(), Some("C:\\Games\\My Game\\Game.exe"));
        assert_eq!(y.get("Installed_Dependencies"), Some(&Yaml::List(vec![])));
    }

    #[test]
    fn lists_at_key_indent() {
        let y = parse("a:\n- x\n- y: 1\n  z: 2\nb: c # note\n");
        assert_eq!(y.get("a"), Some(&Yaml::List(vec![Yaml::Str("x".into()),
            Yaml::Map(vec![("y".into(), Yaml::Str("1".into())), ("z".into(), Yaml::Str("2".into()))])])));
        assert_eq!(y.text(&["b"]).as_deref(), Some("c"));
    }
}
