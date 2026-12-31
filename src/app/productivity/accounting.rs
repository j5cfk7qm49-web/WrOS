use super::Page;
use crate::app::{App, Overlay};
use anyhow::Context;
use grimoire_core::{
    accounting::{Role, Source, Totals},
    editor::Editor,
    measure::{Counts, Mutation, Origin},
    productivity::{self as model, Metric, Reading, Snapshot, SprintKind, SprintStatus},
    project::Kind,
};
use std::collections::BTreeSet;

/// Every real source editor opts in; App applies disabled/unavailable policy
/// before routing another input. Programmatic loads never enqueue input.
pub fn source_editor(text: &str) -> Editor {
    let mut e = Editor::from_scene(text);
    e.measure_operations(true);
    e
}
impl App {
    pub(super) fn metric_source(&self, i: usize) -> Option<Source> {
        let n = self.project.nodes.get(i)?;
        if n.kind != Kind::Scene || n.read_only || n.never_read() {
            return None;
        }
        let path = n.path.strip_prefix(&self.project.root).ok()?.to_path_buf();
        let role = if n.in_manuscript && !self.project.in_trash(i) {
            Role::Manuscript
        } else if path.starts_with("notes")
            || path.starts_with("characters")
            || path.starts_with("places")
        {
            Role::Notes
        } else if path.starts_with("research") {
            Role::Research
        } else {
            Role::Other
        };
        Some(Source { path, role })
    }
    /// Drain before any source editor is adopted/detached; moving two view
    /// contexts itself stays pure and can still be used while drawing.
    pub fn capture_productivity(&mut self) {
        let mut batches = vec![(self.open, self.editor.take_mutations())];
        if let Some(other) = &mut self.views.other {
            batches.push((other.open, other.editor.take_mutations()));
        }
        for (i, mutations) in batches {
            if let Some(source) = i.and_then(|i| self.metric_source(i)) {
                for mutation in mutations {
                    self.productivity.record(source.clone(), mutation);
                }
            }
        }
        let on = self.productivity.tracking();
        self.editor.measure_operations(on);
        if let Some(other) = &mut self.views.other {
            other.editor.measure_operations(on);
        }
    }
    pub fn record_source_operation(&mut self, i: usize, origin: Origin, counts: Counts) {
        if let Some(source) = self.metric_source(i) {
            self.productivity
                .record(source, Mutation { origin, counts });
        }
    }
    pub fn adopt_project_replace(
        &mut self,
        i: usize,
        text: &str,
        step: u64,
        origin: Origin,
        counts: Counts,
    ) -> bool {
        if self.open == Some(i) {
            self.editor
                .adopt_project_replace(text, step, origin, counts)
        } else if let Some(other) = &mut self.views.other
            && other.open == Some(i)
        {
            other
                .editor
                .adopt_project_replace(text, step, origin, counts)
        } else {
            let node = &self.project.nodes[i];
            if let Some(history) = self.undo_stash.get_mut(&node.path) {
                let mut editor = grimoire_core::editor::Editor::from_scene(&node.body);
                editor.set_history(std::mem::take(history));
                let adopted = editor.adopt_project_replace(text, step, origin, counts);
                *history = editor.take_history();
                if !adopted {
                    return false;
                }
            }
            self.record_source_operation(i, origin, counts);
            true
        }
    }
    pub fn refresh_productivity_snapshot(&mut self) {
        let complete_native = !self.project.nodes.iter().any(|n| {
            n.in_manuscript
                && n.kind == Kind::Scene
                && (n.read_only || n.disk.unavailable.is_some())
        });
        let scenes = self
            .project
            .nodes
            .iter()
            .filter(|n| {
                n.kind == Kind::Scene
                    && n.in_manuscript
                    && !n.read_only
                    && n.disk.unavailable.is_none()
            })
            .filter_map(|n| {
                Some((
                    n.path.strip_prefix(&self.project.root).ok()?.to_path_buf(),
                    n.words() as u64,
                ))
            })
            .collect();
        self.productivity.snapshot = Snapshot {
            complete: self.productivity.ledger.complete
                && self.productivity.unrecorded == Counts::default(),
            entries: self.productivity.ledger.known.clone(),
            manuscript_words: complete_native.then(|| self.project.total_words() as u64),
            scenes,
        };
        let now = self.productivity.clock.now();
        let totals = Totals::collect(
            self.productivity.ledger.known.iter(),
            &now.day(),
            &now.day(),
            Role::Manuscript,
        );
        let footnotes = self.productivity.config.include_footnotes;
        self.productivity.summary = if !self.productivity.snapshot.complete {
            "Recorded metrics unavailable/incomplete; no totals guessed".into()
        } else if totals.input.gaps + totals.replay.gaps > 0 {
            format!(
                "{} word totals unavailable ({} gaps) · chars +{} / −{}",
                now.day(),
                totals.input.gaps + totals.replay.gaps,
                totals.input.inserted_chars,
                totals.input.deleted_chars
            )
        } else {
            format!(
                "{} +{} / −{} · net {}",
                now.day(),
                totals.input.added_words(footnotes),
                totals.input.removed_words(footnotes),
                totals.net(footnotes)
            )
        };
        self.productivity.stats_date = now.day();
        let p = &self.productivity;
        self.productivity.goal_summary = p.config.goals.iter().find(|g| g.enabled).map_or(
            "No enabled advanced goals · Enter adds/reviews".into(),
            |g| {
                format!(
                    "{}: {} / {} (checkpoint)",
                    g.label,
                    p.snapshot
                        .goal(g, &now.day(), p.config.include_footnotes)
                        .map_or("unavailable".into(), |n| n.to_string()),
                    g.target
                )
            },
        );
        let p = &self.productivity;
        self.productivity.calendar_summary = p.config.schedule.as_ref().map_or(
            "No calendar schedule · n creates the November preset".into(),
            |s| {
                let net = p.snapshot.value(
                    Metric::NetInput,
                    &s.start,
                    &s.end,
                    None,
                    None,
                    p.config.include_footnotes,
                );
                format!(
                    "{}→{}: {} / {} recorded (checkpoint)",
                    s.start,
                    s.end,
                    net.map_or("unavailable".into(), |n| n.to_string()),
                    s.target
                )
            },
        );
    }
    /// What the current sprint reads now. History that is only temporarily
    /// incomplete (maintenance that can't finish yet, with every edit still
    /// recorded or queued) is held, so the sprint keeps its baseline; only
    /// edits that couldn't be recorded count as lost.
    pub(super) fn sprint_reading(&self) -> Reading {
        let p = &self.productivity;
        let Some(s) = &p.sprint else {
            return Reading::Lost;
        };
        match p.snapshot.lifetime(s.metric(), s.mode, s.include_footnotes) {
            Some(r) => Reading::Complete(r),
            None if !p.ledger.complete && p.unrecorded == Counts::default() => Reading::Held,
            None => Reading::Lost,
        }
    }
    /// Debounced metadata checkpoints are independent of prose saves. A normal
    /// quit/book switch refuses to discard pending records; force quit remains
    /// an explicit, separately labelled user choice.
    pub fn checkpoint_productivity(&mut self, force: bool) -> bool {
        self.checkpoint_with_measurements(force, &mut false)
    }

    // A challenge needs a published ledger, even if saving a timer fails.
    // Keep the full checkpoint result for quit, project switches and timers.
    pub(super) fn checkpoint_challenge(&mut self) -> bool {
        let mut published = false;
        self.checkpoint_with_measurements(true, &mut published);
        published
    }

    fn checkpoint_with_measurements(&mut self, force: bool, published: &mut bool) -> bool {
        self.capture_productivity();
        let now = self.productivity.clock.now();
        if !force && now.mono_ms.saturating_sub(self.productivity.last_flush) < 30_000 {
            return true;
        }
        self.productivity.last_flush = now.mono_ms;
        // A reopened sprint recovers only its saved local gain. Paused
        // ledger groups cannot increase it, even if settings cannot be saved.
        // A previous settings save may have failed after a clean settlement.
        // Retry that exact result before flushing, without counting it twice.
        let independent_edits =
            self.productivity.following_sprint && self.productivity.unchanged_recovery();
        let deferred = self
            .productivity
            .prepare_recovery(&self.project.root)
            .err()
            .map(|e| format!("Sprint recovery deferred: {e:#}; r reload/retry"));
        // A pristine, paused recovery can publish independent ledger edits
        // even if the settings file cannot be reloaded. Keep the warning.
        if !self.productivity.following_sprint
            && !self.productivity.unchanged_recovery()
            && let Some(warning) = &deferred
        {
            self.productivity.warning = warning.clone();
            return false;
        }
        let saved_pending = self
            .productivity
            .config
            .sprint
            .as_ref()
            .is_some_and(|s| s.held_unsettled);
        let needs_checkpoint = self.productivity.sprint.as_ref().is_some_and(|s| {
            if s.held_unsettled {
                s.anchor_ms.is_none()
            } else {
                saved_pending
            }
        });
        let mut marker_error = None;
        if self.productivity.ledger.pending_count() > 0
            && deferred.is_none()
            && !independent_edits
            && needs_checkpoint
            && let Err(e) = self.productivity.update(|settings| {
                let sprint = settings.sprint.as_mut().context("Missing pending sprint")?;
                sprint.settle_held(Reading::Held, true);
                Ok(())
            })
        {
            marker_error = Some(format!(
                "Sprint checkpoint not recorded: {e:#}; r reload/retry"
            ));
        }
        let mut marker_saved = false;
        if self.productivity.ledger.pending_count() > 0
            && let Some(marker) = self
                .productivity
                .sprint
                .as_ref()
                .and_then(|s| s.publication_marker())
        {
            let live = self.productivity.sprint.replace(marker);
            let result = self.productivity.update(|_| Ok(()));
            self.productivity.sprint = live;
            // Independent ledger edits must still be written if sprint
            // settings are stale or unwritable. Report the failed checkpoint.
            match result {
                Ok(()) => marker_saved = true,
                Err(e) => {
                    marker_error = Some(format!(
                        "Sprint checkpoint not recorded: {e:#}; r reload/retry"
                    ))
                }
            }
        }
        // A failed settings write must not leave an exact-looking count
        // on restart. A clean settlement already in memory needs no invalidation.
        if saved_pending
            && self.productivity.ledger.pending_count() > 0
            && !independent_edits
            && !self.productivity.following_sprint
            && (marker_error.is_some() || deferred.is_some())
            && self
                .productivity
                .sprint
                .as_ref()
                .is_some_and(|s| s.held_unsettled || s.anchor_ms.is_some())
            && let Err(error) = self.productivity.mark_interrupted(&self.project.root)
        {
            self.productivity.warning = format!(
                "Sprint checkpoint and recovery record unavailable: {error:#}; pending edits retained; r reload/retry"
            );
            return false;
        }
        // flush appends only this writer's published groups to known, even
        // when a later part fails. Capture that prefix before folding or
        // reloading can mix in another window's edits.
        let first = self.productivity.ledger.known.len();
        let flushed = self.productivity.ledger.flush();
        #[cfg(test)]
        if let Some(hook) = self.productivity.after_sprint_flush.take() {
            hook();
        }
        if let Some(sprint) = &mut self.productivity.sprint {
            sprint.record_published(&self.productivity.ledger.known[first..]);
        }
        if let Err(e) = flushed {
            self.productivity.warning =
                format!("Edit ledger not recorded: {e:#}; pending groups retained; r reload/retry");
            // A force quit can skip the next checkpoint. Save the local
            // gain for the published prefix without crediting pending edits.
            // Keep the live count retryable. Only the saved copy must
            // remember that an unpublished suffix could still be lost.
            if (marker_saved || marker_error.is_some())
                && let Some(marker) = self
                    .productivity
                    .sprint
                    .as_ref()
                    .and_then(|s| s.publication_marker())
            {
                let live = self.productivity.sprint.replace(marker);
                let result = self.productivity.update(|_| Ok(()));
                self.productivity.sprint = live;
                if let Err(error) = result {
                    self.productivity
                        .warning
                        .push_str(&format!("; sprint checkpoint not recorded: {error:#}"));
                }
            }
            // A recovery that failed inside the save marks history incomplete;
            // show that now instead of the last complete totals, on an open
            // Edits page too.
            self.refresh_productivity_snapshot();
            if let Overlay::Productivity { page, sel, .. } = self.overlay {
                self.productivity.build_rows(page, sel);
            }
            return false;
        }
        // The save above stands either way. Maintenance that fails, even after
        // moving files, makes history incomplete rather than leaving the old
        // complete flag in place; a later checkpoint rereads it. A save that
        // finished an interrupted fold also rereads, like a fold here would.
        let reread = self.productivity.ledger.take_reread();
        match self.productivity.ledger.fold_if_needed(&now.day()) {
            Ok(changed) if changed || reread || !self.productivity.ledger.complete => {
                self.productivity.ledger.reload();
            }
            Ok(_) => {}
            Err(e) => {
                self.productivity.ledger.complete = false;
                self.productivity.ledger.warning =
                    format!("Ledger unavailable/incomplete: {e:#}; originals preserved");
            }
        }
        self.refresh_productivity_snapshot();
        *published = (deferred.is_none() || self.productivity.following_sprint)
            && self.productivity.ledger.pending_count() == 0
            && self.productivity.unrecorded == Counts::default();
        if let Some(warning) = marker_error {
            self.productivity.warning = warning;
            return false;
        }
        if let Some(warning) = deferred {
            self.productivity.warning = warning;
            return self.productivity.following_sprint
                && self.productivity.unrecorded == Counts::default();
        }
        let reading = self.sprint_reading();
        // Pending edits from this recovery interval were handled before
        // flush. Earlier groups in this session may have been published
        // independently while another window owned the sprint.
        if let Some(s) = &mut self.productivity.sprint {
            s.advance_reading(&now, reading);
            // A sprint saved while history was catching up counts those
            // words once a complete reading comes back after a restart.
            if s.settle_held(reading, false) {
                if s.status == SprintStatus::Completed && s.break_timer.is_some() {
                    // Earlier checkpoints could contain a break over pending work.
                    let _ = s.skip_break(&now);
                }
                // A failed automatic checkpoint is derived from the shared
                // snapshot. Remember it separately from subsequent user work.
                self.productivity.unsaved_settlement = Some(s.clone());
            }
        }
        if self.productivity.store.is_some() {
            let mut next = self.productivity.config.clone();
            next.sprint = self.productivity.sprint.clone();
            let mut awards = match next.observe_awards(&self.productivity.snapshot, &now.stamp()) {
                Ok(a) => a,
                Err(e) => {
                    self.productivity.warning =
                        format!("Optional milestones not recorded: {e:#}; ledger/prose preserved");
                    Vec::new()
                }
            };
            for id in self.deck.progress.completed_lessons() {
                let label = format!("Observed offline learning exercise {id}");
                if next
                    .award(&format!("learning-{id}"), &label, false, &now.stamp())
                    .unwrap_or(false)
                {
                    awards.push(label);
                }
            }
            if let Some(s) = &next.sprint
                && s.status == SprintStatus::Completed
                && s.kind != SprintKind::Break
                && !s.metrics_incomplete
                && (s.kind != SprintKind::NoEditing || !s.deletion_observed)
            {
                let id = format!("sprint-{}", s.id);
                if next
                    .award(&id, "Completed an optional sprint", true, &now.stamp())
                    .unwrap_or(false)
                {
                    awards.push("Completed an optional sprint".into());
                }
            }
            if next != self.productivity.config {
                let value = next.clone();
                let critical = serde_json::to_value(&next.sprint).ok()
                    != serde_json::to_value(&self.productivity.config.sprint).ok();
                if let Err(e) = self.productivity.update(|s| {
                    *s = value;
                    Ok(())
                }) {
                    self.productivity.warning = if critical {
                        format!("Sprint checkpoint not recorded: {e:#}; live runtime retained")
                    } else {
                        format!(
                            "Optional milestone checkpoint not recorded: {e:#}; operation ledger and saved prose retained"
                        )
                    };
                    if critical {
                        return false;
                    }
                    return self.productivity.unrecorded == Counts::default();
                }
            }
            if !awards.is_empty() && self.productivity.config.notifications && !self.focus_mode {
                self.msg = format!("Optional milestone: {}", awards.join("; "));
            }
        }
        if self.productivity.unrecorded != Counts::default() {
            return false;
        }
        if self.productivity.store.is_some() {
            self.productivity.warning.clear();
        }
        if let Overlay::Productivity { page, sel, .. } = self.overlay {
            self.productivity.build_rows(page, sel);
        }
        true
    }
    pub fn tick_productivity(&mut self) {
        // What's counted waits in memory until its folder is back.
        if self.away {
            return;
        }
        let now = self.productivity.clock.now();
        if self
            .productivity
            .last_tick
            .is_some_and(|t| now.mono_ms >= t && now.mono_ms - t < 1000)
            && self.productivity.stats_date == now.day()
        {
            return;
        }
        self.productivity.last_tick = Some(now.mono_ms);
        if now.mono_ms < self.productivity.last_flush {
            self.productivity.activity.pause();
            self.productivity.last_flush = now.mono_ms;
        }
        if self
            .productivity
            .sprint
            .as_ref()
            .is_some_and(|s| s.time_due(&now))
        {
            self.checkpoint_productivity(true);
            return;
        }
        let reading = self.sprint_reading();
        let finished = self
            .productivity
            .sprint
            .as_mut()
            .is_some_and(|s| s.advance_reading(&now, reading));
        if finished
            || self.productivity.ledger.pending_count() > 0
            || self.productivity.sprint.as_ref().is_some_and(|s| {
                (s.status == SprintStatus::Running && s.anchor_ms.is_some())
                    || s.break_timer
                        .as_ref()
                        .is_some_and(|b| b.status == SprintStatus::Running && b.anchor_ms.is_some())
            })
        {
            self.checkpoint_productivity(finished);
        }
        if let Overlay::Productivity {
            page: Page::Sprints,
            sel,
            ..
        } = self.overlay
        {
            self.productivity.build_rows(Page::Sprints, sel);
        }
        if self.productivity.stats_date != now.day() {
            self.refresh_productivity_snapshot();
        }
        if self.productivity.date != now.day() && self.productivity.day.is_none() {
            self.productivity.date = now.day();
        }
    }
    pub fn pause_productivity_activity(&mut self) {
        self.productivity.activity.pause();
    }
    pub fn reload_productivity(&mut self) {
        self.capture_productivity();
        // Materialize the live monotonic segment before comparing serialized
        // state: an un-ticked running timer is still unsaved local work.
        let now = self.productivity.clock.now();
        let reading = self.sprint_reading();
        if let Some(s) = &mut self.productivity.sprint {
            s.advance_reading(&now, reading);
        }
        let root = self.project.root.clone();
        match model::Settings::load(&root) {
            Ok(s) => {
                let before = serde_json::to_value(&self.productivity.config.sprint).ok();
                let incoming = serde_json::to_value(&s.value.sprint).ok();
                let live = serde_json::to_value(&self.productivity.sprint).ok();
                let pending_sprint_work = !self.productivity.unchanged_recovery()
                    && self.productivity.sprint.is_some()
                    && (self.productivity.ledger.pending_count() > 0
                        || self.productivity.unrecorded != Counts::default());
                // A second window may have settled, resumed, or finished
                // the sprint. Its progress can legitimately change. Only a
                // pristine automatic result can yield to that saved state.
                let recovered_elsewhere = self
                    .productivity
                    .unsaved_settlement
                    .as_ref()
                    .is_some_and(|auto| {
                        self.productivity.sprint.as_ref() == Some(auto)
                            && s.value
                                .sprint
                                .iter()
                                .chain(&s.value.sprint_history)
                                .any(|saved| saved.id == auto.id && saved.kind == auto.kind)
                    });
                if incoming != before
                    && !recovered_elsewhere
                    && (live != before || pending_sprint_work)
                {
                    self.productivity.warning="Conflicting external and uncheckpointed local sprint states; both originals retained, no automatic merge/overwrite".into();
                    self.msg = self.productivity.warning.clone();
                    return;
                }
                if incoming != before {
                    self.productivity.timer_revision =
                        self.productivity.timer_revision.wrapping_add(1);
                    self.productivity.unsaved_settlement = None;
                    self.productivity.sprint = s.value.sprint.clone();
                }
                self.productivity.config = s.value.clone();
                self.productivity.store = Some(s);
                self.productivity.release_settled_sprint();
            }
            Err(e) => {
                self.productivity.warning =
                    format!("Settings reload refused: {e:#}; original retained");
                return;
            }
        }
        self.productivity.ledger.reload();
        self.productivity.day = None;
        self.productivity.activity.pause();
        self.capture_productivity();
        let checkpointed = self.checkpoint_productivity(true);
        if checkpointed && self.productivity.ledger.complete {
            self.msg = "Recorded metadata explicitly reloaded/retried; prose never replaced".into();
        } else if !self.productivity.ledger.complete {
            self.msg = self.productivity.ledger.warning.clone();
        } else {
            self.msg = self.productivity.warning.clone();
        }
    }
    pub fn productivity_saved_sources(&mut self, saved: &[usize]) {
        if !self.productivity.config.achievements || self.productivity.store.is_none() {
            return;
        }
        let finished = |n: &grimoire_core::project::Node| {
            n.meta("status").is_some_and(|s| {
                matches!(
                    s.to_lowercase().as_str(),
                    "done" | "finished" | "complete" | "completed" | "final"
                )
            })
        };
        let mut sources = Vec::new();
        let mut parents = BTreeSet::new();
        for &i in saved {
            if let Some(source) = self.metric_source(i).filter(|s| s.role == Role::Manuscript)
                && finished(&self.project.nodes[i])
            {
                sources.push((source.path, "Saved a scene marked finished (author status)"));
                if let Some(parent) = self.parents[i] {
                    parents.insert(parent);
                }
            }
        }
        for parent in parents {
            let scenes: Vec<_> = self
                .project
                .nodes
                .iter()
                .enumerate()
                .filter(|(i, n)| {
                    n.kind == Kind::Scene && n.in_manuscript && self.parents[*i] == Some(parent)
                })
                .collect();
            if !scenes.is_empty()
                && scenes.iter().all(|(_, n)| {
                    !n.dirty && !n.read_only && n.disk.unavailable.is_none() && finished(n)
                })
                && let Ok(path) = self.project.nodes[parent]
                    .path
                    .strip_prefix(&self.project.root)
            {
                sources.push((
                    path.to_path_buf(),
                    "Chapter's scenes all marked finished (author statuses)",
                ));
            }
        }
        if sources.is_empty() {
            return;
        }
        let now = self.productivity.clock.now();
        let result = self.productivity.update(|settings| {
            for (path, label) in sources {
                let id = format!(
                    "finished-source-{:x}",
                    grimoire_core::sync::Fingerprint::of(&path.to_string_lossy()).hash
                );
                if settings.award(&id, label, false, &now.stamp())? {
                    settings
                        .awards
                        .last_mut()
                        .context("New award unavailable")?
                        .source = Some(path);
                }
            }
            Ok(())
        });
        if let Err(e) = result {
            self.productivity.warning = format!(
                "Optional finished-source status milestone not recorded: {e:#}; Markdown status retained"
            );
        }
    }
}
