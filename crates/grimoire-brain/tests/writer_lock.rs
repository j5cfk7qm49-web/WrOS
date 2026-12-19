#![cfg(test)]
use std::path::Path;
use std::process::Command;

use grimoire_brain::storage::{DurableStore, StorageError};

// Run in its own test binary: until exec closes inherited file descriptors,
// the child could keep a parallel recovery test's writer lock alive.
#[test]
fn only_one_process_can_open_the_writer() {
    const CHILD: &str = "WROS_BRAIN_LOCK_CHILD";
    if let Some(root) = std::env::var_os(CHILD) {
        assert!(matches!(
            DurableStore::open(Path::new(&root), 8),
            Err(StorageError::WriterBusy)
        ));
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let writer = DurableStore::open(folder.path(), 7).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "only_one_process_can_open_the_writer"])
        .env(CHILD, folder.path())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    drop(writer);
    assert!(DurableStore::open(folder.path(), 8).is_ok());
}
