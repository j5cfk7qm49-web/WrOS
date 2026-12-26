//! The Brain internals `grimoire-brain-bench` measures, behind the `bench-hooks` feature.
//!
//! The app never turns this feature on. The benchmark and its SQLite ledger used to live in
//! this crate and call these directly; they are thin wrappers so the moved code measures the
//! same functions as before.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::bounded_store::PagedBrain;
use crate::model::{Edit, ModelError, NodeId, OpId, Snapshot};
use crate::projection;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Check an edit the way Brain's own replicas do before recording it.
pub fn validate(edit: &Edit) -> std::result::Result<(), ModelError> {
    edit.validate()
}

/// Replace the paged library's SQLite view with `snapshot`, as a fresh install would.
pub fn prime_view(brain: &mut PagedBrain, snapshot: &Snapshot) -> Result<()> {
    brain.prime_view(snapshot)
}

/// The paged library's view WAL file, whose size the benchmark reports.
pub fn wal_path(brain: &PagedBrain) -> PathBuf {
    brain.wal_path()
}

pub fn open_database(path: &Path) -> Result<Connection> {
    projection::open_database(path)
}

pub fn create_view(db: &Connection) -> Result<()> {
    projection::create_view(db)
}

pub fn read_note(db: &Connection, node: NodeId) -> Result<Option<String>> {
    projection::read_note(db, node)
}

pub fn has_stamp(db: &Connection, expected: &[u8]) -> Result<bool> {
    projection::has_stamp(db, expected)
}

pub fn stamp_view(db: &Connection, stamp: &[u8]) -> Result<()> {
    projection::stamp_view(db, stamp)
}

pub fn replace_view(db: &mut Connection, stamp: &[u8], snapshot: &Snapshot) -> Result<()> {
    projection::replace_view(db, stamp, snapshot)
}

pub fn apply_text(db: &Connection, edit: &Edit) -> Result<bool> {
    projection::apply_text(db, edit)
}

pub fn op_key(id: OpId) -> [u8; 16] {
    projection::op_key(id)
}

pub fn flush_wal(db: &Connection) -> Result<()> {
    projection::flush_wal(db)
}
