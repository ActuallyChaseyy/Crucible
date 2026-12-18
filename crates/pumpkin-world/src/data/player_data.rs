use pumpkin_nbt::compound::NbtCompound;
use std::fs::{File, create_dir_all};
use std::io;
use std::path::{Path, PathBuf};
use tracing::{debug, error};
use uuid::Uuid;

/// Manages the storage and retrieval of player data from disk and memory cache.
///
/// This struct provides functions to load and save player data to/from NBT files,
/// with a memory cache to handle player disconnections temporarily.
pub struct PlayerDataStorage {
    /// Path to the directory where player data is stored
    data_path: PathBuf,
    /// Whether player data saving is enabled
    save_enabled: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum PlayerDataError {
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
    #[error("NBT error: {0}")]
    Nbt(String),
}

impl PlayerDataStorage {
    /// Creates a new `PlayerDataStorage` with the specified data path and cache expiration time.
    pub fn new(data_path: impl Into<PathBuf>, enabled: bool) -> Self {
        let path = data_path.into();
        if !path.exists()
            && let Err(e) = create_dir_all(&path)
        {
            error!(
                "Failed to create player data directory at {}: {e}",
                path.display()
            );
        }

        Self {
            data_path: path,
            save_enabled: enabled,
        }
    }

    #[must_use]
    pub const fn get_data_path(&self) -> &PathBuf {
        &self.data_path
    }

    #[must_use]
    pub const fn is_save_enabled(&self) -> bool {
        self.save_enabled
    }

    pub const fn set_save_enabled(&mut self, enabled: bool) {
        self.save_enabled = enabled;
    }

    /// Returns the path for a player's data file based on their UUID.
    #[must_use]
    pub fn get_player_data_path(&self, uuid: &Uuid) -> PathBuf {
        self.get_data_path().join(format!("{uuid}.dat"))
    }

    /// Loads player data from NBT file or cache.
    ///
    /// This function first checks if player data exists in the cache.
    /// If not, it attempts to load the data from a .dat file on disk.
    ///
    /// # Arguments
    ///
    /// * `uuid` - The UUID of the player to load data for.
    ///
    /// # Returns
    ///
    /// A Result containing either the player's NBT data or an error.
    pub fn load_player_data(&self, uuid: &Uuid) -> Result<(bool, NbtCompound), PlayerDataError> {
        // If player data saving is disabled, return empty data
        if !self.is_save_enabled() {
            return Ok((false, NbtCompound::new()));
        }

        // If not in cache, load from disk
        let path = self.get_player_data_path(uuid);
        if !path.exists() {
            debug!("No player data file found for {uuid}");
            return Ok((false, NbtCompound::new()));
        }

        let file = match File::open(&path) {
            Ok(file) => file,
            Err(e) => {
                error!("Failed to open player data file for {uuid}: {e}");
                return Err(PlayerDataError::Io(e));
            }
        };

        match pumpkin_nbt::nbt_compress::read_gzip_compound_tag(file) {
            Ok(nbt) => {
                debug!("Loaded player data for {uuid} from disk");
                Ok((true, nbt))
            }
            Err(e) => {
                error!("Failed to read player data for {uuid}: {e}");
                Err(PlayerDataError::Nbt(e.to_string()))
            }
        }
    }

    /// Saves player data to NBT file and updates cache.
    ///
    /// This function saves the player's data to a .dat file on disk and also
    /// updates the in-memory cache with the latest data.
    ///
    /// # Arguments
    ///
    /// * `uuid` - The UUID of the player to save data for.
    /// * `data` - The NBT compound data to save.
    ///
    /// # Returns
    ///
    /// A Result indicating success or the error that occurred.
    pub fn save_player_data(&self, uuid: &Uuid, data: NbtCompound) -> Result<(), PlayerDataError> {
        // Skip saving if disabled in config
        if !self.is_save_enabled() {
            return Ok(());
        }

        let path = self.get_player_data_path(uuid);

        // Ensure parent directory exists
        if let Some(parent) = path.parent()
            && let Err(e) = create_dir_all(parent)
        {
            error!("Failed to create player data directory for {uuid}: {e}");
            return Err(PlayerDataError::Io(e));
        }

        // Write beside the target and rename over it, so a crash mid-write cannot leave a
        // truncated `<uuid>.dat` (vanilla `Util.safeReplaceFile`). The previous file is kept as
        // `<uuid>.dat_old`.
        let temp_path = path.with_extension(format!("dat.{}.tmp", Uuid::new_v4()));
        let result = (|| -> Result<(), PlayerDataError> {
            let file = File::create_new(&temp_path)?;
            pumpkin_nbt::nbt_compress::write_gzip_compound_tag(data, file)
                .map_err(|e| PlayerDataError::Nbt(e.to_string()))?;
            if path.try_exists()? {
                std::fs::copy(&path, path.with_extension("dat_old"))?;
            }
            std::fs::rename(&temp_path, &path)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                debug!("Saved player data for {uuid} to disk");
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(&temp_path);
                error!("Failed to save player data for {uuid}: {e}");
                Err(e)
            }
        }
    }
}

/// Moves player files from the 26.x layout to the 1.21.1 layout.
///
/// `players/data` becomes `playerdata` and `players/advancements` becomes `advancements`.
/// Vanilla 1.21.1 refuses to start in a world that still has a `players` directory, and does not
/// read player files from inside it.
///
/// Existing files at the destination are never overwritten. Anything this does not recognise is
/// left in `players`, which is then kept.
///
/// # Errors
/// Returns the first I/O error; files moved before it stay moved.
pub fn migrate_legacy_player_directories(world_path: &Path) -> io::Result<()> {
    let legacy = world_path.join("players");
    if !legacy.is_dir() {
        return Ok(());
    }
    for (from, to) in [
        (legacy.join("data"), world_path.join("playerdata")),
        (legacy.join("advancements"), world_path.join("advancements")),
    ] {
        if !from.is_dir() {
            continue;
        }
        create_dir_all(&to)?;
        for entry in std::fs::read_dir(&from)? {
            let entry = entry?;
            let destination = to.join(entry.file_name());
            if entry.file_type()?.is_file() && !destination.exists() {
                std::fs::rename(entry.path(), destination)?;
            }
        }
        // Fails, and is ignored, while unmoved files remain.
        let _ = std::fs::remove_dir(&from);
    }
    let _ = std::fs::remove_dir(&legacy);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn save_replaces_atomically_and_keeps_the_previous_file() {
        let dir = TempDir::new().unwrap();
        let storage = PlayerDataStorage::new(dir.path(), true);
        let uuid = Uuid::from_u128(7);
        let mut first = NbtCompound::new();
        first.put_int("Score", 1);
        storage.save_player_data(&uuid, first).unwrap();
        let mut second = NbtCompound::new();
        second.put_int("Score", 2);
        storage.save_player_data(&uuid, second).unwrap();

        let (found, loaded) = storage.load_player_data(&uuid).unwrap();
        assert!(found);
        assert_eq!(loaded.get_int("Score"), Some(2));
        let old = std::fs::File::open(
            storage
                .get_player_data_path(&uuid)
                .with_extension("dat_old"),
        )
        .unwrap();
        let previous = pumpkin_nbt::nbt_compress::read_gzip_compound_tag(old).unwrap();
        assert_eq!(previous.get_int("Score"), Some(1));
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temporary files left behind");
    }

    #[test]
    fn corrupt_player_file_is_an_error_not_an_empty_player() {
        let dir = TempDir::new().unwrap();
        let storage = PlayerDataStorage::new(dir.path(), true);
        let uuid = Uuid::from_u128(9);
        std::fs::write(storage.get_player_data_path(&uuid), b"\x1f\x8b not gzip").unwrap();
        assert!(storage.load_player_data(&uuid).is_err());
    }

    #[test]
    fn migration_moves_files_without_overwriting() {
        let world = TempDir::new().unwrap();
        let root = world.path();
        std::fs::create_dir_all(root.join("players/data")).unwrap();
        std::fs::create_dir_all(root.join("players/advancements")).unwrap();
        std::fs::create_dir_all(root.join("playerdata")).unwrap();
        std::fs::write(root.join("players/data/a.dat"), b"legacy-a").unwrap();
        std::fs::write(root.join("players/data/b.dat"), b"legacy-b").unwrap();
        std::fs::write(root.join("players/advancements/a.json"), b"{}").unwrap();
        std::fs::write(root.join("playerdata/b.dat"), b"current-b").unwrap();

        migrate_legacy_player_directories(root).unwrap();

        assert_eq!(
            std::fs::read(root.join("playerdata/a.dat")).unwrap(),
            b"legacy-a"
        );
        assert_eq!(
            std::fs::read(root.join("playerdata/b.dat")).unwrap(),
            b"current-b"
        );
        assert_eq!(
            std::fs::read(root.join("advancements/a.json")).unwrap(),
            b"{}"
        );
        // `players/data` still holds the file that could not be moved, so it is kept.
        assert_eq!(
            std::fs::read(root.join("players/data/b.dat")).unwrap(),
            b"legacy-b"
        );
    }

    #[test]
    fn migration_removes_the_emptied_players_directory() {
        let world = TempDir::new().unwrap();
        let root = world.path();
        std::fs::create_dir_all(root.join("players/data")).unwrap();
        std::fs::write(root.join("players/data/a.dat"), b"x").unwrap();
        migrate_legacy_player_directories(root).unwrap();
        assert!(!root.join("players").exists());
        assert!(root.join("playerdata/a.dat").is_file());
        // Running again on a clean world is a no-op.
        migrate_legacy_player_directories(root).unwrap();
    }
}
