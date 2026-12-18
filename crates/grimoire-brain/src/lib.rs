#![warn(clippy::print_stdout, clippy::print_stderr)]

//! Brain operations, replication and local storage.

#[cfg(feature = "qualification")]
pub mod automerge_store;
#[cfg(feature = "qualification")]
pub mod benchmark;
#[cfg(feature = "runtime")]
pub mod bounded_store;
pub mod epub_reference;
pub mod graph;
pub mod library;
#[cfg(feature = "runtime")]
mod library_projection;
pub mod loro_store;
#[cfg(any(feature = "runtime", test))]
mod markdown_fence;
pub mod model;
pub mod pdf_reference;
#[cfg(feature = "runtime")]
mod projection;
#[cfg(feature = "runtime")]
mod readable;
pub mod replica;
pub mod review;
#[cfg(feature = "runtime")]
mod review_projection;
pub mod schema;
#[cfg(feature = "runtime")]
mod search;
#[cfg(feature = "qualification")]
mod sqlite_ledger;
pub mod storage;
