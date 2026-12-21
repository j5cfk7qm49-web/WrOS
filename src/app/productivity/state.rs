use anyhow::{Context, Result, bail};
use chrono::{Duration as CivilDuration, NaiveDate};
use grimoire_core::{
    accounting::{ActiveClock, Clock, Ledger, Role, Source, SystemClock},
    challenges::{self, Day, Profile},
    measure::{Counts, Mutation},
    productivity::{self as model, Metric, Snapshot, Sprint, SprintKind, SprintStatus},
    statefile::{self, Store},
};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Goals,
    Calendar,
    Sprints,
    Achievements,
    Challenges,
    GoalTypes,
    SprintTypes,
    ChallengeFilters,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Goal(usize),
    ScheduleStart,
    ScheduleEnd,
    ScheduleTarget,
    Idle,
    Sprint {
        kind: SprintKind,
        selected: (u64, Option<(u64, Option<u64>)>),
        pause_work: bool,
    },
}
// A single guarded fallback for a refused settings checkpoint. Bind it
// to the saved interval, so later sprints never inherit an old warning.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct InterruptedSprint {
    version: u8,
    sprint: u64,
    bytes: u64,
    hash: u64,
}

impl statefile::Validate for InterruptedSprint {
    fn validate(&self) -> Result<()> {
        if self.version != 1 {
            bail!("Unsupported sprint recovery record");
        }
        Ok(())
    }
}

impl InterruptedSprint {
    fn load(root: &Path) -> Result<Store<Self>> {
        Store::load(
            root,
            Path::new(".grimoire/writingdeck/interrupted-sprint.json"),
            Self {
                version: 1,
                sprint: 0,
                bytes: 0,
                hash: 0,
            },
        )
    }

    fn for_sprint(sprint: &Sprint) -> Result<Self> {
        let stamp = grimoire_core::sync::Fingerprint::of_bytes(&serde_json::to_vec(sprint)?);
        Ok(Self {
            version: 1,
            sprint: sprint.id,
            bytes: stamp.len,
            hash: stamp.hash,
        })
    }

    fn matches(&self, sprint: &Sprint) -> Result<bool> {
        let key = Self::for_sprint(sprint)?;
        Ok(self.sprint == key.sprint && self.bytes == key.bytes && self.hash == key.hash)
    }
}

pub struct Productivity {
    #[cfg(unix)]
    project_root: std::path::PathBuf,
    sprint_owner: Option<std::fs::File>,
    // Another window may resume the very same sprint and break IDs.
    pub(super) timer_revision: u64,
    pub(super) following_sprint: bool,
    pub(super) unsaved_settlement: Option<Sprint>,
    #[cfg(test)]
    pub(crate) after_sprint_flush: Option<Box<dyn FnOnce() + Send>>,
    pub(super) render_fit: std::cell::Cell<(usize, usize)>,
    pub store: Option<Store<model::Settings>>,
    pub config: model::Settings,
    pub ledger: Ledger,
    pub clock: Box<dyn Clock>,
    pub activity: ActiveClock,
    pub sprint: Option<Sprint>,
    pub snapshot: Snapshot,
    pub day: Option<Store<Day>>,
    pub date: String,
    pub(super) calendar_date: NaiveDate,
    pub warning: String,
    pub(crate) rows: Vec<String>,
    pub(super) row_selection: Option<usize>,
    pub(super) draft_profile: Option<Profile>,
    pub(super) last_flush: u64,
    pub(super) last_tick: Option<u64>,
    pub unrecorded: Counts,
    pub summary: String,
    pub stats_date: String,
    pub goal_summary: String,
    pub calendar_summary: String,
}
impl Productivity {
    pub fn load(root: &Path) -> Self {
        let clock: Box<dyn Clock> = Box::<SystemClock>::default();
        let now = clock.now();
        let (store, config, warning) = match model::Settings::load(root) {
            Ok(s) => {
                let c = s.value.clone();
                (Some(s), c, String::new())
            }
            Err(e) => {
                let c = model::Settings {
                    tracking: false,
                    achievements: false,
                    challenges: false,
                    ..model::Settings::default()
                };
                (
                    None,
                    c,
                    format!("Productivity settings unavailable: {e:#}; originals preserved"),
                )
            }
        };
        let sprint = config.sprint.clone();
        Self {
            #[cfg(unix)]
            project_root: root.to_owned(),
            sprint_owner: None,
            timer_revision: 0,
            following_sprint: false,
            unsaved_settlement: None,
            #[cfg(test)]
            after_sprint_flush: None,
            render_fit: std::cell::Cell::new((0, 0)),
            store,
            config,
            ledger: Ledger::load(root),
            clock,
            activity: ActiveClock::default(),
            sprint,
            snapshot: Snapshot::default(),
            day: None,
            date: now.day(),
            calendar_date: now.wall.date_naive(),
            warning,
            rows: vec![],
            row_selection: None,
            draft_profile: None,
            last_flush: now.mono_ms,
            last_tick: None,
            unrecorded: Counts::default(),
            summary: "Recorded metrics starting; no baseline-derived gross/time".into(),
            stats_date: now.day(),
            goal_summary: "No advanced goals · Enter adds one".into(),
            calendar_summary: "No calendar schedule · n creates the November preset".into(),
        }
    }
    pub fn tracking(&self) -> bool {
        self.store.is_some() && self.config.tracking
    }
    pub(super) fn unchanged_recovery(&self) -> bool {
        self.sprint == self.config.sprint
            && self
                .sprint
                .as_ref()
                .is_some_and(|s| s.held_unsettled && s.anchor_ms.is_none())
    }

    pub(super) fn mark_interrupted(&mut self, root: &Path) -> Result<()> {
        let owned = self.sprint_owner.is_some();
        self.claim_pending()?;
        let result = (|| -> Result<()> {
            let saved = self
                .config
                .sprint
                .as_ref()
                .context("Missing saved sprint")?;
            let mut record = InterruptedSprint::load(root)?;
            // Compare persisted fields only (runtime anchors are not saved).
            // A running writer may have lost ownership after a failed save.
            match model::Settings::load(root) {
                Ok(current) => {
                    let key = InterruptedSprint::for_sprint(saved)?;
                    let current = current
                        .value
                        .sprint
                        .as_ref()
                        .context("Saved sprint removed")?;
                    if !current.held_unsettled || !key.matches(current)? {
                        bail!("Sprint changed in another window");
                    }
                }
                // A pristine paused session has no running gain to attribute.
                // It may flag its own copy but cannot displace existing evidence.
                Err(_) if self.unchanged_recovery() && !record.exists() => {}
                Err(error) => return Err(error),
            }
            if !record.value.matches(saved)? {
                record.update(|r| {
                    *r = InterruptedSprint::for_sprint(saved)?;
                    Ok(())
                })?;
            }
            Ok(())
        })();
        // Keep authority through publication for running work. A paused
        // recovery must reload the record at its next checkpoint.
        if !owned && (result.is_err() || self.unchanged_recovery()) {
            self.sprint_owner = None;
        }
        result
    }

    pub(super) fn prepare_recovery(&mut self, root: &Path) -> Result<()> {
        if !self
            .config
            .sprint
            .as_ref()
            .is_some_and(|s| s.held_unsettled)
            || self.sprint_owner.is_some()
        {
            return Ok(());
        }
        // Only contention on this attempt authorizes independent writes.
        let followed = std::mem::take(&mut self.following_sprint);
        if let Err(e) = self.claim_pending() {
            if matches!(
                e.downcast_ref::<std::fs::TryLockError>(),
                Some(std::fs::TryLockError::WouldBlock)
            ) {
                self.following_sprint = true;
            }
            return Err(e);
        }
        // The previous owner may have finished before our first attempt.
        // Read the settings and ledger together under ownership, even if
        // this window never observed contention. Never replace local work.
        if self.unchanged_recovery() {
            let store = model::Settings::load(root).inspect_err(|_| self.sprint_owner = None)?;
            if followed || store.value != self.config {
                if store.value.sprint != self.config.sprint {
                    self.timer_revision = self.timer_revision.wrapping_add(1);
                }
                self.config = store.value.clone();
                self.sprint = self.config.sprint.clone();
                self.store = Some(store);
            }
            self.ledger.reload();
            self.release_settled_sprint();
            if let Some(sprint) = self.sprint.as_mut().filter(|s| s.held_unsettled) {
                // Preserve unknown records. Without a readable record we
                // cannot promise an exact count, but can still settle it.
                let interrupted = InterruptedSprint::load(root)
                    .and_then(|record| record.value.matches(sprint))
                    .unwrap_or(true);
                if interrupted && sprint.settle_held(model::Reading::Held, true) {
                    self.unsaved_settlement = Some(sprint.clone());
                }
            }
        }
        Ok(())
    }

    // A pending interval still belongs to its live writer. Use a separate
    // directory from the ledger lock so other windows can publish edits.
    fn claim_pending(&mut self) -> Result<()> {
        #[cfg(unix)]
        if self.sprint_owner.is_none() {
            let file = std::fs::File::open(&self.project_root)?;
            file.try_lock()
                .context("Sprint busy in another window or unavailable")?;
            // Store::update verifies the fingerprint before every write.
            // A stale snapshot is a save conflict, not a busy window.
            self.sprint_owner = Some(file);
        }
        Ok(())
    }

    pub fn update<R>(&mut self, f: impl FnOnce(&mut model::Settings) -> Result<R>) -> Result<R> {
        let owned = self.sprint_owner.is_some();
        let runtime = self.sprint.clone();
        // Even an unrelated setting rewrites the whole sprint snapshot.
        // Serialize the fingerprint check and replacement with the first
        // recovery marker, releasing ownership after ordinary saves.
        if self.store.is_none() {
            bail!("productivity metadata unavailable; original preserved; reload explicitly");
        }
        self.claim_pending()?;
        let store = self
            .store
            .as_mut()
            .context("productivity metadata unavailable")?;
        let result = store.update(|s| {
            s.sprint = runtime;
            f(s)
        });
        if result.is_err()
            && (!owned
                || self.sprint.as_ref().is_none_or(|s| s.anchor_ms.is_none())
                || store.verify().is_err())
        {
            // A failed recovery must not strand ownership in a stale window.
            self.sprint_owner = None;
        }
        let result = result?;
        self.following_sprint = false;
        self.config = store.value.clone();
        self.sprint = self.config.sprint.clone();
        self.unsaved_settlement = None;
        self.release_settled_sprint();
        Ok(result)
    }

    pub(super) fn release_settled_sprint(&mut self) {
        if !self
            .config
            .sprint
            .as_ref()
            .is_some_and(|s| s.held_unsettled)
        {
            self.sprint_owner = None;
            self.following_sprint = false;
        }
    }
    pub(super) fn record(&mut self, source: Source, mutation: Mutation) {
        if !self.tracking() {
            self.activity.pause();
            return;
        }
        let now = self.clock.now();
        let activity = self.activity.edit(
            now.clone(),
            &source,
            self.config.mode,
            mutation.origin,
            self.config.idle_seconds as u64 * 1000,
        );
        if source.role == Role::Manuscript
            && mutation.counts.deleted_chars > 0
            && let Some(s) = &mut self.sprint
            && s.kind == SprintKind::NoEditing
            && s.status == SprintStatus::Running
            && s.anchor_ms.is_some()
        {
            s.deletion_observed = true;
        }
        if let Err(e) = self
            .ledger
            .observe(&now, source, self.config.mode, mutation, activity)
        {
            self.unrecorded.plus(mutation.counts);
            self.warning = format!("Metrics incomplete: {e:#}; manuscript buffers retained");
        }
    }
    pub(super) fn recent(&self, root: &Path, date: &str) -> Result<BTreeSet<String>> {
        let d = grimoire_core::journal::date(date)?;
        let mut ids = BTreeSet::new();
        for n in 1..=7 {
            let Some(previous) = d.checked_sub_signed(CivilDuration::days(n)) else {
                break;
            };
            let p = challenges::path(&previous.to_string())?;
            if grimoire_core::journal::date(&previous.to_string()).is_err() {
                break;
            }
            if let Some(bytes) = statefile::read(root, &p)? {
                let day: Day = serde_json::from_slice(&bytes)?;
                grimoire_core::statefile::Validate::validate(&day)?;
                if day.date != previous.to_string() {
                    bail!("recent challenge date mismatch; original preserved");
                }
                ids.extend(day.assignments.into_iter().map(|a| a.record_id));
                ids.extend(
                    day.rerolls
                        .into_iter()
                        .flat_map(|r| [r.old_record, r.replacement]),
                );
            }
        }
        Ok(ids)
    }

    pub(super) fn load_challenge_day(&mut self, root: &Path) -> Result<()> {
        self.day = None;
        if !self.config.challenges {
            bail!("Daily challenges disabled; no assignment generated");
        }
        let now = self.clock.now();
        let date = self.date.clone();
        let path = challenges::path(&date)?;
        let existing = statefile::read(root, &path)?;
        if existing.is_none() && date != now.day() {
            bail!("No assignment recorded for this date; no historical work/assignment invented");
        }
        let default = match existing {
            Some(bytes) => serde_json::from_slice::<Day>(&bytes)?,
            None => Day::assign(
                &now,
                self.config.challenge_profile.clone(),
                self.config.challenge_seed,
                &self.recent(root, &date)?,
            )?,
        };
        let mut store = Store::load(root, &path, default)?;
        if store.value.date != date {
            bail!("Challenge date mismatch; original preserved");
        }
        if !store.exists() {
            store.update(|_| Ok(()))?;
        }
        self.day = Some(store);
        Ok(())
    }
    pub(super) fn row_count(&self, page: Page) -> usize {
        match page {
            Page::Goals => self.config.goals.len(),
            Page::GoalTypes => GOALS.len(),
            Page::Sprints => 0,
            Page::SprintTypes => SPRINTS.len(),
            Page::Challenges => self.day.as_ref().map_or(0, |s| s.value.assignments.len()),
            Page::ChallengeFilters => 13,
            Page::Achievements => self.config.awards.len(),
            _ => 0,
        }
    }
}

pub(super) const GOALS: [(&str, Metric, u64); 9] = [
    ("Daily input additions", Metric::InputAdded, 500),
    ("Weekly keyboard additions", Metric::TypedAdded, 3500),
    ("Monthly recorded net change", Metric::NetInput, 10000),
    (
        "Native current project words",
        Metric::ManuscriptWords,
        80000,
    ),
    ("Native current scene words", Metric::SceneWords, 1000),
    ("Daily observed active minutes", Metric::ActiveMinutes, 30),
    ("Daily revision operations", Metric::RevisionOperations, 10),
    ("Daily footnote additions", Metric::FootnoteAdded, 100),
    ("Scheduled deadline net change", Metric::NetInput, 50000),
];
pub(super) const SPRINTS: [(SprintKind, &str, u64); 5] = [
    (
        SprintKind::Timed,
        "Timed (elapsed minutes, not active-writing proof)",
        15,
    ),
    (
        SprintKind::Words,
        "Words (recorded net, including replay; paste allowed)",
        250,
    ),
    (
        SprintKind::Revision,
        "Revision (operations in Revision mode)",
        20,
    ),
    (
        SprintKind::NoEditing,
        "No-editing experiment (deletions retained and reported)",
        10,
    ),
    (
        SprintKind::Challenge,
        "Link selected accepted measured challenge",
        50,
    ),
];
