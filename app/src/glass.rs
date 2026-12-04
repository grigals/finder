// The program's icon, drawn here from the shapes in icons/colour. Used for the window and, by build.rs, for the program
// file.

const BLUE: [f32; 3] = [59.0, 111.0, 245.0];

/// `n` by `n` pixels of RGBA. Small icons have fewer and thicker shapes.
pub fn draw(n: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; n * n * 4];
    // Drawn on a 96 by 96 grid.
    let per = if n >= 128 { 4 } else { 8 };
    let one = 1.0 / (per * per) as f32;
    // At 16 px the usual corners are under a pixel of see-through and look square, so small icons round more.
    let round = if n <= 20 { 32.0 } else { 22.0 };
    let detail = match n {
        0..=16 => 0,
        17..=32 => 1,
        _ => 2,
    };
    for y in 0..n {
        for x in 0..n {
            let (mut tile, mut white) = (0.0f32, 0.0f32);
            for s in 0..per * per {
                let at = |k: usize, i: usize| {
                    (k as f32 + (i as f32 + 0.5) / per as f32) * 96.0 / n as f32
                };
                let p = (at(x, s % per), at(y, s / per));
                if in_tile(p, round) {
                    tile += one;
                    if in_shape(p, detail) {
                        white += one;
                    }
                }
            }
            if tile > 0.0 {
                let mix = white / tile;
                let p = &mut rgba[(y * n + x) * 4..][..4];
                for (k, c) in BLUE.into_iter().enumerate() {
                    p[k] = (c + (255.0 - c) * mix).round() as u8;
                }
                p[3] = (tile.min(1.0) * 255.0).round() as u8;
            }
        }
    }
    rgba
}

/// A square with rounded corners of radius `r` on the 96 grid.
fn in_tile(p: (f32, f32), r: f32) -> bool {
    let d = |v: f32| ((v - 48.0).abs() - (48.0 - r)).max(0.0);
    d(p.0).hypot(d(p.1)) < r
}

fn in_shape(p: (f32, f32), detail: u8) -> bool {
    let ring = |x: f32, r: f32, w: f32| ((p.0 - x).hypot(p.1 - 42.0) - r).abs() < w / 2.0;
    if detail < 2 {
        return ring(46.0, 19.0, 8.75)
            || near(p, (59.0, 55.0), (74.0, 70.0), 5.0)
            || detail == 1 && near(p, (80.0, 16.0), (80.0, 16.0), 5.0);
    }
    ring(44.0, 18.0, 7.0)
        || near(p, (57.0, 55.0), (72.0, 70.0), 4.0)
        || near(p, (10.0, 34.0), (19.0, 34.0), 2.5)
        || near(p, (8.0, 46.0), (19.0, 46.0), 2.5)
        || near(p, (80.0, 16.0), (80.0, 16.0), 5.0)
}

/// Within `r` of the line from `a` to `b`.
fn near(p: (f32, f32), a: (f32, f32), b: (f32, f32), r: f32) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy) < r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_every_size() {
        for n in [16, 20, 24, 32, 48, 64, 128, 256] {
            let p = draw(n);
            assert_eq!(p.len(), n * n * 4);
            assert_eq!(p[3], 0, "the corners are clear");
            let blue = p.as_chunks::<4>().0.contains(&[59, 111, 245, 255]);
            let white = p.as_chunks::<4>().0.contains(&[255; 4]);
            assert!(blue && white, "{n}");
        }
    }
}
