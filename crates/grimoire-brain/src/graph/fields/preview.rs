//! Revision-pinned schema change previews, cancellation/limit checks,
//! dependent query detection, and stale-preview refresh handling.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use thiserror::Error;

use crate::graph::fields::store::FieldStore;
use crate::graph::fields::validate::TaxonomyView;
use crate::graph::fields::{Diagnostic, DiagnosticKind};
use crate::graph::projection::{FactChange, ProjectionError, Revision, SchemaPreview};
use crate::graph::query::{
    Atom, CancelHandle, Cell, Clause, Limit, Limits, Query, QueryDefinition, Relation,
    SavedDefinition, Term,
};
use crate::graph::taxonomy::TypeId;
use crate::graph::{GraphOpId, Lifecycle, OperationId};
use crate::model::{FieldId, NodeId};
use crate::schema::SavedQuery;

/// Categorized counts of newly introduced impacts in a schema preview.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewSummary {
    pub missing_essential: usize,
    pub excess_values: usize,
    pub changed_validity: usize,
    pub schema_conflicts: usize,
    pub value_conflicts: usize,
    pub affected_items: BTreeSet<NodeId>,
    pub truncated: bool,
}

/// A schema preview pinned to a specific read `Revision`.
///
/// Before confirming and publishing the schema change, callers check freshness
/// against the current authoritative revision; if data changed, the preview
/// reports that it must be refreshed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedSchemaPreview {
    pub pinned_revision: Revision,
    pub preview: SchemaPreview,
    pub summary: PreviewSummary,
    pub proposal: Vec<FactChange>,
}

impl PinnedSchemaPreview {
    /// Returns `true` when the authoritative revision has moved past the
    /// revision this preview was computed against.
    pub fn needs_refresh(&self, current_revision: &Revision) -> bool {
        self.pinned_revision != *current_revision
    }
}

/// Error returned when confirming a schema preview whose pinned revision is
/// stale.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum PreviewConfirmError {
    #[error("Schema preview is stale and must be refreshed before confirmation")]
    RefreshRequired { pinned: Revision, current: Revision },
}

/// Overlay taxonomy that reflects proposed `FactChange::Type` retirements or
/// reactivations without mutating the caller's taxonomy.
struct OverlayTaxonomy<'a> {
    base: &'a dyn TaxonomyView,
    type_overrides: BTreeMap<TypeId, Lifecycle>,
}

impl TaxonomyView for OverlayTaxonomy<'_> {
    fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
        self.base
            .effective_types_with_liveness(item, &|ty| self.is_type_live(ty))
    }

    fn is_type_live(&self, ty: TypeId) -> bool {
        match self.type_overrides.get(&ty) {
            Some(Lifecycle::Live) => true,
            Some(Lifecycle::Removed) => false,
            None => self.base.is_type_live(ty),
        }
    }

    fn is_item_live(&self, item: NodeId) -> bool {
        self.base.is_item_live(item)
    }

    fn type_display_name(&self, ty: TypeId) -> Option<String> {
        self.base.type_display_name(ty)
    }
}

/// Compute a cancellable, limit-bounded schema change preview pinned to
/// `revision`.
///
/// Never mutates `store` or converts any stored values.
pub fn preview_schema(
    store: &FieldStore,
    taxonomy: &dyn TaxonomyView,
    items: &[NodeId],
    revision: Revision,
    proposal: &[FactChange],
    limits: Limits,
    cancel: &CancelHandle,
) -> Result<PinnedSchemaPreview, ProjectionError> {
    let started = Instant::now();
    check_budget(cancel, started, limits, 0)?;

    // Build proposed overlay state without mutating the base store.
    let mut proposed = store.clone();
    let mut type_overrides = BTreeMap::new();
    let mut touched_fields = BTreeSet::new();
    let mut touched_types = BTreeSet::new();

    for (index, change) in proposal.iter().enumerate() {
        check_budget(cancel, started, limits, index + 1)?;
        let preview_op = OperationId::Graph(GraphOpId {
            clock: u64::MAX,
            device: index as u64,
        });
        if let FactChange::Entry(entry_id, None) = change
            && let Some(existing) = proposed.entry(*entry_id)
        {
            touched_fields.insert(existing.field);
        }
        proposed.apply_fact_change(preview_op, change);
        match change {
            FactChange::Field(field, _) => {
                touched_fields.insert(*field);
            }
            FactChange::Binding(owner, field, _) => {
                touched_types.insert(*owner);
                touched_fields.insert(*field);
            }
            FactChange::Type(ty, Some(def)) => {
                touched_types.insert(*ty);
                type_overrides.insert(*ty, def.lifecycle);
            }
            FactChange::Type(ty, None) => {
                touched_types.insert(*ty);
                type_overrides.insert(*ty, Lifecycle::Removed);
            }
            FactChange::Entry(_, Some(entry)) => {
                touched_fields.insert(entry.field);
            }
            _ => {}
        }
    }

    let overlay_taxonomy = OverlayTaxonomy {
        base: taxonomy,
        type_overrides,
    };

    let mut summary = PreviewSummary::default();
    let mut examples = Vec::new();
    let mut candidates_checked = 0usize;

    let mut sorted_items: Vec<NodeId> = items.to_vec();
    sorted_items.sort();
    sorted_items.dedup();

    for item in sorted_items {
        check_budget(cancel, started, limits, candidates_checked)?;
        if !taxonomy.is_item_live(item) {
            continue;
        }

        let mut candidate_fields = store.relevant_field_ids(taxonomy, item);
        candidate_fields.extend(proposed.relevant_field_ids(&overlay_taxonomy, item));

        for field in candidate_fields {
            candidates_checked += 1;
            check_budget(cancel, started, limits, candidates_checked)?;

            let before = store.validate_field_detailed(taxonomy, item, field);
            let after = proposed.validate_field_detailed(&overlay_taxonomy, item, field);

            let before_diags: BTreeSet<(Option<_>, DiagnosticKind)> = before
                .validation
                .diagnostics
                .iter()
                .map(|d| (d.entry, d.kind))
                .collect();

            let new_diags: Vec<Diagnostic> = after
                .validation
                .diagnostics
                .into_iter()
                .filter(|d| !before_diags.contains(&(d.entry, d.kind)))
                .collect();

            let validity_changed = before.validation.agreed != after.validation.agreed;

            if !new_diags.is_empty() || validity_changed {
                summary.affected_items.insert(item);
            }

            for diag in new_diags {
                match diag.kind {
                    DiagnosticKind::MissingEssential => summary.missing_essential += 1,
                    DiagnosticKind::ExcessValues => summary.excess_values += 1,
                    DiagnosticKind::Unparseable
                    | DiagnosticKind::DisallowedValue
                    | DiagnosticKind::InvalidTarget => summary.changed_validity += 1,
                    DiagnosticKind::SchemaConflict => summary.schema_conflicts += 1,
                    DiagnosticKind::ValueConflict => summary.value_conflicts += 1,
                }
                if examples.len() < limits.rows {
                    examples.push(diag);
                } else {
                    summary.truncated = true;
                }
            }
        }
    }

    let dependent_queries = find_dependent_queries(
        store.saved_queries(),
        &touched_fields,
        &touched_types,
        cancel,
        started,
        limits,
        candidates_checked,
    )?;

    check_budget(cancel, started, limits, candidates_checked)?;

    let preview = SchemaPreview {
        affected: summary.affected_items.len(),
        examples,
        dependent_queries,
    };

    Ok(PinnedSchemaPreview {
        pinned_revision: revision,
        preview,
        summary,
        proposal: proposal.to_vec(),
    })
}

/// Confirm a pinned schema preview against `current_revision`.
///
/// If data changed since the preview was computed, returns
/// `PreviewConfirmError::RefreshRequired` so the caller refreshes the preview
/// before publishing the schema change.
pub fn confirm_preview(
    preview: &PinnedSchemaPreview,
    current_revision: &Revision,
) -> Result<(), PreviewConfirmError> {
    if preview.needs_refresh(current_revision) {
        return Err(PreviewConfirmError::RefreshRequired {
            pinned: preview.pinned_revision.clone(),
            current: current_revision.clone(),
        });
    }
    Ok(())
}

/// Recompute a stale preview against `current_revision` using its original
/// proposal.
pub fn refresh_preview(
    store: &FieldStore,
    taxonomy: &dyn TaxonomyView,
    items: &[NodeId],
    current_revision: Revision,
    stale: &PinnedSchemaPreview,
    limits: Limits,
    cancel: &CancelHandle,
) -> Result<PinnedSchemaPreview, ProjectionError> {
    preview_schema(
        store,
        taxonomy,
        items,
        current_revision,
        &stale.proposal,
        limits,
        cancel,
    )
}

fn check_budget(
    cancel: &CancelHandle,
    started: Instant,
    limits: Limits,
    candidates: usize,
) -> Result<(), ProjectionError> {
    if cancel.is_cancelled() {
        return Err(ProjectionError::Cancelled);
    }
    if candidates > limits.candidates {
        return Err(ProjectionError::LimitReached(Limit::StagedCandidates));
    }
    if started.elapsed() > limits.wall_time {
        return Err(ProjectionError::LimitReached(Limit::WallTime));
    }
    Ok(())
}

fn find_dependent_queries(
    queries: &BTreeMap<NodeId, SavedDefinition>,
    touched_fields: &BTreeSet<FieldId>,
    touched_types: &BTreeSet<TypeId>,
    cancel: &CancelHandle,
    started: Instant,
    limits: Limits,
    candidates_checked: usize,
) -> Result<Vec<NodeId>, ProjectionError> {
    check_budget(cancel, started, limits, candidates_checked)?;
    if touched_fields.is_empty() && touched_types.is_empty() {
        return Ok(Vec::new());
    }
    let mut dependent = Vec::new();
    for (&node, saved) in queries {
        check_budget(cancel, started, limits, candidates_checked)?;
        if query_depends_on(&saved.definition, touched_fields, touched_types) {
            dependent.push(node);
        }
    }
    Ok(dependent)
}

fn query_depends_on(
    definition: &QueryDefinition,
    touched_fields: &BTreeSet<FieldId>,
    touched_types: &BTreeSet<TypeId>,
) -> bool {
    match definition {
        QueryDefinition::Legacy(legacy) => match legacy {
            SavedQuery::Field { field, .. } => touched_fields.contains(field),
            SavedQuery::Tagged(tag) => touched_types.contains(&TypeId::LegacyCompanion(*tag)),
            SavedQuery::Text(_) | SavedQuery::LinksTo(_) | SavedQuery::LinksFrom(_) => false,
        },
        QueryDefinition::Advanced(query) => {
            advanced_query_depends_on(query, touched_fields, touched_types)
        }
    }
}

fn advanced_query_depends_on(
    query: &Query,
    touched_fields: &BTreeSet<FieldId>,
    touched_types: &BTreeSet<TypeId>,
) -> bool {
    query
        .columns
        .iter()
        .any(|t| term_depends_on(t, touched_fields, touched_types))
        || query
            .body
            .iter()
            .any(|c| clause_depends_on(c, touched_fields, touched_types))
        || query.rules.iter().any(|r| {
            r.body
                .iter()
                .any(|c| clause_depends_on(c, touched_fields, touched_types))
        })
}

fn clause_depends_on(
    clause: &Clause,
    touched_fields: &BTreeSet<FieldId>,
    touched_types: &BTreeSet<TypeId>,
) -> bool {
    match clause {
        Clause::Positive(atom) | Clause::Negative(atom) => {
            atom_depends_on(atom, touched_fields, touched_types)
        }
        Clause::Compare { left, right, .. } => {
            term_depends_on(left, touched_fields, touched_types)
                || term_depends_on(right, touched_fields, touched_types)
        }
    }
}

fn atom_depends_on(
    atom: &Atom,
    touched_fields: &BTreeSet<FieldId>,
    touched_types: &BTreeSet<TypeId>,
) -> bool {
    if atom.relation == Relation::Value
        && !touched_fields.is_empty()
        && matches!(atom.terms.get(1), Some(Term::Variable(_) | Term::Wildcard))
    {
        return true;
    }
    atom.terms
        .iter()
        .any(|t| term_depends_on(t, touched_fields, touched_types))
}

fn term_depends_on(
    term: &Term,
    touched_fields: &BTreeSet<FieldId>,
    touched_types: &BTreeSet<TypeId>,
) -> bool {
    match term {
        Term::Literal(Cell::Field(field)) => touched_fields.contains(field),
        Term::Literal(Cell::Type(ty)) => touched_types.contains(ty),
        _ => false,
    }
}

#[cfg(test)]
mod rc36_tests {
    use super::*;
    use crate::graph::LibraryId;
    use crate::graph::fields::validate::StaticTaxonomy;
    use crate::graph::fields::{FieldDefinition, Restrictions, ValueKind};
    use crate::model::OpId;

    fn test_revision() -> Revision {
        Revision {
            library: LibraryId(1),
            frontier: BTreeSet::new(),
            schema: 1,
        }
    }

    #[test]
    fn rc36_cr250_015() {
        let store = FieldStore::default();
        let taxonomy = StaticTaxonomy::default();
        let revision = test_revision();
        let cancel = CancelHandle::default();
        let field = FieldId::Custom(OpId {
            clock: 1,
            device: 1,
        });
        let proposal = vec![FactChange::Field(
            field,
            Some(FieldDefinition {
                id: field,
                name: "Status".into(),
                kind: ValueKind::Text,
                restrictions: Restrictions::default(),
                choices: Vec::new(),
                lifecycle: Lifecycle::Live,
            }),
        )];

        // Empty proposal fits a zero candidate limit.
        let zero_limits = Limits {
            candidates: 0,
            ..Limits::default()
        };
        assert!(
            preview_schema(
                &store,
                &taxonomy,
                &[],
                revision.clone(),
                &[],
                zero_limits,
                &cancel
            )
            .is_ok()
        );

        // One proposal change exceeds candidates: 0.
        let err = preview_schema(
            &store,
            &taxonomy,
            &[],
            revision.clone(),
            &proposal,
            zero_limits,
            &cancel,
        );
        assert!(
            matches!(
                err,
                Err(ProjectionError::LimitReached(Limit::StagedCandidates))
            ),
            "expected StagedCandidates limit with candidates=0 and 1 change, got {err:?}"
        );

        // Exactly configured number of changes (1) passes with candidates: 1.
        let one_limit = Limits {
            candidates: 1,
            ..Limits::default()
        };
        assert!(
            preview_schema(
                &store,
                &taxonomy,
                &[],
                revision,
                &proposal,
                one_limit,
                &cancel
            )
            .is_ok()
        );
    }

    #[test]
    fn rc36_cr250_016() {
        use crate::graph::fields::{EntryId, FieldEntry, StoredValue, Value};
        use crate::graph::{Creation, Version};

        let mut store = FieldStore::default();
        let item = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let query_node = NodeId::Note(OpId {
            clock: 2,
            device: 1,
        });
        let field = FieldId::Custom(OpId {
            clock: 3,
            device: 1,
        });
        let entry_id = EntryId::Created(Creation {
            operation: GraphOpId {
                clock: 4,
                device: 1,
            },
            slot: 0,
        });
        let unknown_entry = EntryId::Created(Creation {
            operation: GraphOpId {
                clock: 99,
                device: 1,
            },
            slot: 0,
        });

        let setup_op = OperationId::Graph(GraphOpId {
            clock: 4,
            device: 1,
        });
        store.apply_fact_change(
            setup_op,
            &FactChange::Field(
                field,
                Some(FieldDefinition {
                    id: field,
                    name: "Status".into(),
                    kind: ValueKind::Text,
                    restrictions: Restrictions::default(),
                    choices: Vec::new(),
                    lifecycle: Lifecycle::Live,
                }),
            ),
        );
        store.apply_fact_change(
            setup_op,
            &FactChange::Entry(
                entry_id,
                Some(FieldEntry {
                    id: entry_id,
                    item,
                    field,
                    versions: vec![Version {
                        origin: setup_op,
                        value: Some(StoredValue {
                            typed: Some(Value::Text("open".into())),
                            original: Some("open".into()),
                        }),
                    }],
                }),
            ),
        );
        store.set_saved_query(
            query_node,
            Some(SavedDefinition::from(SavedQuery::Field {
                field,
                value: "open".into(),
            })),
        );

        let taxonomy = StaticTaxonomy::default();
        let cancel = CancelHandle::default();

        // Deleting the entry must report the saved field query as dependent.
        let result = preview_schema(
            &store,
            &taxonomy,
            &[item],
            test_revision(),
            &[FactChange::Entry(entry_id, None)],
            Limits::default(),
            &cancel,
        )
        .expect("preview entry deletion");
        assert_eq!(result.preview.dependent_queries, vec![query_node]);

        // Deleting an unknown entry must NOT add a dependency.
        let unknown_result = preview_schema(
            &store,
            &taxonomy,
            &[item],
            test_revision(),
            &[FactChange::Entry(unknown_entry, None)],
            Limits::default(),
            &cancel,
        )
        .expect("preview unknown entry deletion");
        assert!(unknown_result.preview.dependent_queries.is_empty());
    }

    #[test]
    fn rc36_cr250_017() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CancelDuringLastValidation {
            inner: StaticTaxonomy,
            cancel: CancelHandle,
            calls: AtomicUsize,
            cancel_on_call: usize,
        }

        impl TaxonomyView for CancelDuringLastValidation {
            fn effective_types(&self, item: NodeId) -> BTreeSet<TypeId> {
                let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
                if n >= self.cancel_on_call {
                    self.cancel.cancel();
                }
                self.inner.effective_types(item)
            }

            fn is_type_live(&self, ty: TypeId) -> bool {
                self.inner.is_type_live(ty)
            }

            fn is_item_live(&self, item: NodeId) -> bool {
                self.inner.is_item_live(item)
            }

            fn type_display_name(&self, ty: TypeId) -> Option<String> {
                self.inner.type_display_name(ty)
            }
        }

        let mut store = FieldStore::default();
        let item = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let query_node = NodeId::Note(OpId {
            clock: 2,
            device: 1,
        });
        let field = FieldId::Custom(OpId {
            clock: 3,
            device: 1,
        });
        let setup_op = OperationId::Graph(GraphOpId {
            clock: 3,
            device: 1,
        });
        let def = FieldDefinition {
            id: field,
            name: "Status".into(),
            kind: ValueKind::Text,
            restrictions: Restrictions::default(),
            choices: Vec::new(),
            lifecycle: Lifecycle::Live,
        };
        use crate::graph::fields::{EntryId, FieldEntry, StoredValue, Value};
        use crate::graph::{Creation, Version};
        store.apply_fact_change(setup_op, &FactChange::Field(field, Some(def.clone())));
        let entry_id = EntryId::Created(Creation {
            operation: GraphOpId {
                clock: 4,
                device: 1,
            },
            slot: 0,
        });
        store.apply_fact_change(
            setup_op,
            &FactChange::Entry(
                entry_id,
                Some(FieldEntry {
                    id: entry_id,
                    item,
                    field,
                    versions: vec![Version {
                        origin: setup_op,
                        value: Some(StoredValue {
                            typed: Some(Value::Text("open".into())),
                            original: Some("open".into()),
                        }),
                    }],
                }),
            ),
        );
        store.set_saved_query(
            query_node,
            Some(SavedDefinition::from(SavedQuery::Field {
                field,
                value: "open".into(),
            })),
        );

        let cancel = CancelHandle::default();
        // Calls to effective_types: 2 during relevant_field_ids (before/after),
        // then during before/after validate_field_detailed. Trigger on call 4
        // (during the last field validation, after the loop's check_budget).
        let taxonomy = CancelDuringLastValidation {
            inner: StaticTaxonomy::default(),
            cancel: cancel.clone(),
            calls: AtomicUsize::new(0),
            cancel_on_call: 4,
        };

        let res = preview_schema(
            &store,
            &taxonomy,
            &[item],
            test_revision(),
            &[FactChange::Field(field, Some(def))],
            Limits::default(),
            &cancel,
        );
        assert!(
            cancel.is_cancelled(),
            "hook must have triggered cancellation"
        );
        assert!(
            matches!(res, Err(ProjectionError::Cancelled)),
            "cancellation during last field validation must abort before returning, got {res:?}"
        );
    }

    #[test]
    fn rc36_cr250_018() {
        use crate::graph::query::{QUERY_VERSION, Relation};

        let mut store = FieldStore::default();
        let touched_field = FieldId::Custom(OpId {
            clock: 1,
            device: 1,
        });
        let other_field = FieldId::Custom(OpId {
            clock: 2,
            device: 1,
        });
        let var_query_node = NodeId::Note(OpId {
            clock: 3,
            device: 1,
        });
        let lit_other_node = NodeId::Note(OpId {
            clock: 4,
            device: 1,
        });

        let var_query = Query {
            columns: vec![
                Term::Variable("item".into()),
                Term::Variable("field".into()),
                Term::Variable("val".into()),
            ],
            body: vec![Clause::Positive(Atom {
                relation: Relation::Value,
                terms: vec![
                    Term::Variable("item".into()),
                    Term::Variable("field".into()),
                    Term::Variable("val".into()),
                ],
            })],
            rules: Vec::new(),
        };
        let lit_other_query = Query {
            columns: vec![Term::Variable("item".into())],
            body: vec![Clause::Positive(Atom {
                relation: Relation::Value,
                terms: vec![
                    Term::Variable("item".into()),
                    Term::Literal(Cell::Field(other_field)),
                    Term::Variable("val".into()),
                ],
            })],
            rules: Vec::new(),
        };

        store.set_saved_query(
            var_query_node,
            Some(SavedDefinition {
                version: QUERY_VERSION,
                definition: QueryDefinition::Advanced(var_query),
            }),
        );
        store.set_saved_query(
            lit_other_node,
            Some(SavedDefinition {
                version: QUERY_VERSION,
                definition: QueryDefinition::Advanced(lit_other_query),
            }),
        );

        let taxonomy = StaticTaxonomy::default();
        let cancel = CancelHandle::default();
        let proposal = vec![FactChange::Field(
            touched_field,
            Some(FieldDefinition {
                id: touched_field,
                name: "Status".into(),
                kind: ValueKind::Text,
                restrictions: Restrictions::default(),
                choices: Vec::new(),
                lifecycle: Lifecycle::Live,
            }),
        )];

        let res = preview_schema(
            &store,
            &taxonomy,
            &[],
            test_revision(),
            &proposal,
            Limits::default(),
            &cancel,
        )
        .expect("preview");
        assert_eq!(res.preview.dependent_queries, vec![var_query_node]);
    }

    #[test]
    fn rc36_cr250_014() {
        use crate::graph::fields::{Cardinality, FieldBinding};
        use crate::graph::taxonomy::TypeDefinition;

        let mut store = FieldStore::default();
        let item = NodeId::Note(OpId {
            clock: 1,
            device: 1,
        });
        let retired_ty = TypeId::LegacyCompanion(NodeId::Note(OpId {
            clock: 2,
            device: 1,
        }));
        let still_retired_ty = TypeId::LegacyCompanion(NodeId::Note(OpId {
            clock: 3,
            device: 1,
        }));
        let essential_field = FieldId::Custom(OpId {
            clock: 4,
            device: 1,
        });
        let still_retired_field = FieldId::Custom(OpId {
            clock: 5,
            device: 1,
        });
        let setup_op = OperationId::Graph(GraphOpId {
            clock: 5,
            device: 1,
        });

        for (field, name, owner) in [
            (essential_field, "Summary", retired_ty),
            (still_retired_field, "LegacyCode", still_retired_ty),
        ] {
            store.apply_fact_change(
                setup_op,
                &FactChange::Field(
                    field,
                    Some(FieldDefinition {
                        id: field,
                        name: name.into(),
                        kind: ValueKind::Text,
                        restrictions: Restrictions::default(),
                        choices: Vec::new(),
                        lifecycle: Lifecycle::Live,
                    }),
                ),
            );
            store.apply_fact_change(
                setup_op,
                &FactChange::Binding(
                    owner,
                    field,
                    Some(FieldBinding {
                        owner,
                        field,
                        cardinality: Cardinality::One,
                        essential: true,
                        restrictions: Restrictions::default(),
                        shown: true,
                    }),
                ),
            );
        }

        let mut taxonomy = StaticTaxonomy::default();
        taxonomy.set_effective_types(item, [retired_ty, still_retired_ty]);
        taxonomy.retire_type(retired_ty);
        taxonomy.retire_type(still_retired_ty);

        let cancel = CancelHandle::default();
        let proposal = vec![FactChange::Type(
            retired_ty,
            Some(TypeDefinition {
                id: retired_ty,
                lifecycle: Lifecycle::Live,
            }),
        )];

        let res = preview_schema(
            &store,
            &taxonomy,
            &[item],
            test_revision(),
            &proposal,
            Limits::default(),
            &cancel,
        )
        .expect("preview reactivation");

        assert_eq!(
            res.summary.missing_essential, 1,
            "reactivating retired_ty must report 1 MissingEssential (and keep still_retired_ty filtered)"
        );
        assert!(res.summary.affected_items.contains(&item));
        assert_eq!(res.preview.examples.len(), 1);
        assert_eq!(res.preview.examples[0].field, essential_field);
        assert_eq!(
            res.preview.examples[0].kind,
            DiagnosticKind::MissingEssential
        );
    }
}
