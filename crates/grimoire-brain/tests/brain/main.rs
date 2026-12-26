//! Brain's tests as one program, so they link once. Three files stay outside: `benchmark.rs` and
//! `writer_lock.rs` start processes, and a child can briefly hold another test's writer lock;
//! `graph_query_text_no_copy.rs` replaces the allocator.

mod bounded_bundle;
mod bounded_markdown;
mod bounded_store;
mod bounded_study;
mod common;
mod convergence;
mod epub_capture;
mod graph_bundle;
mod graph_bundle_library_id;
mod graph_edges;
mod graph_fields;
mod graph_items;
mod graph_markdown;
mod graph_outline;
mod graph_outline_connections;
mod graph_projection;
mod graph_publication;
mod graph_query;
mod graph_query_tuples_budget;
mod graph_rebuild;
mod graph_rules;
mod graph_study;
mod graph_taxonomy;
mod library;
mod model;
mod pdf_capture;
mod recovery;
mod review;
mod runtime_store;
