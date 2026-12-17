//! Query axis: 50,000 linked notes, 200,000 typed links, 500 tags.
//!
//! The same graph goes into each engine. A query that an engine can't run is recorded with its
//! error rather than stopping the run, because "can't do this" is a result too.

#![allow(dead_code)]

use std::path::Path;
use std::time::Instant;

use serde_json::{Value as J, json};

use crate::{Res, Rng, disk_bytes, emit, ms, pct, word};

const NOTES: i64 = 50_000;
const LINKS: usize = 200_000;
const TAGS: i64 = 500;
const SAMPLES: usize = 20;
const TYPES: &[&str] = &["Book", "Person", "Idea", "Quote", "Place", "Chapter", "Character", "Source"];
const STATUSES: &[&str] = &["reading", "done", "wishlist", "draft", "final"];
const RELS: &[&str] =
    &["cites", "mentions", "supports", "contradicts", "inspired", "partof", "authored", "about", "sees", "next"];

pub struct Note {
    pub id: i64,
    pub kind: &'static str,
    pub title: String,
    pub year: i64,
    pub status: &'static str,
    pub body: String,
}

pub struct Graph {
    pub notes: Vec<Note>,
    pub links: Vec<(i64, i64, &'static str)>,
    pub tags: Vec<(i64, i64)>,
}

/// A rarer word, like a name or a term: about 20,000 of them, a few far more common than most.
pub fn rare(rng: &mut Rng) -> String {
    let cap = rng.below(20_000) + 1;
    let mut n = rng.below(cap);
    let mut w = String::from("zq");
    loop {
        w.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
        if n == 0 {
            return w;
        }
    }
}

pub fn graph() -> Graph {
    let mut rng = Rng::new(38_038);
    let notes = (0..NOTES)
        .map(|id| Note {
            id,
            kind: TYPES[rng.below(TYPES.len() as u64) as usize],
            title: (0..3).map(|_| word(&mut rng)).collect::<Vec<_>>().join(" "),
            year: 1900 + rng.below(125) as i64,
            status: STATUSES[rng.below(STATUSES.len() as u64) as usize],
            body: (0..60)
                .map(|i| if i % 10 == 9 { rare(&mut rng) } else { word(&mut rng).to_string() })
                .collect::<Vec<_>>()
                .join(" "),
        })
        .collect();
    let mut links = Vec::with_capacity(LINKS);
    while links.len() < LINKS {
        let src = rng.below(NOTES as u64) as i64;
        // A few hubs gather many links, like a main character or a key book.
        let dst = if rng.chance(30) { rng.below(500) as i64 } else { rng.below(NOTES as u64) as i64 };
        if src != dst {
            links.push((src, dst, RELS[rng.below(RELS.len() as u64) as usize]));
        }
    }
    let mut tags = Vec::new();
    for id in 0..NOTES {
        let mut seen = Vec::new();
        for _ in 0..rng.below(6) {
            let t = rng.below(TAGS as u64) as i64;
            if !seen.contains(&t) {
                seen.push(t);
                tags.push((id, t));
            }
        }
    }
    Graph { notes, links, tags }
}

/// Inputs for the timed queries, the same for every engine.
fn inputs() -> Vec<(i64, i64, i64, String)> {
    let mut rng = Rng::new(99);
    (0..SAMPLES)
        .map(|_| {
            (
                rng.below(NOTES as u64) as i64,
                rng.below(500) as i64,
                rng.below(TAGS as u64) as i64,
                rare(&mut rng),
            )
        })
        .collect()
}

/// Runs one named query over every input; returns timings and row counts, or the first error.
fn time_query(name: &str, mut f: impl FnMut(usize) -> Res<usize>) -> (String, J) {
    let mut times = Vec::new();
    let mut rows = 0usize;
    for i in 0..SAMPLES {
        let start = Instant::now();
        match f(i) {
            Ok(n) => rows += n,
            Err(e) => return (name.into(), json!({"error": e.to_string()})),
        }
        times.push(ms(start));
    }
    let (p50, p95) = pct(times);
    (name.into(), json!({"p50_ms": p50, "p95_ms": p95, "rows": rows}))
}

fn report(engine: &str, open_ms: f64, first_ms: f64, results: Vec<(String, J)>, dir: &Path) {
    let mut out = json!({"axis": "graph", "engine": engine, "phase": "query",
                         "open_ms": open_ms, "first_query_ms": first_ms, "disk_bytes": disk_bytes(dir)});
    for (k, v) in results {
        out[k] = v;
    }
    emit(out);
}

// ---------------------------------------------------------------- SQLite

#[cfg(feature = "graph-sqlite")]
mod sqlite {
    use super::*;
    use rusqlite::{Connection, params};

    pub fn build(dir: &Path) -> Res<()> {
        let g = graph();
        let path = dir.join("graph.db");
        let start = Instant::now();
        let mut c = Connection::open(&path)?;
        c.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
             CREATE TABLE note(id INTEGER PRIMARY KEY, type TEXT, title TEXT, year INTEGER, status TEXT, body TEXT);
             CREATE TABLE link(src INTEGER, dst INTEGER, rel TEXT);
             CREATE TABLE note_tag(note INTEGER, tag INTEGER);
             CREATE VIRTUAL TABLE note_fts USING fts5(body, content='note', content_rowid='id');",
        )?;
        let tx = c.transaction()?;
        {
            let mut n = tx.prepare("INSERT INTO note VALUES (?1,?2,?3,?4,?5,?6)")?;
            for x in &g.notes {
                n.execute(params![x.id, x.kind, x.title, x.year, x.status, x.body])?;
            }
            let mut l = tx.prepare("INSERT INTO link VALUES (?1,?2,?3)")?;
            for (s, d, r) in &g.links {
                l.execute(params![s, d, r])?;
            }
            let mut t = tx.prepare("INSERT INTO note_tag VALUES (?1,?2)")?;
            for (n, tg) in &g.tags {
                t.execute(params![n, tg])?;
            }
        }
        tx.execute_batch(
            "CREATE INDEX link_src ON link(src, dst); CREATE INDEX link_dst ON link(dst, src);
             CREATE INDEX note_tag_tag ON note_tag(tag, note); CREATE INDEX note_tag_note ON note_tag(note);
             CREATE INDEX note_type ON note(type, status);
             INSERT INTO note_fts(note_fts) VALUES ('rebuild');
             ANALYZE;",
        )?;
        tx.commit()?;
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        emit(json!({"axis": "graph", "engine": "sqlite", "phase": "build", "load_ms": ms(start),
                    "disk_bytes": disk_bytes(dir)}));
        Ok(())
    }

    pub fn query(dir: &Path) -> Res<()> {
        let inputs = inputs();
        let start = Instant::now();
        let mut c = Connection::open(dir.join("graph.db"))?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
        let open_ms = ms(start);
        let first = Instant::now();
        let _: i64 = c.query_row("SELECT count(*) FROM link WHERE dst=?1", [inputs[0].0], |r| r.get(0))?;
        let first_ms = ms(first);
        let mut results = Vec::new();
        results.push(time_query("backlinks", |i| {
            let mut s = c.prepare_cached("SELECT l.src, l.rel, n.title FROM link l JOIN note n ON n.id=l.src WHERE l.dst=?1")?;
            Ok(s.query_map([inputs[i].0], |_| Ok(()))?.count())
        }));
        results.push(time_query("two_hop", |i| {
            let mut s = c.prepare_cached(
                "SELECT DISTINCT l2.dst FROM link l1 JOIN link l2 ON l2.src=l1.dst WHERE l1.src=?1",
            )?;
            Ok(s.query_map([inputs[i].0], |_| Ok(()))?.count())
        }));
        results.push(time_query("typed_filter", |i| {
            let mut s = c.prepare_cached(
                "SELECT DISTINCT n.id FROM note_tag t JOIN link l ON l.dst=t.note JOIN note n ON n.id=l.src
                 WHERE t.tag=?1 AND n.type='Book' AND n.status='reading'",
            )?;
            Ok(s.query_map([inputs[i].2], |_| Ok(()))?.count())
        }));
        results.push(time_query("shortest_path_4", |i| {
            // Breadth-first search in the application, one indexed lookup per node.
            let (from, to) = (inputs[i].0, inputs[i].1);
            let mut s = c.prepare_cached("SELECT dst FROM link WHERE src=?1")?;
            let mut seen = std::collections::HashSet::from([from]);
            let mut frontier = vec![from];
            for depth in 1..=4 {
                let mut next = Vec::new();
                for n in frontier {
                    for d in s.query_map([n], |r| r.get::<_, i64>(0))? {
                        let d = d?;
                        if d == to {
                            let _ = depth;
                            return Ok(1); // one path found, counted like the graph engines' one row
                        }
                        if seen.insert(d) {
                            next.push(d);
                        }
                    }
                }
                frontier = next;
            }
            Ok(0)
        }));
        results.push(time_query("full_text", |i| {
            let mut s = c.prepare_cached("SELECT rowid FROM note_fts WHERE note_fts MATCH ?1 LIMIT 20")?;
            Ok(s.query_map([&inputs[i].3], |_| Ok(()))?.count())
        }));
        let mut next_id = NOTES + 1;
        results.push(time_query("write_note_and_4_links", |i| {
            let tx = c.transaction()?;
            tx.execute("INSERT INTO note VALUES (?1,'Idea','new note',2026,'draft','body')", [next_id])?;
            for k in 0..4 {
                tx.execute("INSERT INTO link VALUES (?1,?2,'mentions')", params![next_id, inputs[(i + k) % SAMPLES].0])?;
            }
            tx.commit()?;
            next_id += 1;
            Ok(1)
        }));
        report("sqlite", open_ms, first_ms, results, dir);
        Ok(())
    }
}

// ---------------------------------------------------------------- LadybugDB

#[cfg(feature = "graph-lbug")]
mod ladybug {
    use super::*;
    use lbug::{Connection, Database, SystemConfig, Value};

    /// The full-text add-on, built from LadybugDB's own source and loaded from a local file.
    /// Never `INSTALL fts`, which downloads it from the vendor's server.
    fn fts_extension() -> Option<String> {
        std::env::var("LBUG_FTS_EXT").ok().filter(|p| Path::new(p).is_file())
    }

    fn config() -> SystemConfig {
        // Set explicitly for a small laptop instead of the default share of system memory.
        SystemConfig::default().buffer_pool_size(256 * 1024 * 1024).max_num_threads(2)
    }

    pub fn build(dir: &Path) -> Res<()> {
        let g = graph();
        let csv = dir.join("csv");
        std::fs::create_dir_all(&csv)?;
        let write = |name: &str, lines: Vec<String>| -> Res<String> {
            let p = csv.join(name);
            std::fs::write(&p, lines.join("\n") + "\n")?;
            Ok(p.display().to_string())
        };
        let start = Instant::now();
        let notes = write(
            "notes.csv",
            g.notes.iter().map(|n| format!("{},{},{},{},{},{}", n.id, n.kind, n.title, n.year, n.status, n.body)).collect(),
        )?;
        let tags = write("tags.csv", (0..TAGS).map(|t| format!("{t},tag{t}")).collect())?;
        let links = write("links.csv", g.links.iter().map(|(s, d, r)| format!("{s},{d},{r}")).collect())?;
        let has = write("has.csv", g.tags.iter().map(|(n, t)| format!("{n},{t}")).collect())?;
        let db = Database::new(dir.join("db"), config())?;
        let c = Connection::new(&db)?;
        let fts = fts_extension();
        if let Some(ext) = &fts {
            c.query(&format!("LOAD EXTENSION '{ext}'"))?;
        }
        for q in [
            "CREATE NODE TABLE Note(id INT64, type STRING, title STRING, year INT64, status STRING, body STRING, PRIMARY KEY(id))".to_string(),
            "CREATE NODE TABLE Tag(id INT64, name STRING, PRIMARY KEY(id))".into(),
            "CREATE REL TABLE Link(FROM Note TO Note, rel STRING)".into(),
            "CREATE REL TABLE HasTag(FROM Note TO Tag)".into(),
            format!("COPY Note FROM '{notes}' (HEADER=false)"),
            format!("COPY Tag FROM '{tags}' (HEADER=false)"),
            format!("COPY Link FROM '{links}' (HEADER=false)"),
            format!("COPY HasTag FROM '{has}' (HEADER=false)"),
        ] {
            c.query(&q)?;
        }
        if fts.is_some() {
            c.query("CALL CREATE_FTS_INDEX('Note', 'note_fts', ['body'])")?;
        }
        drop(c);
        drop(db);
        std::fs::remove_dir_all(&csv)?;
        emit(json!({"axis": "graph", "engine": "ladybug", "phase": "build", "load_ms": ms(start),
                    "disk_bytes": disk_bytes(dir)}));
        Ok(())
    }

    pub fn query(dir: &Path) -> Res<()> {
        let inputs = inputs();
        let start = Instant::now();
        let db = Database::new(dir.join("db"), config())?;
        let c = Connection::new(&db)?;
        let fts = fts_extension();
        if let Some(ext) = &fts {
            c.query(&format!("LOAD EXTENSION '{ext}'"))?;
        }
        let open_ms = ms(start);
        let first = Instant::now();
        let mut p = c.prepare("MATCH (a:Note)-[:Link]->(b:Note) WHERE b.id = $x RETURN count(a)")?;
        c.execute(&mut p, vec![("x", Value::Int64(inputs[0].0))])?.count();
        let first_ms = ms(first);
        let run = |q: &str, params: Vec<(&str, Value)>| -> Res<usize> {
            let mut p = c.prepare(q)?;
            Ok(c.execute(&mut p, params)?.count())
        };
        let mut results = Vec::new();
        results.push(time_query("backlinks", |i| {
            run("MATCH (a:Note)-[l:Link]->(b:Note) WHERE b.id = $x RETURN a.id, l.rel, a.title",
                vec![("x", Value::Int64(inputs[i].0))])
        }));
        results.push(time_query("two_hop", |i| {
            run("MATCH (a:Note)-[:Link]->(:Note)-[:Link]->(c:Note) WHERE a.id = $x RETURN DISTINCT c.id",
                vec![("x", Value::Int64(inputs[i].0))])
        }));
        results.push(time_query("typed_filter", |i| {
            run("MATCH (n:Note)-[:Link]->(:Note)-[:HasTag]->(t:Tag) WHERE t.id = $t AND n.type = 'Book' AND n.status = 'reading' RETURN DISTINCT n.id",
                vec![("t", Value::Int64(inputs[i].2))])
        }));
        results.push(time_query("shortest_path_4", |i| {
            run("MATCH p = (a:Note)-[:Link* SHORTEST 1..4]->(b:Note) WHERE a.id = $x AND b.id = $y RETURN length(p)",
                vec![("x", Value::Int64(inputs[i].0)), ("y", Value::Int64(inputs[i].1))])
        }));
        if fts.is_some() {
            results.push(time_query("full_text", |i| {
                run("CALL QUERY_FTS_INDEX('Note', 'note_fts', $q) RETURN node.id, score ORDER BY score DESC LIMIT 20",
                    vec![("q", Value::String(inputs[i].3.clone()))])
            }));
        } else {
            results.push((
                "full_text".into(),
                json!({"error": "not tested: no locally built fts extension (LBUG_FTS_EXT unset)"}),
            ));
        }
        let mut next_id = NOTES + 1;
        results.push(time_query("write_note_and_4_links", |i| {
            c.query("BEGIN TRANSACTION")?;
            run("CREATE (:Note {id: $n, type: 'Idea', title: 'new note', year: 2026, status: 'draft', body: 'body'})",
                vec![("n", Value::Int64(next_id))])?;
            for k in 0..4 {
                run("MATCH (a:Note), (b:Note) WHERE a.id = $n AND b.id = $d CREATE (a)-[:Link {rel: 'mentions'}]->(b)",
                    vec![("n", Value::Int64(next_id)), ("d", Value::Int64(inputs[(i + k) % SAMPLES].0))])?;
            }
            c.query("COMMIT")?;
            next_id += 1;
            Ok(1)
        }));
        drop(c);
        drop(db);
        report("ladybug", open_ms, first_ms, results, dir);
        Ok(())
    }
}

// ---------------------------------------------------------------- Grafeo

#[cfg(feature = "graph-grafeo")]
mod grafeo_db {
    use super::*;
    use grafeo::{GrafeoDB, Value};
    use std::collections::HashMap;

    pub fn build(dir: &Path) -> Res<()> {
        let g = graph();
        let start = Instant::now();
        let db = GrafeoDB::open(dir.join("graph.grafeo"))?;
        let mut ids = Vec::with_capacity(g.notes.len());
        for n in &g.notes {
            ids.push(db.create_node_with_props(
                &["Note"],
                [
                    ("id", Value::from(n.id)),
                    ("type", Value::from(n.kind)),
                    ("title", Value::from(n.title.as_str())),
                    ("year", Value::from(n.year)),
                    ("status", Value::from(n.status)),
                    ("body", Value::from(n.body.as_str())),
                ],
            )?);
        }
        let tag_ids = (0..TAGS)
            .map(|t| db.create_node_with_props(&["Tag"], [("id", Value::from(t))]))
            .collect::<Result<Vec<_>, _>>()?;
        for (s, d, r) in &g.links {
            db.create_edge_with_props(ids[*s as usize], ids[*d as usize], "Link", [("rel", Value::from(*r))])?;
        }
        for (n, t) in &g.tags {
            db.create_edge(ids[*n as usize], tag_ids[*t as usize], "HasTag")?;
        }
        db.create_property_index("id")?;
        db.create_text_index("Note", "body")?;
        db.close()?;
        emit(json!({"axis": "graph", "engine": "grafeo", "phase": "build", "load_ms": ms(start),
                    "disk_bytes": disk_bytes(dir)}));
        Ok(())
    }

    pub fn query(dir: &Path) -> Res<()> {
        let inputs = inputs();
        let start = Instant::now();
        let db = GrafeoDB::open(dir.join("graph.grafeo"))?;
        let open_ms = ms(start);
        let run = |q: &str, params: Vec<(&str, Value)>| -> Res<usize> {
            let params: HashMap<String, Value> = params.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            Ok(db.execute_with_params(q, params)?.row_count())
        };
        let first = Instant::now();
        run("MATCH (a:Note)-[:Link]->(b:Note) WHERE b.id = $x RETURN count(a)", vec![("x", Value::from(inputs[0].0))])?;
        let first_ms = ms(first);
        let mut results = Vec::new();
        results.push(time_query("backlinks", |i| {
            run("MATCH (a:Note)-[l:Link]->(b:Note) WHERE b.id = $x RETURN a.id, l.rel, a.title",
                vec![("x", Value::from(inputs[i].0))])
        }));
        results.push(time_query("two_hop", |i| {
            run("MATCH (a:Note)-[:Link]->(:Note)-[:Link]->(c:Note) WHERE a.id = $x RETURN DISTINCT c.id",
                vec![("x", Value::from(inputs[i].0))])
        }));
        results.push(time_query("typed_filter", |i| {
            run("MATCH (n:Note)-[:Link]->(:Note)-[:HasTag]->(t:Tag) WHERE t.id = $t AND n.type = 'Book' AND n.status = 'reading' RETURN DISTINCT n.id",
                vec![("t", Value::from(inputs[i].2))])
        }));
        results.push(time_query("shortest_path_4", |i| {
            run("MATCH p = ANY SHORTEST (a:Note)-[:Link]->{1,4}(b:Note) WHERE a.id = $x AND b.id = $y RETURN length(p)",
                vec![("x", Value::from(inputs[i].0)), ("y", Value::from(inputs[i].1))])
        }));
        results.push(time_query("full_text", |i| Ok(db.text_search("Note", "body", &inputs[i].3, 20, None)?.len())));
        let mut next_id = NOTES + 1;
        results.push(time_query("write_note_and_4_links", |i| {
            let n = db.create_node_with_props(
                &["Note"],
                [
                    ("id", Value::from(next_id)),
                    ("type", Value::from("Idea")),
                    ("title", Value::from("new note")),
                    ("year", Value::from(2026i64)),
                    ("status", Value::from("draft")),
                    ("body", Value::from("body")),
                ],
            )?;
            for k in 0..4 {
                let target = inputs[(i + k) % SAMPLES].0;
                run("MATCH (a:Note), (b:Note) WHERE a.id = $n AND b.id = $d INSERT (a)-[:Link {rel: 'mentions'}]->(b)",
                    vec![("n", Value::from(next_id)), ("d", Value::from(target))])?;
            }
            let _ = n;
            next_id += 1;
            Ok(1)
        }));
        db.close()?;
        report("grafeo", open_ms, first_ms, results, dir);
        Ok(())
    }
}

pub fn run(engine: &str, phase: &str, dir: &Path) -> Res<()> {
    std::fs::create_dir_all(dir)?;
    match (engine, phase) {
        #[cfg(feature = "graph-sqlite")]
        ("sqlite", "build") => sqlite::build(dir),
        #[cfg(feature = "graph-sqlite")]
        ("sqlite", "query") => sqlite::query(dir),
        #[cfg(feature = "graph-lbug")]
        ("ladybug", "build") => ladybug::build(dir),
        #[cfg(feature = "graph-lbug")]
        ("ladybug", "query") => ladybug::query(dir),
        #[cfg(feature = "graph-grafeo")]
        ("grafeo", "build") => grafeo_db::build(dir),
        #[cfg(feature = "graph-grafeo")]
        ("grafeo", "query") => grafeo_db::query(dir),
        _ => Err(format!("unknown or not built: {engine} {phase}").into()),
    }
}
