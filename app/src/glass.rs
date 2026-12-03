// A plain magnifying glass, drawn here. Used for the window and, by build.rs, for the program file.

/// `n` by `n` pixels of RGBA.
pub fn draw(n: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; n * n * 4];
    // Drawn on a 64 by 64 grid, with at least 4 samples per pixel and more for small sizes.
    let per = if n >= 64 { 2 } else { 4 };
    let one = 1.0 / (per * per) as f32;
    for y in 0..n {
        for x in 0..n {
            let (mut cover, mut lens) = (0.0f32, 0.0f32);
            for s in 0..per * per {
                let at = |k: usize, i: usize| {
                    (k as f32 + (i as f32 + 0.5) / per as f32) * 64.0 / n as f32
                };
                let (px, py) = (at(x, s % per), at(y, s / per));
                let d = ((px - 26.0).powi(2) + (py - 26.0).powi(2)).sqrt();
                let t = (((px - 40.0) + (py - 40.0)) / 2.0).clamp(0.0, 16.0);
                let h = ((px - 40.0 - t).powi(2) + (py - 40.0 - t).powi(2)).sqrt();
                if (16.0..22.0).contains(&d) || h < 5.0 {
                    cover += one;
                } else if d < 16.0 {
                    lens += one;
                }
            }
            let a = cover + lens * 0.35;
            if a > 0.0 {
                let mix = cover / a;
                let p = &mut rgba[(y * n + x) * 4..][..4];
                for (k, (ring, glass)) in [(30.0, 120.0), (110.0, 190.0), (215.0, 255.0)]
                    .into_iter()
                    .enumerate()
                {
                    p[k] = (ring * mix + glass * (1.0 - mix)) as u8;
                }
                p[3] = (a.min(1.0) * 255.0) as u8;
            }
        }
    }
    rgba
}
