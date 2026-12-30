//! Pixel art stored as text, so it can be read, diffed and edited anywhere.

use std::collections::BTreeMap;

pub const SIZE: usize = 16;

/// 0xRRGGBB, or `None` for transparent.
pub type Sprite = [[Option<u32>; SIZE]; SIZE];

fn color(letter: char) -> Option<Option<u32>> {
    Some(Some(match letter {
        '.' => return Some(None),
        'k' => 0x1a1322,
        'w' => 0xf7f2e6,
        'l' => 0xc3c0cc,
        'g' => 0x8c8898,
        'd' => 0x55506a,
        's' => 0xf0bd92,
        'S' => 0xc98a68,
        'h' => 0x8a5638,
        'H' => 0x553224,
        't' => 0xdcae72,
        'r' => 0xdc4a46,
        'R' => 0x8e2a3a,
        'o' => 0xee8c3c,
        'y' => 0xfad160,
        'e' => 0x86cc5c,
        'E' => 0x3d7a4a,
        'b' => 0x5290e8,
        'B' => 0x2c4a90,
        'c' => 0x7ee0ec,
        'p' => 0xa674d8,
        'P' => 0x5a3a86,
        'm' => 0xee74b4,
        'n' => 0x32304a,
        _ => return None,
    }))
}

pub struct Sheet(BTreeMap<String, Sprite>);

impl Sheet {
    pub fn load() -> anyhow::Result<Self> {
        let mut sheet = Self::parse(include_str!("../assets/sprites/sprites.txt"))?;
        // Cousin Copy is you with the colours changed. That is the joke.
        let mut cousin = *sheet.get("hero");
        for px in cousin.iter_mut().flatten().flatten() {
            *px = match *px {
                0x8a5638 => 0xdcae72,
                0x32304a => 0x3d7a4a,
                0xdc4a46 => 0xfad160,
                other => other,
            };
        }
        sheet.0.insert("cousin".into(), cousin);
        Ok(sheet)
    }

    fn parse(text: &str) -> anyhow::Result<Self> {
        let mut sheet = BTreeMap::new();
        for block in text.split("\n@").skip(1) {
            let mut lines = block.lines();
            let name = lines.next().unwrap_or("").trim().to_owned();
            let rows: Vec<&str> = lines.map(str::trim).filter(|l| !l.is_empty()).collect();
            anyhow::ensure!(rows.len() == SIZE, "{name}: {} rows, need {SIZE}", rows.len());
            let mut sprite = [[None; SIZE]; SIZE];
            for (y, row) in rows.iter().enumerate() {
                let mut cells: Vec<char> = row.chars().collect();
                if cells.len() == SIZE / 2 {
                    cells.extend(cells.clone().into_iter().rev());
                }
                anyhow::ensure!(cells.len() == SIZE, "{name}: row {} is {} wide", y + 1, row.len());
                for (x, c) in cells.into_iter().enumerate() {
                    let unknown = || anyhow::anyhow!("{name}: row {}: unknown colour '{c}'", y + 1);
                    sprite[y][x] = color(c).ok_or_else(unknown)?;
                }
            }
            sheet.insert(name, sprite);
        }
        Ok(Self(sheet))
    }

    /// Falls back to the relic, which at least looks deliberate.
    pub fn get(&self, name: &str) -> &Sprite {
        self.0.get(name).unwrap_or_else(|| &self.0["relic"])
    }

    #[cfg(test)]
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_has_a_face() {
        let sheet = Sheet::load().unwrap();
        for actor in &crate::assets::content().unwrap().actors {
            assert!(actor.id == "heir" || sheet.has(&actor.id), "no sprite for {}", actor.id);
        }
    }
}
