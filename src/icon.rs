//! UWP Launcher's icon, drawn in code so the binary needs no files beside it: a rounded tile with a play symbol on a
//! package box.

pub const SIZE: u32 = 256;

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Coverage of a rounded rectangle at (x, y), anti-aliased over one pixel.
fn rounded(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r;
    (0.5 - d).clamp(0.0, 1.0)
}

fn triangle(x: f32, y: f32, p: [(f32, f32); 3]) -> f32 {
    // signed distances to the three edges, positive inside
    let mut m = f32::MAX;
    for i in 0..3 {
        let (ax, ay) = p[i];
        let (bx, by) = p[(i + 1) % 3];
        let (ex, ey) = (bx - ax, by - ay);
        let len = (ex * ex + ey * ey).sqrt();
        let d = ((x - ax) * ey - (y - ay) * ex) / len;
        m = m.min(-d);
    }
    (m + 0.5).clamp(0.0, 1.0)
}

pub fn rgba() -> Vec<u8> {
    let s = SIZE as f32;
    let top = [0.18, 0.55, 0.95];
    let bottom = [0.36, 0.20, 0.78];
    let mut out = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for j in 0..SIZE {
        for i in 0..SIZE {
            let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
            let tile = rounded(x, y, 8.0, 8.0, s - 8.0, s - 8.0, 52.0);
            let mut c = mix(top, bottom, (x + y) / (2.0 * s));
            // the box: a lighter rounded square with a lid line
            let boxa = rounded(x, y, 58.0, 70.0, s - 58.0, s - 50.0, 18.0);
            c = mix(c, [1.0, 1.0, 1.0], boxa * 0.22);
            let lid = rounded(x, y, 50.0, 62.0, s - 50.0, 96.0, 12.0);
            c = mix(c, [1.0, 1.0, 1.0], lid * 0.35);
            // the play symbol
            let play = triangle(x, y, [(108.0, 118.0), (108.0, 182.0), (162.0, 150.0)]);
            c = mix(c, [1.0, 1.0, 1.0], play);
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
