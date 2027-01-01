//! Which computer a copy is from.

use crate::shelf::{Result, Trouble};
use serde::{Deserialize, Serialize};
use std::fs;
use std::hash::{BuildHasher as _, RandomState};
use std::io::{ErrorKind, Write as _};
use std::path::Path;

const FILE: &str = "copy-device.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    /// What the writer calls it.
    pub name: String,
}

impl Device {
    /// The record can be missing on a computer that never made copies.
    pub fn recorded(data: &Path) -> std::io::Result<bool> {
        match data.join(FILE).symlink_metadata() {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Forget must not create a different identity and report its empty list.
    pub fn existing(data: &Path) -> Result<Device> {
        let bytes = fs::read(data.join(FILE)).map_err(|e| Trouble::Here(e.to_string()))?;
        Device::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Device> {
        let device: Device = serde_json::from_slice(bytes)
            .map_err(|e| Trouble::Here(format!("The copy device record can't be read: {e}")))?;
        if !crate::manifest::is_plain(&device.id) {
            return Err(Trouble::Here(
                "The copy device record has an invalid ID.".into(),
            ));
        }
        Ok(device)
    }

    /// This computer. Its ID is made once and kept in WrOS's own data, not in
    /// a project: a project that's copied or restored elsewhere never passes
    /// for the computer it came from.
    pub fn here(data: &Path, name: &str) -> Result<Device> {
        let path = data.join(FILE);
        let shut = |e: String| Trouble::Here(format!("{} can't be used: {e}", path.display()));
        match fs::read(&path) {
            Ok(bytes) => return Device::decode(&bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(shut(e.to_string())),
        }
        let random = || RandomState::new().hash_one(std::time::SystemTime::now());
        let new = Device {
            id: format!("{:016x}{:016x}", random(), random()),
            name: name.to_string(),
        };
        let bytes = serde_json::to_vec_pretty(&new).map_err(|e| shut(e.to_string()))?;
        fs::create_dir_all(data).map_err(|e| shut(e.to_string()))?;
        let write = |e: std::io::Error| shut(e.to_string());
        let mut stage = tempfile::NamedTempFile::new_in(data).map_err(write)?;
        stage.write_all(&bytes).map_err(write)?;
        stage.as_file().sync_all().map_err(write)?;
        match stage.persist_noclobber(&path) {
            Ok(_) => {
                grimoire_core::atomic::sync_parent(&path);
                Ok(new)
            }
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => Self::existing(data),
            Err(e) => Err(write(e.error)),
        }
    }
}
