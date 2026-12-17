//! Truth-and-merge axis: a 150,000-word manuscript written over 600 days.
//!
//! The same edit script drives every engine: sentences typed word by word (one commit per
//! sentence), deletions, revisions of earlier chapters, a sentinel sentence typed on day 100 and
//! deleted on day 101, a second device forked on day 560 that edits offline, and a trim point on
//! day 570 (keep the last 30 days of edit history).

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use serde_json::json;

use crate::{Res, Rng, bytes_contain, disk_bytes, emit, ms, pct, word};

const DAYS: u32 = 600;
const CHAPTERS: usize = 30;
const FORK_DAY: u32 = 560;
const TRIM_DAY: u32 = 570;
const SENTINEL: &str = "ZQXSENTINELZQX ";
const OFFLINE: &str = "OFFLINEB";

#[derive(Clone, Debug)]
pub enum Op {
    Ins { ch: usize, pos: usize, s: String },
    Del { ch: usize, pos: usize, len: usize },
    Commit,
    Day(u32),
    Fork,
    TrimPoint,
}

/// Deletions per writing day: 5 by default; `BAKEOFF_DELS` raises it for a revision-heavy writer.
fn deletions_per_day() -> usize {
    std::env::var("BAKEOFF_DELS").ok().and_then(|v| v.parse().ok()).unwrap_or(5)
}

/// The main device's script and the offline device's script (applied after the fork).
pub fn script() -> (Vec<Op>, Vec<Op>) {
    let mut rng = Rng::new(36_037);
    let mut lens = vec![0usize; CHAPTERS];
    let mut ops = Vec::new();
    let mut offline = Vec::new();
    let mut sentinel_at = None;
    for day in 0..DAYS {
        ops.push(Op::Day(day));
        if day == FORK_DAY {
            ops.push(Op::Fork);
            // The other device appends 20 sentences to the last chapter, offline.
            let mut pos = lens[CHAPTERS - 1];
            for _ in 0..20 {
                for w in std::iter::once(OFFLINE).chain((0..14).map(|_| word(&mut rng))) {
                    let s = format!("{w} ");
                    offline.push(Op::Ins { ch: CHAPTERS - 1, pos, s: s.clone() });
                    pos += s.len();
                }
                offline.push(Op::Commit);
            }
        }
        if day == TRIM_DAY {
            ops.push(Op::TrimPoint);
        }
        if let Some((ch, pos)) = sentinel_at.take() {
            ops.push(Op::Del { ch, pos, len: SENTINEL.len() });
            ops.push(Op::Commit);
            lens[ch] -= SENTINEL.len();
        }
        let base = ((day / 20) as usize).min(CHAPTERS - 1);
        for _ in 0..24 {
            let ch = if rng.chance(15) { rng.below(base as u64 + 1) as usize } else { base };
            let mut pos = if rng.chance(75) { lens[ch] } else { rng.below(lens[ch] as u64 + 1) as usize };
            for _ in 0..15 {
                let s = format!("{} ", word(&mut rng));
                lens[ch] += s.len();
                ops.push(Op::Ins { ch, pos, s: s.clone() });
                pos += s.len();
            }
            ops.push(Op::Commit);
        }
        for _ in 0..deletions_per_day() {
            let ch = rng.below(base as u64 + 1) as usize;
            let len = 60 + rng.below(90) as usize;
            if lens[ch] > len + 200 {
                let pos = rng.below((lens[ch] - len) as u64) as usize;
                ops.push(Op::Del { ch, pos, len });
                ops.push(Op::Commit);
                lens[ch] -= len;
            }
        }
        if day == 100 {
            let ch = 5;
            ops.push(Op::Ins { ch, pos: lens[ch], s: SENTINEL.into() });
            ops.push(Op::Commit);
            sentinel_at = Some((ch, lens[ch]));
            lens[ch] += SENTINEL.len();
        }
    }
    (ops, offline)
}

/// One sentence appended to the last chapter, for the per-edit measurement.
fn edit_sentence(rng: &mut Rng, mut pos: usize) -> Vec<Op> {
    let mut ops = Vec::new();
    for _ in 0..15 {
        let s = format!("{} ", word(rng));
        ops.push(Op::Ins { ch: CHAPTERS - 1, pos, s: s.clone() });
        pos += s.len();
    }
    ops
}

trait Engine: Sized {
    fn fresh() -> Res<Self>;
    fn apply(&mut self, group: &[Op]) -> Res<()>;
    fn trim_point(&mut self);
    fn fork(&self) -> Res<Self>;
    fn full(&mut self) -> Res<Vec<u8>>;
    fn trimmed(&mut self) -> Res<Option<Vec<u8>>>;
    fn since_fork(&mut self) -> Res<Vec<u8>>;
    fn load(bytes: &[u8]) -> Res<Self>;
    fn import(&mut self, bytes: &[u8]) -> Res<()>;
    fn text(&self) -> Res<String>;
    fn chapter_len(&self, ch: usize) -> Res<usize>;
    fn incremental(&mut self) -> Res<Vec<u8>>;
}

// ---------------------------------------------------------------- Loro

struct Loro {
    doc: loro::LoroDoc,
    trim: Option<loro::Frontiers>,
    fork_vv: Option<loro::VersionVector>,
    inc_vv: loro::VersionVector,
}

impl Loro {
    fn of(doc: loro::LoroDoc) -> Self {
        let inc_vv = doc.oplog_vv();
        Loro { doc, trim: None, fork_vv: None, inc_vv }
    }
    fn t(&self, ch: usize) -> loro::LoroText {
        self.doc.get_text(format!("c{ch}"))
    }
}

impl Engine for Loro {
    fn fresh() -> Res<Self> {
        let doc = loro::LoroDoc::new();
        doc.set_peer_id(1)?;
        Ok(Loro::of(doc))
    }
    fn apply(&mut self, group: &[Op]) -> Res<()> {
        for op in group {
            match op {
                Op::Ins { ch, pos, s } => self.t(*ch).insert(*pos, s)?,
                Op::Del { ch, pos, len } => self.t(*ch).delete(*pos, *len)?,
                _ => {}
            }
        }
        self.doc.commit();
        Ok(())
    }
    fn trim_point(&mut self) {
        self.trim = Some(self.doc.oplog_frontiers());
    }
    fn fork(&self) -> Res<Self> {
        let doc = self.doc.fork();
        doc.set_peer_id(2)?;
        let mut b = Loro::of(doc);
        b.fork_vv = Some(self.doc.oplog_vv());
        Ok(b)
    }
    fn full(&mut self) -> Res<Vec<u8>> {
        Ok(self.doc.export(loro::ExportMode::Snapshot)?)
    }
    fn trimmed(&mut self) -> Res<Option<Vec<u8>>> {
        let f = self.trim.clone().ok_or("no trim point")?;
        Ok(Some(self.doc.export(loro::ExportMode::shallow_snapshot(&f))?))
    }
    fn since_fork(&mut self) -> Res<Vec<u8>> {
        let vv = self.fork_vv.clone().ok_or("not a fork")?;
        Ok(self.doc.export(loro::ExportMode::updates(&vv))?)
    }
    fn load(bytes: &[u8]) -> Res<Self> {
        let doc = loro::LoroDoc::new();
        doc.import(bytes)?;
        doc.set_peer_id(3)?;
        Ok(Loro::of(doc))
    }
    fn import(&mut self, bytes: &[u8]) -> Res<()> {
        let status = self.doc.import(bytes)?;
        if status.pending.is_some() {
            return Err(format!("import left changes pending: {:?}", status.pending).into());
        }
        Ok(())
    }
    fn text(&self) -> Res<String> {
        Ok((0..CHAPTERS).map(|c| self.t(c).to_string()).collect())
    }
    fn chapter_len(&self, ch: usize) -> Res<usize> {
        Ok(self.t(ch).len_unicode())
    }
    fn incremental(&mut self) -> Res<Vec<u8>> {
        let b = self.doc.export(loro::ExportMode::updates(&self.inc_vv))?;
        self.inc_vv = self.doc.oplog_vv();
        Ok(b)
    }
}

// ---------------------------------------------------------------- Yrs

struct Yrs<const GC: bool> {
    doc: yrs::Doc,
    fork_sv: Option<yrs::StateVector>,
    /// Each transaction's own update, as an app saving edits would take it from Yrs. A diff
    /// against a state vector instead re-sends the whole delete set every time.
    updates: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
}

impl<const GC: bool> Yrs<GC> {
    fn with_client(id: u64) -> Self {
        let options = yrs::Options { client_id: yrs::ClientID::new(id), skip_gc: !GC, ..Default::default() };
        let doc = yrs::Doc::with_options(options);
        let updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = updates.clone();
        doc.observe_update_v1("bakeoff", move |_, e| {
            if let Ok(mut u) = sink.lock() {
                u.push(e.update.clone());
            }
        })
        .expect("observe updates");
        Yrs { doc, fork_sv: None, updates }
    }
    fn t(&self, ch: usize) -> yrs::TextRef {
        self.doc.get_or_insert_text(format!("c{ch}").as_str())
    }
    fn state(&self) -> Vec<u8> {
        use yrs::{ReadTxn, Transact};
        self.doc.transact().encode_state_as_update_v1(&yrs::StateVector::default())
    }
}

impl<const GC: bool> Engine for Yrs<GC> {
    fn fresh() -> Res<Self> {
        Ok(Self::with_client(1))
    }
    fn apply(&mut self, group: &[Op]) -> Res<()> {
        use yrs::{Text, Transact};
        let texts: Vec<_> = (0..CHAPTERS).map(|c| self.t(c)).collect();
        let mut txn = self.doc.transact_mut();
        for op in group {
            match op {
                Op::Ins { ch, pos, s } => texts[*ch].insert(&mut txn, *pos as u32, s),
                Op::Del { ch, pos, len } => texts[*ch].remove_range(&mut txn, *pos as u32, *len as u32),
                _ => {}
            }
        }
        Ok(())
    }
    fn trim_point(&mut self) {}
    fn fork(&self) -> Res<Self> {
        use yrs::{ReadTxn, Transact};
        let mut b = Self::with_client(2);
        b.import(&self.state())?;
        b.fork_sv = Some(self.doc.transact().state_vector());
        Ok(b)
    }
    fn full(&mut self) -> Res<Vec<u8>> {
        Ok(self.state())
    }
    fn trimmed(&mut self) -> Res<Option<Vec<u8>>> {
        Ok(None)
    }
    fn since_fork(&mut self) -> Res<Vec<u8>> {
        use yrs::{ReadTxn, Transact};
        let sv = self.fork_sv.clone().ok_or("not a fork")?;
        Ok(self.doc.transact().encode_diff_v1(&sv))
    }
    fn load(bytes: &[u8]) -> Res<Self> {
        let mut y = Self::with_client(3);
        y.import(bytes)?;
        Ok(y)
    }
    fn import(&mut self, bytes: &[u8]) -> Res<()> {
        use yrs::updates::decoder::Decode;
        use yrs::{ReadTxn, Transact};
        for c in 0..CHAPTERS {
            self.t(c);
        }
        let update = yrs::Update::decode_v1(bytes)?;
        let mut txn = self.doc.transact_mut();
        txn.apply_update(update)?;
        if txn.store().pending_update().is_some() {
            return Err("import left changes pending".into());
        }
        Ok(())
    }
    fn text(&self) -> Res<String> {
        use yrs::{GetString, Transact};
        let texts: Vec<_> = (0..CHAPTERS).map(|c| self.t(c)).collect();
        let txn = self.doc.transact();
        Ok(texts.iter().map(|t| t.get_string(&txn)).collect())
    }
    fn chapter_len(&self, ch: usize) -> Res<usize> {
        use yrs::{Text, Transact};
        let t = self.t(ch);
        let txn = self.doc.transact();
        Ok(t.len(&txn) as usize)
    }
    fn incremental(&mut self) -> Res<Vec<u8>> {
        let parts = std::mem::take(&mut *self.updates.lock().map_err(|_| "update sink poisoned")?);
        match parts.len() {
            0 => Ok(Vec::new()),
            1 => Ok(parts.into_iter().next().unwrap_or_default()),
            _ => Ok(yrs::merge_updates_v1(parts.iter().map(Vec::as_slice))?),
        }
    }
}

// ---------------------------------------------------------------- Automerge

struct Am {
    doc: automerge::AutoCommit,
    texts: Vec<automerge::ObjId>,
    fork_heads: Option<Vec<automerge::ChangeHash>>,
}

impl Am {
    fn texts_of(doc: &automerge::AutoCommit) -> Res<Vec<automerge::ObjId>> {
        use automerge::ReadDoc;
        (0..CHAPTERS)
            .map(|c| {
                doc.get(automerge::ROOT, format!("c{c}"))?
                    .map(|(_, id)| id)
                    .ok_or_else(|| "missing chapter".into())
            })
            .collect()
    }
}

impl Engine for Am {
    fn fresh() -> Res<Self> {
        use automerge::transaction::Transactable;
        let mut doc = automerge::AutoCommit::new();
        doc.set_actor(automerge::ActorId::from(vec![1u8; 16]));
        let texts = (0..CHAPTERS)
            .map(|c| doc.put_object(automerge::ROOT, format!("c{c}"), automerge::ObjType::Text))
            .collect::<Result<Vec<_>, _>>()?;
        doc.commit();
        Ok(Am { doc, texts, fork_heads: None })
    }
    fn apply(&mut self, group: &[Op]) -> Res<()> {
        use automerge::transaction::Transactable;
        for op in group {
            match op {
                Op::Ins { ch, pos, s } => self.doc.splice_text(&self.texts[*ch], *pos, 0, s)?,
                Op::Del { ch, pos, len } => self.doc.splice_text(&self.texts[*ch], *pos, *len as isize, "")?,
                _ => {}
            }
        }
        self.doc.commit();
        Ok(())
    }
    fn trim_point(&mut self) {}
    fn fork(&self) -> Res<Self> {
        let mut doc = self.doc.clone();
        let heads = doc.get_heads();
        let mut doc = doc.fork().with_actor(automerge::ActorId::from(vec![2u8; 16]));
        let texts = Am::texts_of(&doc)?;
        doc.commit();
        Ok(Am { doc, texts, fork_heads: Some(heads) })
    }
    fn full(&mut self) -> Res<Vec<u8>> {
        Ok(self.doc.save())
    }
    fn trimmed(&mut self) -> Res<Option<Vec<u8>>> {
        Ok(None)
    }
    fn since_fork(&mut self) -> Res<Vec<u8>> {
        let heads = self.fork_heads.clone().ok_or("not a fork")?;
        Ok(self.doc.save_after(&heads))
    }
    fn load(bytes: &[u8]) -> Res<Self> {
        let mut doc = automerge::AutoCommit::load(bytes)?;
        doc.set_actor(automerge::ActorId::from(vec![3u8; 16]));
        let texts = Am::texts_of(&doc)?;
        Ok(Am { doc, texts, fork_heads: None })
    }
    fn import(&mut self, bytes: &[u8]) -> Res<()> {
        self.doc.load_incremental(bytes)?;
        Ok(())
    }
    fn text(&self) -> Res<String> {
        use automerge::ReadDoc;
        let mut out = String::new();
        for t in &self.texts {
            out.push_str(&self.doc.text(t)?);
        }
        Ok(out)
    }
    fn chapter_len(&self, ch: usize) -> Res<usize> {
        use automerge::ReadDoc;
        Ok(self.doc.length(&self.texts[ch]))
    }
    fn incremental(&mut self) -> Res<Vec<u8>> {
        Ok(self.doc.save_incremental())
    }
}

// ---------------------------------------------------------------- driver for CRDT engines

fn groups(ops: &[Op]) -> Vec<&[Op]> {
    ops.split(|op| matches!(op, Op::Commit)).filter(|g| !g.is_empty()).collect()
}

fn build<E: Engine>(name: &str, dir: &Path) -> Res<()> {
    let (ops, offline) = script();
    let start = Instant::now();
    let mut a = E::fresh()?;
    let mut b = None;
    let mut group = Vec::new();
    let mut commits = 0u64;
    for op in &ops {
        match op {
            Op::Commit => {
                a.apply(&group)?;
                group.clear();
                commits += 1;
            }
            Op::Fork => b = Some(a.fork()?),
            Op::TrimPoint => a.trim_point(),
            Op::Day(_) => {}
            other => group.push(other.clone()),
        }
    }
    let build_ms = ms(start);
    let mut b = b.ok_or("no fork")?;
    for g in groups(&offline) {
        b.apply(g)?;
    }
    let full = a.full()?;
    std::fs::write(dir.join("full.bin"), &full)?;
    let trimmed = a.trimmed()?;
    if let Some(t) = &trimmed {
        std::fs::write(dir.join("trim.bin"), t)?;
    }
    std::fs::write(dir.join("offline.bin"), b.since_fork()?)?;
    let text = a.text()?;
    emit(json!({
        "axis": "text", "engine": name, "phase": "build",
        "words": text.split_whitespace().count(), "commits": commits, "build_ms": build_ms,
        "full_bytes": full.len(), "trim_bytes": trimmed.as_ref().map(|t| t.len()),
        "sentinel_in_full": bytes_contain(&dir.join("full.bin"), SENTINEL.trim().as_bytes()),
        "sentinel_in_trim": trimmed.as_ref().map(|_| bytes_contain(&dir.join("trim.bin"), SENTINEL.trim().as_bytes())),
        "sentinel_in_text": text.contains(SENTINEL.trim()),
    }));
    Ok(())
}

fn open<E: Engine>(name: &str, dir: &Path, file: &str) -> Res<()> {
    let start = Instant::now();
    let bytes = std::fs::read(dir.join(file))?;
    let e = E::load(&bytes)?;
    let text = e.text()?;
    emit(json!({
        "axis": "text", "engine": name, "phase": format!("open-{file}"),
        "open_ms": ms(start), "chars": text.len(),
    }));
    Ok(())
}

fn merge<E: Engine>(name: &str, dir: &Path, file: &str) -> Res<()> {
    let bytes = std::fs::read(dir.join(file))?;
    let offline = std::fs::read(dir.join("offline.bin"))?;
    let mut e = E::load(&bytes)?;
    let start = Instant::now();
    let outcome = e.import(&offline);
    let merge_ms = ms(start);
    let merged = match &outcome {
        Ok(()) => e.text()?.matches(OFFLINE).count(),
        Err(_) => 0,
    };
    emit(json!({
        "axis": "text", "engine": name, "phase": format!("merge-into-{file}"),
        "ok": outcome.is_ok(), "error": outcome.err().map(|e| e.to_string()),
        "offline_sentences_present": merged, "offline_sentences_expected": 20, "merge_ms": merge_ms,
    }));
    Ok(())
}

fn edit<E: Engine>(name: &str, dir: &Path) -> Res<()> {
    let bytes = std::fs::read(dir.join("full.bin"))?;
    let mut e = E::load(&bytes)?;
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("edits.log"))?;
    let mut rng = Rng::new(7);
    let (mut times, mut sizes) = (Vec::new(), Vec::new());
    e.incremental()?; // start counting from the loaded state
    for _ in 0..50 {
        let pos = e.chapter_len(CHAPTERS - 1)?;
        let sentence = edit_sentence(&mut rng, pos);
        let start = Instant::now();
        e.apply(&sentence)?;
        let inc = e.incremental()?;
        log.write_all(&inc)?;
        log.sync_data()?;
        times.push(ms(start));
        sizes.push(inc.len() as f64);
    }
    let (p50, p95) = pct(times);
    emit(json!({
        "axis": "text", "engine": name, "phase": "edit",
        "sentence_save_p50_ms": p50, "sentence_save_p95_ms": p95,
        "bytes_per_sentence": sizes.iter().sum::<f64>() / sizes.len() as f64,
    }));
    Ok(())
}

fn dispatch<E: Engine>(name: &str, phase: &str, dir: &Path) -> Res<()> {
    if phase.ends_with("-trim") && !dir.join("trim.bin").exists() {
        // Yrs (GC drops deleted text instead) and Automerge have no history trimming.
        emit(json!({"axis": "text", "engine": name, "phase": phase,
                    "not_applicable": "this engine has no history trimming"}));
        return Ok(());
    }
    match phase {
        "build" => build::<E>(name, dir),
        "open" => open::<E>(name, dir, "full.bin"),
        "open-trim" => open::<E>(name, dir, "trim.bin"),
        "merge" => merge::<E>(name, dir, "full.bin"),
        "merge-trim" => merge::<E>(name, dir, "trim.bin"),
        "edit" => edit::<E>(name, dir),
        _ => Err(format!("unknown phase {phase}").into()),
    }
}

// ---------------------------------------------------------------- SQLite as the truth

mod sql {
    use super::*;
    use rusqlite::{Connection, params};

    fn conn(path: &Path, sync: &str) -> Res<Connection> {
        let c = Connection::open(path)?;
        c.execute_batch(&format!("PRAGMA journal_mode=WAL; PRAGMA synchronous={sync};"))?;
        Ok(c)
    }

    /// Chapters are whole rows and every commit writes a change-log row with the deleted and
    /// inserted text, so history can be shown and trimmed. No character-level merge.
    pub fn build(dir: &Path) -> Res<()> {
        let (ops, _) = script();
        let path = dir.join("book.db");
        let _ = std::fs::remove_file(&path);
        let mut c = conn(&path, "NORMAL")?;
        c.execute_batch(
            "CREATE TABLE chapter(id INTEGER PRIMARY KEY, body TEXT NOT NULL);
             CREATE TABLE changelog(seq INTEGER PRIMARY KEY, day INTEGER, ch INTEGER, pos INTEGER,
                                    deleted TEXT, inserted TEXT);
             CREATE INDEX changelog_day ON changelog(day);",
        )?;
        let mut bodies = vec![String::new(); CHAPTERS];
        for (i, b) in bodies.iter().enumerate() {
            c.execute("INSERT INTO chapter VALUES (?1, ?2)", params![i as i64, b])?;
        }
        let start = Instant::now();
        let mut day = 0u32;
        let mut group: Vec<Op> = Vec::new();
        for op in &ops {
            match op {
                Op::Day(d) => day = *d,
                Op::Commit => {
                    let tx = c.transaction()?;
                    let mut touched = Vec::new();
                    for op in &group {
                        match op {
                            Op::Ins { ch, pos, s } => {
                                bodies[*ch].insert_str(*pos, s);
                                tx.execute(
                                    "INSERT INTO changelog(day,ch,pos,deleted,inserted) VALUES (?1,?2,?3,'',?4)",
                                    params![day, *ch as i64, *pos as i64, s],
                                )?;
                                touched.push(*ch);
                            }
                            Op::Del { ch, pos, len } => {
                                let gone: String = bodies[*ch].drain(*pos..*pos + *len).collect();
                                tx.execute(
                                    "INSERT INTO changelog(day,ch,pos,deleted,inserted) VALUES (?1,?2,?3,?4,'')",
                                    params![day, *ch as i64, *pos as i64, gone],
                                )?;
                                touched.push(*ch);
                            }
                            _ => {}
                        }
                    }
                    touched.dedup();
                    for ch in touched {
                        tx.execute("UPDATE chapter SET body=?1 WHERE id=?2", params![bodies[ch], ch as i64])?;
                    }
                    tx.commit()?;
                    group.clear();
                }
                Op::Fork | Op::TrimPoint => {}
                other => group.push(other.clone()),
            }
        }
        let build_ms = ms(start);
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        drop(c);
        let trim = dir.join("trim.db");
        std::fs::copy(&path, &trim)?;
        let t = conn(&trim, "FULL")?;
        t.execute_batch(&format!(
            "PRAGMA secure_delete=ON; DELETE FROM changelog WHERE day < {TRIM_DAY}; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);"
        ))?;
        drop(t);
        let text: String = bodies.concat();
        emit(json!({
            "axis": "text", "engine": "sqlite", "phase": "build",
            "words": text.split_whitespace().count(), "build_ms": build_ms,
            "full_bytes": disk_bytes(&path), "trim_bytes": disk_bytes(&trim),
            "sentinel_in_full": bytes_contain(&path, SENTINEL.trim().as_bytes()),
            "sentinel_in_trim": bytes_contain(&trim, SENTINEL.trim().as_bytes()),
            "sentinel_in_text": text.contains(SENTINEL.trim()),
        }));
        Ok(())
    }

    pub fn open(dir: &Path, file: &str) -> Res<()> {
        let start = Instant::now();
        let c = conn(&dir.join(file), "NORMAL")?;
        let mut st = c.prepare("SELECT body FROM chapter ORDER BY id")?;
        let text: String = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        emit(json!({"axis": "text", "engine": "sqlite", "phase": format!("open-{file}"),
                    "open_ms": ms(start), "chars": text.len()}));
        Ok(())
    }

    pub fn edit(dir: &Path) -> Res<()> {
        let mut c = conn(&dir.join("book.db"), "FULL")?;
        let last = (CHAPTERS - 1) as i64;
        let mut body: String = c.query_row("SELECT body FROM chapter WHERE id=?1", [last], |r| r.get(0))?;
        let mut rng = Rng::new(7);
        let (mut times, mut sizes) = (Vec::new(), Vec::new());
        for _ in 0..50 {
            let wal_before = disk_bytes(&dir.join("book.db-wal"));
            let sentence: String = (0..15).map(|_| format!("{} ", word(&mut rng))).collect();
            let start = Instant::now();
            let tx = c.transaction()?;
            tx.execute(
                "INSERT INTO changelog(day,ch,pos,deleted,inserted) VALUES (?1,?2,?3,'',?4)",
                params![DAYS, last, body.len() as i64, sentence],
            )?;
            body.push_str(&sentence);
            tx.execute("UPDATE chapter SET body=?1 WHERE id=?2", params![body, last])?;
            tx.commit()?;
            times.push(ms(start));
            sizes.push(disk_bytes(&dir.join("book.db-wal")).saturating_sub(wal_before) as f64);
        }
        let (p50, p95) = pct(times);
        emit(json!({"axis": "text", "engine": "sqlite", "phase": "edit",
                    "sentence_save_p50_ms": p50, "sentence_save_p95_ms": p95,
                    "bytes_per_sentence": sizes.iter().sum::<f64>() / sizes.len() as f64}));
        Ok(())
    }
}

/// Loro only: what trimming does to named versions, and to a device that synced after the trim.
/// A named version is marked on day 300; history is trimmed at day 570; device C syncs on day 580,
/// goes offline and writes 20 sentences, then merges into the trimmed file.
fn loro_history(dir: &Path) -> Res<()> {
    const NAMED_DAY: u32 = 300;
    const LATE_SYNC_DAY: u32 = 580;
    const LATE: &str = "LATESYNCC";
    let (ops, _) = script();
    let mut a = Loro::fresh()?;
    let (mut named, mut named_text, mut trim_at, mut late) = (None, String::new(), None, None);
    let mut group = Vec::new();
    for op in &ops {
        match op {
            Op::Commit => {
                a.apply(&group)?;
                group.clear();
            }
            Op::Day(NAMED_DAY) => {
                named = Some(a.doc.oplog_frontiers());
                named_text = a.text()?;
            }
            Op::Day(LATE_SYNC_DAY) => {
                let c = a.doc.fork();
                c.set_peer_id(4)?;
                late = Some((c, a.doc.oplog_vv()));
            }
            Op::TrimPoint => trim_at = Some(a.doc.oplog_frontiers()),
            Op::Day(_) | Op::Fork => {}
            other => group.push(other.clone()),
        }
    }
    let (named, trim_at) = (named.ok_or("no named version")?, trim_at.ok_or("no trim point")?);
    let (c, c_vv) = late.ok_or("no late device")?;
    let ct = c.get_text(format!("c{}", CHAPTERS - 1));
    for _ in 0..20 {
        ct.insert(ct.len_unicode(), &format!("{LATE} late sentence. "))?;
        c.commit();
    }
    let late_updates = c.export(loro::ExportMode::updates(&c_vv))?;
    let full = a.doc.export(loro::ExportMode::Snapshot)?;
    let trimmed = a.doc.export(loro::ExportMode::shallow_snapshot(&trim_at))?;

    // 1. The named version from the full file (control) and from the trimmed file.
    let open_named = |bytes: &[u8]| -> Res<bool> {
        let d = loro::LoroDoc::new();
        d.import(bytes)?;
        d.checkout(&named)?;
        let t: String = (0..CHAPTERS).map(|c| d.get_text(format!("c{c}")).to_string()).collect();
        Ok(t == named_text)
    };
    let named_from_full = open_named(&full);
    let named_from_trim = open_named(&trimmed);
    // 2. Keeping a named version as its own snapshot, separate from the trimmed history.
    let kept = a.doc.export(loro::ExportMode::state_only(Some(&named)))?;
    let kept_ok = {
        let d = loro::LoroDoc::new();
        d.import(&kept)?;
        let t: String = (0..CHAPTERS).map(|c| d.get_text(format!("c{c}")).to_string()).collect();
        t == named_text
    };
    // 3. A device that synced after the trim point merges into the trimmed file.
    let d = loro::LoroDoc::new();
    d.import(&trimmed)?;
    let merged = d.import(&late_updates).map_err(|e| e.to_string()).and_then(|st| match st.pending {
        Some(p) => Err(format!("changes left pending: {p:?}")),
        None => Ok(()),
    });
    let late_present = d.get_text(format!("c{}", CHAPTERS - 1)).to_string().matches(LATE).count();
    emit(json!({
        "axis": "text", "engine": "loro", "phase": "history",
        "named_version_from_full": named_from_full.as_ref().map_err(|e| e.to_string()).copied(),
        "named_version_from_trim": named_from_trim.as_ref().map_err(|e| e.to_string()).copied(),
        "named_version_kept_separately_ok": kept_ok, "named_version_kept_bytes": kept.len(),
        "late_device_merge_into_trim_ok": merged.is_ok(),
        "late_device_merge_error": merged.err(),
        "late_sentences_present": late_present, "late_sentences_expected": 20,
    }));
    Ok(())
}

/// Loro only: trimming across devices, and what snapshots really cost.
/// A is the main device. On day 600, B takes a full copy (it synced everything). A trims at day 570,
/// C trims at day 580; each then writes 10 sentences and they sync.
fn loro_history_sync(dir: &Path) -> Res<()> {
    const TRIM_C_DAY: u32 = 580;
    let (ops, _) = script();
    let mut a = Loro::fresh()?;
    let (mut trim_a, mut trim_c) = (None, None);
    let mut group = Vec::new();
    // Per-day snapshot cost: whole manuscript vs only the chapters touched that day.
    let (mut touched, mut day_started) = (std::collections::BTreeSet::new(), false);
    let (mut whole_sum, mut changed_sum, mut writing_days) = (0u64, 0u64, 0u64);
    let mut end_of_day = |a: &Loro, touched: &mut std::collections::BTreeSet<usize>| -> Res<()> {
        if !touched.is_empty() {
            writing_days += 1;
            whole_sum += (0..CHAPTERS).map(|c| a.t(c).len_utf8() as u64).sum::<u64>();
            changed_sum += touched.iter().map(|&c| a.t(c).len_utf8() as u64).sum::<u64>();
            touched.clear();
        }
        Ok(())
    };
    for op in &ops {
        match op {
            Op::Commit => {
                a.apply(&group)?;
                group.clear();
            }
            Op::Day(d) => {
                if day_started {
                    end_of_day(&a, &mut touched)?;
                }
                day_started = true;
                if *d == TRIM_C_DAY {
                    trim_c = Some(a.doc.oplog_frontiers());
                }
            }
            Op::TrimPoint => trim_a = Some(a.doc.oplog_frontiers()),
            Op::Fork => {}
            other => {
                if let Op::Ins { ch, .. } | Op::Del { ch, .. } = other {
                    touched.insert(*ch);
                }
                group.push(other.clone());
            }
        }
    }
    end_of_day(&a, &mut touched)?;
    let (trim_a, trim_c) = (trim_a.ok_or("no trim A")?, trim_c.ok_or("no trim C")?);
    let full = a.doc.export(loro::ExportMode::Snapshot)?;
    let text = a.text()?;
    let state = a.doc.export(loro::ExportMode::state_only(None))?;
    std::fs::write(dir.join("snap-600.bin"), &state)?;
    std::fs::write(dir.join("text-600.txt"), &text)?;
    std::fs::write(dir.join("full-600.bin"), &full)?;
    let sentinel = SENTINEL.trim().as_bytes();
    let has = |b: &[u8]| b.windows(sentinel.len()).any(|w| w == sentinel);
    let load = |bytes: &[u8], peer: u64| -> Res<loro::LoroDoc> {
        let d = loro::LoroDoc::new();
        d.import(bytes)?;
        d.set_peer_id(peer)?;
        Ok(d)
    };
    let write10 = |d: &loro::LoroDoc, tag: &str| -> Res<()> {
        let t = d.get_text(format!("c{}", CHAPTERS - 1));
        for _ in 0..10 {
            t.insert(t.len_unicode(), &format!("{tag} sentence. "))?;
            d.commit();
        }
        Ok(())
    };
    let pending = |r: Result<loro::ImportStatus, loro::LoroError>| -> Result<(), String> {
        match r {
            Ok(st) if st.pending.is_none() => Ok(()),
            Ok(st) => Err(format!("pending: {:?}", st.pending)),
            Err(e) => Err(e.to_string()),
        }
    };

    // Case 1: trimmed A meets full B. B's full snapshot goes into A; A's new edits go into B.
    let a_trim = load(&a.doc.export(loro::ExportMode::shallow_snapshot(&trim_a))?, 11)?;
    let b_full = load(&full, 12)?;
    let a_before = a_trim.export(loro::ExportMode::Snapshot)?;
    write10(&a_trim, "AAFTERTRIM")?;
    write10(&b_full, "BFULLDEVICE")?;
    let b_into_a_snapshot = pending(a_trim.import(&b_full.export(loro::ExportMode::Snapshot)?));
    let b_into_a_updates = pending(a_trim.import(&b_full.export(loro::ExportMode::updates(&a_trim.oplog_vv()))?));
    let a_into_b = pending(b_full.import(&a_trim.export(loro::ExportMode::updates(&b_full.oplog_vv()))?));
    let a_after = a_trim.export(loro::ExportMode::Snapshot)?;
    let a_txt = a_trim.get_text(format!("c{}", CHAPTERS - 1)).to_string();
    let b_txt = b_full.get_text(format!("c{}", CHAPTERS - 1)).to_string();

    // Case 2: A trimmed at 570 and C trimmed at 580, each writes, then they sync both ways.
    let a2 = load(&a.doc.export(loro::ExportMode::shallow_snapshot(&trim_a))?, 21)?;
    let c2 = load(&a.doc.export(loro::ExportMode::shallow_snapshot(&trim_c))?, 22)?;
    write10(&a2, "ATRIM570")?;
    write10(&c2, "CTRIM580")?;
    let c_into_a = pending(a2.import(&c2.export(loro::ExportMode::updates(&a2.oplog_vv()))?));
    let a_into_c = pending(c2.import(&a2.export(loro::ExportMode::updates(&c2.oplog_vv()))?));
    let a2_txt: String = (0..CHAPTERS).map(|c| a2.get_text(format!("c{c}")).to_string()).collect();
    let c2_txt: String = (0..CHAPTERS).map(|c| c2.get_text(format!("c{c}")).to_string()).collect();

    emit(json!({
        "axis": "text", "engine": "loro", "phase": "history-sync",
        "deletions_per_day": deletions_per_day(),
        "words": text.split_whitespace().count(), "text_bytes": text.len(),
        "full_history_bytes": full.len(),
        "trimmed_570_bytes": a.doc.export(loro::ExportMode::shallow_snapshot(&trim_a))?.len(),
        "state_snapshot_600_bytes": state.len(),
        "writing_days": writing_days,
        "avg_daily_whole_snapshot_text_bytes": whole_sum / writing_days.max(1),
        "avg_daily_changed_chapters_text_bytes": changed_sum / writing_days.max(1),
        "case1_trimmed_a_imports_full_b_snapshot": b_into_a_snapshot,
        "case1_trimmed_a_imports_full_b_updates": b_into_a_updates,
        "case1_full_b_imports_trimmed_a_updates": a_into_b,
        "case1_a_is_shallow_after": a_trim.is_shallow(),
        "case1_a_snapshot_bytes_before_after": [a_before.len(), a_after.len()],
        "case1_a_regained_deleted_marker": has(&a_after),
        "case1_b_still_holds_deleted_marker": has(&b_full.export(loro::ExportMode::Snapshot)?),
        "case1_a_has_b_sentences": a_txt.matches("BFULLDEVICE").count(),
        "case1_b_has_a_sentences": b_txt.matches("AAFTERTRIM").count(),
        "case2_c_into_a": c_into_a, "case2_a_into_c": a_into_c,
        "case2_texts_equal": a2_txt == c2_txt,
        "case2_both_sets_present": [a2_txt.matches("ATRIM570").count(), a2_txt.matches("CTRIM580").count()],
    }));
    Ok(())
}

pub fn run(engine: &str, phase: &str, dir: &Path) -> Res<()> {
    std::fs::create_dir_all(dir)?;
    match engine {
        "loro" if phase == "history" => loro_history(dir),
        "loro" if phase == "history-sync" => loro_history_sync(dir),
        "loro" => dispatch::<Loro>(engine, phase, dir),
        "yrs-gc" => dispatch::<Yrs<true>>(engine, phase, dir),
        "yrs-keep" => dispatch::<Yrs<false>>(engine, phase, dir),
        "automerge" => dispatch::<Am>(engine, phase, dir),
        "sqlite" => match phase {
            "build" => sql::build(dir),
            "open" => sql::open(dir, "book.db"),
            "open-trim" => sql::open(dir, "trim.db"),
            "edit" => sql::edit(dir),
            "merge" | "merge-trim" => {
                emit(json!({"axis": "text", "engine": "sqlite", "phase": phase, "ok": false,
                            "error": "no character-level merge: a second device's edits become a conflict copy"}));
                Ok(())
            }
            _ => Err(format!("unknown phase {phase}").into()),
        },
        _ => Err(format!("unknown engine {engine}").into()),
    }
}
