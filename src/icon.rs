//! Pogue's icon, drawn in code so the binary needs no files beside it: a tilted lollipop on a transparent background,
//! its candy a swirl of red, green, blue and yellow (wine-pogue's glass holds the same four colours), outlined in grey
//! so it shows on light and dark backgrounds alike.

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
    let colors = [hex(0xF25022), hex(0x7FBA00), hex(0x00A4EF), hex(0xFFB900)];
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

            let (c, alpha) = px;
            out.extend_from_slice(&[(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, (alpha * 255.0) as u8]);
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
