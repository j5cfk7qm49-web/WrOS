#![cfg(feature = "runtime")]
//! Round 113: CodeRabbit Major findings on the SQLite projection (PR #250).

use grimoire_brain::graph::conformance::empty_revision;
use grimoire_brain::graph::projection::SqliteProjection;
use rusqlite::Connection;
use tempfile::tempdir;

/// 4906658555: both delete-before-insert paths for agreed values must seek by
/// (field, item), not scan every value of the field.
#[test]
fn agreed_value_deletes_seek_by_field_and_item() {
    let dir = tempdir().unwrap();
    let projection = SqliteProjection::open_in_cache(dir.path(), empty_revision()).unwrap();
    let conn = Connection::open(projection.db_path()).unwrap();
    let plan: Vec<String> = conn
        .prepare(
            "EXPLAIN QUERY PLAN DELETE FROM graph_agreed_values WHERE item_key = ?1 AND field_key = ?2",
        )
        .unwrap()
        .query_map([b"i".to_vec(), b"f".to_vec()], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let plan = plan.join("\n");
    assert!(
        plan.contains("item_key=?") && plan.contains("field_key=?"),
        "delete does not seek by field and item: {plan}"
    );
}
