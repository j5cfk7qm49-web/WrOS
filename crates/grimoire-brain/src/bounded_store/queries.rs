//! Advanced queries for the terminal Outline's **Edit query…** box (Brain
//! session 11).
//!
//! A query is parsed against the current names, checked, and run on a
//! background thread over an in-memory reference dataset pinned to one graph
//! revision. The input loop polls; `Esc` cancels. A cancelled or timed-out
//! run keeps its text so the writer can edit and run it again.

use std::sync::Arc;
use std::time::Duration;

use crate::graph::Lifecycle;
use crate::graph::edges::{EdgeKind, EdgeState};
use crate::graph::fields::DiagnosticKind;
use crate::graph::items::ItemStatus;
use crate::graph::projection::{IndexStatus, ReadStamp, Revision};
use crate::graph::query::runner::{QueryCoordinator, RunOutcome, RunnerConfig};
use crate::graph::query::sql::{
    ReferenceAlternative, ReferenceEdge, ReferenceItem, ReferencePlacement,
};
use crate::graph::query::{
    Cell, NameCatalog, QUERY_VERSION, QueryDefinition, ReferenceStore, SavedDefinition,
    check_definition, parse_and_bind,
};
use crate::model::NodeId;
use crate::projection::{Result, read_note};

use super::PagedBrain;
use super::schema::{domains, revision};

/// One row of a query result: the items it names, by title. Rows offer item
/// actions; **Show placements** finds where an item is placed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryRow {
    pub items: Vec<(NodeId, String)>,
}

/// Where a query run stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryState {
    /// Nothing has run yet.
    Idle,
    Running,
    Done {
        rows: Vec<QueryRow>,
        /// More rows matched than one page holds.
        truncated: bool,
    },
    /// Cancelled, out of time, or refused. The text is kept for editing.
    Stopped(String),
}

/// One editable query and its latest run. The Outline keeps one of these
/// while the **Edit query…** box is open.
pub struct QueryRun {
    /// The text the writer typed, kept whatever happens to the run.
    pub text: String,
    pub state: QueryState,
    coordinator: QueryCoordinator,
    revision: Option<Revision>,
    titles: std::collections::BTreeMap<NodeId, String>,
    config: RunnerConfig,
}

impl Default for QueryRun {
    fn default() -> Self {
        Self::new(String::new())
    }
}

/// Closing Edit query… drops the run; a query still running stops then
/// rather than finishing on its own.
impl Drop for QueryRun {
    fn drop(&mut self) {
        self.coordinator.cancel_active();
    }
}

impl std::fmt::Debug for QueryRun {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("QueryRun")
            .field("text", &self.text)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl QueryRun {
    pub fn new(text: String) -> Self {
        Self {
            text,
            state: QueryState::Idle,
            coordinator: QueryCoordinator::new(),
            revision: None,
            titles: Default::default(),
            config: RunnerConfig::default(),
        }
    }

    /// Use a shorter time limit. Tests only.
    #[doc(hidden)]
    pub fn with_time_limit(mut self, limit: Duration) -> Self {
        self.config.limits.wall_time = limit;
        self
    }

    pub fn is_running(&self) -> bool {
        self.state == QueryState::Running
    }

    /// Parse and start the query without waiting for it. A problem in the
    /// text stops it at once, with the problem in plain words.
    pub fn start(&mut self, brain: &mut PagedBrain) -> Result<()> {
        let data = brain.query_data()?;
        let limits = self.config.limits;
        let query = match parse_and_bind(&self.text, &data.catalog, limits) {
            Ok(query) => query,
            Err(error) => {
                self.state = QueryState::Stopped(format!("This query can't run: {error}"));
                return Ok(());
            }
        };
        let saved = SavedDefinition {
            version: QUERY_VERSION,
            definition: QueryDefinition::Advanced(query),
        };
        let checked = match check_definition(&saved, limits) {
            Ok(checked) => checked,
            Err(error) => {
                self.state = QueryState::Stopped(format!("This query can't run: {error}"));
                return Ok(());
            }
        };
        let stamp = ReadStamp {
            revision: data.revision.clone(),
            status: IndexStatus::Current,
        };
        self.titles = data.titles;
        self.revision = Some(data.revision);
        self.coordinator.submit_reference(
            Arc::new(data.store),
            stamp,
            saved,
            checked,
            None,
            self.config,
        );
        self.state = QueryState::Running;
        Ok(())
    }

    /// Pick up a finished run, if there is one. Never blocks.
    pub fn poll(&mut self) -> bool {
        if !self.is_running() {
            return false;
        }
        let Some(revision) = self.revision.clone() else {
            return false;
        };
        match self.coordinator.poll(&revision) {
            Some(outcome) => {
                self.finish(outcome);
                true
            }
            None => false,
        }
    }

    /// Wait up to `timeout` for the run. Tests only.
    #[doc(hidden)]
    pub fn wait(&mut self, timeout: Duration) {
        if !self.is_running() {
            return;
        }
        let Some(revision) = self.revision.clone() else {
            return;
        };
        if let Some(outcome) = self.coordinator.wait_for_active(&revision, timeout) {
            self.finish(outcome);
        }
    }

    /// Stop the run. Its text stays for editing.
    pub fn cancel(&mut self) {
        if self.is_running() {
            self.coordinator.cancel_active();
            self.state = QueryState::Stopped(
                "Query cancelled. Your query is still here to edit and run again.".to_owned(),
            );
        }
    }

    fn finish(
        &mut self,
        outcome: std::result::Result<RunOutcome, crate::graph::projection::ProjectionError>,
    ) {
        self.state = match outcome {
            Ok(RunOutcome::Complete(run)) => QueryState::Done {
                truncated: !run.is_authoritative_full_set(),
                rows: run
                    .rows()
                    .iter()
                    .map(|cells| QueryRow {
                        items: cells
                            .iter()
                            .filter_map(|cell| match cell {
                                Cell::Item(item) => Some((
                                    *item,
                                    self.titles
                                        .get(item)
                                        .cloned()
                                        .unwrap_or_else(|| item.external_id()),
                                )),
                                _ => None,
                            })
                            .collect(),
                    })
                    .filter(|row| !row.items.is_empty())
                    .collect(),
            },
            Ok(RunOutcome::Incomplete(run)) => QueryState::Stopped(format!(
                "{} Your query is still here to edit and run again.",
                run.message()
            )),
            Err(error) => QueryState::Stopped(format!("This query stopped: {error}")),
        };
    }
}

/// What a run reads: the reference dataset, the names `@` binds to, and the
/// titles results show, all from one revision.
struct QueryData {
    store: ReferenceStore,
    catalog: NameCatalog,
    titles: std::collections::BTreeMap<NodeId, String>,
    revision: Revision,
}

impl PagedBrain {
    fn query_data(&mut self) -> Result<QueryData> {
        self.refresh_view()?;
        self.with_graph(|brain, cache| {
            let domains = domains(cache)?;
            let edges = EdgeState::replay_history(&cache.history)?;
            let mut store = ReferenceStore::default();
            let mut catalog = NameCatalog::new();
            let mut titles = std::collections::BTreeMap::new();
            for &item in cache.items.items().keys() {
                let status = cache.items.status(item);
                if status == ItemStatus::Missing {
                    continue;
                }
                let title = brain.title(cache, item)?;
                // `text(…)` searches the whole note, as the SQLite index does,
                // not just the title shown in result rows.
                let body = match item {
                    NodeId::Today(_) | NodeId::Builtin(_) => title.clone(),
                    _ => match read_note(&brain.view, item)? {
                        Some(body) => body,
                        None => cache
                            .items
                            .item(item)
                            .map(|record| record.body.clone())
                            .unwrap_or_default(),
                    },
                };
                store.items.push(ReferenceItem {
                    id: item,
                    body,
                    status,
                });
                catalog.insert_item(item, title.clone());
                titles.insert(item, title);
                for ty in domains.taxonomy.direct_types(item) {
                    store.direct_types.push((item, ty));
                }
                for tag in domains.taxonomy.direct_tags(item) {
                    store.tags.push((item, tag));
                }
            }
            for (ty, definition) in domains.taxonomy.type_definitions() {
                if definition.lifecycle != Lifecycle::Live {
                    continue;
                }
                catalog.insert_type(ty, brain.type_name(cache, ty)?);
                for parent in domains.taxonomy.direct_type_parents(ty) {
                    store.type_extends.push((ty, parent));
                }
            }
            for (tag, _) in domains.taxonomy.tag_definitions() {
                catalog.insert_tag(tag, brain.title(cache, tag)?);
                for parent in domains.taxonomy.direct_tag_parents(tag) {
                    store.tag_parents.push((tag, parent));
                }
            }
            for &item in &domains.items {
                for read in domains.fields.field_reads(&domains.view, item) {
                    catalog.insert_field(read.definition.id, read.definition.name.clone());
                    for value in &read.validation.agreed {
                        store.values.push((item, read.definition.id, value.clone()));
                    }
                    for diagnostic in &read.validation.diagnostics {
                        if matches!(
                            diagnostic.kind,
                            DiagnosticKind::ValueConflict | DiagnosticKind::SchemaConflict
                        ) {
                            store
                                .conflicts
                                .push((item, read.definition.id, diagnostic.kind));
                        }
                    }
                    for entry in read.entries.iter().filter(|entry| entry.versions.len() > 1) {
                        for version in &entry.versions {
                            if let Some(Some(typed)) =
                                version.value.as_ref().map(|stored| stored.typed.clone())
                            {
                                store.alternatives.push(ReferenceAlternative {
                                    item,
                                    field: read.definition.id,
                                    value: typed,
                                    operation: version.origin,
                                });
                            }
                        }
                    }
                }
            }
            store.incomplete = domains
                .fields
                .incomplete_items(&domains.view, &domains.items);
            for (kind, named) in edges.named_kinds() {
                if let Some(label) = named.label() {
                    catalog.insert_edge_kind(EdgeKind::Named(kind), label);
                }
            }
            catalog.insert_edge_kind(EdgeKind::Plain, "link");
            for placement in cache
                .items
                .placements()
                .values()
                .filter(|placement| placement.lifecycle == Lifecycle::Live)
            {
                store.placements.push(ReferencePlacement {
                    id: placement.id,
                    parent: placement.position.parent,
                    child: placement.child,
                });
            }
            let directory = brain.endpoint_directory(cache)?;
            for record in edges.edges().values().filter(|record| record.is_live()) {
                for end in [record.edge.from, record.edge.to] {
                    if let Some(reason) = directory.resolve_endpoint(end).unavailable() {
                        store.unresolved.push((record.edge.id, end, reason));
                    }
                }
                store.edges.push(ReferenceEdge {
                    id: record.edge.id,
                    from: record.edge.from,
                    kind: record.edge.kind,
                    to: record.edge.to,
                });
            }
            Ok(QueryData {
                store,
                catalog,
                titles,
                revision: revision(&cache.history),
            })
        })
    }
}
