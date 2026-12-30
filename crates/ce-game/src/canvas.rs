//! A 640x360 software framebuffer. Everything on screen is drawn here, pixel by pixel.

use font8x8::legacy::BASIC_LEGACY;

use crate::sprites::Sprite;

pub const W: i32 = 640;
pub const H: i32 = 360;

/// Light: a multiplier per channel. 1.0 leaves a colour alone.
#[derive(Clone, Copy, Debug)]
pub struct Light(pub f32, pub f32, pub f32);

impl Light {
    pub const FULL: Light = Light(1.0, 1.0, 1.0);

    pub fn plus(self, o: Light, k: f32) -> Light {
        Light(self.0 + o.0 * k, self.1 + o.1 * k, self.2 + o.2 * k)
    }

    pub fn mix(self, o: Light, t: f32) -> Light {
        Light(self.0 * (1.0 - t), self.1 * (1.0 - t), self.2 * (1.0 - t)).plus(o, t)
    }
}

fn split(c: u32) -> [f32; 3] {
    [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32]
}

fn join(c: [f32; 3]) -> u32 {
    c.iter().fold(0, |all, v| all << 8 | v.clamp(0.0, 255.0) as u32)
}

pub fn lit(c: u32, l: Light) -> u32 {
    let [r, g, b] = split(c);
    join([r * l.0, g * l.1, b * l.2])
}

pub fn shade(c: u32, k: f32) -> u32 {
    lit(c, Light(k, k, k))
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let (a, b) = (split(a), split(b));
    join([0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0)))
}

pub struct Canvas {
    pub px: Vec<u32>,
    /// Drawing outside this rectangle does nothing: x0, y0, x1, y1.
    clip: (i32, i32, i32, i32),
}

impl Canvas {
    pub fn new() -> Self {
        Self { px: vec![0; (W * H) as usize], clip: (0, 0, W, H) }
    }

    pub fn clip(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.clip = (x.max(0), y.max(0), (x + w).min(W), (y + h).min(H));
    }

    pub fn unclip(&mut self) {
        self.clip = (0, 0, W, H);
    }

    pub fn set(&mut self, x: i32, y: i32, c: u32) {
        let (x0, y0, x1, y1) = self.clip;
        if x >= x0 && x < x1 && y >= y0 && y < y1 {
            self.px[(y * W + x) as usize] = c;
        }
    }

    pub fn blend(&mut self, x: i32, y: i32, c: u32, t: f32) {
        if (0..W).contains(&x) && (0..H).contains(&y) {
            self.set(x, y, mix(self.px[(y * W + x) as usize], c, t));
        }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        for yy in y.max(0)..(y + h).min(H) {
            for xx in x.max(0)..(x + w).min(W) {
                self.set(xx, yy, c);
            }
        }
    }

    pub fn tint(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, t: f32) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.blend(xx, yy, c, t);
            }
        }
    }

    /// A panel with a two-tone bevel.
    pub fn panel(&mut self, x: i32, y: i32, w: i32, h: i32, face: u32, edge: u32) {
        self.fill(x, y, w, h, 0x120e18);
        self.fill(x + 1, y + 1, w - 2, h - 2, edge);
        self.fill(x + 2, y + 2, w - 3, h - 3, shade(edge, 0.55));
        self.fill(x + 3, y + 3, w - 6, h - 6, face);
    }

    pub fn text(&mut self, x: i32, y: i32, text: &str, c: u32) {
        self.text_scaled(x, y, text, c, 1);
    }

    /// Text with a dark drop shadow, for use over scenery.
    pub fn label(&mut self, x: i32, y: i32, text: &str, c: u32) {
        for (dx, dy) in [(1, 0), (0, 1), (1, 1), (-1, 0), (0, -1)] {
            self.text(x + dx, y + dy, text, 0x120e18);
        }
        self.text(x, y, text, c);
    }

    pub fn text_scaled(&mut self, x: i32, y: i32, text: &str, c: u32, scale: i32) {
        for (n, b) in text.bytes().enumerate() {
            let glyph = BASIC_LEGACY[usize::from(b.min(127))];
            for (row, bits) in (0..).zip(glyph) {
                for col in (0..8).filter(|col| bits & (1 << col) != 0) {
                    self.fill(x + (n as i32 * 8 + col) * scale, y + row * scale, scale, scale, c);
                }
            }
        }
    }

    /// `flash` whitens the sprite.
    pub fn sprite(&mut self, x: i32, y: i32, s: &Sprite, scale: i32, light: Light, flash: bool) {
        for (row, line) in (0..).zip(s) {
            for (col, px) in (0..).zip(line) {
                let Some(px) = px else { continue };
                let c = if flash { 0xffffff } else { lit(*px, light) };
                self.fill(x + col * scale, y + row * scale, scale, scale, c);
            }
        }
    }

    pub fn shadow(&mut self, cx: i32, cy: i32, rx: i32, ry: i32) {
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                if (dx * ry).pow(2) + (dy * rx).pow(2) <= (rx * ry).pow(2) {
                    self.blend(cx + dx, cy + dy, 0x000000, 0.4);
                }
            }
        }
    }

    pub fn bar(&mut self, x: i32, y: i32, w: i32, (value, max): (i32, i32), label: &str, c: u32) {
        self.fill(x, y, w, 12, 0x120e18);
        self.fill(x + 1, y + 1, w - 2, 10, shade(c, 0.22));
        let full = ((w - 2) * value.clamp(0, max.max(1)) + max.max(1) - 1) / max.max(1);
        self.fill(x + 1, y + 1, full, 10, c);
        self.fill(x + 1, y + 1, full, 3, mix(c, 0xffffff, 0.35));
        self.fill(x + 1, y + 9, full, 2, shade(c, 0.7));
        self.label(x + 5, y + 2, label, 0xffffff);
    }

    pub fn png(&self) -> anyhow::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, W as u32, H as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let bytes: Vec<u8> =
            self.px.iter().flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]).collect();
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&bytes)?;
        writer.finish()?;
        Ok(out)
    }
}
