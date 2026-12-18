//! Real editor-operation ledger and injected monotonic/civil clocks.
//! Source text is never serialized. Inter-edit activity is explicitly bounded;
//! neither a wall-clock baseline nor Git can become gross/typing-time evidence.
use crate::{
    measure::{Counts, Mutation, Origin},
    statefile::{self, Store, Validate},
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, FixedOffset, Local, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    pub mono_ms: u64,
    pub wall: DateTime<FixedOffset>,
    pub zone: Option<String>,
}
impl Moment {
    pub fn day(&self) -> String {
        self.wall.format("%Y-%m-%d").to_string()
    }
    pub fn stamp(&self) -> String {
        self.wall.to_rfc3339()
    }
    pub fn validate(&self) -> Result<()> {
        crate::journal::date(&self.day())?;
        if let Some(z) = &self.zone {
            let zone: Tz = z.parse().context("unknown IANA timezone")?;
            if self.wall.with_timezone(&zone).offset().fix() != *self.wall.offset() {
                bail!("timezone/offset mismatch");
            }
        }
        Ok(())
    }
}
use chrono::Offset;
pub trait Clock: Send {
    fn now(&self) -> Moment;
}
pub struct SystemClock {
    base: Instant,
}
impl Default for SystemClock {
    fn default() -> Self {
        Self {
            base: Instant::now(),
        }
    }
}
fn system_zone() -> Option<Tz> {
    std::env::var("TZ")
        .ok()
        .and_then(|s| s.trim_start_matches(':').parse().ok())
        .or_else(|| {
            fs::read_link("/etc/localtime").ok().and_then(|p| {
                p.to_string_lossy()
                    .split("zoneinfo/")
                    .nth(1)
                    .and_then(|s| s.parse().ok())
            })
        })
        .or_else(|| {
            fs::read_to_string("/etc/timezone")
                .ok()
                .and_then(|s| s.trim().parse().ok())
        })
}
impl Clock for SystemClock {
    fn now(&self) -> Moment {
        let wall = Local::now().fixed_offset();
        let zone = system_zone()
            .filter(|z| wall.with_timezone(z).offset().fix() == *wall.offset())
            .map(|z| z.name().into());
        Moment {
            mono_ms: self.base.elapsed().as_millis().min(u64::MAX as u128) as u64,
            wall,
            zone,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    Manuscript,
    Notes,
    Research,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Drafting,
    Revision,
    ReadThrough,
}
impl Mode {
    pub fn next(self) -> Self {
        match self {
            Self::Drafting => Self::Revision,
            Self::Revision => Self::ReadThrough,
            Self::ReadThrough => Self::Drafting,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    pub role: Role,
}
impl Validate for Source {
    fn validate(&self) -> Result<()> {
        crate::pins::source_relative(&self.path)?;
        if self.role == Role::Manuscript && !self.path.starts_with("manuscript") {
            bail!("manuscript ledger source outside manuscript");
        }
        if self.role == Role::Research && !self.path.starts_with("research") {
            bail!("research ledger source outside research");
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Activity {
    pub date: Option<String>,
    pub zone: Option<String>,
    pub span_start: String,
    pub span_end: String,
    pub milliseconds: u64,
    pub typed_pair: bool,
}
#[derive(Default)]
pub struct ActiveClock {
    last: Option<(Moment, Source, Mode, Origin)>,
}
impl ActiveClock {
    pub fn pause(&mut self) {
        self.last = None;
    }
    /// Credit only an observed pair of edits, never startup, idle tail, a long
    /// gap, another document/mode, or restored/imported text. UTC/zone changes
    /// retain monotonic duration as unassigned, not invented daily time.
    pub fn edit(
        &mut self,
        now: Moment,
        source: &Source,
        mode: Mode,
        origin: Origin,
        idle_ms: u64,
    ) -> Vec<Activity> {
        let previous = self
            .last
            .replace((now.clone(), source.clone(), mode, origin));
        let Some((old, old_source, old_mode, old_origin)) = previous else {
            return vec![];
        };
        let Some(elapsed) = now.mono_ms.checked_sub(old.mono_ms) else {
            return vec![];
        };
        if elapsed == 0
            || elapsed > idle_ms
            || old_source != *source
            || old_mode != mode
            || matches!(origin, Origin::Restore | Origin::Programmatic)
            || matches!(old_origin, Origin::Restore | Origin::Programmatic)
        {
            return vec![];
        }
        let typed = origin == Origin::Typing && old_origin == Origin::Typing;
        let activity = |date: Option<String>, ms| Activity {
            span_start: date.clone().unwrap_or_else(|| old.day().min(now.day())),
            span_end: date.clone().unwrap_or_else(|| old.day().max(now.day())),
            date,
            zone: now.zone.clone(),
            milliseconds: ms,
            typed_pair: typed,
        };
        let utc_ms = now.wall.timestamp_millis() - old.wall.timestamp_millis();
        if old.validate().is_err()
            || now.validate().is_err()
            || old.zone != now.zone
            || utc_ms <= 0
            || (utc_ms as i128 - elapsed as i128).abs() > 20
        {
            return vec![activity(None, elapsed)];
        }
        if old.day() == now.day() && old.wall.offset() == now.wall.offset() {
            return vec![activity(Some(now.day()), elapsed)];
        }
        let Some(zone) = now.zone.as_ref().and_then(|z| z.parse::<Tz>().ok()) else {
            return vec![activity(None, elapsed)];
        };
        let first = old.wall.with_timezone(&zone).date_naive();
        let last = now.wall.with_timezone(&zone).date_naive();
        if first == last {
            return vec![activity(Some(first.to_string()), elapsed)];
        }
        // Binary search the actual IANA civil-date boundary, including DST. No
        // assumption that a day lasts 24 hours or offset remains fixed overnight.
        let mut low = 0i64;
        let mut high = utc_ms;
        while low < high {
            let mid = low + (high - low) / 2;
            let Some(at) = Utc
                .timestamp_millis_opt(old.wall.timestamp_millis() + mid)
                .single()
            else {
                return vec![activity(None, elapsed)];
            };
            let date = at.with_timezone(&zone).date_naive();
            if date == first {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let split = ((low as u128 * elapsed as u128) / utc_ms as u128) as u64;
        vec![
            activity(Some(first.to_string()), split),
            activity(Some(last.to_string()), elapsed - split),
        ]
        .into_iter()
        .filter(|a| a.milliseconds > 0)
        .collect()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub date: String,
    pub zone: Option<String>,
    pub first_at: String,
    pub last_at: String,
    pub source: Source,
    pub mode: Mode,
    pub origin: Origin,
    pub counts: Counts,
    pub activity: Vec<Activity>,
}
impl Validate for Entry {
    fn validate(&self) -> Result<()> {
        crate::journal::date(&self.date)?;
        self.source.validate()?;
        if !identifier(&self.id) || self.activity.len() > 16 {
            bail!("invalid ledger identity/activity bound");
        }
        let first = DateTime::parse_from_rfc3339(&self.first_at)?;
        let last = DateTime::parse_from_rfc3339(&self.last_at)?;
        if last.format("%Y-%m-%d").to_string() != self.date
            || first.format("%Y-%m-%d").to_string() != self.date
        {
            bail!("ledger date differs from observed local date");
        }
        if let Some(z) = &self.zone {
            let _: Tz = z.parse().context("unknown IANA timezone")?;
        }
        for a in &self.activity {
            crate::journal::date(&a.span_start)?;
            crate::journal::date(&a.span_end)?;
            if a.span_start > a.span_end
                || a.date
                    .as_ref()
                    .is_some_and(|d| d != &a.span_start || d != &a.span_end)
            {
                bail!("invalid activity civil span");
            }
            if let Some(d) = &a.date {
                crate::journal::date(d)?;
            }
            if let Some(z) = &a.zone {
                let _: Tz = z.parse().context("unknown activity IANA timezone")?;
            }
            if a.milliseconds > 31_622_400_000 {
                bail!("activity exceeds yearly bound");
            }
        }
        if [
            self.counts.added,
            self.counts.removed,
            self.counts.foot_added,
            self.counts.foot_removed,
            self.counts.to_footnote,
            self.counts.from_footnote,
            self.counts.to_excluded,
            self.counts.from_excluded,
            self.counts.foot_to_excluded,
            self.counts.excluded_to_foot,
            self.counts.gaps,
        ]
        .into_iter()
        .any(|n| n > 1_000_000_000_000)
            || self.counts.operations > 1_000_000_000
            || self.counts.inserted_chars > 1_000_000_000_000
            || self.counts.deleted_chars > 1_000_000_000_000
        {
            bail!("ledger counters out of range");
        }
        Ok(())
    }
}
fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    version: u32,
    session: String,
    part: u32,
    entries: Vec<Entry>,
}
impl Validate for Part {
    fn validate(&self) -> Result<()> {
        if self.version != 1
            || !identifier(&self.session)
            || self.part == 0
            || self.entries.len() > 128
        {
            bail!("unknown/invalid ledger part; preserved");
        }
        let mut ids = BTreeSet::new();
        for e in &self.entries {
            e.validate()?;
            if !ids.insert(&e.id) || !e.id.starts_with(&format!("{}-", self.session)) {
                bail!("conflicting ledger record ID");
            }
        }
        Ok(())
    }
}

pub const FOLD_FILES: usize = 1024;
pub const FOLD_BYTES: usize = 8 * 1024 * 1024;
const ARCHIVE_DIR: &str = "archive";
const ARCHIVE_SIBLING_DIR: &str = "ledger-archive";
const FOLD_JOURNAL: &str = "fold.pending";
const FOLD_STAGING_EXT: &str = "fold";
const MAX_SCAN_FILES: usize = 16384;
const MAX_SCAN_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FoldJournal {
    originals: Vec<String>,
    folded: Vec<String>,
}
struct Pending {
    entry: Entry,
    sealed: bool,
}
pub struct Ledger {
    root: PathBuf,
    pub session: String,
    next: u64,
    pub known: Vec<Entry>,
    pending: Vec<Pending>,
    writers: BTreeMap<String, (u32, Store<Part>)>,
    pub warning: String,
    pub complete: bool,
}
impl Ledger {
    pub fn load(root: &Path) -> Self {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let session = format!(
            "s{:x}-{:x}-{:x}",
            Utc::now().timestamp_nanos_opt().unwrap_or_default(),
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        );
        let mut s = Self {
            root: fs::canonicalize(root).unwrap_or_else(|_| root.into()),
            session,
            next: 1,
            known: vec![],
            pending: vec![],
            writers: BTreeMap::new(),
            warning: String::new(),
            complete: false,
        };
        s.reload();
        s
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub fn pending_entries(&self) -> impl Iterator<Item = &Entry> {
        self.pending.iter().map(|p| &p.entry)
    }
    pub fn observe(
        &mut self,
        now: &Moment,
        source: Source,
        mode: Mode,
        mutation: Mutation,
        activity: Vec<Activity>,
    ) -> Result<()> {
        if mutation.origin == Origin::Programmatic {
            return Ok(());
        }
        now.validate()?;
        source.validate()?;
        if !mutation.counts.input() {
            return Ok(());
        }
        if let Some(p) = self.pending.last_mut().filter(|p| {
            !p.sealed
                && p.entry.date == now.day()
                && p.entry.zone == now.zone
                && p.entry.source == source
                && p.entry.mode == mode
                && p.entry.origin == mutation.origin
        }) {
            p.entry.counts.plus(mutation.counts);
            p.entry.last_at = now.stamp();
            merge_activity(&mut p.entry.activity, activity);
            return Ok(());
        }
        if self.pending.len() >= 4096 {
            bail!(
                "4096 pending operation groups; ledger not recorded; save/retry before continuing metrics"
            );
        }
        let id = format!("{}-{:x}", self.session, self.next);
        self.next = self.next.checked_add(1).context("ledger IDs exhausted")?;
        self.pending.push(Pending {
            entry: Entry {
                id,
                date: now.day(),
                zone: now.zone.clone(),
                first_at: now.stamp(),
                last_at: now.stamp(),
                source,
                mode,
                origin: mutation.origin,
                counts: mutation.counts,
                activity,
            },
            sealed: false,
        });
        Ok(())
    }
    pub fn flush(&mut self) -> Result<usize> {
        for pending in &mut self.pending {
            pending.sealed = true;
        }
        let mut written = 0;
        while let Some(entry) = self.pending.first().map(|p| p.entry.clone()) {
            if let Some(old) = self.known.iter().find(|e| e.id == entry.id) {
                if old != &entry {
                    bail!("conflicting existing operation group; all versions retained");
                }
                self.pending.remove(0);
                written += 1;
                continue;
            }
            let day = entry.date.clone();
            if !self.writers.contains_key(&day) {
                let part = 1;
                let store = self.open_part(&day, part)?;
                self.writers.insert(day.clone(), (part, store));
            }
            if self.writers[&day].1.value.entries.len() >= 128 {
                let next = self.writers[&day]
                    .0
                    .checked_add(1)
                    .context("ledger parts exhausted")?;
                let store = self.open_part(&day, next)?;
                self.writers.insert(day.clone(), (next, store));
                continue;
            }
            // Publish a bounded same-date prefix once, not a full metadata
            // rewrite/fsync for every group. Only dequeue after success. Size
            // rollover also handles long references/activity without requiring
            // exactly 128 records in every part.
            let store = &self.writers[&day].1;
            let room = 128 - store.value.entries.len();
            let mut count = self
                .pending
                .iter()
                .take(room)
                .take_while(|p| {
                    p.entry.date == day && !self.known.iter().any(|e| e.id == p.entry.id)
                })
                .count();
            let planned = loop {
                let mut next = store.value.clone();
                for p in self.pending.iter().take(count) {
                    if let Some(existing) = next.entries.iter().find(|e| e.id == p.entry.id) {
                        if existing != &p.entry {
                            bail!("conflicting operation ID; preserved");
                        }
                    } else {
                        next.entries.push(p.entry.clone());
                    }
                }
                if serde_json::to_vec_pretty(&next)?.len() < statefile::MAX_BYTES {
                    break Some(next);
                }
                if count > 1 {
                    count = count.div_ceil(2);
                    continue;
                }
                if store.value.entries.is_empty() {
                    bail!("operation group exceeds metadata size bound; pending original retained");
                }
                break None;
            };
            let Some(next) = planned else {
                let number = self.writers[&day]
                    .0
                    .checked_add(1)
                    .context("ledger parts exhausted")?;
                let store = self.open_part(&day, number)?;
                self.writers.insert(day, (number, store));
                continue;
            };
            self.writers
                .get_mut(&day)
                .context("ledger writer unavailable")?
                .1
                .update(|part| {
                    *part = next;
                    Ok(())
                })?;
            for pending in self.pending.drain(..count) {
                self.known.push(pending.entry);
            }
            written += count;
        }
        if self.complete {
            self.warning.clear();
        }
        Ok(written)
    }
    fn open_part(&self, day: &str, number: u32) -> Result<Store<Part>> {
        crate::journal::date(day)?;
        let relative = PathBuf::from(format!(
            ".grimoire/writingdeck/ledger/{day}/{}-{number:06}.json",
            self.session
        ));
        let store = Store::load(
            &self.root,
            &relative,
            Part {
                version: 1,
                session: self.session.clone(),
                part: number,
                entries: vec![],
            },
        )?;
        if store.value.session != self.session
            || store.value.part != number
            || store.value.entries.iter().any(|e| e.date != day)
        {
            bail!("ledger path/identity mismatch; preserved");
        }
        Ok(store)
    }
    pub fn reload(&mut self) {
        self.writers.clear();
        let today = Local::now().format("%Y-%m-%d").to_string();
        if let Err(e) = self.fold_if_needed(&today) {
            self.complete = false;
            self.warning = format!("Ledger unavailable/incomplete: {e:#}; originals preserved");
            return;
        }
        match self.read_all() {
            Ok(entries) => {
                self.known = entries;
                self.complete = true;
                self.warning.clear();
            }
            Err(e) => {
                self.complete = false;
                self.warning = format!("Ledger unavailable/incomplete: {e:#}; originals preserved");
            }
        }
    }
    /// Fold sealed days strictly before `today` into fewer parts in the existing v1
    /// `Part` format once active files or bytes reach the threshold, archiving originals
    /// under `.grimoire/writingdeck/ledger-archive/<day>/`.
    pub fn fold_if_needed(&mut self, today: &str) -> Result<bool> {
        let Some(root) = self.ledger_dir()? else {
            return Ok(false);
        };
        let mut recovered = false;
        let mut files = 0usize;
        let mut total_bytes = 0usize;
        let mut days = Vec::new();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ARCHIVE_DIR {
                if entry.file_type()?.is_symlink() || !entry.file_type()?.is_dir() {
                    bail!("invalid ledger archive directory");
                }
                continue;
            }
            if crate::journal::date(&name).is_err()
                || entry.file_type()?.is_symlink()
                || !entry.file_type()?.is_dir()
            {
                continue;
            }
            let day_path = entry.path();
            if day_path.join(FOLD_JOURNAL).exists() {
                recover_pending_fold(&root, &day_path, &name)?;
                recovered = true;
            }
            let mut day_files = 0usize;
            for file in fs::read_dir(&day_path)? {
                let file = file?;
                if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                files += 1;
                day_files += 1;
                total_bytes = total_bytes.saturating_add(file.metadata()?.len() as usize);
            }
            if name.as_str() < today && day_files > 1 {
                days.push(name);
            }
        }
        if files < FOLD_FILES && total_bytes < FOLD_BYTES {
            return Ok(recovered);
        }
        days.sort();
        let mut folded_any = recovered;
        for day in days {
            if self.fold_day(&root, &day)? {
                folded_any = true;
            }
        }
        Ok(folded_any)
    }
    /// Fold all sealed days strictly before `today` regardless of threshold.
    /// Returns true if any day was folded or recovered.
    pub fn fold_old_parts(&mut self, today: &str) -> Result<bool> {
        crate::journal::date(today)?;
        let Some(root) = self.ledger_dir()? else {
            return Ok(false);
        };
        let mut days = Vec::new();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ARCHIVE_DIR {
                if entry.file_type()?.is_symlink() || !entry.file_type()?.is_dir() {
                    bail!("invalid ledger archive directory");
                }
                continue;
            }
            if crate::journal::date(&name).is_err()
                || entry.file_type()?.is_symlink()
                || !entry.file_type()?.is_dir()
            {
                continue;
            }
            if name.as_str() < today {
                days.push(name);
            }
        }
        days.sort();
        let mut folded_any = false;
        for day in days {
            if self.fold_day(&root, &day)? {
                folded_any = true;
            }
        }
        Ok(folded_any)
    }
    fn fold_day(&self, ledger_root: &Path, day: &str) -> Result<bool> {
        let day_path = ledger_root.join(day);
        if day_path.join(FOLD_JOURNAL).exists() {
            recover_pending_fold(ledger_root, &day_path, day)?;
            return Ok(true);
        }
        let mut originals: Vec<String> = Vec::new();
        for file in fs::read_dir(&day_path)? {
            let file = file?;
            if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if file.file_type()?.is_symlink() || !file.file_type()?.is_file() {
                bail!("invalid ledger part file");
            }
            originals.push(file.file_name().to_string_lossy().to_string());
        }
        if originals.len() <= 1 {
            return Ok(false);
        }
        originals.sort();
        let mut merged: Vec<Entry> = Vec::new();
        let mut seen_ids = BTreeSet::new();
        for name in &originals {
            let relative = PathBuf::from(format!(".grimoire/writingdeck/ledger/{day}/{name}"));
            let bytes = statefile::read(&self.root, &relative)?
                .context("ledger part disappeared while folding")?;
            let part: Part = serde_json::from_slice(&bytes)?;
            part.validate()?;
            let expected = format!("{}-{:06}.json", part.session, part.part);
            if *name != expected {
                bail!("ledger filename/receipt mismatch");
            }
            for entry in part.entries {
                if entry.date != day || !seen_ids.insert(entry.id.clone()) {
                    bail!("ledger dates or IDs conflict; no total guessed");
                }
                push_merged_entry(&mut merged, entry);
            }
        }
        // Choose a unique session prefix for the folded parts that doesn't collide
        // with any existing file in the day directory or archive.
        let fold_session = unique_fold_session(ledger_root, &day_path, day);
        let mut parts: Vec<(String, Part)> = Vec::new();
        let mut current: Vec<Entry> = Vec::new();
        let mut part_no = 1u32;
        let mut seq = 1u64;
        for mut entry in merged {
            entry.id = format!("{fold_session}-{seq:x}");
            seq = seq.checked_add(1).context("folded ledger IDs exhausted")?;
            entry.validate()?;
            current.push(entry);
            let candidate = Part {
                version: 1,
                session: fold_session.clone(),
                part: part_no,
                entries: current.clone(),
            };
            let fits = current.len() <= 128
                && serde_json::to_vec_pretty(&candidate)?.len() < statefile::MAX_BYTES;
            if !fits {
                let last = current.pop().context("empty folded part")?;
                if current.is_empty() {
                    bail!("single ledger entry exceeds metadata size bound while folding");
                }
                let sealed = Part {
                    version: 1,
                    session: fold_session.clone(),
                    part: part_no,
                    entries: std::mem::take(&mut current),
                };
                parts.push((format!("{fold_session}-{part_no:06}.json"), sealed));
                part_no = part_no
                    .checked_add(1)
                    .context("folded ledger parts exhausted")?;
                current.push(last);
            }
        }
        if !current.is_empty() {
            parts.push((
                format!("{fold_session}-{part_no:06}.json"),
                Part {
                    version: 1,
                    session: fold_session.clone(),
                    part: part_no,
                    entries: current,
                },
            ));
        }
        // Only commit if folding actually reduces the number of files.
        if parts.len() >= originals.len() {
            return Ok(false);
        }
        let folded_names: Vec<String> = parts.iter().map(|(name, _)| name.clone()).collect();
        // Step 1: Write all folded parts to staging files (.json.fold) and fsync them.
        for (name, part) in &parts {
            part.validate()?;
            let bytes = serde_json::to_vec_pretty(part)?;
            let staging = day_path.join(format!("{name}.{FOLD_STAGING_EXT}"));
            write_synced(&staging, &bytes)?;
        }
        // Step 2: Persist the fold journal (non-.json) and fsync the day dir.
        let journal = FoldJournal {
            originals: originals.clone(),
            folded: folded_names.clone(),
        };
        let journal_path = day_path.join(FOLD_JOURNAL);
        write_synced(&journal_path, &serde_json::to_vec_pretty(&journal)?)?;
        fsync_dir(&day_path)?;
        // Step 3: Move originals into ledger-archive/<day>/ beside ledger/ (never deleting them).
        let archive_day = archive_dir(ledger_root).join(day);
        fs::create_dir_all(&archive_day)?;
        for name in &originals {
            let from = day_path.join(name);
            let to = unique_archive_dest(&archive_day, name);
            if from.exists() {
                fs::rename(&from, &to)?;
            }
        }
        fsync_dir(&archive_day)?;
        fsync_dir(&day_path)?;
        // Step 4: Rename staged folded parts into place (.json).
        for name in &folded_names {
            let staging = day_path.join(format!("{name}.{FOLD_STAGING_EXT}"));
            let final_path = day_path.join(name);
            if staging.exists() {
                fs::rename(&staging, &final_path)?;
            }
        }
        fsync_dir(&day_path)?;
        // Step 5: Remove the pending journal marker.
        if journal_path.exists() {
            fs::remove_file(&journal_path)?;
            fsync_dir(&day_path)?;
        }
        Ok(true)
    }
    fn ledger_dir(&self) -> Result<Option<PathBuf>> {
        let probe = statefile::checked(
            &self.root,
            Path::new(".grimoire/writingdeck/ledger/probe.json"),
        )?;
        let root = probe.parent().context("missing ledger directory")?;
        if !root.exists() {
            return Ok(None);
        }
        Ok(Some(root.to_path_buf()))
    }
    fn read_all(&self) -> Result<Vec<Entry>> {
        let Some(root) = self.ledger_dir()? else {
            return Ok(vec![]);
        };
        let mut out = Vec::new();
        let mut ids = BTreeSet::new();
        let mut files = 0;
        let mut total_bytes = 0;
        for (day_count, day) in fs::read_dir(&root)?.enumerate() {
            if day_count >= MAX_SCAN_FILES {
                bail!("ledger date directory bound exceeded; history unavailable, not zero");
            }
            let day = day?;
            let name = day.file_name().to_string_lossy().to_string();
            if name == ARCHIVE_DIR {
                if day.file_type()?.is_symlink() || !day.file_type()?.is_dir() {
                    bail!("invalid ledger archive directory");
                }
                continue;
            }
            if crate::journal::date(&name).is_err() {
                if day.file_type()?.is_dir()
                    || day.file_type()?.is_symlink()
                    || day.path().extension().is_some_and(|e| e == "json")
                {
                    bail!(
                        "unrecognized ledger entry; originals preserved; no complete total assumed"
                    );
                }
                continue;
            }
            if day.file_type()?.is_symlink() || !day.file_type()?.is_dir() {
                bail!("invalid ledger date directory");
            }
            let day_path = day.path();
            // If a fold was interrupted, read consistently from either the intact
            // originals or the staged/committed folded parts, never both and never neither.
            let journal_path = day_path.join(FOLD_JOURNAL);
            let mut to_read: Vec<(String, PathBuf)> = Vec::new();
            if journal_path.exists() {
                let journal: FoldJournal = serde_json::from_slice(&fs::read(&journal_path)?)?;
                let all_originals_present =
                    journal.originals.iter().all(|n| day_path.join(n).exists());
                if all_originals_present {
                    for orig in &journal.originals {
                        to_read.push((orig.clone(), day_path.join(orig)));
                    }
                } else {
                    for folded in &journal.folded {
                        let committed = day_path.join(folded);
                        let staging = day_path.join(format!("{folded}.{FOLD_STAGING_EXT}"));
                        if committed.exists() {
                            to_read.push((folded.clone(), committed));
                        } else if staging.exists() {
                            to_read.push((folded.clone(), staging));
                        } else {
                            bail!("interrupted ledger fold missing part {folded}");
                        }
                    }
                }
                // Include any unrelated parts that were not part of the interrupted fold.
                let orig_set: BTreeSet<&str> =
                    journal.originals.iter().map(String::as_str).collect();
                let fold_set: BTreeSet<&str> = journal.folded.iter().map(String::as_str).collect();
                for file in fs::read_dir(&day_path)? {
                    let file = file?;
                    let fname = file.file_name().to_string_lossy().to_string();
                    if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                        continue;
                    }
                    if !orig_set.contains(fname.as_str()) && !fold_set.contains(fname.as_str()) {
                        to_read.push((fname, file.path()));
                    }
                }
            } else {
                for file in fs::read_dir(&day_path)? {
                    let file = file?;
                    files += 1;
                    if files > MAX_SCAN_FILES {
                        bail!(
                            "ledger history exceeds bounded scan; narrow/archive with originals retained"
                        );
                    }
                    if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                        continue;
                    }
                    to_read.push((file.file_name().to_string_lossy().to_string(), file.path()));
                }
            }
            for (expected_name, path) in to_read {
                let relative = path.strip_prefix(&self.root)?.to_path_buf();
                let bytes =
                    statefile::read(&self.root, &relative)?.context("ledger part disappeared")?;
                total_bytes += bytes.len();
                if total_bytes > MAX_SCAN_BYTES {
                    bail!("ledger history exceeds 64 MiB scan");
                }
                let part: Part = serde_json::from_slice(&bytes)?;
                part.validate()?;
                let expected = format!("{}-{:06}.json", part.session, part.part);
                if expected_name != expected {
                    bail!("ledger filename/receipt mismatch");
                }
                for entry in part.entries {
                    if entry.date != name || !ids.insert(entry.id.clone()) {
                        bail!("ledger dates or IDs conflict; no total guessed");
                    }
                    out.push(entry);
                }
            }
        }
        Ok(out)
    }
}

fn recover_pending_fold(ledger_root: &Path, day_path: &Path, day: &str) -> Result<()> {
    let journal_path = day_path.join(FOLD_JOURNAL);
    let journal: FoldJournal = serde_json::from_slice(&fs::read(&journal_path)?)?;
    let all_originals_present = journal.originals.iter().all(|n| day_path.join(n).exists());
    if all_originals_present {
        for folded in &journal.folded {
            let staging = day_path.join(format!("{folded}.{FOLD_STAGING_EXT}"));
            if staging.exists() {
                fs::remove_file(&staging)?;
            }
        }
        fs::remove_file(&journal_path)?;
        fsync_dir(day_path)?;
        return Ok(());
    }
    let archive_day = archive_dir(ledger_root).join(day);
    fs::create_dir_all(&archive_day)?;
    for name in &journal.originals {
        let from = day_path.join(name);
        if from.exists() {
            let to = unique_archive_dest(&archive_day, name);
            fs::rename(&from, &to)?;
        }
    }
    fsync_dir(&archive_day)?;
    for name in &journal.folded {
        let staging = day_path.join(format!("{name}.{FOLD_STAGING_EXT}"));
        let final_path = day_path.join(name);
        if staging.exists() && !final_path.exists() {
            fs::rename(&staging, &final_path)?;
        }
    }
    fs::remove_file(&journal_path)?;
    fsync_dir(day_path)?;
    Ok(())
}

fn unique_fold_session(ledger_root: &Path, day_path: &Path, day: &str) -> String {
    static FOLD_SERIAL: AtomicU64 = AtomicU64::new(0);
    let archive_day = archive_dir(ledger_root).join(day);
    loop {
        let candidate = format!(
            "f{:x}-{:x}-{:x}",
            Utc::now().timestamp_nanos_opt().unwrap_or_default(),
            std::process::id(),
            FOLD_SERIAL.fetch_add(1, Ordering::Relaxed)
        );
        let part_name = format!("{candidate}-000001.json");
        if !day_path.join(&part_name).exists() && !archive_day.join(&part_name).exists() {
            return candidate;
        }
    }
}

fn archive_dir(ledger_root: &Path) -> PathBuf {
    ledger_root
        .parent()
        .unwrap_or(ledger_root)
        .join(ARCHIVE_SIBLING_DIR)
}

fn unique_archive_dest(archive_day: &Path, name: &str) -> PathBuf {
    let dest = archive_day.join(name);
    if !dest.exists() {
        return dest;
    }
    for n in 2.. {
        let alt = archive_day.join(format!("{name}.{n}"));
        if !alt.exists() {
            return alt;
        }
    }
    unreachable!("exhausted archive filename suffixes")
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

fn fsync_dir(dir: &Path) -> Result<()> {
    let f = fs::File::open(dir)?;
    f.sync_all()?;
    Ok(())
}

fn push_merged_entry(merged: &mut Vec<Entry>, entry: Entry) {
    if let Some(target) = merged.iter_mut().find(|existing| {
        existing.date == entry.date
            && existing.zone == entry.zone
            && existing.source == entry.source
            && existing.mode == entry.mode
            && existing.origin == entry.origin
            && can_merge_counts(&existing.counts, &entry.counts)
            && can_merge_activity(&existing.activity, &entry.activity)
    }) {
        target.counts.plus(entry.counts);
        merge_activity(&mut target.activity, entry.activity);
        if let (Ok(old_first), Ok(new_first)) = (
            DateTime::parse_from_rfc3339(&target.first_at),
            DateTime::parse_from_rfc3339(&entry.first_at),
        ) && new_first < old_first
        {
            target.first_at = entry.first_at;
        }
        if let (Ok(old_last), Ok(new_last)) = (
            DateTime::parse_from_rfc3339(&target.last_at),
            DateTime::parse_from_rfc3339(&entry.last_at),
        ) && new_last > old_last
        {
            target.last_at = entry.last_at;
        }
    } else {
        merged.push(entry);
    }
}

fn can_merge_counts(a: &Counts, b: &Counts) -> bool {
    const MAX_COUNT: u64 = 1_000_000_000_000;
    const MAX_OPS: u64 = 1_000_000_000;
    [
        (a.added, b.added),
        (a.removed, b.removed),
        (a.foot_added, b.foot_added),
        (a.foot_removed, b.foot_removed),
        (a.to_footnote, b.to_footnote),
        (a.from_footnote, b.from_footnote),
        (a.to_excluded, b.to_excluded),
        (a.from_excluded, b.from_excluded),
        (a.foot_to_excluded, b.foot_to_excluded),
        (a.excluded_to_foot, b.excluded_to_foot),
        (a.gaps, b.gaps),
        (a.inserted_chars, b.inserted_chars),
        (a.deleted_chars, b.deleted_chars),
    ]
    .into_iter()
    .all(|(x, y)| x.checked_add(y).is_some_and(|sum| sum <= MAX_COUNT))
        && a.operations
            .checked_add(b.operations)
            .is_some_and(|sum| sum <= MAX_OPS)
}

fn can_merge_activity(target: &[Activity], more: &[Activity]) -> bool {
    const MAX_MS: u64 = 31_622_400_000;
    let mut simulated = target.to_vec();
    for a in more {
        if let Some(old) = simulated.iter_mut().find(|b| {
            b.date == a.date
                && b.zone == a.zone
                && b.typed_pair == a.typed_pair
                && b.span_start == a.span_start
                && b.span_end == a.span_end
        }) {
            let Some(sum) = old.milliseconds.checked_add(a.milliseconds) else {
                return false;
            };
            if sum > MAX_MS {
                return false;
            }
            old.milliseconds = sum;
        } else if simulated.len() < 16 {
            simulated.push(a.clone());
        } else {
            return false;
        }
    }
    true
}
fn merge_activity(target: &mut Vec<Activity>, more: Vec<Activity>) {
    for a in more {
        if let Some(old) = target.iter_mut().find(|b| {
            b.date == a.date
                && b.zone == a.zone
                && b.typed_pair == a.typed_pair
                && b.span_start == a.span_start
                && b.span_end == a.span_end
        }) {
            old.milliseconds = old.milliseconds.saturating_add(a.milliseconds);
        } else {
            target.push(a);
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Totals {
    pub input: Counts,
    pub typed: Counts,
    pub pasted: Counts,
    pub replay: Counts,
    pub active_ms: u64,
    pub typed_pair_ms: u64,
    pub unassigned_ms: u64,
    pub revision_operations: u64,
    pub entries: u64,
}
impl Totals {
    pub fn collect<'a>(
        entries: impl Iterator<Item = &'a Entry>,
        from: &str,
        to: &str,
        role: Role,
    ) -> Self {
        let mut t = Self::default();
        for e in entries {
            if e.source.role != role {
                continue;
            }
            if e.date.as_str() >= from && e.date.as_str() <= to {
                t.entries += 1;
                match e.origin {
                    Origin::Undo | Origin::Redo | Origin::Restore => t.replay.plus(e.counts),
                    Origin::Programmatic => {}
                    _ => t.input.plus(e.counts),
                }
                if e.origin == Origin::Typing {
                    t.typed.plus(e.counts);
                }
                if e.origin == Origin::Paste {
                    t.pasted.plus(e.counts);
                }
                if e.mode == Mode::Revision
                    && !matches!(
                        e.origin,
                        Origin::Undo | Origin::Redo | Origin::Restore | Origin::Programmatic
                    )
                {
                    t.revision_operations =
                        t.revision_operations.saturating_add(e.counts.operations);
                }
            }
            for a in &e.activity {
                match &a.date {
                    Some(d) if d.as_str() >= from && d.as_str() <= to => {
                        t.active_ms = t.active_ms.saturating_add(a.milliseconds);
                        if a.typed_pair {
                            t.typed_pair_ms = t.typed_pair_ms.saturating_add(a.milliseconds);
                        }
                    }
                    None if a.span_start.as_str() <= to && a.span_end.as_str() >= from => {
                        t.unassigned_ms = t.unassigned_ms.saturating_add(a.milliseconds)
                    }
                    _ => {}
                }
            }
        }
        t
    }
    pub fn net(&self, footnotes: bool) -> i128 {
        self.input.net(footnotes) + self.replay.net(footnotes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn time(mono: u64, utc: &str, zone: &str) -> Moment {
        let z: Tz = zone.parse().unwrap();
        let at = DateTime::parse_from_rfc3339(utc)
            .unwrap()
            .with_timezone(&z)
            .fixed_offset();
        Moment {
            mono_ms: mono,
            wall: at,
            zone: Some(zone.into()),
        }
    }
    fn source() -> Source {
        Source {
            path: "manuscript/scene.md".into(),
            role: Role::Manuscript,
        }
    }
    fn count() -> Mutation {
        Mutation {
            origin: Origin::Typing,
            counts: Counts {
                added: 1,
                inserted_chars: 4,
                operations: 1,
                ..Counts::default()
            },
        }
    }
    fn root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("wd-ledger-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }
    #[test]
    fn only_observed_edit_pairs_get_time_no_startup_or_idle_tail() {
        let mut c = ActiveClock::default();
        let a = time(0, "2026-10-25T00:00:00Z", "UTC");
        let b = time(500, "2026-10-25T00:00:00.500Z", "UTC");
        assert!(
            c.edit(a, &source(), Mode::Drafting, Origin::Typing, 60_000)
                .is_empty()
        );
        assert_eq!(
            c.edit(b, &source(), Mode::Drafting, Origin::Typing, 60_000)[0].milliseconds,
            500
        );
        c.pause();
        assert!(
            c.edit(
                time(2000, "2026-10-25T00:00:02Z", "UTC"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                60_000
            )
            .is_empty()
        );
    }
    #[test]
    fn idle_document_mode_and_clock_resets_are_not_invented_time() {
        for scenario in 0..4 {
            let mut c = ActiveClock::default();
            c.edit(
                time(100, "2026-10-25T00:00:00Z", "UTC"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                1000,
            );
            let mut s = source();
            let mut mode = Mode::Drafting;
            let mono = match scenario {
                0 => 5000,
                1 => 99,
                _ => 200,
            };
            if scenario == 2 {
                s.path = "notes/other.md".into();
                s.role = Role::Notes;
            }
            if scenario == 3 {
                mode = Mode::Revision;
            }
            assert!(
                c.edit(
                    time(mono, "2026-10-25T00:00:00.100Z", "UTC"),
                    &s,
                    mode,
                    Origin::Typing,
                    1000
                )
                .is_empty()
            );
        }
    }
    #[test]
    fn civil_midnight_splits_monotonic_time_exactly() {
        let mut c = ActiveClock::default();
        c.edit(
            time(0, "2026-10-25T06:59:59Z", "America/Los_Angeles"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        let a = c.edit(
            time(2000, "2026-10-25T07:00:01Z", "America/Los_Angeles"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        assert_eq!(
            a.iter()
                .map(|a| (a.date.as_deref(), a.milliseconds))
                .collect::<Vec<_>>(),
            vec![(Some("2026-10-24"), 1000), (Some("2026-10-25"), 1000)]
        );
    }
    #[test]
    fn dst_fall_back_and_spring_forward_are_not_wall_duration() {
        for (a, b) in [
            ("2026-11-01T08:59:59Z", "2026-11-01T09:00:01Z"),
            ("2026-03-08T09:59:59Z", "2026-03-08T10:00:01Z"),
        ] {
            let mut c = ActiveClock::default();
            c.edit(
                time(0, a, "America/Los_Angeles"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                60_000,
            );
            let x = c.edit(
                time(2000, b, "America/Los_Angeles"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                60_000,
            );
            assert_eq!(x.len(), 1);
            assert_eq!(x[0].milliseconds, 2000);
            assert!(x[0].date.is_some());
        }
    }
    #[test]
    fn wall_jumps_and_zone_travel_keep_unassigned_duration_not_false_days() {
        let mut c = ActiveClock::default();
        c.edit(
            time(0, "2026-10-25T00:00:00Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        let x = c.edit(
            time(500, "2026-10-24T23:00:00Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        assert_eq!(x[0].date, None);
        assert_eq!(x[0].milliseconds, 500);
        let x = c.edit(
            time(1000, "2026-10-24T23:00:00.500Z", "Asia/Tokyo"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        assert_eq!(x[0].date, None);
    }
    #[test]
    fn paste_and_history_do_not_manufacture_exclusive_keyboard_time() {
        let mut c = ActiveClock::default();
        c.edit(
            time(0, "2026-10-25T00:00:00Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        let a = c.edit(
            time(500, "2026-10-25T00:00:00.500Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Paste,
            60_000,
        );
        assert!(!a[0].typed_pair);
        assert!(
            c.edit(
                time(1000, "2026-10-25T00:00:01Z", "UTC"),
                &source(),
                Mode::Drafting,
                Origin::Restore,
                60_000
            )
            .is_empty()
        );
    }
    #[test]
    fn ledger_writes_metadata_only_and_reopens_without_duplicating() {
        let r = root("roundtrip");
        let mut l = Ledger::load(&r);
        assert!(!r.join(".grimoire").exists());
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        assert_eq!(l.pending_count(), 1);
        assert_eq!(l.flush().unwrap(), 1);
        assert_eq!(l.flush().unwrap(), 0);
        let reopened = Ledger::load(&r);
        assert!(reopened.complete);
        assert_eq!(reopened.known, l.known);
        assert_eq!(
            Totals::collect(
                reopened.known.iter(),
                "2026-10-25",
                "2026-10-25",
                Role::Manuscript
            )
            .input
            .added,
            1
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn aggregates_are_sealed_on_failure_and_repaired_retry_keeps_both() {
        let r = root("failure");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        l.flush().unwrap();
        let file = fs::read_dir(r.join(".grimoire/writingdeck/ledger/2026-10-25"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let saved = fs::read(&file).unwrap();
        let future = b"{\"version\":999,\"preserve\":true}";
        fs::write(&file, future).unwrap();
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        assert!(l.flush().is_err());
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        assert_eq!(l.pending_count(), 2);
        assert_eq!(fs::read(&file).unwrap(), future);
        l.reload();
        assert!(!l.complete);
        fs::write(&file, &saved).unwrap();
        l.reload();
        l.flush().unwrap();
        assert_eq!(l.known.len(), 3);
        assert_eq!(Ledger::load(&r).known.len(), 3);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn non_manuscript_replay_and_typing_are_separate() {
        let r = root("roles");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        let s = Source {
            path: "notes/a.md".into(),
            role: Role::Notes,
        };
        l.observe(&t, s, Mode::Drafting, count(), vec![]).unwrap();
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        l.observe(
            &t,
            source(),
            Mode::Drafting,
            Mutation {
                origin: Origin::Undo,
                counts: count().counts.inverse(),
            },
            vec![],
        )
        .unwrap();
        l.flush().unwrap();
        let totals = Totals::collect(l.known.iter(), "2026-10-25", "2026-10-25", Role::Manuscript);
        assert_eq!(totals.input.added, 1);
        assert_eq!(totals.replay.removed, 1);
        assert_eq!(totals.net(false), 0);
        assert_eq!(totals.typed.added, 1);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn pending_groups_stay_in_memory_until_a_successful_guarded_write() {
        let r = root("pending");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        for _ in 0..1000 {
            l.observe(&t, source(), Mode::Drafting, count(), vec![])
                .unwrap();
        }
        assert!(l.known.is_empty());
        assert_eq!(l.pending_count(), 1);
        l.flush().unwrap();
        assert_eq!(l.known[0].counts.added, 1000);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn separate_sessions_do_not_share_writers_or_overwrite() {
        let r = root("sessions");
        let mut a = Ledger::load(&r);
        let mut b = Ledger::load(&r);
        assert_ne!(a.session, b.session);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        for l in [&mut a, &mut b] {
            l.observe(&t, source(), Mode::Drafting, count(), vec![])
                .unwrap();
            l.flush().unwrap();
        }
        let l = Ledger::load(&r);
        assert!(l.complete);
        assert_eq!(l.known.len(), 2);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn part_rotation_keeps_all_unique_records() {
        let r = root("rotate");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        for _ in 0..130 {
            l.observe(&t, source(), Mode::Drafting, count(), vec![])
                .unwrap();
            l.flush().unwrap();
        }
        assert_eq!(Ledger::load(&r).known.len(), 130);
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger/2026-10-25"))
                .unwrap()
                .count(),
            2
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn batched_multipart_failure_retains_the_unpublished_prefix_and_exact_retry_has_no_duplicates()
    {
        let root = std::env::temp_dir().join(format!("wd-batch-ledger-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let mut ledger = Ledger::load(&root);
        let at = Moment {
            mono_ms: 0,
            wall: DateTime::parse_from_rfc3339("2026-10-25T12:00:00+00:00").unwrap(),
            zone: Some("UTC".into()),
        };
        for i in 0..260 {
            ledger
                .observe(
                    &at,
                    Source {
                        path: format!("manuscript/scene-{i}.md").into(),
                        role: Role::Manuscript,
                    },
                    Mode::Drafting,
                    Mutation {
                        origin: Origin::Typing,
                        counts: Counts {
                            added: 1,
                            inserted_chars: 4,
                            operations: 1,
                            ..Counts::default()
                        },
                    },
                    vec![],
                )
                .unwrap();
        }
        let blocked = root.join(format!(
            ".grimoire/writingdeck/ledger/2026-10-25/{}-000002.json",
            ledger.session
        ));
        fs::create_dir_all(blocked.parent().unwrap()).unwrap();
        let future = b"{\"version\":999,\"keep\":true}";
        fs::write(&blocked, future).unwrap();
        assert!(ledger.flush().is_err());
        assert_eq!(ledger.known.len(), 128);
        assert_eq!(ledger.pending_count(), 132);
        assert_eq!(fs::read(&blocked).unwrap(), future);
        fs::remove_file(blocked).unwrap();
        assert_eq!(ledger.flush().unwrap(), 132);
        assert_eq!(ledger.pending_count(), 0);
        let loaded = Ledger::load(&root);
        assert!(loaded.complete);
        assert_eq!(loaded.known.len(), 260);
        assert_eq!(ledger.flush().unwrap(), 0);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn long_reference_activity_groups_roll_parts_by_bytes_before_the_record_limit() {
        let root = std::env::temp_dir().join(format!("wd-byte-ledger-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let mut ledger = Ledger::load(&root);
        let at = Moment {
            mono_ms: 0,
            wall: DateTime::parse_from_rfc3339("2026-10-25T12:00:00+00:00").unwrap(),
            zone: Some("UTC".into()),
        };
        let activity = Activity {
            date: Some("2026-10-25".into()),
            zone: Some("UTC".into()),
            span_start: "2026-10-25".into(),
            span_end: "2026-10-25".into(),
            milliseconds: 1,
            typed_pair: false,
        };
        for i in 0..128 {
            ledger
                .observe(
                    &at,
                    Source {
                        path: format!("manuscript/{}-{i}.md", "語".repeat(3000)).into(),
                        role: Role::Manuscript,
                    },
                    Mode::Drafting,
                    Mutation {
                        origin: Origin::Typing,
                        counts: Counts {
                            added: 1,
                            inserted_chars: 4,
                            operations: 1,
                            ..Counts::default()
                        },
                    },
                    vec![activity.clone(); 16],
                )
                .unwrap();
        }
        assert_eq!(ledger.flush().unwrap(), 128);
        let entries: Vec<_> = fs::read_dir(root.join(".grimoire/writingdeck/ledger/2026-10-25"))
            .unwrap()
            .map(|p| p.unwrap())
            .collect();
        assert!(entries.len() > 1);
        assert!(
            entries
                .iter()
                .all(|p| p.metadata().unwrap().len() <= statefile::MAX_BYTES as u64)
        );
        let loaded = Ledger::load(&root);
        assert!(loaded.complete);
        assert_eq!(loaded.known.len(), 128);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn nrisk_143_002_archive_dir_is_ignored_by_read_all() {
        let r = root("archive-ignored");
        let archive = r.join(".grimoire/writingdeck/ledger/archive/2026-10-20");
        fs::create_dir_all(&archive).unwrap();
        let l = Ledger::load(&r);
        assert!(
            l.complete,
            "expected archive dir to be ignored: {}",
            l.warning
        );
        fs::remove_dir_all(r).unwrap();
    }
    fn totals_eq(a: &Totals, b: &Totals) -> bool {
        a.input == b.input
            && a.typed == b.typed
            && a.pasted == b.pasted
            && a.replay == b.replay
            && a.active_ms == b.active_ms
            && a.typed_pair_ms == b.typed_pair_ms
            && a.unassigned_ms == b.unassigned_ms
            && a.revision_operations == b.revision_operations
            && a.net(false) == b.net(false)
            && a.net(true) == b.net(true)
    }
    fn write_part_file(root: &Path, day: &str, session: &str, part_no: u32, entries: Vec<Entry>) {
        let dir = root.join(format!(".grimoire/writingdeck/ledger/{day}"));
        fs::create_dir_all(&dir).unwrap();
        let part = Part {
            version: 1,
            session: session.to_owned(),
            part: part_no,
            entries,
        };
        part.validate().unwrap();
        let bytes = serde_json::to_vec_pretty(&part).unwrap();
        fs::write(dir.join(format!("{session}-{part_no:06}.json")), bytes).unwrap();
    }
    #[test]
    fn nrisk_143_002_fold_preserves_totals_and_archives_originals() {
        let r = root("fold-totals");
        let act = |ms| Activity {
            date: Some("2026-10-20".into()),
            zone: Some("UTC".into()),
            span_start: "2026-10-20".into(),
            span_end: "2026-10-20".into(),
            milliseconds: ms,
            typed_pair: true,
        };
        for i in 1..=3u32 {
            let session = format!("s{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: "2026-10-20".into(),
                zone: Some("UTC".into()),
                first_at: format!("2026-10-20T1{i}:00:00+00:00"),
                last_at: format!("2026-10-20T1{i}:05:00+00:00"),
                source: source(),
                mode: if i == 3 {
                    Mode::Revision
                } else {
                    Mode::Drafting
                },
                origin: if i == 2 {
                    Origin::Paste
                } else {
                    Origin::Typing
                },
                counts: Counts {
                    added: i as u64,
                    foot_added: 1,
                    inserted_chars: 10,
                    operations: 2,
                    ..Counts::default()
                },
                activity: vec![act(1000 * i as u64)],
            };
            write_part_file(&r, "2026-10-20", &session, 1, vec![entry]);
        }
        // Today's part must remain unfolded.
        let today_entry = Entry {
            id: "stoday-1".into(),
            date: "2026-10-25".into(),
            zone: Some("UTC".into()),
            first_at: "2026-10-25T09:00:00+00:00".into(),
            last_at: "2026-10-25T09:01:00+00:00".into(),
            source: source(),
            mode: Mode::Drafting,
            origin: Origin::Typing,
            counts: Counts {
                added: 7,
                operations: 1,
                ..Counts::default()
            },
            activity: vec![],
        };
        write_part_file(&r, "2026-10-25", "stoday", 1, vec![today_entry]);

        let before = Ledger::load(&r);
        assert!(before.complete);
        let t_past_before = Totals::collect(
            before.known.iter(),
            "2026-10-20",
            "2026-10-20",
            Role::Manuscript,
        );
        let t_all_before = Totals::collect(
            before.known.iter(),
            "2026-10-01",
            "2026-10-31",
            Role::Manuscript,
        );

        let mut ledger = Ledger::load(&r);
        assert!(ledger.fold_old_parts("2026-10-25").unwrap());
        ledger.reload();
        assert!(ledger.complete, "{}", ledger.warning);

        let t_past_after = Totals::collect(
            ledger.known.iter(),
            "2026-10-20",
            "2026-10-20",
            Role::Manuscript,
        );
        let t_all_after = Totals::collect(
            ledger.known.iter(),
            "2026-10-01",
            "2026-10-31",
            Role::Manuscript,
        );
        assert!(totals_eq(&t_past_before, &t_past_after));
        assert!(totals_eq(&t_all_before, &t_all_after));

        // Originals preserved in archive/; active dir reduced to 1 folded part.
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger-archive/2026-10-20"))
                .unwrap()
                .count(),
            3
        );
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger/2026-10-20"))
                .unwrap()
                .filter(|e| e
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .and_then(|s| s.to_str())
                    == Some("json"))
                .count(),
            1
        );
        // Today's directory is untouched.
        assert!(
            r.join(".grimoire/writingdeck/ledger/2026-10-25/stoday-000001.json")
                .exists()
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn nrisk_143_002_fold_keeps_ledger_loadable_past_16384_parts() {
        let r = root("fold-many-parts");
        let day = "2026-10-10";
        // Populate 1,030 part files (just over FOLD_FILES = 1,024) and confirm
        // reload automatically folds them to 1 part while keeping exact totals.
        for i in 1..=1030u32 {
            let session = format!("sp{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: "2026-10-10T10:00:00+00:00".into(),
                last_at: "2026-10-10T10:00:01+00:00".into(),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: 1,
                    inserted_chars: 4,
                    operations: 1,
                    ..Counts::default()
                },
                activity: vec![],
            };
            write_part_file(&r, day, &session, 1, vec![entry]);
        }
        let loaded = Ledger::load(&r);
        assert!(loaded.complete, "{}", loaded.warning);
        let t = Totals::collect(loaded.known.iter(), day, day, Role::Manuscript);
        assert_eq!(t.input.added, 1030);
        assert_eq!(
            fs::read_dir(r.join(format!(".grimoire/writingdeck/ledger/{day}")))
                .unwrap()
                .filter(|e| e
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .and_then(|s| s.to_str())
                    == Some("json"))
                .count(),
            1
        );
        assert_eq!(
            fs::read_dir(r.join(format!(".grimoire/writingdeck/ledger-archive/{day}")))
                .unwrap()
                .count(),
            1030
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn nrisk_143_002_fold_crash_safety_at_every_step() {
        let r = root("fold-crash");
        let day = "2026-10-20";
        let day_path = r.join(format!(".grimoire/writingdeck/ledger/{day}"));
        let archive_day = r.join(format!(".grimoire/writingdeck/ledger-archive/{day}"));
        for i in 1..=3u32 {
            let session = format!("sc{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: "2026-10-20T10:00:00+00:00".into(),
                last_at: "2026-10-20T10:01:00+00:00".into(),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: 10,
                    inserted_chars: 40,
                    operations: 1,
                    ..Counts::default()
                },
                activity: vec![],
            };
            write_part_file(&r, day, &session, 1, vec![entry]);
        }
        let originals = vec![
            "sc1-000001.json".to_owned(),
            "sc2-000001.json".to_owned(),
            "sc3-000001.json".to_owned(),
        ];
        let folded_name = "ffold-000001.json".to_owned();
        let folded_part = Part {
            version: 1,
            session: "ffold".into(),
            part: 1,
            entries: vec![Entry {
                id: "ffold-1".into(),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: "2026-10-20T10:00:00+00:00".into(),
                last_at: "2026-10-20T10:01:00+00:00".into(),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: 30,
                    inserted_chars: 120,
                    operations: 3,
                    ..Counts::default()
                },
                activity: vec![],
            }],
        };
        let folded_bytes = serde_json::to_vec_pretty(&folded_part).unwrap();
        let journal = FoldJournal {
            originals: originals.clone(),
            folded: vec![folded_name.clone()],
        };
        let journal_bytes = serde_json::to_vec_pretty(&journal).unwrap();

        // Case 1: Crash after writing staging + journal, before moving ANY original.
        fs::write(
            day_path.join(format!("{folded_name}.{FOLD_STAGING_EXT}")),
            &folded_bytes,
        )
        .unwrap();
        fs::write(day_path.join(FOLD_JOURNAL), &journal_bytes).unwrap();
        let l1 = Ledger::load(&r);
        assert!(l1.complete, "{}", l1.warning);
        assert_eq!(
            Totals::collect(l1.known.iter(), day, day, Role::Manuscript)
                .input
                .added,
            30
        );

        // Case 2: Crash mid-move (1 of 3 originals moved to archive, staging not yet renamed).
        fs::create_dir_all(&archive_day).unwrap();
        fs::write(
            day_path.join(format!("{folded_name}.{FOLD_STAGING_EXT}")),
            &folded_bytes,
        )
        .unwrap();
        fs::write(day_path.join(FOLD_JOURNAL), &journal_bytes).unwrap();
        fs::rename(
            day_path.join(&originals[0]),
            archive_day.join(&originals[0]),
        )
        .unwrap();
        let l2 = Ledger::load(&r);
        assert!(l2.complete, "{}", l2.warning);
        assert_eq!(
            Totals::collect(l2.known.iter(), day, day, Role::Manuscript)
                .input
                .added,
            30
        );
        // Recovery should have finished moving all originals and committed the folded part.
        assert!(!day_path.join(FOLD_JOURNAL).exists());
        assert!(day_path.join(&folded_name).exists());
        assert_eq!(fs::read_dir(&archive_day).unwrap().count(), 3);

        fs::remove_dir_all(r).unwrap();
    }
    /// Simulate rc35's `Ledger::read_all` loop verbatim from commit 6dc780ef.
    fn rc35_read_all(project_root: &Path) -> Result<Vec<Entry>> {
        let probe = statefile::checked(
            project_root,
            Path::new(".grimoire/writingdeck/ledger/probe.json"),
        )?;
        let root = probe.parent().context("missing ledger directory")?;
        if !root.exists() {
            return Ok(vec![]);
        }
        let mut out = Vec::new();
        let mut ids = BTreeSet::new();
        let mut files = 0;
        let mut total_bytes = 0;
        for (day_count, day) in fs::read_dir(root)?.enumerate() {
            if day_count >= 16384 {
                bail!("ledger date directory bound exceeded; history unavailable, not zero");
            }
            let day = day?;
            let name = day.file_name().to_string_lossy().to_string();
            if crate::journal::date(&name).is_err() {
                if day.file_type()?.is_dir()
                    || day.file_type()?.is_symlink()
                    || day.path().extension().is_some_and(|e| e == "json")
                {
                    bail!(
                        "unrecognized ledger entry; originals preserved; no complete total assumed"
                    );
                }
                continue;
            }
            if day.file_type()?.is_symlink() || !day.file_type()?.is_dir() {
                bail!("invalid ledger date directory");
            }
            for file in fs::read_dir(day.path())? {
                let file = file?;
                files += 1;
                if files > 16384 {
                    bail!(
                        "ledger history exceeds bounded scan; narrow/archive with originals retained"
                    );
                }
                if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let relative = file.path().strip_prefix(project_root)?.to_path_buf();
                let bytes =
                    statefile::read(project_root, &relative)?.context("ledger part disappeared")?;
                total_bytes += bytes.len();
                if total_bytes > 64 * 1024 * 1024 {
                    bail!("ledger history exceeds 64 MiB scan");
                }
                let part: Part = serde_json::from_slice(&bytes)?;
                part.validate()?;
                let expected = format!("{}-{:06}.json", part.session, part.part);
                if file.file_name().to_string_lossy() != expected {
                    bail!("ledger filename/receipt mismatch");
                }
                for entry in part.entries {
                    if entry.date != name || !ids.insert(entry.id.clone()) {
                        bail!("ledger dates or IDs conflict; no total guessed");
                    }
                    out.push(entry);
                }
            }
        }
        Ok(out)
    }
    #[test]
    fn nrisk_143_002_rc35_reads_folded_ledger_with_same_totals() {
        let r = root("rc35-compat");
        let day = "2026-10-20";
        for i in 1..=3u32 {
            let session = format!("sr{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: format!("2026-10-20T1{i}:00:00+00:00"),
                last_at: format!("2026-10-20T1{i}:05:00+00:00"),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: i as u64,
                    inserted_chars: 10,
                    operations: 2,
                    ..Counts::default()
                },
                activity: vec![],
            };
            write_part_file(&r, day, &session, 1, vec![entry]);
        }
        let before = rc35_read_all(&r).unwrap();
        let t_before = Totals::collect(before.iter(), day, day, Role::Manuscript);

        let mut ledger = Ledger::load(&r);
        assert!(ledger.fold_old_parts("2026-10-25").unwrap());

        let after_rc35 = rc35_read_all(&r)
            .expect("rc35 must still be able to read a folded ledger without error");
        let t_after = Totals::collect(after_rc35.iter(), day, day, Role::Manuscript);
        assert!(totals_eq(&t_before, &t_after));
        assert!(
            !r.join(".grimoire/writingdeck/ledger/archive").exists(),
            "folding must not create an archive directory inside ledger/"
        );
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger-archive/2026-10-20"))
                .unwrap()
                .count(),
            3
        );
        fs::remove_dir_all(r).unwrap();
    }
}
