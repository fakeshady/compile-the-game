//! The goose as a Windows icon file, made from the same sprite the game draws.

use crate::sprites::{SIZE, Sprite};

/// Whole multiples of the sprite, so every pixel stays square.
const SCALES: [usize; 4] = [1, 2, 3, 16];

pub fn ico(sprite: &Sprite) -> anyhow::Result<Vec<u8>> {
    let mut images = Vec::new();
    for scale in SCALES {
        // Some programs cannot read small PNG images, and a big BMP would be 256 KB.
        let image = if scale * SIZE < 256 { bmp(sprite, scale) } else { png(sprite, scale)? };
        images.push((scale * SIZE, image));
    }
    let mut out = Vec::new();
    for v in [0, 1, images.len() as u16] {
        out.extend(v.to_le_bytes());
    }
    let mut offset = 6 + 16 * images.len();
    for (side, image) in &images {
        // 256 does not fit in a byte and is written as 0.
        out.extend([*side as u8, *side as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((image.len() as u32).to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        offset += image.len();
    }
    for (_, image) in images {
        out.extend(image);
    }
    Ok(out)
}

fn bmp(sprite: &Sprite, scale: usize) -> Vec<u8> {
    let side = scale * SIZE;
    // One bit per pixel, in rows of whole 32-bit words.
    let mask_row = side.div_ceil(32) * 4;
    let mut out = Vec::new();
    // The height counts the picture and the mask below it.
    for v in [40, side as u32, side as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    // Rows go from the bottom up.
    for y in (0..side).rev() {
        for x in 0..side {
            let px = sprite[y / scale][x / scale];
            out.extend(px.map_or(0, |c| 0xff00_0000 | c).to_le_bytes());
        }
    }
    for y in (0..side).rev() {
        let mut row = vec![0u8; mask_row];
        for x in (0..side).filter(|x| sprite[y / scale][x / scale].is_none()) {
            row[x / 8] |= 0x80 >> (x % 8);
        }
        out.extend(row);
    }
    out
}

fn png(sprite: &Sprite, scale: usize) -> anyhow::Result<Vec<u8>> {
    let side = scale * SIZE;
    let mut px = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let [_, r, g, b] = sprite[y / scale][x / scale].unwrap_or(0).to_be_bytes();
            px.extend([r, g, b, if sprite[y / scale][x / scale].is_some() { 255 } else { 0 }]);
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, side as u32, side as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&px)?;
    Ok(out)
}

/// The window library can only load an icon from a file, so it gets one in the temporary folder.
/// Without it the title bar shows a blank default. Not worth stopping the game over.
#[cfg(windows)]
pub fn show(window: &mut minifb::Window) {
    use std::os::windows::ffi::OsStrExt;
    let path = std::env::temp_dir().join("compile-error-inheritance.ico");
    if std::fs::write(&path, include_bytes!("../assets/icon.ico")).is_ok() {
        // Not `Icon::from_str`: in minifb 0.29 that returns a pointer to freed memory.
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        window.set_icon(minifb::Icon::Path(wide.as_ptr()));
    }
}

#[cfg(not(windows))]
pub fn show(_: &mut minifb::Window) {}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_matches_the_goose() {
        let sheet = crate::sprites::Sheet::load().unwrap();
        let saved: &[u8] = include_bytes!("../assets/icon.ico");
        assert!(
            super::ico(sheet.get("goose")).unwrap() == saved,
            "run: cargo run -p ce-game -- icon crates/ce-game/assets/icon.ico"
        );
    }
}
