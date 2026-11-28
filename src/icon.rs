//! UWP Launcher's icon, drawn in code so the binary needs no files beside it: a wine glass on a dark tile, its wine in
//! four bands of red, green, blue and yellow.

pub const SIZE: u32 = 256;

type Rgb = [f32; 3];

fn hex(v: u32) -> Rgb {
    [((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0]
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn cover(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Signed distance (about, in pixels) to an ellipse's edge: negative inside.
fn ellipse(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let n = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
    (n - 1.0) * rx.min(ry)
}

fn rounded_rect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r;
    if x > x0 + r && x < x1 - r && y > y0 + r && y < y1 - r { -((x - x0).min(x1 - x).min(y - y0).min(y1 - y)) } else { d }
}

pub fn rgba() -> Vec<u8> {
    let s = SIZE as f32;
    let (red, green, blue, yellow) = (hex(0xF25022), hex(0x7FBA00), hex(0x00A4EF), hex(0xFFB900));
    let glass = hex(0xEEF3FA);
    let (bowl_cx, bowl_cy, rx, ry, rim) = (128.0, 100.0, 70.0, 76.0, 38.0);
    let wall = 7.0;
    let wine_top = 108.0;
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for j in 0..SIZE {
        for i in 0..SIZE {
            let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
            let tile = cover(rounded_rect(x, y, 8.0, 8.0, s - 8.0, s - 8.0, 52.0));
            let mut c = mix(hex(0x2B3A58), hex(0x161C2B), y / s);

            // the wine: inside the bowl's inner wall, below its surface, in four bands
            let inner = ellipse(x, y, bowl_cx, bowl_cy, rx - wall, ry - wall);
            let bottom = bowl_cy + ry - wall;
            let band = ((y - wine_top) / ((bottom - wine_top) / 4.0)).floor() as i32;
            let wine_color = match band { i32::MIN..=0 => red, 1 => green, 2 => blue, _ => yellow };
            let wine = cover(inner) * cover(wine_top - y);
            c = mix(c, wine_color, wine);
            // a lighter surface line on the wine
            c = mix(c, mix(red, glass, 0.45), cover(inner) * cover((y - wine_top).abs() - 1.5));

            // the bowl: a wall between two ellipses, open above the rim, with a faint fill of glass
            let outer = ellipse(x, y, bowl_cx, bowl_cy, rx, ry);
            let below_rim = cover(rim - y);
            let wall_a = cover(outer) * (1.0 - cover(inner)) * below_rim;
            c = mix(c, glass, wall_a * 0.92);
            c = mix(c, glass, cover(outer) * cover(inner) * below_rim * (1.0 - wine) * 0.10);
            // a highlight down the left of the bowl
            let hl = ellipse(x, y, bowl_cx - 32.0, bowl_cy - 6.0, 10.0, 34.0);
            c = mix(c, glass, cover(hl) * cover(inner + 2.0) * (1.0 - wine) * 0.30);

            // stem and foot
            let stem = cover(rounded_rect(x, y, 121.0, bowl_cy + ry - 4.0, 135.0, 216.0, 4.0));
            c = mix(c, glass, stem * 0.92);
            let foot = cover(ellipse(x, y, 128.0, 216.0, 52.0, 10.0));
            c = mix(c, glass, foot * 0.92);

            out.extend_from_slice(&[(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, (tile * 255.0) as u8]);
        }
    }
    out
}

pub fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_raw(SIZE, SIZE, rgba()).expect("icon size");
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).expect("png");
    out.into_inner()
}
