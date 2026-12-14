//! A known game's picture in the shape it's shown in (knownapps_schema::art_aspect), on its background colour and placed
//! as its entry says: shared by Pogue (knownapps.rs) and the list's editor (tools/known-editor), so the editor's preview
//! is what players see. Needs only the image crate.

/// "#rrggbb" or "#rrggbbaa" (the # may be left out).
pub fn parse_color(s: &str) -> Option<[u8; 4]> {
    let h = s.trim().trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    match h.len() {
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

/// The picture in the shape it's shown in (`aspect` width:height; None keeps its own), on its background colour,
/// placed as `align` says (centre; top, bottom, left, right, or two of them): as a PNG.
pub fn compose(data: &[u8], aspect: Option<(u32, u32)>, background: Option<&str>, align: Option<&str>) -> Option<Vec<u8>> {
    let bg = background.and_then(parse_color);
    let img = image::load_from_memory(data).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let (cw, ch) = match aspect {
        Some((aw, ah)) if w * ah >= h * aw => (w, (w * ah).div_ceil(aw)),
        Some((aw, ah)) => ((h * aw).div_ceil(ah), h),
        None => (w, h),
    };
    if (cw, ch) == (w, h) && bg.is_none() {
        return Some(data.to_vec());
    }
    let mut canvas = image::RgbaImage::from_pixel(cw, ch, image::Rgba(bg.unwrap_or([0, 0, 0, 0])));
    let a = align.unwrap_or("").to_lowercase();
    let x = if a.contains("left") { 0 } else if a.contains("right") { cw - w } else { (cw - w) / 2 };
    let y = if a.contains("top") { 0 } else if a.contains("bottom") { ch - h } else { (ch - h) / 2 };
    image::imageops::overlay(&mut canvas, &img, x as i64, y as i64);
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(canvas).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(png)
}
