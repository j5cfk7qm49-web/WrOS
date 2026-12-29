//! Which computer a copy is from.

use crate::shelf::{Result, Trouble};
use grimoire_core::atomic;
use serde::{Deserialize, Serialize};
use std::fs;
use std::hash::{BuildHasher as _, RandomState};
use std::io::ErrorKind;
use std::path::Path;

const FILE: &str = "copy-device.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    /// What the writer calls it.
    pub name: String,
}

impl Device {
    /// Forget must not create a different identity and report its empty list.
    pub fn existing(data: &Path) -> Result<Device> {
        let bytes = fs::read(data.join(FILE)).map_err(|e| Trouble::Here(e.to_string()))?;
        serde_json::from_slice(&bytes).map_err(|e| Trouble::Here(e.to_string()))
    }

    /// This computer. Its ID is made once and kept in WrOS's own data, not in
    /// a project: a project that's copied or restored elsewhere never passes
    /// for the computer it came from.
    pub fn here(data: &Path, name: &str) -> Result<Device> {
        let path = data.join(FILE);
        let shut = |e: String| Trouble::Here(format!("{} can't be used: {e}", path.display()));
        match fs::read(&path) {
            Ok(bytes) => {
                let known = serde_json::from_slice::<Device>(&bytes).ok();
                if let Some(known) = known.filter(|d| crate::manifest::is_plain(&d.id)) {
                    return Ok(known);
                }
            }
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
        atomic::write(&path, &bytes).map_err(|e| shut(format!("{e:#}")))?;
        Ok(new)
    }
}
