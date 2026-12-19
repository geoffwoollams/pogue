//! The player's Minecraft skin (Settings' Player profile): checked, kept as Pogue's copy, and drawn from the front for
//! the preview. Games get its path and arm model as WINE_UWP_MC_SKIN and WINE_UWP_MC_SKIN_MODEL.
use crate::paths;
use image::{imageops, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The arms: 4 pixels wide (Steve's) or 3 (Alex's).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    #[default]
    Classic,
    Slim,
}

impl Model {
    /// As WINE_UWP_MC_SKIN_MODEL and game.conf have it.
    pub fn key(self) -> &'static str {
        match self {
            Model::Classic => "classic",
            Model::Slim => "slim",
        }
    }
}

/// The skin in `data` if it is one: a PNG of 64×64, 64×32 (the old layout) or 128×128 (HD).
fn decode(data: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory_with_format(data, image::ImageFormat::Png).ok()?;
    matches!((img.width(), img.height()), (64, 64) | (64, 32) | (128, 128)).then(|| img.to_rgba8())
}

pub fn read(p: &Path) -> Option<RgbaImage> {
    decode(&std::fs::read(p).ok()?)
}

/// Check a picture is a skin and copy it, unchanged, into Pogue's settings folder.
pub fn import(src: &Path) -> Result<PathBuf, String> {
    let bad = || t!("{file} isn't a Minecraft skin: it has to be a PNG of 64×64, 64×32 or 128×128 pixels.", file = src.display());
    // a skin is a few tens of KB: something far bigger isn't read at all
    if std::fs::metadata(src).map(|m| m.len() > 4 * 1024 * 1024).unwrap_or(true) {
        return Err(bad());
    }
    let data = std::fs::read(src).map_err(|_| bad())?;
    decode(&data).ok_or_else(bad)?;
    let dest = paths::gui_config().join("skin.png");
    crate::util::write_atomic(&dest, &data).map_err(|e| t!("couldn't save the skin: {e}", e))?;
    Ok(dest)
}

/// The skin seen from the front, standing: 16×32 pixels (14 wide with slim arms), twice that for an HD skin, the outer
/// layer (hat, jacket, sleeves, trousers) over the body.
pub fn front_view(skin: &RgbaImage, model: Model) -> RgbaImage {
    let s = skin.width() / 64;
    let old = skin.height() * 2 == skin.width();
    let arm = if model == Model::Slim { 3 } else { 4 };
    let mut out = RgbaImage::new((8 + 2 * arm) * s, 32 * s);
    let part = |x: u32, y: u32, w: u32, h: u32| imageops::crop_imm(skin, x * s, y * s, w * s, h * s).to_image();
    let mut draw = |mut img: RgbaImage, x: u32, y: u32, solid: bool| {
        // the body itself is drawn solid, whatever its alpha (as Minecraft does): only the outer layer is see-through
        if solid {
            img.pixels_mut().for_each(|p| p.0[3] = 255);
        }
        imageops::overlay(&mut out, &img, (x * s) as i64, (y * s) as i64);
    };
    let legs = arm + 4;
    // the character's right side is on the viewer's left
    draw(part(8, 8, 8, 8), arm, 0, true);
    draw(part(20, 20, 8, 12), arm, 8, true);
    draw(part(44, 20, arm, 12), 0, 8, true);
    draw(part(4, 20, 4, 12), arm, 20, true);
    if old {
        // one arm and one leg, mirrored for the other side
        draw(imageops::flip_horizontal(&part(44, 20, arm, 12)), arm + 8, 8, true);
        draw(imageops::flip_horizontal(&part(4, 20, 4, 12)), legs, 20, true);
    } else {
        draw(part(36, 52, arm, 12), arm + 8, 8, true);
        draw(part(20, 52, 4, 12), legs, 20, true);
    }
    // an old skin's hat area with no see-through pixel at all is unused paint, not a hat (Minecraft's rule)
    if !old || imageops::crop_imm(skin, 32 * s, 0, 32 * s, 16 * s).to_image().pixels().any(|p: &Rgba<u8>| p.0[3] < 128) {
        draw(part(40, 8, 8, 8), arm, 0, false);
    }
    if !old {
        draw(part(20, 36, 8, 12), arm, 8, false);
        draw(part(44, 36, arm, 12), 0, 8, false);
        draw(part(52, 52, arm, 12), arm + 8, 8, false);
        draw(part(4, 36, 4, 12), arm, 20, false);
        draw(part(4, 52, 4, 12), legs, 20, false);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut d = std::io::Cursor::new(Vec::new());
        RgbaImage::new(w, h).write_to(&mut d, image::ImageFormat::Png).unwrap();
        d.into_inner()
    }

    #[test]
    fn only_skin_sizes() {
        for (w, h) in [(64, 64), (64, 32), (128, 128)] {
            assert!(decode(&png(w, h)).is_some());
        }
        for (w, h) in [(32, 32), (128, 64), (64, 65), (256, 256)] {
            assert!(decode(&png(w, h)).is_none());
        }
        assert!(decode(b"not a picture").is_none());
    }

    #[test]
    fn front() {
        let red = Rgba([255, 0, 0, 255]);
        let mut skin = RgbaImage::new(64, 64);
        // the left arm (the viewer's right) and the jacket
        skin.put_pixel(36, 52, red);
        skin.put_pixel(20, 36, red);
        let v = front_view(&skin, Model::Classic);
        assert_eq!(v.dimensions(), (16, 32));
        assert_eq!(*v.get_pixel(12, 8), red);
        assert_eq!(*v.get_pixel(4, 8), red);
        assert_eq!(v.get_pixel(0, 0).0[3], 0);
        assert_eq!(front_view(&skin, Model::Slim).dimensions(), (14, 32));
        assert_eq!(*front_view(&skin, Model::Slim).get_pixel(11, 8), red);
        // an old skin's left arm is its right one mirrored
        let mut old = RgbaImage::new(64, 32);
        old.put_pixel(44, 20, red);
        let v = front_view(&old, Model::Classic);
        assert_eq!((*v.get_pixel(0, 8), *v.get_pixel(15, 8)), (red, red));
        assert_eq!(front_view(&RgbaImage::new(128, 128), Model::Classic).dimensions(), (32, 64));
    }
}
