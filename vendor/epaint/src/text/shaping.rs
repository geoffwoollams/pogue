//! Added to epaint 0.31.1: text in scripts whose letters change with their neighbours (Devanagari, Thai, Arabic …) is
//! shaped with `harfrust`, text that is read from right to left is put in its order with `unicode-bidi`, and a whole
//! interface can be read from right to left.
//!
//! Text that needs none of it is laid out by epaint's own code, as ever. A [`Glyph`] is still one character, in the order of
//! the text; what is drawn for a cluster of several hangs on its first one.
//!
//! In a right-to-left interface the program lays everything out from left to right as before, and the finished picture is
//! turned round ([`set_mirror_width`]). Text is laid out turned round already, so that it can be read afterwards.

use std::ops::Range;
#[cfg(not(test))]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU32, Ordering};

use emath::{pos2, vec2};
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation as _;

use super::font::{Font, UvRect};
use super::text_layout::{push_glyph, Paragraph, PointScale};
use super::{FontsImpl, Glyph, LayoutJob, Row};

#[cfg(not(test))]
static RIGHT_TO_LEFT: AtomicBool = AtomicBool::new(false);
static MIRROR_WIDTH: AtomicU32 = AtomicU32::new(0);

/// Whether the interface is read from right to left: its picture is turned round, and a text with letters of a
/// right-to-left script starts at the right whatever its first letter is.
pub fn set_right_to_left(on: bool) {
    #[cfg(test)]
    return tests::RIGHT_TO_LEFT.set(on);
    #[cfg(not(test))]
    RIGHT_TO_LEFT.store(on, Ordering::Relaxed);
}

pub fn right_to_left() -> bool {
    #[cfg(test)]
    return tests::RIGHT_TO_LEFT.get();
    #[cfg(not(test))]
    RIGHT_TO_LEFT.load(Ordering::Relaxed)
}

/// How wide the window is, in points, for turning its picture round. To be told before each frame.
pub fn set_mirror_width(width: f32) {
    MIRROR_WIDTH.store(width.to_bits(), Ordering::Relaxed);
}

/// The width to turn a picture round in, in a right-to-left interface.
pub fn mirror_width() -> Option<f32> {
    let width = f32::from_bits(MIRROR_WIDTH.load(Ordering::Relaxed));
    (right_to_left() && width > 0.0).then_some(width)
}

/// Whether the cursor goes the other way through this text than through the interface: to the end of it with the arrow
/// that goes back.
pub fn runs_against(text: &str) -> bool {
    let first = text.split('\n').next().unwrap_or("");
    starts_at_the_right(first) != right_to_left()
}

/// What a glyph's `flags` say.
pub(crate) const JOINED: u8 = 1; // it can't be parted from the one before
pub(crate) const NO_CURSOR: u8 = 2; // no cursor goes before it
pub(crate) const LEFTWARD: u8 = 4; // the text goes on to its left
pub(crate) const BREAK_AFTER: u8 = 8; // a word ends with it, without a space

/// A picture of a letter or mark, at an offset from the glyph it hangs on.
pub(crate) struct Drawn {
    pub uv_rect: UvRect,
    pub x: f32,
    pub y: f32,
}

/// Whether this text can't be laid out letter by letter from left to right.
pub(crate) fn needed(text: &str) -> bool {
    text.chars().any(|c| c >= '\u{300}' && (is_complex(c) || is_control(c))) || (right_to_left() && text.split('\n').any(has_bullet))
}

/// Letters that change with their neighbours, or are read from right to left, and marks that go on others.
fn is_complex(c: char) -> bool {
    matches!(c as u32,
        0x300..=0x36f | 0x483..=0x489 | 0x590..=0x109f | 0x1100..=0x11ff | 0x1700..=0x18af | 0x1900..=0x1cff | 0x1dc0..=0x1dff
        | 0xa800..=0xa82f | 0xa840..=0xa95f | 0xa960..=0xa9ff | 0xaa00..=0xaaff | 0xabc0..=0xabff | 0xd7b0..=0xd7ff
        | 0xfb1d..=0xfdff | 0xfe20..=0xfe2f | 0xfe70..=0xfefc | 0x10800..=0x11fff | 0x1e800..=0x1eeff)
}

/// Marks that belong to a letter of any script.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36f | 0x483..=0x489 | 0x1dc0..=0x1dff | 0xfe20..=0xfe2f)
}

/// Characters that say how the text around them is ordered.
fn is_control(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Zero width joiner and non-joiner.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// Scripts without spaces between words.
fn is_unspaced(c: char) -> bool {
    matches!(c as u32, 0xe00..=0xeff | 0x1000..=0x109f | 0x1780..=0x17ff)
}

/// A rough script: letters of two are shaped apart.
fn script(c: char) -> u32 {
    match c as u32 {
        0x590..=0x5ff | 0xfb1d..=0xfb4f => 1,
        0x600..=0x6ff | 0x750..=0x77f | 0x870..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfefc => 2,
        0x1100..=0x11ff | 0xa960..=0xa97f | 0xd7b0..=0xd7ff => 3,
        c => 16 + c / 0x80,
    }
}

/// Chinese, Japanese and Korean writing: a run of it comes from one font where one has it all.
pub(crate) fn is_east_asian(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xffef | 0x20000..=0x3ffff)
}

/// The font for a run of it at the start of `rest`: one that has all there is in the text, so that its signs suit the letters,
/// else one that has all of the run.
pub(crate) fn east_asian_font(font: &Font, all: impl Iterator<Item = char> + Clone, rest: impl Iterator<Item = char> + Clone) -> Option<usize> {
    font.font_with(all.filter(|c| is_east_asian(*c))).or_else(|| font.font_with(rest.take_while(|c| is_east_asian(*c))))
}

fn is_right_to_left(c: char) -> bool {
    c >= '\u{590}' && matches!(bidi_class(c), BidiClass::R | BidiClass::AL)
}

fn starts_at_the_right(text: &str) -> bool {
    if right_to_left() {
        text.chars().any(is_right_to_left) || has_bullet(text)
    } else {
        // (its first letter says it)
        text.chars().find_map(|c| match bidi_class(c) {
            BidiClass::L => Some(false),
            BidiClass::R | BidiClass::AL => Some(true),
            _ => None,
        }).unwrap_or(false)
    }
}

/// The parts of a right-to-left text that stay in their own left-to-right order with the signs at their ends: paths,
/// commands, "1.5 GB", names of several words. By character.
fn left_to_right_parts(text: &[char]) -> Vec<Range<usize>> {
    const SENTENCE: &str = ".,:;!?…،؛؟";
    // (a vowel sign is its letter's)
    let mut right = vec![false; text.len()];
    for (i, &c) in text.iter().enumerate() {
        right[i] = is_right_to_left(c) || i > 0 && right[i - 1] && bidi_class(c) == BidiClass::NSM;
    }
    let letter = |c: char| c.is_alphabetic() && !is_right_to_left(c);
    let mut parts: Vec<Range<usize>> = Vec::new();
    let mut open = false; // whether the next word may belong to the last part
    let mut i = 0;
    while i < text.len() {
        if text[i].is_whitespace() {
            i += 1;
            continue;
        }
        let mut start = i;
        let after_letter = i > 0 && right[i - 1];
        while i < text.len() && !text[i].is_whitespace() && !right[i] {
            i += 1;
        }
        if i == start {
            // a right-to-left letter
            i += 1;
            open = false;
            continue;
        }
        if after_letter {
            // joined to a word (a prefix, as in "the .iso"): only what a path or an ending begins with is its own
            while start < i && !text[start].is_alphanumeric() && !"./~\\".contains(text[start]) {
                start += 1;
            }
        }
        let mut end = i;
        if i < text.len() && right[i] {
            while end > start && !text[end - 1].is_alphanumeric() {
                end -= 1;
            }
        }
        let word = &text[start..end];
        let own = word.iter().any(|&c| letter(c) || c.is_ascii_digit()) && !word.iter().any(|&c| is_control(c));
        if !own {
            open = false;
            continue;
        }
        if open && !after_letter && parts.last().is_some_and(|p| p.end + 1 == start) {
            parts.last_mut().unwrap().end = end;
        } else {
            parts.push(start..end);
        }
        open = end == i && !SENTENCE.contains(word[word.len() - 1]);
    }
    // a bracket whose other half is elsewhere is the sentence's, not the part's
    let mut whole = Vec::new();
    for p in parts {
        let mut open: Vec<usize> = Vec::new();
        let mut lone: Vec<usize> = Vec::new();
        for i in p.clone() {
            let Some((opens, other)) = other_half(text[i]) else { continue };
            if opens {
                open.push(i);
            } else if open.last().is_some_and(|o| text[*o] == other) {
                open.pop();
            } else {
                lone.push(i);
            }
        }
        lone.extend(open);
        lone.sort_unstable();
        let mut start = p.start;
        for end in lone.into_iter().chain([p.end]) {
            whole.push(start..end);
            start = end + 1;
        }
    }
    let mut parts = whole;
    let quotes = |r: &Range<usize>, c: char| text[r.clone()].iter().filter(|&&x| x == c).count();
    let quote = |c: char| c == '"' || c == '\'';
    for p in &mut parts {
        while let Some(&last) = text[p.clone()].last() {
            if !(last.is_whitespace() || SENTENCE.contains(last) || (quote(last) && quotes(p, last) % 2 == 1)) {
                break;
            }
            p.end -= 1;
        }
        while let Some(&first) = text[p.clone()].first() {
            if !(first.is_whitespace() || (quote(first) && quotes(p, first) % 2 == 1)) {
                break;
            }
            p.start += 1;
        }
    }
    // (numbers alone are ordered right without help, unless they have a sign)
    parts.retain(|p| {
        let part = &text[p.clone()];
        part.iter().any(|&c| letter(c)) || (part.iter().any(|c| "-+−×*#=<>~".contains(*c)) && !part.contains(&'–'))
    });
    parts
}

/// Whether a bracket or a pair's quotation mark opens, and its other half.
fn other_half(c: char) -> Option<(bool, char)> {
    ["()", "[]", "{}", "«»", "“”"].iter().find_map(|pair| {
        let (open, close) = (pair.chars().next()?, pair.chars().last()?);
        if c == open { Some((true, close)) } else { (c == close).then_some((false, open)) }
    })
}

/// A bullet or another sign, and then text: it stands where the line starts, also before a name in other letters.
fn has_bullet(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| !c.is_ascii() && !c.is_alphanumeric() && !is_complex(c)) && chars.next().is_some_and(char::is_whitespace)
}

/// The level of each character (odd: from right to left), and whether the text starts at the right.
fn levels(text: &[char]) -> (Vec<u8>, bool) {
    let whole: String = text.iter().collect();
    if !text.iter().any(|&c| is_right_to_left(c) || is_control(c)) && !(right_to_left() && has_bullet(&whole)) {
        return (vec![0; text.len()], false);
    }
    let right = starts_at_the_right(&whole);
    let parts = if right { left_to_right_parts(text) } else { Vec::new() };
    // with the parts marked, for the algorithm only
    let mut marked = String::with_capacity(whole.len() + parts.len() * 6);
    let mut places = Vec::with_capacity(text.len());
    let mut next = parts.iter().peekable();
    for (i, c) in text.iter().enumerate() {
        if next.peek().is_some_and(|p| p.start == i) {
            marked.push('\u{2066}');
        }
        places.push(marked.len());
        // (a paragraph is one line here, whatever is in it)
        marked.push(if bidi_class(*c) == BidiClass::B { ' ' } else { *c });
        if next.peek().is_some_and(|p| p.end == i + 1) {
            marked.push('\u{2069}');
            next.next();
        }
    }
    let info = BidiInfo::new(&marked, Some(if right { Level::rtl() } else { Level::ltr() }));
    (places.into_iter().map(|p| info.levels[p].number()).collect(), right)
}

/// The sign to draw for one in right-to-left text.
fn turned(c: char) -> char {
    const PAIRS: [(char, char); 8] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('«', '»'), ('‹', '›'), ('≤', '≥'), ('⟨', '⟩')];
    for (a, b) in PAIRS {
        if c == a {
            return b;
        }
        if c == b {
            return a;
        }
    }
    c
}

/// Lays out the paragraphs of a text that needs shaping, each in the order of its characters and as one long row. Rows are
/// put in the order they are read in by [`arrange_row`], once they are broken.
pub(super) fn paragraphs(fonts: &mut FontsImpl, job: &LayoutJob, drawn: &mut Vec<Drawn>) -> Vec<Paragraph> {
    let mut out = vec![Paragraph::from_section_index(0)];
    let mut text: Vec<char> = Vec::new();
    let mut sections: Vec<u32> = Vec::new();
    let wrap_width = job.effective_wrap_width();
    let mut finish = |fonts: &mut FontsImpl, out: &mut Vec<Paragraph>, text: &mut Vec<char>, sections: &mut Vec<u32>| {
        shape_paragraph(fonts, job, text, sections, out.last_mut().unwrap(), drawn);
        let paragraph = out.last_mut().unwrap();
        if paragraph.glyphs.last().is_some_and(|g| g.max_x() > wrap_width) {
            find_words(text, &mut paragraph.glyphs);
        }
        text.clear();
        sections.clear();
    };
    for (index, section) in job.sections.iter().enumerate() {
        let index = index as u32;
        let font = fonts.font(&section.format.font_id);
        let line_height = section.format.line_height.unwrap_or_else(|| font.row_height());
        if text.is_empty() {
            out.last_mut().unwrap().empty_paragraph_height = line_height;
        }
        for c in job.text[section.byte_range.clone()].chars() {
            if job.break_on_newline && c == '\n' {
                finish(fonts, &mut out, &mut text, &mut sections);
                let mut next = Paragraph::from_section_index(index);
                next.empty_paragraph_height = line_height;
                out.push(next);
            } else {
                text.push(c);
                sections.push(index);
            }
        }
    }
    finish(fonts, &mut out, &mut text, &mut sections);
    out
}

fn shape_paragraph(fonts: &mut FontsImpl, job: &LayoutJob, text: &[char], sections: &[u32], paragraph: &mut Paragraph, drawn: &mut Vec<Drawn>) {
    let (levels, right) = levels(text);
    paragraph.right_to_left = right;
    let mut last_glyph_id = None;
    let mut preferred = None;
    let mut i = 0;
    let mut section_before = None;
    while i < text.len() {
        let section_index = sections[i];
        let section = &job.sections[section_index as usize];
        if section_before != Some(section_index) {
            paragraph.cursor_x += section.leading_space;
            section_before = Some(section_index);
            last_glyph_id = None;
            preferred = None;
        }
        let font = fonts.font(&section.format.font_id);
        let same = |j: usize| sections[j] == section_index && levels[j] == levels[i];
        // as far as it is shaped together
        let mut end = i;
        if is_complex(text[i]) && !is_mark(text[i]) {
            let first = script(text[i]);
            end += 1;
            while end < text.len() && same(end) && (is_joiner(text[end]) || is_mark(text[end]) || (is_complex(text[end]) && script(text[end]) == first)) {
                end += 1;
            }
        } else if i + 1 < text.len() && is_mark(text[i + 1]) && !text[i].is_whitespace() {
            end += 1;
            while end < text.len() && sections[end] == section_index && is_mark(text[end]) {
                end += 1;
            }
        }
        if end > i {
            let mut start = i;
            while start < end {
                // all of it in one font, else each letter in the first that has it
                let (index, stop) = match font.font_with(text[start..end].iter().copied()) {
                    Some(f) => (Some(f), end),
                    None => {
                        let f = font.font_with(text[start..=start].iter().copied());
                        let mut stop = start + 1;
                        while stop < end && f == font.font_with(text[stop..=stop].iter().copied()) {
                            stop += 1;
                        }
                        (f, stop)
                    }
                };
                match index {
                    Some(f) => shape_word(font, f, &text[start..stop], levels[i], section_index, section.format.line_height, paragraph, drawn),
                    None => {
                        // (no font has it)
                        for &c in &text[start..stop] {
                            let mut last = None;
                            push_glyph(font, paragraph, c, c, &section.format, section_index, &mut last, None);
                            paragraph.glyphs.last_mut().unwrap().level = levels[i];
                        }
                    }
                }
                start = stop;
            }
            last_glyph_id = None;
            preferred = None;
            i = end;
            continue;
        }
        let c = text[i];
        if !is_east_asian(c) {
            preferred = None;
        } else if i == 0 || !is_east_asian(text[i - 1]) || preferred.is_none() {
            let of_section = |from: usize| text[from..].iter().copied().zip(&sections[from..]).filter(|(_, s)| **s == section_index).map(|(c, _)| c);
            preferred = east_asian_font(font, of_section(0), of_section(i));
        }
        let shown = if levels[i] % 2 == 1 { turned(c) } else { c };
        push_glyph(font, paragraph, c, shown, &section.format, section_index, &mut last_glyph_id, preferred);
        paragraph.glyphs.last_mut().unwrap().level = levels[i];
        i += 1;
    }
}

/// Letters that are drawn together, in one font and one direction. They take a whole number of pixels, and are placed within
/// that to a quarter of one, so that those that join do.
#[allow(clippy::too_many_arguments)]
fn shape_word(font: &mut Font, index: usize, word: &[char], level: u8, section_index: u32, line_height: Option<f32>, paragraph: &mut Paragraph, drawn: &mut Vec<Drawn>) {
    let text: String = word.iter().collect();
    let right = level % 2 == 1;
    let font_impl = font.font_impl(index);
    let shaped = font_impl.shape(&text, right);
    let pixel = 1.0 / font.pixels_per_point();
    let line_height = line_height.unwrap_or_else(|| font.row_height());

    // what belongs together, from left to right: its first byte, where it is, how wide, and what is drawn for it
    struct Cluster {
        byte: usize,
        left: f32,
        width: f32,
        glyphs: Range<usize>,
    }
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut pen = 0.0;
    for (i, g) in shaped.iter().enumerate() {
        match clusters.last_mut() {
            Some(c) if c.byte == g.cluster => {
                c.width += g.advance;
                c.glyphs.end = i + 1;
            }
            _ => clusters.push(Cluster { byte: g.cluster, left: pen, width: g.advance, glyphs: i..i + 1 }),
        }
        pen += g.advance;
    }
    if let Some(c) = clusters.last_mut() {
        c.width += pen.round() - pen;
    }
    clusters.sort_by_key(|c| c.byte);

    let starts: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
    let bytes: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    paragraph.cursor_x = font.round_to_pixel(paragraph.cursor_x);
    let pens: Vec<f32> = shaped.iter().scan(0.0, |x, g| { let at = *x; *x += g.advance; Some(at) }).collect();
    let word_start = paragraph.cursor_x;
    let mut done = 0.0; // pixels of this word so far, in the order of the text
    let mut next = 0; // characters so far
    for (n, cluster) in clusters.iter().enumerate() {
        let end_byte = clusters.get(n + 1).map_or(text.len(), |c| c.byte);
        let end = bytes.partition_point(|b| *b < end_byte);
        let cursors = bytes[next..end].iter().filter(|b| starts.binary_search(b).is_ok()).count().max(1);
        let share = cluster.width / cursors as f32;
        let owner_left = if right { cluster.left + cluster.width - share } else { cluster.left };
        let from = drawn.len() as u32;
        for i in cluster.glyphs.clone() {
            let g = &shaped[i];
            let quarters = ((pens[i] + g.x) * 4.0).round() as i32;
            let uv_rect = font_impl.glyph_picture(g.id, quarters.rem_euclid(4) as u8);
            if !uv_rect.is_nothing() {
                drawn.push(Drawn { uv_rect, x: (quarters.div_euclid(4) as f32 - owner_left) * pixel, y: -g.y.round() * pixel });
            }
        }
        for k in next..end {
            let first = k == next;
            let cursor = first || starts.binary_search(&bytes[k]).is_ok();
            let width = if cursor { share } else { 0.0 };
            paragraph.glyphs.push(Glyph {
                chr: word[k],
                pos: pos2(word_start + done * pixel, f32::NAN),
                advance_width: width * pixel,
                line_height,
                // on the first font's line, whatever its own measures are
                font_impl_height: font.row_height(),
                font_impl_ascent: font.ascent(),
                font_height: font.row_height(),
                font_ascent: font.ascent(),
                uv_rect: UvRect::default(),
                section_index,
                level,
                flags: if first { 0 } else { JOINED } | if starts.binary_search(&bytes[k]).is_ok() { 0 } else { NO_CURSOR | JOINED },
                drawn: if first { (from, drawn.len() as u32) } else { (0, 0) },
            });
            done += width;
        }
        next = end;
    }
    paragraph.cursor_x = font.round_to_pixel(word_start + done * pixel);
}

/// Marks where words end in scripts that don't write spaces between them (Thai, Lao, Khmer, Burmese), found with the small
/// neural models of ICU. Asked only for a text that has to be broken.
fn find_words(text: &[char], glyphs: &mut [Glyph]) {
    use icu_segmenter::{options::LineBreakOptions, LineSegmenter};
    let mut i = 0;
    while i < text.len() {
        if !is_unspaced(text[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < text.len() && (is_unspaced(text[i]) || is_joiner(text[i])) {
            i += 1;
        }
        let run: String = text[start..i].iter().collect();
        for end in LineSegmenter::new_lstm(LineBreakOptions::default()).segment_str(&run) {
            if end > 0 && end < run.len() {
                let last = start + run[..end].chars().count() - 1;
                if glyphs[last + 1].flags & JOINED == 0 {
                    glyphs[last].flags |= BREAK_AFTER;
                }
            }
        }
    }
}

/// Cuts letters off the end of a row until the sign for left out text fits.
pub(super) fn elide_row(fonts: &mut FontsImpl, job: &LayoutJob, row: &mut Row) {
    let Some(sign) = job.wrap.overflow_character else { return };
    let first = row.glyphs.first().map_or(0.0, |g| g.pos.x);
    loop {
        let (section_index, x) = row.glyphs.last().map_or((row.section_index_at_start, first), |g| (g.section_index, g.max_x()));
        let format = &job.sections[section_index as usize].format;
        let font = fonts.font(&format.font_id);
        let mut end = Paragraph::from_section_index(section_index);
        end.cursor_x = font.round_to_pixel(x);
        push_glyph(font, &mut end, sign, sign, format, section_index, &mut None, None);
        let mut glyph = end.glyphs[0];
        glyph.level = row.right_to_left as u8;
        if glyph.max_x() - first <= job.effective_wrap_width() || row.glyphs.is_empty() {
            row.glyphs.push(glyph);
            return;
        }
        while row.glyphs.pop().is_some_and(|g| g.flags & JOINED != 0) {}
    }
}

/// Puts a row in the order it is read in, and in a right-to-left interface lays it out turned round.
pub(super) fn arrange_row(scale: PointScale, row: &mut Row, mirrored: bool) {
    if row.glyphs.is_empty() {
        return;
    }
    if row.right_to_left || row.glyphs.iter().any(|g| g.level > 0) {
        let base = row.right_to_left as u8;
        for g in row.glyphs.iter_mut().rev().take_while(|g| g.chr.is_whitespace() || is_control(g.chr)) {
            g.level = base;
        }
        let lefts: Vec<f32> = row.glyphs.iter().map(|g| g.pos.x).collect();
        let end = row.glyphs.last().unwrap().max_x();
        let levels: Vec<Level> = row.glyphs.iter().map(|g| Level::new(g.level).unwrap_or(Level::rtl())).collect();
        let mut x = lefts[0];
        for i in BidiInfo::reorder_visual(&levels) {
            // (with the kerning after it)
            let step = lefts.get(i + 1).copied().unwrap_or(end) - lefts[i];
            row.glyphs[i].pos.x = x;
            x += step;
        }
        for g in &mut row.glyphs {
            if g.level % 2 == 1 {
                g.flags |= LEFTWARD;
            }
        }
    }
    if mirrored {
        let both = scale.round_to_pixel(row.rect.min.x + row.rect.max.x);
        for g in &mut row.glyphs {
            g.pos.x = both - g.max_x();
            g.flags ^= LEFTWARD;
        }
    }
}

/// Listings, logs and code of several lines keep their left edge in a right-to-left interface.
pub(super) fn keep_left_edge(scale: PointScale, job: &LayoutJob, rows: &mut [Row]) {
    if rows.len() < 2 || rows.iter().any(|r| r.right_to_left) || job.sections.iter().any(|s| s.format.font_id.family != super::FontFamily::Monospace) {
        return;
    }
    let right = rows.iter().map(|r| r.rect.max.x).fold(0.0, f32::max);
    for row in rows {
        let by = scale.round_to_pixel(right - row.rect.max.x);
        row.rect = row.rect.translate(vec2(by, 0.0));
        for g in &mut row.glyphs {
            g.pos.x += by;
        }
    }
}

/// Aligns a row whose glyphs aren't simply one after the other.
pub(super) fn align_row(scale: PointScale, row: &mut Row, halign: emath::Align) {
    let seen = |g: &&Glyph| !g.chr.is_whitespace() && !is_control(g.chr);
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    let all = !row.glyphs.iter().any(|g| seen(&g));
    for g in row.glyphs.iter().filter(|g| all || seen(g)) {
        left = left.min(g.pos.x);
        right = right.max(g.max_x());
    }
    if left > right {
        return;
    }
    let width = right - left;
    let to = match halign {
        emath::Align::LEFT => 0.0,
        emath::Align::Center => -width / 2.0,
        emath::Align::RIGHT => -width,
    };
    let by = scale.round_to_pixel(to - left);
    for g in &mut row.glyphs {
        g.pos.x += by;
    }
    row.rect.min.x = to;
    row.rect.max.x = to + width;
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// (each test has its own)
        pub static RIGHT_TO_LEFT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn order(text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let (levels, _) = levels(&chars);
        let levels: Vec<Level> = levels.into_iter().map(|l| Level::new(l).unwrap()).collect();
        BidiInfo::reorder_visual(&levels).into_iter().map(|i| chars[i]).collect()
    }

    #[test]
    fn what_stays_left_to_right() {
        set_right_to_left(true);
        // (read from the right: the Hebrew letters stand for any such script)
        for (text, seen) in [
            ("אב /home/x/Games גד", "דג /home/x/Games בא"),
            ("אב ~/a b/c.iso.", ".~/a b/c.iso בא"),
            ("אב 1.5 GB · 3 גד", "דג 3 · 1.5 GB בא"),
            ("Pogue אב", "בא Pogue"),
            ("אב (Pogue)", "(Pogue) בא"),
            ("אב: --run -5", "--run -5 :בא"),
            ("אב 1920×1080", "1920×1080 בא"),
            ("אב \u{2068}Go!\u{2069} גד", "דג \u{2068}Go!\u{2069} בא"),
            ("C:\\Games\\a.exe", "C:\\Games\\a.exe"),
            (".pogue אב", "בא .pogue"),
            ("אב Win (.exe ג.msi) ד", "ד (.msiג .exe) Win בא"),
            ("אב Game (New Edition) ד", "ד Game (New Edition) בא"),
            ("• Pogue 9.9", "Pogue 9.9 •"),
            ("אב .iso, .cue", ".cue ,.iso בא"),
            ("אב .iso, גד", "דג ,.iso בא"),
            ("אב.iso", ".isoבא"),
            ("אָב גד", "דג בָא"),
            ("אב-abc", "abc-בא"),
            ("אב Ctrl+Alt+Del גד", "דג Ctrl+Alt+Del בא"),
            ("אב \"~/x\"", "\"~/x\" בא"),
            ("Zelda: אב", "בא :Zelda"),
            ("\u{200f}Zelda: No such file", "No such file :Zelda"),
            ("Zelda: No such file", "Zelda: No such file"),
        ] {
            let got = order(text)
            .replace(['\u{200f}', '\u{2068}', '\u{2069}'], "");
            assert_eq!(got.replace(')', "(").replace('(', "|"), seen.replace(['\u{2068}', '\u{2069}'], "").replace(')', "(").replace('(', "|"), "{text}");
        }
        set_right_to_left(false);
        assert_eq!(order("Removed אב now"), "Removed בא now");
    }
}
