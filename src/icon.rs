//! Pogue's icon, drawn in code so the binary needs no files beside it: a tilted lollipop on a transparent background,
//! its candy a swirl of pink, green, purple and yellow (the runners' logos have the same four colours), outlined in grey
//! so it shows on light and dark backgrounds alike. Also the icon DOS games show, as their programs have none.

pub const SIZE: u32 = 256;

type Rgb = [f32; 3];

fn hex(v: u32) -> Rgb {
    [((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0]
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

pub fn cover(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Signed distance (about, in pixels) to an ellipse's edge: negative inside.
fn ellipse(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let n = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
    (n - 1.0) * rx.min(ry)
}

pub fn rounded_rect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r;
    if x > x0 + r && x < x1 - r && y > y0 + r && y < y1 - r { -((x - x0).min(x1 - x).min(y - y0).min(y1 - y)) } else { d }
}

/// Paints `c` with coverage `a` over a straight-alpha pixel.
fn over(px: &mut (Rgb, f32), c: Rgb, a: f32) {
    let a = a.clamp(0.0, 1.0);
    let na = a + px.1 * (1.0 - a);
    if na > 0.0 {
        for k in 0..3 {
            px.0[k] = (c[k] * a + px.0[k] * px.1 * (1.0 - a)) / na;
        }
        px.1 = na;
    }
}

pub fn rgba() -> Vec<u8> {
    let colors = [hex(0xFF5C8A), hex(0x36C9A5), hex(0x7C6CF2), hex(0xFFC857)];
    let light = hex(0xEEF3FA);
    let dark = hex(0x161C2B);
    let outline = hex(0x8A96AC);
    // the lollipop is drawn upright in design units (candy at (128, 104), radius 70, stick down to 232), then leant
    // 22 degrees to the right about its middle, scaled and moved to fill the square with a 4 px margin
    let (cx, cy, r) = (128.0f32, 104.0f32, 70.0f32);
    let (pivot_x, pivot_y) = (128.0f32, 133.0f32);
    let (sin, cos) = (-22.0f32).to_radians().sin_cos();
    let (scale, shift_x, shift_y) = (1.2525f32, 13.15f32, 2.5f32);
    let line = 4.0; // the outline's width
    let turns = 1.15; // how far each arm of the swirl winds from the middle to the edge
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for j in 0..SIZE {
        for i in 0..SIZE {
            let (ox, oy) = ((i as f32 + 0.5 - 128.0 - shift_x) / scale, (j as f32 + 0.5 - 128.0 - shift_y) / scale);
            let (x, y) = (pivot_x + ox * cos + oy * sin, pivot_y - ox * sin + oy * cos);
            let cov = |d: f32| cover(d * scale); // distances are in design units, coverage in pixels
            let mut px = ([0.0f32; 3], 0.0f32);

            let stick_d = rounded_rect(x, y, 121.0, cy, 135.0, 232.0, 5.0);
            let candy_d = ellipse(x, y, cx, cy, r, r);
            over(&mut px, outline, cov(stick_d.min(candy_d) - line));
            // the stick, behind the candy, with a little shade down its right side and the candy's shadow at its top
            let stick = cov(stick_d);
            over(&mut px, mix(light, hex(0xB9C4D6), ((x - 121.0) / 14.0).powi(2)), stick);
            px.0 = mix(px.0, dark, stick * cov(ellipse(x, y, cx, cy + 4.0, r + 2.0, r + 2.0)) * 0.35);

            // the candy: four arms of a swirl, each colour's edge smoothed over about a pixel
            let (dx, dy) = (x - cx, y - cy);
            let d = (dx * dx + dy * dy).sqrt();
            let a = dy.atan2(dx) / std::f32::consts::TAU;
            let t = (a + d / r * turns).rem_euclid(1.0) * 4.0;
            let grad = 4.0 * ((1.0 / (std::f32::consts::TAU * d.max(1.0))).powi(2) + (turns / r).powi(2)).sqrt() / scale;
            let band = t.floor() as usize % 4;
            let f = t.fract();
            let edge = (f.min(1.0 - f) / grad).min(0.5) + 0.5; // 0.5 at a boundary, 1 a pixel inside
            let neighbour = if f < 0.5 { (band + 3) % 4 } else { (band + 1) % 4 };
            let candy = cov(candy_d);
            over(&mut px, mix(colors[neighbour], colors[band], edge), candy);
            // shading: darker towards the lower right, a shine at the upper left
            let shade = ((dx + dy) / (2.0 * r)).clamp(0.0, 1.0);
            px.0 = mix(px.0, dark, candy * shade * 0.22);
            px.0 = mix(px.0, light, candy * cov(ellipse(x, y, cx - 26.0, cy - 30.0, 22.0, 12.0)) * 0.45);

            #[cfg(feature = "dev")]
            dev_sign(&mut px, i as f32 + 0.5, j as f32 + 0.5);
            let (c, alpha) = px;
            out.extend_from_slice(&[(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, (alpha * 255.0) as u8]);
        }
    }
    out
}

/// PogueDev's has an orange plate with DEV across it.
#[cfg(feature = "dev")]
fn dev_sign(px: &mut (Rgb, f32), x: f32, y: f32) {
    let dark = hex(0x161C2B);
    let plate = rounded_rect(x, y, 14.0, 150.0, 242.0, 246.0, 16.0);
    over(px, dark, cover(plate - 6.0));
    over(px, hex(0xFFA01E), cover(plate));
    // the letters' strokes, as lines with a width
    let line = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((x - x0 - t * dx).powi(2) + (y - y0 - t * dy).powi(2)).sqrt() - 7.0
    };
    let strokes = [(38., 168., 38., 228.), (38., 168., 58., 168.), (38., 228., 58., 228.), (58., 168., 78., 184.), (78., 184., 78., 212.), (78., 212., 58., 228.),
        (106., 168., 106., 228.), (106., 168., 146., 168.), (106., 198., 138., 198.), (106., 228., 146., 228.), (172., 168., 195., 228.), (195., 228., 218., 168.)];
    let d = strokes.iter().map(|s| line(s.0, s.1, s.2, s.3)).fold(f32::MAX, f32::min);
    over(px, dark, cover(d));
}

pub fn png() -> Vec<u8> {
    static PNG: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    PNG.get_or_init(|| encode(rgba())).clone()
}

pub fn encode(rgba: Vec<u8>) -> Vec<u8> {
    let img = image::RgbaImage::from_raw(SIZE, SIZE, rgba).expect("icon size");
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("png");
    out.into_inner()
}

/// 5x7 pixel glyphs for the DOS prompt, C:\>, a row a byte, its low five bits the pixels from the left.
const PROMPT: [[u8; 7]; 4] = [
    [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
    [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
    [0b10000, 0b10000, 0b01000, 0b00100, 0b00010, 0b00001, 0b00001],
    [0b10000, 0b01000, 0b00100, 0b00010, 0b00100, 0b01000, 0b10000],
];

/// The icon every DOS game had in older Pogues, known by it: a dark text-mode window, its title bar red, green, blue and yellow, showing a C:\> prompt
/// and cursor in blocky pixels, outlined in grey like Pogue's own icon.
pub fn dos_rgba() -> Vec<u8> {
    let colors = [hex(0xF25022), hex(0x7FBA00), hex(0x00A4EF), hex(0xFFB900)];
    let light = hex(0xEEF3FA);
    let dark = hex(0x161C2B);
    let navy = hex(0x2B364F);
    let outline = hex(0x8A96AC);
    let (x0, y0, x1, y1, r) = (16.0f32, 32.0f32, 240.0f32, 224.0f32, 16.0f32); // the window
    let line = 5.0; // the outline's width, inside the window's edge
    let bar = 70.0; // the title bar's bottom edge, a line across the window
    let (tx, ty, dot) = (38.0f32, 112.0f32, 6.0f32); // the prompt: where it starts, a glyph pixel's size
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for j in 0..SIZE {
        for i in 0..SIZE {
            let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
            let mut px = ([0.0f32; 3], 0.0f32);
            let win = rounded_rect(x, y, x0, y0, x1, y1, r);
            over(&mut px, outline, cover(win));
            let inside = cover(win + line);
            if inside > 0.0 {
                let band = (((x - x0) / (x1 - x0) * 4.0) as usize).min(3);
                over(&mut px, if y < bar { colors[band] } else { dark }, inside);
                over(&mut px, navy, inside * cover((y - bar).abs() - 2.5));
                // the prompt's pixels, on whole pixels so they stay sharp; then the cursor, a glyph's width
                let (gx, gy) = (((x - tx) / dot).floor(), ((y - ty) / dot).floor());
                let lit = if gx >= 0.0 && (0.0..7.0).contains(&gy) {
                    let (g, col) = ((gx / 6.0) as usize, gx as usize % 6);
                    (g < 4 && col < 5 && PROMPT[g][gy as usize] >> (4 - col) & 1 == 1) || (g == 4 && col < 5 && gy == 6.0)
                } else {
                    false
                };
                if lit {
                    over(&mut px, light, inside);
                }
            }
            let (c, alpha) = px;
            out.extend_from_slice(&[(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, (alpha * 255.0) as u8]);
        }
    }
    out
}

/// That icon as PNG bytes, drawn once.
pub fn dos_png() -> &'static [u8] {
    static PNG: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    PNG.get_or_init(|| encode(dos_rgba()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn dos_icon() {
        let px = super::dos_rgba();
        let at = |x: usize, y: usize| &px[(y * super::SIZE as usize + x) * 4..][..4];
        assert_eq!(at(2, 2)[3], 0, "transparent outside the window");
        assert_eq!(at(40, 50), [0xF2, 0x50, 0x22, 255], "the title bar's red");
        assert_eq!(at(220, 50), [0xFF, 0xB9, 0x00, 255], "the title bar's yellow");
        assert_eq!(at(195, 151), [0xEE, 0xF3, 0xFA, 255], "the cursor");
        assert_eq!(at(195, 140), [0x16, 0x1C, 0x2B, 255], "the screen above it");
        assert_eq!(at(38 + 6 + 2, 112 + 2), [0xEE, 0xF3, 0xFA, 255], "the C's top");
        assert!(super::dos_png().starts_with(b"\x89PNG"));
    }
}
