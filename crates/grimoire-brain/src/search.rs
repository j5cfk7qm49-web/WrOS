//! Derived, bounded lists over live notes. The journal remains authoritative.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Params, TransactionBehavior, params};
use serde::de::DeserializeOwned;

use crate::model::{Change, FieldId, NodeId, Snapshot};
use crate::projection::{OutlineRow, Result};
use crate::schema::{FieldSpec, SavedQuery, default_fields};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteDetails {
    pub tags: Vec<NodeId>,
    pub links: Vec<NodeId>,
    pub fields: Vec<(FieldId, String)>,
    pub query: Option<SavedQuery>,
}

pub(crate) fn create_tables(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_tags(
            node TEXT NOT NULL, target TEXT NOT NULL, PRIMARY KEY(node, target)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS tagged_notes ON note_tags(target, node);
         CREATE TABLE IF NOT EXISTS note_links(
            node TEXT NOT NULL, target TEXT NOT NULL, PRIMARY KEY(node, target)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS linked_notes ON note_links(target, node);
         CREATE TABLE IF NOT EXISTS note_fields(
            node TEXT NOT NULL, field TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY(node, field)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS field_values ON note_fields(field, value, node);
         CREATE TABLE IF NOT EXISTS tag_schema(
            tag TEXT NOT NULL, field TEXT NOT NULL, spec TEXT NOT NULL, PRIMARY KEY(tag, field)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS note_queries(node TEXT PRIMARY KEY, query TEXT NOT NULL)
         WITHOUT ROWID;
         CREATE VIRTUAL TABLE IF NOT EXISTS brain_fts USING fts5(
            body, content='', contentless_delete=1
         );
         CREATE TRIGGER IF NOT EXISTS brain_fts_insert AFTER INSERT ON live_notes BEGIN
            INSERT INTO brain_fts(rowid, body) VALUES (NEW.rowid, NEW.body);
         END;
         CREATE TRIGGER IF NOT EXISTS brain_fts_update AFTER UPDATE OF body ON live_notes
         WHEN OLD.body <> NEW.body BEGIN
            DELETE FROM brain_fts WHERE rowid=OLD.rowid;
            INSERT INTO brain_fts(rowid, body) VALUES (NEW.rowid, NEW.body);
         END;
         CREATE TRIGGER IF NOT EXISTS brain_fts_delete AFTER DELETE ON live_notes BEGIN
            DELETE FROM brain_fts WHERE rowid=OLD.rowid;
         END;",
    )?;
    Ok(())
}

pub(crate) fn reset(db: &Connection) -> Result<()> {
    db.execute_batch(
        "INSERT INTO brain_fts(brain_fts) VALUES ('delete-all');
         DELETE FROM note_tags; DELETE FROM note_links; DELETE FROM note_fields;
         DELETE FROM tag_schema; DELETE FROM note_queries;",
    )?;
    Ok(())
}

pub(crate) fn populate_note(db: &Connection, snapshot: &Snapshot, node: NodeId) -> Result<()> {
    let key = serde_json::to_string(&node)?;
    for tag in snapshot.tags(node) {
        set_relation(db, Relation::Tag, &key, tag, true)?;
    }
    for target in snapshot.links(node) {
        set_relation(db, Relation::Link, &key, target, true)?;
    }
    for (field, value) in snapshot.fields(node) {
        set_field(db, &key, field, Some(value))?;
    }
    if let Some(query) = snapshot.saved_search(node) {
        set_query(db, &key, Some(query))?;
    }
    Ok(())
}

pub(crate) fn populate_schema(db: &Connection, snapshot: &Snapshot, tag: NodeId) -> Result<()> {
    let defaults = default_fields(tag);
    for (field, spec) in snapshot.fields_for_tag(tag) {
        if defaults.get(&field) != Some(&spec) {
            set_schema(db, tag, field, &spec)?;
        }
    }
    Ok(())
}

pub(crate) fn apply(db: &Connection, change: &Change) -> Result<bool> {
    match change {
        Change::SetTag { node, tag, present } => set_relation(
            db,
            Relation::Tag,
            &serde_json::to_string(node)?,
            *tag,
            *present,
        )?,
        Change::SetLink {
            node,
            target,
            present,
        } => set_relation(
            db,
            Relation::Link,
            &serde_json::to_string(node)?,
            *target,
            *present,
        )?,
        Change::SetField { node, field, value } => {
            set_field(db, &serde_json::to_string(node)?, *field, value.as_deref())?
        }
        Change::SetSearch { node, query } => {
            set_query(db, &serde_json::to_string(node)?, query.as_ref())?
        }
        Change::DefineField { tag, field, spec } => set_schema(db, *tag, *field, spec)?,
        _ => return Ok(false),
    }
    Ok(true)
}

enum Relation {
    Tag,
    Link,
}

fn set_relation(
    db: &Connection,
    relation: Relation,
    node: &str,
    target: NodeId,
    present: bool,
) -> Result<()> {
    let sql = match (relation, present) {
        (Relation::Tag, true) => "INSERT OR IGNORE INTO note_tags VALUES (?1, ?2)",
        (Relation::Link, true) => "INSERT OR IGNORE INTO note_links VALUES (?1, ?2)",
        (Relation::Tag, false) => "DELETE FROM note_tags WHERE node=?1 AND target=?2",
        (Relation::Link, false) => "DELETE FROM note_links WHERE node=?1 AND target=?2",
    };
    db.prepare_cached(sql)?
        .execute(params![node, serde_json::to_string(&target)?])?;
    Ok(())
}

fn set_field(db: &Connection, node: &str, field: FieldId, value: Option<&str>) -> Result<()> {
    let field = serde_json::to_string(&field)?;
    if let Some(value) = value {
        db.prepare_cached("INSERT OR REPLACE INTO note_fields VALUES (?1, ?2, ?3)")?
            .execute(params![node, field, value])?;
    } else {
        db.prepare_cached("DELETE FROM note_fields WHERE node=?1 AND field=?2")?
            .execute(params![node, field])?;
    }
    Ok(())
}

fn set_schema(db: &Connection, tag: NodeId, field: FieldId, spec: &FieldSpec) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO tag_schema VALUES (?1, ?2, ?3)")?
        .execute(params![
            serde_json::to_string(&tag)?,
            serde_json::to_string(&field)?,
            serde_json::to_string(spec)?
        ])?;
    Ok(())
}

fn set_query(db: &Connection, node: &str, query: Option<&SavedQuery>) -> Result<()> {
    if let Some(query) = query {
        db.prepare_cached("INSERT OR REPLACE INTO note_queries VALUES (?1, ?2)")?
            .execute(params![node, serde_json::to_string(query)?])?;
    } else {
        db.prepare_cached("DELETE FROM note_queries WHERE node=?1")?
            .execute([node])?;
    }
    Ok(())
}

fn identifiers<T: DeserializeOwned>(db: &Connection, sql: &str, node: &str) -> Result<Vec<T>> {
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([node])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        result.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
    }
    Ok(result)
}

pub(crate) fn details(db: &Connection, node: NodeId) -> Result<NoteDetails> {
    let node = serde_json::to_string(&node)?;
    let tags = identifiers(
        db,
        "SELECT target FROM note_tags WHERE node=?1 ORDER BY target",
        &node,
    )?;
    let links = identifiers(
        db,
        "SELECT target FROM note_links WHERE node=?1 ORDER BY target",
        &node,
    )?;
    let mut statement =
        db.prepare_cached("SELECT field, value FROM note_fields WHERE node=?1 ORDER BY field")?;
    let mut fields = Vec::new();
    let mut rows = statement.query([&node])?;
    while let Some(row) = rows.next()? {
        fields.push((
            serde_json::from_str(&row.get::<_, String>(0)?)?,
            row.get(1)?,
        ));
    }
    let query = db
        .prepare_cached("SELECT query FROM note_queries WHERE node=?1")?
        .query_row([&node], |row| row.get::<_, String>(0))
        .optional()?
        .map(|raw| serde_json::from_str(&raw))
        .transpose()?;
    Ok(NoteDetails {
        tags,
        links,
        fields,
        query,
    })
}

pub(crate) fn fields_for_tag(db: &Connection, tag: NodeId) -> Result<BTreeMap<FieldId, FieldSpec>> {
    let mut fields = default_fields(tag);
    let mut query =
        db.prepare_cached("SELECT field, spec FROM tag_schema WHERE tag=?1 ORDER BY field")?;
    let mut rows = query.query([serde_json::to_string(&tag)?])?;
    while let Some(row) = rows.next()? {
        fields.insert(
            serde_json::from_str(&row.get::<_, String>(0)?)?,
            serde_json::from_str(&row.get::<_, String>(1)?)?,
        );
    }
    Ok(fields)
}

pub(crate) fn search(
    db: &Connection,
    query: &SavedQuery,
    offset: u32,
    count: u16,
) -> Result<Vec<OutlineRow>> {
    const TAGS: &str =
        "SELECT notes.node, notes.body, EXISTS(SELECT 1 FROM live_outline WHERE parent=notes.node)
        FROM note_tags AS hit JOIN live_notes AS notes ON notes.node=hit.node
        WHERE hit.target=?1 ORDER BY hit.node LIMIT ?2 OFFSET ?3";
    const LINKS: &str =
        "SELECT notes.node, notes.body, EXISTS(SELECT 1 FROM live_outline WHERE parent=notes.node)
        FROM note_links AS hit JOIN live_notes AS notes ON notes.node=hit.node
        WHERE hit.target=?1 ORDER BY hit.node LIMIT ?2 OFFSET ?3";
    const OUTGOING: &str =
        "SELECT notes.node, notes.body, EXISTS(SELECT 1 FROM live_outline WHERE parent=notes.node)
        FROM note_links AS hit JOIN live_notes AS notes ON notes.node=hit.target
        WHERE hit.node=?1 ORDER BY hit.target LIMIT ?2 OFFSET ?3";
    const FIELDS: &str =
        "SELECT notes.node, notes.body, EXISTS(SELECT 1 FROM live_outline WHERE parent=notes.node)
        FROM note_fields AS hit JOIN live_notes AS notes ON notes.node=hit.node
        WHERE hit.field=?1 AND hit.value=?4 ORDER BY hit.node LIMIT ?2 OFFSET ?3";
    const TEXT: &str = "WITH candidates AS MATERIALIZED (
        SELECT rowid, rank FROM brain_fts WHERE brain_fts MATCH ?1 ORDER BY rowid LIMIT 128
        ) SELECT notes.node, notes.body, EXISTS(SELECT 1 FROM live_outline WHERE parent=notes.node)
        FROM candidates JOIN live_notes AS notes ON notes.rowid=candidates.rowid
        ORDER BY candidates.rank, candidates.rowid LIMIT ?2 OFFSET ?3";
    let count = count.min(120);
    match query {
        SavedQuery::Text(value) => {
            let Some(pattern) = literal_phrase(value)? else {
                return Ok(Vec::new());
            };
            results(db, TEXT, params![pattern, count, offset])
        }
        SavedQuery::Tagged(tag) => results(
            db,
            TAGS,
            params![serde_json::to_string(tag)?, count, offset],
        ),
        SavedQuery::LinksTo(target) => results(
            db,
            LINKS,
            params![serde_json::to_string(target)?, count, offset],
        ),
        SavedQuery::LinksFrom(node) => results(
            db,
            OUTGOING,
            params![serde_json::to_string(node)?, count, offset],
        ),
        SavedQuery::Field { field, value } => results(
            db,
            FIELDS,
            params![serde_json::to_string(field)?, count, offset, value],
        ),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MatchCursor {
    Node(String),
    RowId(i64),
}

/// Read one keyset-addressed page of live notes matching `query`, in key order.
/// Because each page advances strictly past the previous key (`node` or FTS
/// `rowid`), deletes or edits to earlier notes between pages never skip later
/// matches.
pub(crate) fn matching_note_ids_page(
    db: &Connection,
    query: &SavedQuery,
    after: Option<&MatchCursor>,
    page_size: usize,
) -> Result<(Vec<NodeId>, Option<MatchCursor>)> {
    const TAGS: &str = "SELECT notes.node FROM note_tags AS hit
        JOIN live_notes AS notes ON notes.node=hit.node
        WHERE hit.target=?1 AND hit.node>?2 ORDER BY hit.node LIMIT ?3";
    const LINKS: &str = "SELECT notes.node FROM note_links AS hit
        JOIN live_notes AS notes ON notes.node=hit.node
        WHERE hit.target=?1 AND hit.node>?2 ORDER BY hit.node LIMIT ?3";
    const OUTGOING: &str = "SELECT notes.node FROM note_links AS hit
        JOIN live_notes AS notes ON notes.node=hit.target
        WHERE hit.node=?1 AND hit.target>?2 ORDER BY hit.target LIMIT ?3";
    const FIELDS: &str = "SELECT notes.node FROM note_fields AS hit
        JOIN live_notes AS notes ON notes.node=hit.node
        WHERE hit.field=?1 AND hit.value=?4 AND hit.node>?2 ORDER BY hit.node LIMIT ?3";
    const TEXT: &str = "SELECT notes.rowid, notes.node FROM brain_fts
        JOIN live_notes AS notes ON notes.rowid=brain_fts.rowid
        WHERE brain_fts MATCH ?1 AND brain_fts.rowid>?2 ORDER BY brain_fts.rowid LIMIT ?3";

    let page_size = page_size.max(1);
    let limit = i64::try_from(page_size).unwrap_or(i64::MAX);
    match query {
        SavedQuery::Text(value) => {
            let Some(pattern) = literal_phrase(value)? else {
                return Ok((Vec::new(), None));
            };
            let after_rowid = match after {
                Some(MatchCursor::RowId(rowid)) => *rowid,
                _ => i64::MIN,
            };
            let mut stmt = db.prepare_cached(TEXT)?;
            let mut rows = stmt.query(params![pattern, after_rowid, limit])?;
            let mut ids = Vec::new();
            let mut last_rowid = None;
            while let Some(row) = rows.next()? {
                last_rowid = Some(row.get::<_, i64>(0)?);
                ids.push(serde_json::from_str(&row.get::<_, String>(1)?)?);
            }
            let next = (ids.len() == page_size)
                .then_some(last_rowid)
                .flatten()
                .map(MatchCursor::RowId);
            Ok((ids, next))
        }
        SavedQuery::Tagged(tag) => {
            let after_node = match after {
                Some(MatchCursor::Node(node)) => node.as_str(),
                _ => "",
            };
            node_ids_page(
                db,
                TAGS,
                params![serde_json::to_string(tag)?, after_node, limit],
                page_size,
            )
        }
        SavedQuery::LinksTo(target) => {
            let after_node = match after {
                Some(MatchCursor::Node(node)) => node.as_str(),
                _ => "",
            };
            node_ids_page(
                db,
                LINKS,
                params![serde_json::to_string(target)?, after_node, limit],
                page_size,
            )
        }
        SavedQuery::LinksFrom(node) => {
            let after_node = match after {
                Some(MatchCursor::Node(node)) => node.as_str(),
                _ => "",
            };
            node_ids_page(
                db,
                OUTGOING,
                params![serde_json::to_string(node)?, after_node, limit],
                page_size,
            )
        }
        SavedQuery::Field { field, value } => {
            let after_node = match after {
                Some(MatchCursor::Node(node)) => node.as_str(),
                _ => "",
            };
            node_ids_page(
                db,
                FIELDS,
                params![serde_json::to_string(field)?, after_node, limit, value],
                page_size,
            )
        }
    }
}

/// Collect every live note matching `query` across keyset-addressed pages
/// inside a single read transaction, with no cap on total matches.
pub(crate) fn collect_matching_note_ids(
    db: &mut Connection,
    query: &SavedQuery,
    page_size: usize,
) -> Result<BTreeSet<NodeId>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let mut matched = BTreeSet::new();
    let mut cursor = None;
    loop {
        let (page, next) = matching_note_ids_page(&tx, query, cursor.as_ref(), page_size)?;
        matched.extend(page);
        match next {
            Some(next_cursor) => cursor = Some(next_cursor),
            None => break,
        }
    }
    Ok(matched)
}

fn node_ids_page(
    db: &Connection,
    sql: &str,
    parameters: impl Params,
    page_size: usize,
) -> Result<(Vec<NodeId>, Option<MatchCursor>)> {
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query(parameters)?;
    let mut ids = Vec::new();
    let mut last_raw = None;
    while let Some(row) = rows.next()? {
        let raw = row.get::<_, String>(0)?;
        ids.push(serde_json::from_str(&raw)?);
        last_raw = Some(raw);
    }
    let next = (ids.len() == page_size)
        .then_some(last_raw)
        .flatten()
        .map(MatchCursor::Node);
    Ok((ids, next))
}

pub(crate) fn backlink_count(db: &Connection, target: NodeId) -> Result<u64> {
    let mut query = db.prepare_cached(
        "SELECT count(*) FROM note_links AS hit JOIN live_notes AS notes ON notes.node=hit.node
         WHERE hit.target=?1",
    )?;
    let count: i64 = query.query_row([serde_json::to_string(&target)?], |row| row.get(0))?;
    Ok(u64::try_from(count)?)
}

pub(crate) fn literal_phrase(value: &str) -> Result<Option<String>> {
    let value = value.trim();
    if value.len() > 1024 {
        return Err("Search text is too long".into());
    }
    // Punctuation and quotes cannot change the expression or invoke operators.
    Ok((!value.is_empty()).then(|| format!("\"{}\"", value.replace('"', "\"\""))))
}

fn results(db: &Connection, sql: &str, parameters: impl Params) -> Result<Vec<OutlineRow>> {
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query(parameters)?;
    let mut matches = Vec::new();
    while let Some(row) = rows.next()? {
        matches.push(OutlineRow {
            id: serde_json::from_str(&row.get::<_, String>(0)?)?,
            body: row.get(1)?,
            has_children: row.get(2)?,
        });
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OpId;
    use crate::projection::{create_view, open_database};

    fn note_id(clock: u64) -> NodeId {
        NodeId::Note(OpId { clock, device: 1 })
    }

    fn insert_live_note(db: &Connection, node: NodeId, body: &str) {
        let key = serde_json::to_string(&node).expect("serialize node");
        db.execute(
            "INSERT INTO live_notes(node, body) VALUES (?1, ?2)",
            params![key, body],
        )
        .expect("insert live_note");
    }

    #[test]
    fn keyset_paging_survives_deletes_and_edits_between_pages() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = open_database(&dir.path().join("view.sqlite")).expect("open db");
        create_view(&db).expect("create view");

        let tag = note_id(1);
        let n1 = note_id(2);
        let n2 = note_id(3);
        let n3 = note_id(4);
        let n4 = note_id(5);
        for (node, body) in [
            (n1, "estuary alpha"),
            (n2, "estuary beta"),
            (n3, "estuary gamma"),
            (n4, "estuary delta :: answer"),
        ] {
            insert_live_note(&db, node, body);
            set_relation(
                &db,
                Relation::Tag,
                &serde_json::to_string(&node).unwrap(),
                tag,
                true,
            )
            .expect("tag note");
        }

        // Tag paging with page size 2: delete n1 and edit n2 between page 1 and page 2.
        let tag_query = SavedQuery::Tagged(tag);
        let (page1, cursor1) =
            matching_note_ids_page(&db, &tag_query, None, 2).expect("tag page 1");
        assert_eq!(page1.len(), 2);
        let first_key = serde_json::to_string(&page1[0]).unwrap();
        let second_key = serde_json::to_string(&page1[1]).unwrap();
        db.execute("DELETE FROM live_notes WHERE node=?1", [&first_key])
            .expect("delete first");
        db.execute(
            "UPDATE live_notes SET body='edited unrelated' WHERE node=?1",
            [&second_key],
        )
        .expect("edit second");

        let (page2, cursor2) =
            matching_note_ids_page(&db, &tag_query, cursor1.as_ref(), 2).expect("tag page 2");
        let page2_set: BTreeSet<NodeId> = page2.iter().copied().collect();
        assert_eq!(
            page2_set,
            BTreeSet::from([n3, n4]),
            "page 2 should contain exactly n3 and n4: {page2:?}"
        );
        assert_eq!(
            page2.len(),
            2,
            "page 2 should not duplicate hits: {page2:?}"
        );
        assert!(cursor2.is_some() || page2.len() == 2);

        // Text paging with page size 1: delete the first hit between pages.
        let text_query = SavedQuery::Text("estuary".into());
        let (t1, tc1) = matching_note_ids_page(&db, &text_query, None, 1).expect("text page 1");
        assert_eq!(t1.len(), 1);
        let mut seen: BTreeSet<NodeId> = t1.iter().copied().collect();
        db.execute(
            "DELETE FROM live_notes WHERE node=?1",
            [serde_json::to_string(&t1[0]).unwrap()],
        )
        .expect("delete text hit");
        let mut tc = tc1;
        while let Some(c) = tc {
            let (tp, next) =
                matching_note_ids_page(&db, &text_query, Some(&c), 1).expect("text next");
            seen.extend(tp);
            tc = next;
        }
        // n1 was deleted and n2 was edited away from "estuary" during the tag check above.
        assert_eq!(
            seen,
            BTreeSet::from([n3, n4]),
            "text paging must return every surviving match plus the first hit read before deletion: {seen:?}"
        );
    }
}
