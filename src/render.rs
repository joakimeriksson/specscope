//! Images: an RGB canvas, palettes, a 5x7 bitmap font for labels, and PNG output.

use anyhow::Result;
use std::path::Path;

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 3]>,
}

impl Canvas {
    pub fn new(w: usize, h: usize, bg: [u8; 3]) -> Canvas {
        Canvas { w, h, px: vec![bg; w * h] }
    }
    pub fn set(&mut self, x: usize, y: usize, c: [u8; 3]) {
        if x < self.w && y < self.h {
            self.px[y * self.w + x] = c;
        }
    }
    pub fn hline(&mut self, y: usize, x0: usize, x1: usize, c: [u8; 3], dotted: bool) {
        for x in x0..x1.min(self.w) {
            if !dotted || x % 4 == 0 {
                self.set(x, y, c);
            }
        }
    }
    pub fn vline(&mut self, x: usize, y0: usize, y1: usize, c: [u8; 3], dotted: bool) {
        for y in y0..y1.min(self.h) {
            if !dotted || y % 4 == 0 {
                self.set(x, y, c);
            }
        }
    }
    pub fn rect(&mut self, x0: usize, y0: usize, w: usize, h: usize, c: [u8; 3]) {
        for y in y0..(y0 + h).min(self.h) {
            for x in x0..(x0 + w).min(self.w) {
                self.set(x, y, c);
            }
        }
    }
    /// text in the 5x7 font, `scale` pixels a dot, with a dark backing for legibility
    pub fn text(&mut self, x: usize, y: usize, s: &str, c: [u8; 3], scale: usize) {
        let n = s.chars().count();
        self.rect(x.saturating_sub(2), y.saturating_sub(2), n * 6 * scale + 3, 7 * scale + 4, [0, 0, 0]);
        for (i, ch) in s.chars().enumerate() {
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                self.set(x + (i * 6 + col) * scale + dx, y + row * scale + dy, c);
                            }
                        }
                    }
                }
            }
        }
    }
    pub fn blit(&mut self, other: &Canvas, x0: usize, y0: usize) {
        for y in 0..other.h {
            for x in 0..other.w {
                self.set(x0 + x, y0 + y, other.px[y * other.w + x]);
            }
        }
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let f = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut e = png::Encoder::new(f, self.w as u32, self.h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header()?;
        let data: Vec<u8> = self.px.iter().flat_map(|p| p.iter().copied()).collect();
        w.write_image_data(&data)?;
        Ok(())
    }
}

/// 0..1 -> a perceptual dark-to-bright map (black, indigo, magenta, orange, yellow, white)
pub fn heat(v: f32) -> [u8; 3] {
    const P: [[f32; 3]; 6] =
        [[0., 0., 4.], [40., 10., 100.], [150., 30., 120.], [235., 100., 50.], [252., 220., 90.], [255., 255., 235.]];
    lerp_pal(&P, v)
}

/// -1..1 -> blue (negative), black (0), red (positive): differences
pub fn diverge(v: f32) -> [u8; 3] {
    const P: [[f32; 3]; 5] = [[80., 170., 255.], [20., 60., 160.], [0., 0., 0.], [170., 40., 20.], [255., 190., 80.]];
    lerp_pal(&P, (v + 1.0) / 2.0)
}

fn lerp_pal(p: &[[f32; 3]], v: f32) -> [u8; 3] {
    let v = v.clamp(0.0, 1.0) * (p.len() - 1) as f32;
    let i = (v as usize).min(p.len() - 2);
    let t = v - i as f32;
    let mut c = [0u8; 3];
    for k in 0..3 {
        c[k] = (p[i][k] * (1.0 - t) + p[i + 1][k] * t) as u8;
    }
    c
}

/// a qualitative colour for series `i` (lanes, overlays)
pub fn series(i: usize) -> [u8; 3] {
    const C: [[u8; 3]; 8] = [
        [255, 200, 60],
        [90, 200, 255],
        [255, 110, 110],
        [140, 255, 140],
        [220, 140, 255],
        [255, 255, 255],
        [255, 150, 40],
        [120, 160, 255],
    ];
    C[i % C.len()]
}

fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        ',' => [0, 0, 0, 0, 0x0C, 0x04, 0x08],
        ':' => [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0],
        '-' => [0, 0, 0, 0x1F, 0, 0, 0],
        '+' => [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '=' => [0, 0, 0x1F, 0, 0x1F, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 0x1F],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        _ => [0; 7],
    }
}
