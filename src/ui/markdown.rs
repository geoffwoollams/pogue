//! A release's notes in a window: its headings, lists, bold words and links' words, without the marks they are written with.
use super::fonts::Weight;
use super::theme;
use eframe::egui::{self, RichText};
use std::sync::Arc;

#[derive(Debug, PartialEq)]
enum Line {
    Heading(String),
    /// How far in, its dot or number, and its words.
    Item(usize, String, String),
    Text(String),
    /// A command, as it is.
    Code(String),
    Gap,
}

fn lines(text: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut code = false;
    for l in text.lines().map(str::trim_end) {
        let t = l.trim_start();
        if t.starts_with("```") {
            code = !code;
            continue;
        }
        let numbered = |t: &str| {
            let n = t.bytes().take_while(u8::is_ascii_digit).count();
            // (a line may go on with a year)
            let mark = (1..=3).contains(&n) && matches!(t.get(n..n + 2), Some(". " | ") "));
            mark.then(|| (t[..=n].to_string(), t[n + 2..].to_string()))
        };
        let item = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)).map(|i| ("•".to_string(), i.to_string())).or_else(|| numbered(t));
        let heading = t.trim_start_matches('#');
        // (a table: its rows as lines, without the one under its heads)
        let row = t.strip_prefix('|').map(|r| r.trim_end_matches('|').split('|').map(str::trim).collect::<Vec<_>>());
        let line = match (item, row) {
            _ if code => Line::Code(l.into()),
            _ if t.is_empty() => Line::Gap,
            _ if heading.len() < t.len() && heading.starts_with(' ') => Line::Heading(heading.trim().replace("**", "")),
            (Some((mark, i)), _) => Line::Item((l.len() - t.len()) / 2, mark, i.trim().into()),
            (_, Some(row)) if row.iter().all(|c| c.chars().all(|c| "-: ".contains(c))) => continue,
            (_, Some(row)) => Line::Text(row.join("   ")),
            _ => {
                // (a line goes on until an empty one)
                if let Some(Line::Text(before) | Line::Item(_, _, before)) = out.last_mut().filter(|l| !matches!(l, Line::Text(t) if t.contains("   "))) {
                    *before += " ";
                    *before += t;
                    continue;
                }
                Line::Text(t.into())
            }
        };
        out.push(line);
        if matches!(out[..], [.., Line::Gap, Line::Gap] | [Line::Gap]) {
            out.pop();
        }
    }
    out
}

/// The words of a line, and which of them are bold. A link is only its words.
fn words(line: &str) -> Vec<(String, bool)> {
    let mut plain = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('[') {
        let link = rest[at + 1..].split_once("](").and_then(|(words, to)| Some((words, to.split_once(')')?.1))).filter(|(w, _)| !w.contains(['[', ']']));
        match link {
            Some((words, after)) => {
                plain += rest[..at].trim_end_matches('!');
                plain += words;
                rest = after;
            }
            None => {
                plain += &rest[..=at];
                rest = &rest[at + 1..];
            }
        }
    }
    plain += rest;
    let plain = plain.replace('`', "");
    // (one that isn't closed is no mark)
    let parts: Vec<&str> = plain.split("**").collect();
    if parts.len() % 2 == 0 {
        return vec![(plain, false)];
    }
    parts.into_iter().enumerate().filter(|(_, p)| !p.is_empty()).map(|(i, p)| (p.to_string(), i % 2 == 1)).collect()
}

pub(super) fn show(ui: &mut egui::Ui, text: &str) {
    let label = |ui: &mut egui::Ui, line: &str| {
        let mut job = egui::text::LayoutJob::default();
        for (w, bold) in words(line) {
            let w = RichText::new(w).color(ui.visuals().text_color());
            let w = if bold { w.bold() } else { w };
            w.append_to(&mut job, ui.style(), egui::FontSelection::Default, egui::Align::Center);
        }
        ui.add(egui::Label::new(job).wrap());
    };
    // (worked out once, not for every picture)
    let id = egui::Id::new("markdown").with(text);
    let known = ui.data(|d| d.get_temp::<Arc<Vec<Line>>>(id));
    let all = known.unwrap_or_else(|| {
        let all = Arc::new(lines(text));
        ui.data_mut(|d| d.insert_temp(id, all.clone()));
        all
    });
    for l in all.iter() {
        match l {
            Line::Heading(h) => {
                ui.add(egui::Label::new(RichText::new(h).title().size(theme::SUBTITLE)).wrap());
            }
            Line::Item(deep, mark, i) => {
                ui.horizontal_top(|ui| {
                    ui.add_space(8.0 + 16.0 * (*deep).min(4) as f32);
                    ui.label(mark);
                    label(ui, i);
                });
            }
            Line::Text(t) => label(ui, t),
            Line::Code(c) => {
                ui.add(egui::Label::new(RichText::new(c).monospace().size(theme::SMALL)).wrap());
            }
            Line::Gap => ui.add_space(4.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_releases_notes() {
        let got = lines("\n## New in 1.2\n\n\n- **Kites** fly\n  higher\n  - and further\n\n| Yours | Get |\n| --- | :-: |\n| PC | `kites` |\n```\n# run it\n```\nOne\ntwo #3");
        let text = |t: &str| t.to_string();
        assert_eq!(got, [Line::Heading(text("New in 1.2")), Line::Gap, Line::Item(0, text("•"), text("**Kites** fly higher")), Line::Item(1, text("•"), text("and further")), Line::Gap,
            Line::Text(text("Yours   Get")), Line::Text(text("PC   `kites`")), Line::Code(text("# run it")), Line::Text(text("One two #3"))]);
    }

    #[test]
    fn numbered_lists() {
        let item = |n: &str, t: &str| Line::Item(0, n.into(), t.into());
        assert_eq!(lines("1. Open it\n2. Wait\n   a while\n10) Play"), [item("1.", "Open it"), item("2.", "Wait a while"), item("10)", "Play")]);
        assert_eq!(lines("It is from\n1999. Nearly 1.5 times"), [Line::Text("It is from 1999. Nearly 1.5 times".into())]);
    }

    #[test]
    fn words_without_their_marks() {
        let of = |l: &str| words(l).into_iter().map(|(w, b)| if b { w.to_uppercase() } else { w }).collect::<String>();
        assert_eq!(of("**Boats** float: see [the `list`](https://example.com/a_b) [1], 2 ** 3"), "**Boats** float: see the list [1], 2 ** 3");
        assert_eq!(of("**Boats** float: [more](https://example.com) and ![x](y.png)"), "BOATS float: more and x");
        assert_eq!(of("a_b [c] é"), "a_b [c] é");
    }
}
