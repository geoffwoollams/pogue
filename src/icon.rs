//! Pogue's icon, drawn in code so the binary needs no files beside it: a lollipop on a dark tile, its candy a swirl
//! of red, green, blue and yellow (wine-pogue's glass holds the same four colours).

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
    let colors = [hex(0xF25022), hex(0x7FBA00), hex(0x00A4EF), hex(0xFFB900)];
    let light = hex(0xEEF3FA);
    let (cx, cy, r) = (128.0f32, 104.0f32, 70.0f32);
    let rim = 6.0;
    let turns = 1.15; // how far each arm of the swirl winds from the middle to the edge
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for j in 0..SIZE {
        for i in 0..SIZE {
            let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
            let tile = cover(rounded_rect(x, y, 8.0, 8.0, s - 8.0, s - 8.0, 52.0));
            let mut c = mix(hex(0x2B3A58), hex(0x161C2B), y / s);

            // the stick, behind the candy, with a little shade down its right side
            let stick = cover(rounded_rect(x, y, 121.0, cy, 135.0, 232.0, 5.0));
            c = mix(c, mix(light, hex(0xB9C4D6), ((x - 121.0) / 14.0).powi(2)), stick);
            // the candy's shadow on the stick
            c = mix(c, hex(0x161C2B), stick * cover(ellipse(x, y, cx, cy + 4.0, r + 2.0, r + 2.0)) * 0.35);

            // the candy: four arms of a swirl, each colour's edge smoothed over about a pixel
            let (dx, dy) = (x - cx, y - cy);
            let d = (dx * dx + dy * dy).sqrt();
            let a = dy.atan2(dx) / std::f32::consts::TAU;
            let t = (a + d / (r - rim) * turns).rem_euclid(1.0) * 4.0;
            let grad = 4.0 * ((1.0 / (std::f32::consts::TAU * d.max(1.0))).powi(2) + (turns / (r - rim)).powi(2)).sqrt();
            let band = t.floor() as usize % 4;
            let f = t.fract();
            let edge = (f.min(1.0 - f) / grad).min(0.5) + 0.5; // 0.5 at a boundary, 1 a pixel inside
            let neighbour = if f < 0.5 { (band + 3) % 4 } else { (band + 1) % 4 };
            let candy_color = mix(colors[neighbour], colors[band], edge);
            let candy = cover(ellipse(x, y, cx, cy, r - rim, r - rim));
            // a light rim around the candy, like the glass's wall
            let disc = cover(ellipse(x, y, cx, cy, r, r));
            c = mix(c, light, disc * 0.92);
            c = mix(c, candy_color, candy);
            // shading: darker towards the lower right, a shine at the upper left
            let shade = ((dx + dy) / (2.0 * r)).clamp(0.0, 1.0);
            c = mix(c, hex(0x161C2B), candy * shade * 0.22);
            let shine = cover(ellipse(x, y, cx - 26.0, cy - 30.0, 22.0, 12.0));
            c = mix(c, light, candy * shine * 0.45);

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
