//! Storage measurements and the comparison engines for the Brain qualification: the
//! headless benchmark behind `brain-bench`, the Automerge adapter and the SQLite ledger.
//! None of it is part of the app. It reaches the Brain internals it measures through
//! `grimoire_brain::bench_hooks`.

pub mod automerge_store;
pub mod benchmark;
pub mod sqlite_ledger;
