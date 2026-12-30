//! One autosave. Never deletes or overwrites a save it cannot read.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, bail};
use ce_core::content::Content;
use ce_core::world::World;
use serde::{Deserialize, Serialize};

/// Bump whenever content or `World` changes in a way that breaks old saves.
const FORMAT: u32 = 2;

#[derive(Serialize, Deserialize)]
struct Header {
    format_version: u32,
}

pub struct Slot(PathBuf);

impl Slot {
    pub fn default_location() -> Option<Self> {
        let dirs = directories::ProjectDirs::from("", "", "compile-error-inheritance")?;
        Some(Self(dirs.data_dir().join("autosave.ron")))
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn exists(&self) -> bool {
        self.0.exists()
    }

    /// Written next to the old save, then renamed over it, so a crash cannot leave half a file.
    pub fn write(&self, world: &World) -> anyhow::Result<()> {
        let folder = self.0.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(folder)?;
        let header = ron::to_string(&Header { format_version: FORMAT })?;
        let temp = self.0.with_extension("tmp");
        fs::write(&temp, format!("{header}\n{}", ron::to_string(world)?))?;
        fs::rename(&temp, &self.0).context("could not replace the old save")
    }

    pub fn read(&self, content: Arc<Content>) -> anyhow::Result<World> {
        let text = fs::read_to_string(&self.0)?;
        let (header, body) = text.split_once('\n').context("the save is incomplete")?;
        let header: Header = ron::from_str(header).context("this is not a save file")?;
        if header.format_version != FORMAT {
            bail!("the save is from another version of the game");
        }
        let mut world: World = ron::from_str(body).context("the save is damaged")?;
        world.content = content;
        Ok(world)
    }

    /// Who signed the will, for the next game to bury.
    pub fn write_legacy(&self, who: &str) {
        let _ = fs::write(self.0.with_file_name("legacy.txt"), who);
    }

    pub fn read_legacy(&self) -> Option<String> {
        let text = fs::read_to_string(self.0.with_file_name("legacy.txt")).ok()?;
        let line: String =
            text.lines().next()?.chars().filter(|c| (' '..='~').contains(c)).take(50).collect();
        (!line.is_empty()).then_some(line)
    }

    /// The game is over, one way or another. Kept under another name.
    pub fn retire(&self) {
        let _ = fs::rename(&self.0, self.0.with_extension("finished.ron"));
    }

    /// Moves a save we could not read out of the way, so a new game cannot destroy it.
    pub fn set_aside(&self) -> anyhow::Result<()> {
        let mut n = 1;
        let mut to = self.0.with_extension("unreadable.ron");
        while to.exists() {
            n += 1;
            to = self.0.with_extension(format!("unreadable{n}.ron"));
        }
        Ok(fs::rename(&self.0, to)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_core::world::{Dir, Intent};

    #[test]
    fn a_save_comes_back_the_same_and_a_bad_one_is_kept() {
        let folder = std::env::temp_dir().join(format!("ce-save-test-{}", std::process::id()));
        let slot = Slot::at(folder.join("autosave.ron"));
        let content = crate::assets::content().unwrap();
        let mut world = World::new(content.clone(), 3);
        for _ in 0..3 {
            world.step(Intent::Move(Dir::Down));
            slot.write(&world).unwrap();
        }
        assert_eq!(slot.read(content.clone()).unwrap().state_hash(), world.state_hash());
        fs::write(&slot.0, "(format_version:99)\n()").unwrap();
        assert!(slot.read(content).is_err());
        slot.set_aside().unwrap();
        assert!(!slot.exists() && folder.join("autosave.unreadable.ron").exists());
        assert_eq!(slot.read_legacy(), None);
        slot.write_legacy("Heir 3 v0.4");
        assert_eq!(slot.read_legacy().as_deref(), Some("Heir 3 v0.4"));
        fs::remove_dir_all(folder).unwrap();
    }
}
