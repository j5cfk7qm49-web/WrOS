#![warn(clippy::print_stdout, clippy::print_stderr)]

//! A whole project in one checked file.
//!
//! The app works on the project's folder: its scenes and notes are small text
//! files there. This crate stands behind that folder. It takes in what changed
//! ([`Book::take_in`]), keeps every text as ordinary Typst with an ID for each
//! paragraph, and can say at any time what the folder should hold
//! ([`Book::working`]).
//!
//! `docs/superpowers/specs/2026-12-24-rc37-book-storage-design.md` has the why.

pub mod alone;
pub mod convert;
mod doc;
pub mod forget;
mod ids;
pub mod judge;
pub mod store;
pub mod working;

pub use doc::{Book, Kind, Newer, Scene, State, Taken, Text};
pub use judge::{Judged, Pick, Trial};
pub use working::Working;

/// An ID nothing else has: ten letters and digits.
pub(crate) fn fresh_id() -> String {
    const SIGNS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    // Loro gives every new document a random number of 64 bits.
    let mut n = loro::LoroDoc::new().peer_id();
    let mut out = String::new();
    for _ in 0..10 {
        out.push(SIGNS[(n % 32) as usize] as char);
        n /= 32;
    }
    out
}
