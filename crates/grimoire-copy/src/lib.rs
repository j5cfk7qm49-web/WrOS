#![warn(clippy::print_stdout, clippy::print_stderr)]

//! A complete copy of a project, or of Brain, in a place that keeps files.
//!
//! [`send`] makes a copy and [`look`] and [`fetch`] bring one back. What they
//! ask of the place is [`Shelf`], and nothing else in here knows what it is.
//!
//! ```text
//! projects/<project id>/
//!   <device id>/
//!     copy-<number>-<mark>.json   the manifest, sent last: it makes a copy count
//!     book-<checksum>.wros        what only this device writes
//!   files/<checksum>              pictures and the like, the same for all devices
//! brain/<library id>/             the same again
//! ```
//!
//! A file is named by its checksum and never changes, so a copy that was cut
//! off leaves the ones before it whole. Each device keeps its newest two.
//!
//! `docs/superpowers/specs/2026-12-25-rc37-history-and-drive-copy-design.md`
//! has the why.

mod back;
mod brain;
mod device;
mod manifest;
mod project;
#[cfg(test)]
mod project_tests;
mod send;
mod shelf;
mod source;
#[cfg(test)]
mod stand_in;
#[cfg(test)]
mod tests;

pub use back::{Found, Looked, fetch, look};
pub use brain::{Brain, brain, shelve, stamp_of, unfold_brain};
pub use device::Device;
pub use manifest::{FORMAT, Held, Kind, Manifest, Waiting};
pub use project::{Project, is_passing, project, stamp, unfold};
pub use send::{Outgoing, Sent, explain, forget_before, send, send_recording};
pub use shelf::{Entry, Mark, Result, Shelf, Trouble};
pub use source::{Marks, PackMember, Source, What};
