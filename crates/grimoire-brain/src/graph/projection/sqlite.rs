//! SQLite-backed implementation of the Brain graph [`Projection`] trait.
//!
//! Stores facts and the revision stamp in one versioned SQLite database under
//! the graph cache directory (distinct from legacy `live.sqlite`). Readers open
//! read-only WAL snapshot transactions pinned to the committed revision at
//! `open_read()`, while `apply_delta()` applies all fact changes and the new
//! stamp inside a single `IMMEDIATE` transaction.

use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};

use crate::graph::edges::{Direction, EdgeRecord};
use crate::graph::fields::{
    Diagnostic, FieldBinding, FieldDefinition, FieldEntry, Validation, Value,
};
use crate::graph::items::{Item, ItemStatus, Parent, Placement};
use crate::graph::projection::codec::{
    decode_children_cursor, decode_connections_cursor, decode_op_id, encode_card_key,
    encode_children_cursor, encode_connections_cursor, encode_edge_id, encode_edge_kind,
    encode_edition_key, encode_entry_id, encode_field_id, encode_node_id, encode_op_id,
    encode_order_key, encode_parent, encode_placement_id, encode_relation_id, encode_type_id,
    validate_cursor_scope, validate_delta_header, validate_fact_change,
};
use crate::graph::projection::{
    Cursor, Delta, FactChange, FieldRead, IndexStatus, ItemRead, Page, Projection, ProjectionError,
    QueryPage, ReadRevision, ReadScope, ReadStamp, Revision, SchemaPreview, check_cancelled,
    graph_cache_path,
};
use crate::graph::query::{CancelHandle, Limits, SavedDefinition};
use crate::graph::taxonomy::{Relation, TypeId};
use crate::graph::{LibraryId, Lifecycle, NotBuiltYet, OperationId};
use crate::library::{Edition, EditionKey};
use crate::model::{FieldId, NodeId};
use crate::review::{CardKey, Review, Schedule};

const RELATION_TYPE_MEMBERSHIP: i64 = 0;
const RELATION_TYPE_EXTENSION: i64 = 1;
const RELATION_TAG_MEMBERSHIP: i64 = 2;
const RELATION_TAG_PARENTAGE: i64 = 3;

#[derive(Serialize, Deserialize)]
struct StoredItemRead {
    status: ItemStatus,
    item: Option<Item>,
}

#[derive(Serialize, Deserialize)]
struct StoredValidation {
    agreed: Vec<Value>,
    diagnostics: Vec<Diagnostic>,
}

/// SQLite-backed implementation of [`Projection`].
pub struct SqliteProjection {
    db_path: PathBuf,
    writer: Connection,
}

impl SqliteProjection {
    /// Open or initialize the graph projection inside a Brain cache directory,
    /// using the versioned graph cache path (`<cache_root>/graph-v1/projection.sqlite`)
    /// so it never collides with legacy `live.sqlite`.
    pub fn open_in_cache(cache_root: &Path, initial: Revision) -> Result<Self, ProjectionError> {
        Self::open(&graph_cache_path(cache_root), initial)
    }

    /// Open or initialize the graph projection at an explicit SQLite file path.
    pub fn open(db_path: &Path, initial: Revision) -> Result<Self, ProjectionError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(io_err)?;
        }
        let mut writer = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sql_err)?;
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA synchronous=FULL;
                 PRAGMA cache_size=-8192;
                 PRAGMA temp_store=FILE;",
            )
            .map_err(sql_err)?;
        writer
            .busy_timeout(Duration::from_secs(2))
            .map_err(sql_err)?;
        create_tables(&writer)?;

        let tx = writer
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;
        if let Some(existing) = read_stamp_optional(&tx)? {
            if existing.revision.library != initial.library
                || existing.revision.schema != initial.schema
            {
                return Err(ProjectionError::StaleRevision);
            }
        } else {
            write_stamp(
                &tx,
                &ReadStamp {
                    revision: initial,
                    status: IndexStatus::Current,
                },
            )?;
        }
        tx.commit().map_err(sql_err)?;

        Ok(Self {
            db_path: db_path.to_path_buf(),
            writer,
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn set_status(&mut self, status: IndexStatus) -> Result<(), ProjectionError> {
        let tx = self
            .writer
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;
        let mut stamp = read_stamp(&tx)?;
        stamp.status = status;
        write_stamp(&tx, &stamp)?;
        tx.commit().map_err(sql_err)?;
        Ok(())
    }
}

/// Pinned immutable read handle backed by a read-only SQLite WAL snapshot
/// transaction.
pub struct SqliteRead {
    conn: Connection,
    stamp: ReadStamp,
    /// The projection's publication counter in this snapshot.
    publication: u64,
}

impl Drop for SqliteRead {
    fn drop(&mut self) {
        let _ = self.conn.execute_batch("ROLLBACK;");
    }
}

impl Projection for SqliteProjection {
    type Read = SqliteRead;

    fn open_read(&self) -> Result<Self::Read, ProjectionError> {
        let conn = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sql_err)?;
        conn.execute_batch(
            "PRAGMA query_only=ON;
             PRAGMA cache_size=-4096;
             PRAGMA temp_store=FILE;",
        )
        .map_err(sql_err)?;
        conn.busy_timeout(Duration::from_secs(2)).map_err(sql_err)?;
        conn.execute_batch("BEGIN DEFERRED;").map_err(sql_err)?;
        let read = read_stamp(&conn).and_then(|stamp| Ok((stamp, read_publication(&conn)?)));
        let (stamp, publication) = match read {
            Ok(read) => read,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        };
        Ok(SqliteRead {
            conn,
            stamp,
            publication,
        })
    }

    fn apply_delta(&mut self, delta: &Delta) -> Result<(), ProjectionError> {
        let tx = self
            .writer
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;
        let mut stamp = read_stamp(&tx)?;
        validate_delta_header(&stamp.revision, delta)?;
        for change in &delta.changes {
            apply_change(&tx, change)?;
        }
        stamp.revision = delta.to.clone();
        write_stamp(&tx, &stamp)?;
        tx.execute(
            "INSERT INTO graph_publication (singleton, counter) VALUES (1, 1)
             ON CONFLICT(singleton) DO UPDATE SET counter = counter + 1",
            [],
        )
        .map_err(sql_err)?;
        tx.commit().map_err(sql_err)?;
        Ok(())
    }
}

/// The publication counter, or 0 for a file made before the counter existed
/// (its cursors then still compare equal within one read).
fn read_publication(db: &Connection) -> Result<u64, ProjectionError> {
    let exists: bool = db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'graph_publication')",
        )
        .map_err(sql_err)?
        .query_row([], |row| row.get(0))
        .map_err(sql_err)?;
    if !exists {
        return Ok(0);
    }
    let counter: Option<i64> = db
        .prepare_cached("SELECT counter FROM graph_publication WHERE singleton = 1")
        .map_err(sql_err)?
        .query_row([], |row| row.get(0))
        .optional()
        .map_err(sql_err)?;
    Ok(counter.map_or(0, |value| value as u64))
}

impl ReadRevision for SqliteRead {
    fn stamp(&self) -> &ReadStamp {
        &self.stamp
    }

    fn item(&self, id: NodeId) -> Result<ItemRead, ProjectionError> {
        let payload: Option<String> = self
            .conn
            .prepare_cached("SELECT payload FROM graph_items WHERE id_key = ?1")
            .map_err(sql_err)?
            .query_row([encode_node_id(id)], |row| row.get(0))
            .optional()
            .map_err(sql_err)?;
        match payload {
            Some(json) => {
                let stored: StoredItemRead = from_json(&json)?;
                Ok(ItemRead {
                    status: stored.status,
                    item: stored.item,
                })
            }
            None => Ok(ItemRead {
                status: ItemStatus::Missing,
                item: None,
            }),
        }
    }

    fn unfiled_roots(&self) -> Result<Vec<NodeId>, ProjectionError> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT i.payload FROM graph_items i
                 WHERE i.status IN ('Live', 'Unfiled')
                   AND NOT EXISTS (
                       SELECT 1 FROM graph_placements p
                       WHERE p.child_key = i.id_key AND p.live = 1
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM graph_tags g
                       WHERE g.id_key = i.id_key AND g.live = 1
                   )
                 ORDER BY i.id_key ASC",
            )
            .map_err(sql_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sql_err)?;
        let mut type_stmt = self
            .conn
            .prepare_cached("SELECT 1 FROM graph_types WHERE id_key = ?1 AND live = 1 LIMIT 1")
            .map_err(sql_err)?;
        let mut roots = Vec::new();
        for row in rows {
            let json = row.map_err(sql_err)?;
            let stored: StoredItemRead = from_json(&json)?;
            if !matches!(stored.status, ItemStatus::Live | ItemStatus::Unfiled) {
                continue;
            }
            let Some(item) = stored.item else {
                continue;
            };
            if item.lifecycle != Lifecycle::Live {
                continue;
            }
            let is_live_type: Option<i64> = type_stmt
                .query_row([encode_type_id(TypeId::Item(item.id))], |row| row.get(0))
                .optional()
                .map_err(sql_err)?;
            if is_live_type.is_some() {
                continue;
            }
            roots.push(item.id);
        }
        roots.sort();
        Ok(roots)
    }

    fn children(
        &self,
        parent: Parent,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<Placement>, ProjectionError> {
        let scope = ReadScope::Children(parent);
        let after = match cursor {
            Some(cursor) => {
                validate_cursor_scope(&self.stamp.revision, &scope, cursor)?;
                Some(decode_children_cursor(&cursor.position, self.publication)?)
            }
            None => None,
        };
        if count == 0 {
            return Ok(Page {
                rows: Vec::new(),
                next: None,
            });
        }

        let limit = i64::try_from(count.saturating_add(1)).unwrap_or(i64::MAX);
        let parent_key = encode_parent(parent);
        let mut placements = Vec::new();
        if let Some((after_order, after_id)) = after {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT payload FROM graph_placements
                     WHERE parent_key = ?1 AND live = 1
                       AND (order_key > ?2 OR (order_key = ?2 AND id_key > ?3))
                     ORDER BY order_key ASC, id_key ASC
                     LIMIT ?4",
                )
                .map_err(sql_err)?;
            let mut rows = stmt
                .query(params![parent_key, after_order, after_id, limit])
                .map_err(sql_err)?;
            while let Some(row) = rows.next().map_err(sql_err)? {
                let json: String = row.get(0).map_err(sql_err)?;
                placements.push(from_json::<Placement>(&json)?);
            }
        } else {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT payload FROM graph_placements
                     WHERE parent_key = ?1 AND live = 1
                     ORDER BY order_key ASC, id_key ASC
                     LIMIT ?2",
                )
                .map_err(sql_err)?;
            let mut rows = stmt.query(params![parent_key, limit]).map_err(sql_err)?;
            while let Some(row) = rows.next().map_err(sql_err)? {
                let json: String = row.get(0).map_err(sql_err)?;
                placements.push(from_json::<Placement>(&json)?);
            }
        }

        let has_more = placements.len() > count;
        placements.truncate(count);
        let next = if has_more {
            placements.last().map(|last| Cursor {
                revision: self.stamp.revision.clone(),
                scope,
                position: encode_children_cursor(self.publication, &last.position.order, last.id),
            })
        } else {
            None
        };
        Ok(Page {
            rows: placements,
            next,
        })
    }

    fn connections(
        &self,
        item: NodeId,
        direction: Direction,
        cursor: Option<&Cursor>,
        count: usize,
    ) -> Result<Page<EdgeRecord>, ProjectionError> {
        let scope = ReadScope::Connections(item, direction);
        let after = match cursor {
            Some(cursor) => {
                validate_cursor_scope(&self.stamp.revision, &scope, cursor)?;
                Some(decode_connections_cursor(
                    &cursor.position,
                    self.publication,
                )?)
            }
            None => None,
        };
        if count == 0 {
            return Ok(Page {
                rows: Vec::new(),
                next: None,
            });
        }

        let limit = i64::try_from(count.saturating_add(1)).unwrap_or(i64::MAX);
        let item_key = encode_node_id(item);
        let mut edges = Vec::new();
        match (direction, after) {
            (Direction::Outgoing, Some((after_kind, after_id))) => {
                let mut stmt = self
                    .conn
                    .prepare_cached(
                        "SELECT payload FROM graph_edges
                         WHERE from_key = ?1 AND live = 1
                           AND (kind_key > ?2 OR (kind_key = ?2 AND id_key > ?3))
                         ORDER BY kind_key ASC, id_key ASC
                         LIMIT ?4",
                    )
                    .map_err(sql_err)?;
                let mut rows = stmt
                    .query(params![item_key, after_kind, after_id, limit])
                    .map_err(sql_err)?;
                while let Some(row) = rows.next().map_err(sql_err)? {
                    let json: String = row.get(0).map_err(sql_err)?;
                    edges.push(from_json::<EdgeRecord>(&json)?);
                }
            }
            (Direction::Outgoing, None) => {
                let mut stmt = self
                    .conn
                    .prepare_cached(
                        "SELECT payload FROM graph_edges
                         WHERE from_key = ?1 AND live = 1
                         ORDER BY kind_key ASC, id_key ASC
                         LIMIT ?2",
                    )
                    .map_err(sql_err)?;
                let mut rows = stmt.query(params![item_key, limit]).map_err(sql_err)?;
                while let Some(row) = rows.next().map_err(sql_err)? {
                    let json: String = row.get(0).map_err(sql_err)?;
                    edges.push(from_json::<EdgeRecord>(&json)?);
                }
            }
            (Direction::Incoming, Some((after_kind, after_id))) => {
                let mut stmt = self
                    .conn
                    .prepare_cached(
                        "SELECT payload FROM graph_edges
                         WHERE to_key = ?1 AND live = 1
                           AND (kind_key > ?2 OR (kind_key = ?2 AND id_key > ?3))
                         ORDER BY kind_key ASC, id_key ASC
                         LIMIT ?4",
                    )
                    .map_err(sql_err)?;
                let mut rows = stmt
                    .query(params![item_key, after_kind, after_id, limit])
                    .map_err(sql_err)?;
                while let Some(row) = rows.next().map_err(sql_err)? {
                    let json: String = row.get(0).map_err(sql_err)?;
                    edges.push(from_json::<EdgeRecord>(&json)?);
                }
            }
            (Direction::Incoming, None) => {
                let mut stmt = self
                    .conn
                    .prepare_cached(
                        "SELECT payload FROM graph_edges
                         WHERE to_key = ?1 AND live = 1
                         ORDER BY kind_key ASC, id_key ASC
                         LIMIT ?2",
                    )
                    .map_err(sql_err)?;
                let mut rows = stmt.query(params![item_key, limit]).map_err(sql_err)?;
                while let Some(row) = rows.next().map_err(sql_err)? {
                    let json: String = row.get(0).map_err(sql_err)?;
                    edges.push(from_json::<EdgeRecord>(&json)?);
                }
            }
        }

        let has_more = edges.len() > count;
        edges.truncate(count);
        let next = if has_more {
            edges.last().map(|last| Cursor {
                revision: self.stamp.revision.clone(),
                scope,
                position: encode_connections_cursor(self.publication, last.edge.kind, last.edge.id),
            })
        } else {
            None
        };
        Ok(Page { rows: edges, next })
    }

    fn effective_types(&self, item: NodeId) -> Result<Vec<TypeId>, ProjectionError> {
        Ok(self.effective_type_set(item)?.into_iter().collect())
    }

    fn fields(&self, item: NodeId) -> Result<Vec<FieldRead>, ProjectionError> {
        // A removed type keeps its place among the item's types, but binds no
        // fields.
        let mut types = BTreeSet::new();
        for ty in self.effective_type_set(item)? {
            if self.is_type_live(ty)? {
                types.insert(ty);
            }
        }
        let item_key = encode_node_id(item);
        let mut field_ids = BTreeSet::new();

        {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT payload FROM graph_bindings WHERE owner_key = ?1")
                .map_err(sql_err)?;
            for &owner in &types {
                let mut rows = stmt.query([encode_type_id(owner)]).map_err(sql_err)?;
                while let Some(row) = rows.next().map_err(sql_err)? {
                    let binding: FieldBinding =
                        from_json(&row.get::<_, String>(0).map_err(sql_err)?)?;
                    field_ids.insert(binding.field);
                }
            }
        }
        {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT payload FROM graph_entries WHERE item_key = ?1")
                .map_err(sql_err)?;
            let mut rows = stmt.query([&item_key]).map_err(sql_err)?;
            while let Some(row) = rows.next().map_err(sql_err)? {
                let entry: FieldEntry = from_json(&row.get::<_, String>(0).map_err(sql_err)?)?;
                field_ids.insert(entry.field);
            }
        }
        {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT field_json FROM graph_field_validations WHERE item_key = ?1",
                )
                .map_err(sql_err)?;
            let mut rows = stmt.query([&item_key]).map_err(sql_err)?;
            while let Some(row) = rows.next().map_err(sql_err)? {
                let field_id: FieldId = from_json(&row.get::<_, String>(0).map_err(sql_err)?)?;
                field_ids.insert(field_id);
            }
        }

        let mut result = Vec::new();
        for field_id in field_ids {
            let field_key = encode_field_id(field_id);
            let def_json: Option<String> = self
                .conn
                .prepare_cached("SELECT payload FROM graph_fields WHERE id_key = ?1")
                .map_err(sql_err)?
                .query_row([&field_key], |row| row.get(0))
                .optional()
                .map_err(sql_err)?;
            let Some(def_json) = def_json else {
                continue;
            };
            let definition: FieldDefinition = from_json(&def_json)?;

            let mut bindings = Vec::new();
            {
                let mut stmt = self
                    .conn
                    .prepare_cached(
                        "SELECT payload FROM graph_bindings WHERE owner_key = ?1 AND field_key = ?2",
                    )
                    .map_err(sql_err)?;
                for &owner in &types {
                    let row: Option<String> = stmt
                        .query_row(params![encode_type_id(owner), &field_key], |row| row.get(0))
                        .optional()
                        .map_err(sql_err)?;
                    if let Some(json) = row {
                        bindings.push(from_json::<FieldBinding>(&json)?);
                    }
                }
            }

            let mut entries = Vec::new();
            {
                let mut stmt = self
                    .conn
                    .prepare_cached(
                        "SELECT payload FROM graph_entries
                         WHERE item_key = ?1 AND field_key = ?2
                         ORDER BY id_key ASC",
                    )
                    .map_err(sql_err)?;
                let mut rows = stmt
                    .query(params![&item_key, &field_key])
                    .map_err(sql_err)?;
                while let Some(row) = rows.next().map_err(sql_err)? {
                    entries.push(from_json::<FieldEntry>(
                        &row.get::<_, String>(0).map_err(sql_err)?,
                    )?);
                }
            }

            let validation_json: Option<String> = self
                .conn
                .prepare_cached(
                    "SELECT payload FROM graph_field_validations
                     WHERE item_key = ?1 AND field_key = ?2",
                )
                .map_err(sql_err)?
                .query_row(params![&item_key, &field_key], |row| row.get(0))
                .optional()
                .map_err(sql_err)?;
            let validation = match validation_json {
                Some(json) => {
                    let stored: StoredValidation = from_json(&json)?;
                    Validation {
                        agreed: stored.agreed,
                        diagnostics: stored.diagnostics,
                    }
                }
                None => Validation {
                    agreed: Vec::new(),
                    diagnostics: Vec::new(),
                },
            };

            result.push(FieldRead {
                definition,
                bindings,
                entries,
                validation,
            });
        }
        Ok(result)
    }

    fn edition(&self, key: EditionKey) -> Result<Option<Edition>, ProjectionError> {
        let json: Option<String> = self
            .conn
            .prepare_cached("SELECT payload FROM graph_editions WHERE id_key = ?1")
            .map_err(sql_err)?
            .query_row([encode_edition_key(key)], |row| row.get(0))
            .optional()
            .map_err(sql_err)?;
        json.map(|raw| from_json(&raw)).transpose()
    }

    fn due_cards(
        &self,
        now: i64,
        items: Option<&BTreeSet<NodeId>>,
    ) -> Result<Vec<CardKey>, ProjectionError> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT c.key_json FROM graph_cards AS c
                 JOIN graph_items AS i ON i.id_key = c.node_key
                 LEFT JOIN graph_review_schedules AS s ON s.card_key = c.id_key
                 WHERE i.status IN ('Live', 'Unfiled')
                   AND (s.due_at IS NULL OR s.due_at <= ?1)
                 ORDER BY coalesce(s.due_at, -9223372036854775808) ASC, c.id_key ASC",
            )
            .map_err(sql_err)?;
        let mut rows = stmt.query([now]).map_err(sql_err)?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().map_err(sql_err)? {
            let key: CardKey = from_json(&row.get::<_, String>(0).map_err(sql_err)?)?;
            if let Some(filter) = items
                && !filter.contains(&key.node)
            {
                continue;
            }
            result.push(key);
        }
        Ok(result)
    }

    fn run_query(
        &self,
        query: &SavedDefinition,
        cursor: Option<&Cursor>,
        _limits: Limits,
        cancel: &CancelHandle,
    ) -> Result<QueryPage, ProjectionError> {
        check_cancelled(cancel)?;
        if let Some(cursor) = cursor {
            validate_cursor_scope(
                &self.stamp.revision,
                &ReadScope::Query(query.clone()),
                cursor,
            )?;
        }
        Err(NotBuiltYet.into())
    }

    fn preview_schema(
        &self,
        _proposal: &[FactChange],
        _limits: Limits,
        cancel: &CancelHandle,
    ) -> Result<SchemaPreview, ProjectionError> {
        check_cancelled(cancel)?;
        Err(NotBuiltYet.into())
    }
}

impl SqliteRead {
    fn effective_type_set(&self, item: NodeId) -> Result<BTreeSet<TypeId>, ProjectionError> {
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT object_json FROM graph_assignments
                     WHERE kind = ?1 AND subject_key = ?2 AND live = 1",
                )
                .map_err(sql_err)?;
            let mut rows = stmt
                .query(params![RELATION_TYPE_MEMBERSHIP, encode_node_id(item)])
                .map_err(sql_err)?;
            while let Some(row) = rows.next().map_err(sql_err)? {
                let ty: TypeId = from_json(&row.get::<_, String>(0).map_err(sql_err)?)?;
                if visited.insert(ty) {
                    queue.push_back(ty);
                }
            }
        }
        {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT object_json FROM graph_assignments
                     WHERE kind = ?1 AND subject_key = ?2 AND live = 1",
                )
                .map_err(sql_err)?;
            while let Some(current) = queue.pop_front() {
                let mut rows = stmt
                    .query(params![RELATION_TYPE_EXTENSION, encode_type_id(current)])
                    .map_err(sql_err)?;
                while let Some(row) = rows.next().map_err(sql_err)? {
                    let parent: TypeId = from_json(&row.get::<_, String>(0).map_err(sql_err)?)?;
                    if visited.insert(parent) {
                        queue.push_back(parent);
                    }
                }
            }
        }
        Ok(visited)
    }

    fn is_type_live(&self, ty: TypeId) -> Result<bool, ProjectionError> {
        self.conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM graph_types WHERE id_key = ?1 AND live = 1)",
            )
            .map_err(sql_err)?
            .query_row([encode_type_id(ty)], |row| row.get(0))
            .map_err(sql_err)
    }
}

fn create_tables(db: &Connection) -> Result<(), ProjectionError> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS graph_publication (
            singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
            counter INTEGER NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_stamp (
            singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
            library BLOB NOT NULL,
            schema_version INTEGER NOT NULL,
            frontier TEXT NOT NULL,
            status TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_items (
            id_key BLOB PRIMARY KEY,
            status TEXT NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_placements (
            id_key BLOB PRIMARY KEY,
            parent_key BLOB NOT NULL,
            child_key BLOB NOT NULL,
            order_key BLOB NOT NULL,
            live INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS graph_placements_parent_order
            ON graph_placements (parent_key, live, order_key, id_key);
         CREATE INDEX IF NOT EXISTS graph_placements_child
            ON graph_placements (child_key, live, id_key);

         CREATE TABLE IF NOT EXISTS graph_edges (
            id_key BLOB PRIMARY KEY,
            from_key BLOB NOT NULL,
            to_key BLOB NOT NULL,
            kind_key BLOB NOT NULL,
            live INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS graph_edges_from_kind
            ON graph_edges (from_key, live, kind_key, id_key);
         CREATE INDEX IF NOT EXISTS graph_edges_to_kind
            ON graph_edges (to_key, live, kind_key, id_key);

         CREATE TABLE IF NOT EXISTS graph_types (
            id_key BLOB PRIMARY KEY,
            live INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_tags (
            id_key BLOB PRIMARY KEY,
            live INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_assignments (
            id_key BLOB PRIMARY KEY,
            kind INTEGER NOT NULL,
            subject_key BLOB NOT NULL,
            object_key BLOB NOT NULL,
            object_json TEXT NOT NULL,
            live INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS graph_assignments_subject
            ON graph_assignments (kind, subject_key, live, object_key);
         CREATE INDEX IF NOT EXISTS graph_assignments_object
            ON graph_assignments (kind, object_key, live, subject_key);

         CREATE TABLE IF NOT EXISTS graph_fields (
            id_key BLOB PRIMARY KEY,
            live INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_bindings (
            owner_key BLOB NOT NULL,
            field_key BLOB NOT NULL,
            payload TEXT NOT NULL,
            PRIMARY KEY (owner_key, field_key)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS graph_bindings_field
            ON graph_bindings (field_key, owner_key);

         CREATE TABLE IF NOT EXISTS graph_entries (
            id_key BLOB PRIMARY KEY,
            item_key BLOB NOT NULL,
            field_key BLOB NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS graph_entries_item_field
            ON graph_entries (item_key, field_key, id_key);
         CREATE INDEX IF NOT EXISTS graph_entries_field
            ON graph_entries (field_key, item_key, id_key);

         CREATE TABLE IF NOT EXISTS graph_field_validations (
            item_key BLOB NOT NULL,
            field_key BLOB NOT NULL,
            field_json TEXT NOT NULL,
            payload TEXT NOT NULL,
            PRIMARY KEY (item_key, field_key)
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_agreed_values (
            field_key BLOB NOT NULL,
            value_json TEXT NOT NULL,
            item_key BLOB NOT NULL,
            PRIMARY KEY (field_key, value_json, item_key)
         ) WITHOUT ROWID;
         -- Rebuilds delete a note's old values by (field, item) before each insert.
         CREATE INDEX IF NOT EXISTS graph_agreed_values_item
            ON graph_agreed_values (field_key, item_key);

         CREATE TABLE IF NOT EXISTS graph_editions (
            id_key BLOB PRIMARY KEY,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_cards (
            id_key BLOB PRIMARY KEY,
            node_key BLOB NOT NULL,
            key_json TEXT NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS graph_cards_node
            ON graph_cards (node_key, id_key);

         CREATE TABLE IF NOT EXISTS graph_reviews (
            op_key BLOB PRIMARY KEY,
            card_key BLOB NOT NULL,
            effective_at INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS graph_reviews_card
            ON graph_reviews (card_key, effective_at, op_key);

         CREATE TABLE IF NOT EXISTS graph_review_schedules (
            card_key BLOB PRIMARY KEY,
            due_at INTEGER NOT NULL,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;

         CREATE TABLE IF NOT EXISTS graph_saved_queries (
            node_key BLOB PRIMARY KEY,
            payload TEXT NOT NULL
         ) WITHOUT ROWID;",
    )
    .map_err(sql_err)?;
    Ok(())
}

fn read_stamp(db: &Connection) -> Result<ReadStamp, ProjectionError> {
    read_stamp_optional(db)?
        .ok_or_else(|| ProjectionError::Index("Graph projection stamp is missing".into()))
}

fn read_stamp_optional(db: &Connection) -> Result<Option<ReadStamp>, ProjectionError> {
    let row = db
        .prepare_cached(
            "SELECT library, schema_version, frontier, status FROM graph_stamp WHERE singleton = 1",
        )
        .map_err(sql_err)?
        .query_row([], |row| {
            Ok((
                row.get::<_, Vec<u8>>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .optional()
        .map_err(sql_err)?;
    let Some((lib_bytes, schema_raw, frontier_json, status_str)) = row else {
        return Ok(None);
    };
    let lib_arr: [u8; 8] = lib_bytes
        .try_into()
        .map_err(|_| ProjectionError::Index("Corrupt library ID in stamp".into()))?;
    let library = LibraryId(u64::from_be_bytes(lib_arr));
    let schema = u32::try_from(schema_raw)
        .map_err(|_| ProjectionError::Index("Corrupt schema version in stamp".into()))?;
    let frontier: BTreeSet<OperationId> = from_json(&frontier_json)?;
    let status = match status_str.as_str() {
        "Current" => IndexStatus::Current,
        "Updating" => IndexStatus::Updating,
        other => {
            return Err(ProjectionError::Index(format!(
                "Unknown index status in stamp: {other}"
            )));
        }
    };
    Ok(Some(ReadStamp {
        revision: Revision {
            library,
            frontier,
            schema,
        },
        status,
    }))
}

fn write_stamp(tx: &Transaction<'_>, stamp: &ReadStamp) -> Result<(), ProjectionError> {
    let status_str = match stamp.status {
        IndexStatus::Current => "Current",
        IndexStatus::Updating => "Updating",
    };
    tx.prepare_cached(
        "INSERT INTO graph_stamp (singleton, library, schema_version, frontier, status)
         VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT(singleton) DO UPDATE SET
            library = excluded.library,
            schema_version = excluded.schema_version,
            frontier = excluded.frontier,
            status = excluded.status",
    )
    .map_err(sql_err)?
    .execute(params![
        stamp.revision.library.0.to_be_bytes().as_slice(),
        i64::from(stamp.revision.schema),
        to_json(&stamp.revision.frontier)?,
        status_str,
    ])
    .map_err(sql_err)?;
    Ok(())
}

fn apply_change(tx: &Transaction<'_>, change: &FactChange) -> Result<(), ProjectionError> {
    validate_fact_change(change)?;
    match change {
        FactChange::Item(id, Some(read)) => {
            let status_str = item_status_str(read.status);
            let stored = StoredItemRead {
                status: read.status,
                item: read.item.clone(),
            };
            tx.prepare_cached(
                "INSERT INTO graph_items (id_key, status, payload) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id_key) DO UPDATE SET status = excluded.status, payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![encode_node_id(*id), status_str, to_json(&stored)?])
            .map_err(sql_err)?;
        }
        FactChange::Item(id, None) => {
            tx.prepare_cached("DELETE FROM graph_items WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_node_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::Placement(id, Some(placement)) => {
            tx.prepare_cached(
                "INSERT INTO graph_placements (id_key, parent_key, child_key, order_key, live, payload)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id_key) DO UPDATE SET
                    parent_key = excluded.parent_key,
                    child_key = excluded.child_key,
                    order_key = excluded.order_key,
                    live = excluded.live,
                    payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_placement_id(*id),
                encode_parent(placement.position.parent),
                encode_node_id(placement.child),
                encode_order_key(&placement.position.order),
                lifecycle_int(placement.lifecycle),
                to_json(placement)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Placement(id, None) => {
            tx.prepare_cached("DELETE FROM graph_placements WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_placement_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::Edge(id, Some(record)) => {
            tx.prepare_cached(
                "INSERT INTO graph_edges (id_key, from_key, to_key, kind_key, live, payload)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id_key) DO UPDATE SET
                    from_key = excluded.from_key,
                    to_key = excluded.to_key,
                    kind_key = excluded.kind_key,
                    live = excluded.live,
                    payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_edge_id(*id),
                encode_node_id(record.edge.from),
                encode_node_id(record.edge.to),
                encode_edge_kind(record.edge.kind),
                lifecycle_int(record.edge.lifecycle),
                to_json(record)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Edge(id, None) => {
            tx.prepare_cached("DELETE FROM graph_edges WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_edge_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::Type(id, Some(def)) => {
            tx.prepare_cached(
                "INSERT INTO graph_types (id_key, live, payload) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id_key) DO UPDATE SET live = excluded.live, payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_type_id(*id),
                lifecycle_int(def.lifecycle),
                to_json(def)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Type(id, None) => {
            tx.prepare_cached("DELETE FROM graph_types WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_type_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::Tag(id, Some(def)) => {
            tx.prepare_cached(
                "INSERT INTO graph_tags (id_key, live, payload) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id_key) DO UPDATE SET live = excluded.live, payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_node_id(*id),
                lifecycle_int(def.lifecycle),
                to_json(def)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Tag(id, None) => {
            tx.prepare_cached("DELETE FROM graph_tags WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_node_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::Assignment(id, Some(assignment)) => {
            let (kind, subject_key, object_key, object_json) = match assignment.relation {
                Relation::TypeMembership { item, member_of } => (
                    RELATION_TYPE_MEMBERSHIP,
                    encode_node_id(item),
                    encode_type_id(member_of),
                    to_json(&member_of)?,
                ),
                Relation::TypeExtension { child, parent } => (
                    RELATION_TYPE_EXTENSION,
                    encode_type_id(child),
                    encode_type_id(parent),
                    to_json(&parent)?,
                ),
                Relation::TagMembership { item, tag } => (
                    RELATION_TAG_MEMBERSHIP,
                    encode_node_id(item),
                    encode_node_id(tag),
                    to_json(&tag)?,
                ),
                Relation::TagParentage { child, parent } => (
                    RELATION_TAG_PARENTAGE,
                    encode_node_id(child),
                    encode_node_id(parent),
                    to_json(&parent)?,
                ),
            };
            tx.prepare_cached(
                "INSERT INTO graph_assignments (id_key, kind, subject_key, object_key, object_json, live, payload)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id_key) DO UPDATE SET
                    kind = excluded.kind,
                    subject_key = excluded.subject_key,
                    object_key = excluded.object_key,
                    object_json = excluded.object_json,
                    live = excluded.live,
                    payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_relation_id(*id),
                kind,
                subject_key,
                object_key,
                object_json,
                lifecycle_int(assignment.lifecycle),
                to_json(assignment)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Assignment(id, None) => {
            tx.prepare_cached("DELETE FROM graph_assignments WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_relation_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::Field(id, Some(def)) => {
            tx.prepare_cached(
                "INSERT INTO graph_fields (id_key, live, payload) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id_key) DO UPDATE SET live = excluded.live, payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_field_id(*id),
                lifecycle_int(def.lifecycle),
                to_json(def)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Field(id, None) => {
            tx.prepare_cached("DELETE FROM graph_fields WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_field_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::Binding(owner, field, Some(binding)) => {
            tx.prepare_cached(
                "INSERT INTO graph_bindings (owner_key, field_key, payload) VALUES (?1, ?2, ?3)
                 ON CONFLICT(owner_key, field_key) DO UPDATE SET payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_type_id(*owner),
                encode_field_id(*field),
                to_json(binding)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Binding(owner, field, None) => {
            tx.prepare_cached("DELETE FROM graph_bindings WHERE owner_key = ?1 AND field_key = ?2")
                .map_err(sql_err)?
                .execute(params![encode_type_id(*owner), encode_field_id(*field)])
                .map_err(sql_err)?;
        }
        FactChange::Entry(id, Some(entry)) => {
            tx.prepare_cached(
                "INSERT INTO graph_entries (id_key, item_key, field_key, payload)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id_key) DO UPDATE SET
                    item_key = excluded.item_key,
                    field_key = excluded.field_key,
                    payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_entry_id(*id),
                encode_node_id(entry.item),
                encode_field_id(entry.field),
                to_json(entry)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Entry(id, None) => {
            tx.prepare_cached("DELETE FROM graph_entries WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_entry_id(*id)])
                .map_err(sql_err)?;
        }
        FactChange::FieldValidation(item, field, Some(validation)) => {
            let item_key = encode_node_id(*item);
            let field_key = encode_field_id(*field);
            let stored = StoredValidation {
                agreed: validation.agreed.clone(),
                diagnostics: validation.diagnostics.clone(),
            };
            tx.prepare_cached(
                "INSERT INTO graph_field_validations (item_key, field_key, field_json, payload)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(item_key, field_key) DO UPDATE SET
                    field_json = excluded.field_json,
                    payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                &item_key,
                &field_key,
                to_json(field)?,
                to_json(&stored)?,
            ])
            .map_err(sql_err)?;

            tx.prepare_cached(
                "DELETE FROM graph_agreed_values WHERE item_key = ?1 AND field_key = ?2",
            )
            .map_err(sql_err)?
            .execute(params![&item_key, &field_key])
            .map_err(sql_err)?;
            let mut insert_val = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO graph_agreed_values (field_key, value_json, item_key)
                     VALUES (?1, ?2, ?3)",
                )
                .map_err(sql_err)?;
            for value in &validation.agreed {
                insert_val
                    .execute(params![&field_key, to_json(value)?, &item_key])
                    .map_err(sql_err)?;
            }
        }
        FactChange::FieldValidation(item, field, None) => {
            let item_key = encode_node_id(*item);
            let field_key = encode_field_id(*field);
            tx.prepare_cached(
                "DELETE FROM graph_field_validations WHERE item_key = ?1 AND field_key = ?2",
            )
            .map_err(sql_err)?
            .execute(params![&item_key, &field_key])
            .map_err(sql_err)?;
            tx.prepare_cached(
                "DELETE FROM graph_agreed_values WHERE item_key = ?1 AND field_key = ?2",
            )
            .map_err(sql_err)?
            .execute(params![&item_key, &field_key])
            .map_err(sql_err)?;
        }
        FactChange::Edition(key, Some(edition)) => {
            tx.prepare_cached(
                "INSERT INTO graph_editions (id_key, payload) VALUES (?1, ?2)
                 ON CONFLICT(id_key) DO UPDATE SET payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![encode_edition_key(*key), to_json(edition)?])
            .map_err(sql_err)?;
        }
        FactChange::Edition(key, None) => {
            tx.prepare_cached("DELETE FROM graph_editions WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_edition_key(*key)])
                .map_err(sql_err)?;
        }
        FactChange::Card(key, Some(card)) => {
            tx.prepare_cached(
                "INSERT INTO graph_cards (id_key, node_key, key_json, payload)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id_key) DO UPDATE SET
                    node_key = excluded.node_key,
                    key_json = excluded.key_json,
                    payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![
                encode_card_key(*key),
                encode_node_id(key.node),
                to_json(key)?,
                to_json(card)?,
            ])
            .map_err(sql_err)?;
        }
        FactChange::Card(key, None) => {
            tx.prepare_cached("DELETE FROM graph_cards WHERE id_key = ?1")
                .map_err(sql_err)?
                .execute([encode_card_key(*key)])
                .map_err(sql_err)?;
        }
        FactChange::Review(op_id, review) => {
            let op_key = encode_op_id(*op_id);
            let card_key = encode_card_key(review.card);
            let existing: Option<String> = tx
                .prepare_cached("SELECT payload FROM graph_reviews WHERE op_key = ?1")
                .map_err(sql_err)?
                .query_row([&op_key], |row| row.get(0))
                .optional()
                .map_err(sql_err)?;
            if let Some(existing_json) = existing {
                let existing_review: Review = from_json(&existing_json)?;
                if existing_review != **review {
                    return Err(ProjectionError::InvalidDelta);
                }
            } else {
                tx.prepare_cached(
                    "INSERT INTO graph_reviews (op_key, card_key, effective_at, payload)
                     VALUES (?1, ?2, ?3, ?4)",
                )
                .map_err(sql_err)?
                .execute(params![
                    &op_key,
                    &card_key,
                    review.effective_at,
                    to_json(review.as_ref())?,
                ])
                .map_err(sql_err)?;
            }
            replay_card_schedule(tx, &card_key)?;
        }
        FactChange::SavedQuery(node, Some(def)) => {
            tx.prepare_cached(
                "INSERT INTO graph_saved_queries (node_key, payload) VALUES (?1, ?2)
                 ON CONFLICT(node_key) DO UPDATE SET payload = excluded.payload",
            )
            .map_err(sql_err)?
            .execute(params![encode_node_id(*node), to_json(def)?])
            .map_err(sql_err)?;
        }
        FactChange::SavedQuery(node, None) => {
            tx.prepare_cached("DELETE FROM graph_saved_queries WHERE node_key = ?1")
                .map_err(sql_err)?
                .execute([encode_node_id(*node)])
                .map_err(sql_err)?;
        }
    }
    Ok(())
}

fn replay_card_schedule(tx: &Transaction<'_>, card_key: &[u8]) -> Result<(), ProjectionError> {
    let mut history = Vec::new();
    {
        let mut stmt = tx
            .prepare_cached(
                "SELECT op_key, payload FROM graph_reviews
                 WHERE card_key = ?1
                 ORDER BY effective_at ASC, op_key ASC",
            )
            .map_err(sql_err)?;
        let mut rows = stmt.query([card_key]).map_err(sql_err)?;
        while let Some(row) = rows.next().map_err(sql_err)? {
            let op_bytes: Vec<u8> = row.get(0).map_err(sql_err)?;
            let review_json: String = row.get(1).map_err(sql_err)?;
            history.push((decode_op_id(&op_bytes)?, from_json::<Review>(&review_json)?));
        }
    }
    if let Some(schedule) = Schedule::replay(history.iter().map(|(id, event)| (*id, event)))
        .map_err(|_| ProjectionError::InvalidDelta)?
    {
        tx.prepare_cached(
            "INSERT INTO graph_review_schedules (card_key, due_at, payload)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(card_key) DO UPDATE SET
                due_at = excluded.due_at,
                payload = excluded.payload",
        )
        .map_err(sql_err)?
        .execute(params![card_key, schedule.due_at, to_json(&schedule)?])
        .map_err(sql_err)?;
    }
    Ok(())
}

fn item_status_str(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Live => "Live",
        ItemStatus::Unfiled => "Unfiled",
        ItemStatus::Deleted => "Deleted",
        ItemStatus::Pending => "Pending",
        ItemStatus::Missing => "Missing",
    }
}

fn lifecycle_int(lifecycle: Lifecycle) -> i64 {
    match lifecycle {
        Lifecycle::Live => 1,
        Lifecycle::Removed => 0,
    }
}

fn sql_err(err: rusqlite::Error) -> ProjectionError {
    ProjectionError::Index(err.to_string())
}

fn io_err(err: std::io::Error) -> ProjectionError {
    ProjectionError::Index(err.to_string())
}

fn to_json<T: Serialize>(value: &T) -> Result<String, ProjectionError> {
    serde_json::to_string(value).map_err(|err| ProjectionError::Index(err.to_string()))
}

fn from_json<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, ProjectionError> {
    serde_json::from_str(raw).map_err(|err| ProjectionError::Index(err.to_string()))
}
