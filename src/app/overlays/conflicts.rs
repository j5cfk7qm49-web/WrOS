//! Conflict copies — Grimoire's own and every sync app's — listed, and each
//! settled with both versions side by side: take the copy, keep the scene,
//! or keep both. Nothing is deleted; every choice undoes with Ctrl-Z.

use super::*;
use grimoire_core::merge::{self, Choice, Piece};
use grimoire_core::project::Settle;
use grimoire_core::sync::Fingerprint;
use grimoire_core::tutorial::Event;

/// The three ways to settle one, in the order they're offered.
const CHOICES: [Settle; 3] = [Settle::TakeCopy, Settle::KeepOriginal, Settle::KeepBoth];

impl App {
    /// Every conflict copy in the book (the trash's don't count).
    pub fn conflicts(&self) -> Vec<usize> {
        (0..self.project.nodes.len())
            .filter(|&i| self.project.nodes[i].copy_of.is_some() && !self.project.in_trash(i))
            .collect()
    }

    /// The scene a copy is a copy of, if it's in the tree.
    pub(crate) fn original_of(&self, copy: usize) -> Option<usize> {
        let n = &self.project.nodes[copy];
        let of = n.copy_of.as_ref()?;
        let want = n.path.with_file_name(format!("{}.md", of.original));
        self.project.nodes.iter().position(|m| m.path == want)
    }

    pub fn open_conflicts(&mut self) {
        self.flush();
        if self.conflicts().is_empty() {
            self.msg = "no conflicts · every scene has one version".into();
            return;
        }
        self.overlay = Overlay::Conflicts { sel: 0 };
    }

    pub(super) fn on_conflicts_key(&mut self, key: Key) {
        let list = self.conflicts();
        let Overlay::Conflicts { sel } = &mut self.overlay else {
            return;
        };
        if list_nav(key, sel, list.len(), LIST) {
            return;
        }
        match key {
            Key::Enter => {
                if let Some(&copy) = list.get(*sel) {
                    self.show_conflict(copy);
                }
            }
            Key::Esc => self.overlay = Overlay::None,
            _ => {}
        }
    }

    /// Open the scene, show the copy beside it, and ask.
    fn show_conflict(&mut self, copy: usize) {
        let path = self.project.nodes[copy].path.clone();
        if let Some(orig) = self.original_of(copy) {
            if self.open != Some(orig) {
                self.reveal(orig);
                self.open_scene(orig);
            }
            if self.side_room {
                self.close_codex();
                self.beside = Some(BesidePane {
                    path: path.clone(),
                    scroll: 0,
                });
            }
        } else {
            // Its original is gone: show the copy itself.
            self.reveal(copy);
            self.open_scene(copy);
        }
        // What's on the page is what is compared, so it's in the file first.
        if !self.save_before_project_change() {
            return;
        }
        self.overlay = self.settle_box(path);
    }

    /// The three ways out of a conflict, for the two versions as they are now.
    fn settle_box(&self, copy: PathBuf) -> Overlay {
        let ci = self.project.nodes.iter().position(|n| n.path == copy);
        let seen = |i: Option<usize>| i.and_then(|i| self.project.nodes[i].seen);
        Overlay::Settle {
            seen: (seen(ci.and_then(|i| self.original_of(i))), seen(ci)),
            copy,
            sel: 0,
        }
    }

    pub(super) fn on_settle_key(&mut self, key: Key) {
        let Overlay::Settle { copy, seen, .. } = &self.overlay else {
            return;
        };
        let (copy, seen) = (copy.clone(), *seen);
        let mergeable = self.merge_base_of(&copy).is_some();
        let Overlay::Settle { sel, .. } = &mut self.overlay else {
            return;
        };
        if list_nav(key, sel, CHOICES.len() + usize::from(mergeable), RING) {
            return;
        }
        let pick = match key {
            Key::Enter => Some(*sel),
            Key::Char(c @ '1'..='4') => Some(c as usize - '1' as usize),
            _ => None,
        };
        match pick {
            Some(3) if mergeable => return self.open_merge(copy),
            Some(i) if i < CHOICES.len() => return self.settle_copy(copy, CHOICES[i], seen),
            _ => {}
        }
        if key == Key::Esc {
            self.close_beside_of(&copy);
            self.overlay = Overlay::Conflicts { sel: 0 };
        }
    }

    /// The private last-shared version a sync kept for this Drive copy, if any.
    pub(crate) fn merge_base_of(&self, copy: &Path) -> Option<PathBuf> {
        let root = &self.project.root;
        self.deck
            .shell
            .backup
            .sync
            .pending
            .iter()
            .find(|p| root.join(&p.parked) == copy)
            .and_then(|p| p.merge_base.as_ref().map(PathBuf::from))
    }

    /// Paragraph pieces of the scene against the Drive copy, from their shared base.
    fn merge_pieces(&self, copy: &Path) -> Option<Vec<Piece>> {
        let base = std::fs::read_to_string(self.merge_base_of(copy)?).ok()?;
        let ci = self.project.nodes.iter().position(|n| n.path == copy)?;
        let original = self.original_of(ci)?;
        let mine = std::fs::read_to_string(&self.project.nodes[original].path).ok()?;
        let theirs = std::fs::read_to_string(copy).ok()?;
        Some(merge::three_way(&base, &mine, &theirs))
    }

    fn open_merge(&mut self, copy: PathBuf) {
        // Build "Mine" from the saved editor buffers, rather than the older
        // disk text that settling would otherwise overwrite those words with.
        if !self.save_before_project_change() {
            return;
        }
        if self.project.dirty_count() != 0 || self.tree_stale {
            self.msg = "merge is waiting for saved words and source changes to be re-read".into();
            return;
        }
        let Some(pieces) = self.merge_pieces(&copy) else {
            self.msg = "this copy can't be merged; take it, keep the scene, or keep both".into();
            return;
        };
        if merge::clashes(&pieces) == 0 {
            let text = merge::assemble(&pieces, &[]);
            return self.finish_merge(copy, text, false);
        }
        self.overlay = Overlay::Merge {
            copy: Some(copy),
            pieces,
            choices: Vec::new(),
            side: 0,
            scroll: [0, 0],
        };
    }

    pub(crate) fn open_merge_practice(&mut self) {
        let pieces = merge::three_way(
            "Mara reached the gate.\n",
            "Mara opened the gate.\n",
            "Mara locked the gate.\n",
        );
        self.overlay = Overlay::Merge {
            copy: None,
            pieces,
            choices: Vec::new(),
            side: 0,
            scroll: [0, 0],
        };
    }

    pub(super) fn on_merge_key(&mut self, key: Key) {
        let Overlay::Merge {
            copy,
            pieces,
            choices,
            side,
            scroll,
        } = &mut self.overlay
        else {
            return;
        };
        // How far the chosen version can scroll, and a page of it, as last drawn.
        let (pane, max) = self.merge_panes.get()[*side];
        let page = usize::from(pane.height.max(2) - 1);
        let at = &mut scroll[*side];
        let choice = match key {
            Key::Char('1') => Choice::Mine,
            Key::Char('2') => Choice::Theirs,
            Key::Char('3') => Choice::Both,
            Key::Tab | Key::BackTab => return *side ^= 1,
            Key::Up => return *at = at.saturating_sub(1),
            Key::Down => return *at = (*at + 1).min(max),
            Key::PageUp => return *at = at.saturating_sub(page),
            Key::PageDown => return *at = (*at + page).min(max),
            Key::Home => return *at = 0,
            Key::End => return *at = max,
            Key::Esc => {
                self.overlay = match copy.clone() {
                    Some(copy) => self.settle_box(copy),
                    None => Overlay::Deck(wros::Page::Lesson { id: 49 }),
                };
                return;
            }
            _ => return,
        };
        choices.push(choice);
        *side = 0;
        *scroll = [0, 0];
        if choices.len() == merge::clashes(pieces) {
            let text = merge::assemble(pieces, choices);
            if let Some(copy) = copy.clone() {
                let expected_pieces = pieces.clone();
                let expected_choices = choices.clone();
                self.finish_merge_checked(
                    copy,
                    text,
                    false,
                    Some((&expected_pieces, &expected_choices)),
                );
            } else {
                self.overlay = Overlay::Deck(wros::Page::Lesson { id: 49 });
                self.observe_deck(Event::MergePractised);
                self.msg = format!(
                    "Practice result: {}",
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                );
            }
        }
    }

    /// Publish merged prose straight onto the scene without touching the parked
    /// Drive copy: validate both files against the merge inputs, snapshot the
    /// scene, save atomically with a guard, then move the unchanged copy to
    /// Trash and record both in one undoable `Settled` step.
    pub(crate) fn finish_merge(&mut self, copy: PathBuf, text: String, automatic: bool) {
        self.finish_merge_checked(copy, text, automatic, None);
    }

    fn finish_merge_checked(
        &mut self,
        copy: PathBuf,
        text: String,
        automatic: bool,
        expected: Option<(&[Piece], &[Choice])>,
    ) {
        let before = self.overlay.clone();
        let finish_overlay = |this: &mut Self, ok: bool| {
            if automatic {
                this.overlay = before.clone();
            } else if !ok {
                this.overlay = Overlay::None;
            } else {
                this.overlay = if this.conflicts().is_empty() {
                    Overlay::None
                } else {
                    Overlay::Conflicts { sel: 0 }
                };
            }
        };

        self.flush();
        if !self.save_before_project_change() {
            if automatic {
                self.overlay = before;
            }
            return;
        }
        if self.project.dirty_count() != 0 || self.tree_stale {
            finish_overlay(self, false);
            self.msg = "merge is waiting for saved words and source changes to be re-read".into();
            return;
        }
        let Some(ci) = self.project.nodes.iter().position(|n| n.path == copy) else {
            finish_overlay(self, false);
            self.msg = "that copy isn't there any more".into();
            return;
        };
        let Some(orig) = self.original_of(ci) else {
            finish_overlay(self, false);
            self.msg = "this copy can't be merged; take it, keep the scene, or keep both".into();
            return;
        };
        let original = self.project.nodes[orig].path.clone();
        let title = self.project.nodes[orig].title.clone();
        let orig_seen = self.project.nodes[orig].seen;
        let copy_seen = self.project.nodes[ci].seen;
        let root = self.project.root.clone();

        let Some(base_path) = self.merge_base_of(&copy) else {
            finish_overlay(self, false);
            self.msg = "left both as they were: shared version is unavailable".into();
            return;
        };
        let base = match std::fs::read_to_string(&base_path) {
            Ok(s) => s,
            Err(e) => {
                finish_overlay(self, false);
                self.msg = format!("left both as they were: {e}");
                return;
            }
        };
        let ours = match std::fs::read_to_string(&original) {
            Ok(s) => s,
            Err(e) => {
                finish_overlay(self, false);
                self.msg = format!("left both as they were: {e}");
                return;
            }
        };
        let theirs = match std::fs::read_to_string(&copy) {
            Ok(s) => s,
            Err(e) => {
                finish_overlay(self, false);
                self.msg = format!("left both as they were: {e}");
                return;
            }
        };

        let orig_fp = grimoire_core::sync::Fingerprint::of(&ours);
        let copy_fp = grimoire_core::sync::Fingerprint::of(&theirs);
        let written = crate::app::write_stamp;
        let now = crate::app::HeldMerge {
            copy: copy.clone(),
            scene: (orig_fp, written(&original)),
            theirs: (copy_fp, written(&copy)),
        };
        // A hold lasts only while both files stay exactly as they were: any
        // write, even one that puts the old text back, makes the merge new.
        self.held_merges
            .retain(|held| held.copy.exists() && (held.copy != copy || *held == now));
        if automatic && self.held_merges.contains(&now) {
            // Rolled back before with these same versions; wait for a change
            // or for the writer to settle it in Conflicts.
            finish_overlay(self, false);
            return;
        }
        if orig_seen.is_some_and(|s| s != orig_fp) || copy_seen.is_some_and(|s| s != copy_fp) {
            finish_overlay(self, false);
            self.msg = format!(
                "left both as they were: {title} or its Drive copy changed on disk — read it again first"
            );
            return;
        }
        let live_pieces = merge::three_way(&base, &ours, &theirs);
        let inputs_match = match expected {
            Some((pieces, choices)) => {
                live_pieces == pieces && merge::assemble(&live_pieces, choices) == text
            }
            None => merge::clashes(&live_pieces) == 0 && merge::assemble(&live_pieces, &[]) == text,
        };
        if !inputs_match {
            finish_overlay(self, false);
            self.msg = format!(
                "left both as they were: {title} or its Drive copy changed on disk — review the merge again"
            );
            return;
        }

        if let Err(e) = grimoire_core::history::snapshot(&root, &original, &ours, None) {
            finish_overlay(self, false);
            self.msg = format!("left both as they were: {e}");
            return;
        }

        let seen = orig_seen.or(Some(orig_fp));
        match grimoire_core::sync::save_guarded(&original, &text, seen) {
            Ok(grimoire_core::sync::SaveOutcome::Written) => {}
            Ok(grimoire_core::sync::SaveOutcome::Conflict { .. }) => {
                finish_overlay(self, false);
                self.msg = format!(
                    "left both as they were: {title} changed on disk just now — read it again first"
                );
                return;
            }
            Err(e) => {
                finish_overlay(self, false);
                self.msg = format!("left both as they were: {e}");
                return;
            }
        }

        enum RetireOutcome {
            Trashed(std::path::PathBuf),
            TrashedWithWarning(std::path::PathBuf, String),
        }

        let retire_result: anyhow::Result<RetireOutcome> = (|| {
            let live_copy = std::fs::read_to_string(&copy)?;
            if grimoire_core::sync::Fingerprint::of(&live_copy) != copy_fp {
                anyhow::bail!("the Drive copy changed on disk before it could be moved");
            }
            // Whatever reached Trash must be the version that was reviewed. A
            // copy that changed between our check and the rename is put back
            // rather than settled as if it had been merged.
            let settle_moved = |to: std::path::PathBuf,
                                warning: Option<String>|
             -> anyhow::Result<RetireOutcome> {
                match std::fs::read_to_string(&to) {
                    Ok(moved_text)
                        if grimoire_core::sync::Fingerprint::of(&moved_text) == copy_fp =>
                    {
                        Ok(match warning {
                            Some(warning) => RetireOutcome::TrashedWithWarning(to, warning),
                            None => RetireOutcome::Trashed(to),
                        })
                    }
                    Ok(_) => match restore_without_clobber(&to, &copy) {
                        Ok(()) => {
                            anyhow::bail!(
                                "the Drive copy changed on disk while being moved to Trash"
                            )
                        }
                        Err(_) => {
                            anyhow::bail!(
                                "the Drive copy changed on disk while being moved to Trash and couldn't be put back (kept at {})",
                                to.display()
                            )
                        }
                    },
                    Err(err) => match restore_without_clobber(&to, &copy) {
                        Ok(()) => Err(err.into()),
                        Err(_) => Err(anyhow::anyhow!(
                            "{err}; moved Drive copy kept at {}",
                            to.display()
                        )),
                    },
                }
            };
            match project::trash(&root, &copy) {
                Ok(to) => settle_moved(to, None),
                // The copy reached Trash before a later step failed. Settle
                // the exact item that was moved, never a guess by name.
                Err(err) => match err.downcast_ref::<project::TrashedTo>() {
                    Some(moved) => settle_moved(moved.target.clone(), Some(format!("{err:#}"))),
                    None => Err(err),
                },
            }
        })();

        let (trashed, retire_warning) = match retire_result {
            Ok(RetireOutcome::Trashed(to)) => (to, None),
            Ok(RetireOutcome::TrashedWithWarning(to, warn)) => (to, Some(warn)),
            Err(e) => {
                let merged_fp = grimoire_core::sync::Fingerprint::of(&text);
                match grimoire_core::sync::rollback_guarded(&original, &ours, merged_fp) {
                    Ok(grimoire_core::sync::RollbackOutcome::Restored { kept }) => {
                        let _ = self.reload_tree();
                        finish_overlay(self, false);
                        self.msg = format!(
                            "put {title} back and kept the merged text at {}: couldn't move the Drive copy to Trash ({e})",
                            kept.display()
                        );
                    }
                    Ok(grimoire_core::sync::RollbackOutcome::Unchanged { on_disk }) => {
                        if grimoire_core::sync::Fingerprint::of(&on_disk) == merged_fp {
                            self.record(TreeStep::Settled {
                                what: format!("merge Drive's edits into {title}"),
                                moves: Vec::new(),
                                texts: vec![(original.clone(), ours, text)],
                                links: false,
                            });
                            let _ = self.reload_tree();
                            finish_overlay(self, false);
                            let m = self.mod_label();
                            self.msg = format!(
                                "merged {title}, but couldn't move the Drive copy to Trash ({e}) or roll back automatically; copy kept beside scene · {m}Z undoes"
                            );
                        } else {
                            let _ = self.reload_tree();
                            finish_overlay(self, false);
                            self.msg = format!(
                                "merge incomplete: couldn't move the Drive copy to Trash ({e}), and {title} changed on disk so rollback was skipped (earlier version saved in history) — review both files"
                            );
                        }
                    }
                    Ok(grimoire_core::sync::RollbackOutcome::ExchangedWithConflict {
                        preserved,
                    }) => {
                        let _ = self.reload_tree();
                        finish_overlay(self, false);
                        self.msg = format!(
                            "merge incomplete: couldn't move the Drive copy to Trash ({e}), and {title} changed during rollback — newer edit kept at {} — review both files",
                            preserved.display()
                        );
                    }
                    Err(rb_err) => {
                        let still_merged =
                            std::fs::read_to_string(&original).ok().is_some_and(|live| {
                                grimoire_core::sync::Fingerprint::of(&live) == merged_fp
                            });
                        if still_merged {
                            self.record(TreeStep::Settled {
                                what: format!("merge Drive's edits into {title}"),
                                moves: Vec::new(),
                                texts: vec![(original.clone(), ours, text)],
                                links: false,
                            });
                            let _ = self.reload_tree();
                            finish_overlay(self, false);
                            self.msg = format!(
                                "merged {title}, but couldn't move the Drive copy to Trash ({e}) or roll back ({rb_err}); copy kept beside scene"
                            );
                        } else {
                            let _ = self.reload_tree();
                            finish_overlay(self, false);
                            self.msg = format!(
                                "merge incomplete: couldn't move the Drive copy to Trash ({e}) or roll back {title} ({rb_err}); earlier version saved in history — check both files"
                            );
                        }
                    }
                }
                // Trying the same merge on every tick would keep another copy
                // of it each time. Hold it only when the scene is back as it
                // was and the copy is still the one reviewed; anything newer
                // gets its own first try.
                let fp_of = |path: &Path| {
                    std::fs::read_to_string(path)
                        .ok()
                        .map(|text| grimoire_core::sync::Fingerprint::of(&text))
                };
                if automatic && fp_of(&original) == Some(orig_fp) && fp_of(&copy) == Some(copy_fp) {
                    self.held_merges.push(crate::app::HeldMerge {
                        copy: copy.clone(),
                        scene: (orig_fp, written(&original)),
                        theirs: (copy_fp, written(&copy)),
                    });
                }
                return;
            }
        };

        let moves = vec![(copy.clone(), trashed)];
        self.close_beside_of(&copy);
        self.close_if_trashed(&moves);
        self.follow_many(&moves);
        self.record(TreeStep::Settled {
            what: format!("merge Drive's edits into {title}"),
            moves,
            texts: vec![(original.clone(), ours, text)],
            links: false,
        });
        retire_pending_entry(&mut self.deck.shell.backup.sync.pending, &root, &copy);

        if let Err(e) = self.reload_tree() {
            finish_overlay(self, false);
            self.msg =
                format!("merged Drive's edits into {title}, but couldn't re-read the tree: {e}");
            return;
        }
        finish_overlay(self, true);
        let m = self.mod_label();
        self.msg = match retire_warning {
            Some(warn) => format!(
                "merged Drive's edits into {title}; Drive copy moved to Trash, but follow-up step failed ({warn}) · {m}Z undoes"
            ),
            None => format!("merged Drive's edits into {title} · {m}Z undoes"),
        };
    }

    fn close_beside_of(&mut self, copy: &Path) {
        if self.beside.as_ref().is_some_and(|b| b.path == copy) {
            self.close_beside();
        }
    }

    /// Settle the copy at `copy` the way chosen, and make it one undo step.
    pub(crate) fn settle_copy(
        &mut self,
        copy: PathBuf,
        how: Settle,
        shown: (Option<Fingerprint>, Option<Fingerprint>),
    ) {
        self.flush();
        if !self.save_before_project_change() {
            return;
        }
        let Some(ci) = self.project.nodes.iter().position(|n| n.path == copy) else {
            self.overlay = Overlay::None;
            self.msg = "that copy isn't there any more".into();
            return;
        };
        let label = self.project.nodes[ci]
            .copy_of
            .as_ref()
            .map_or("copy", |c| c.source.label())
            .to_string();
        let title = self.original_of(ci).map_or_else(
            || self.project.nodes[ci].title.clone(),
            |o| self.project.nodes[o].title.clone(),
        );
        // By its name, not by the tree: a scene that was gone may be back.
        let original = self.project.nodes[ci]
            .copy_of
            .as_ref()
            .map(|of| copy.with_file_name(format!("{}.md", of.original)));
        let now = original.as_deref().and_then(Fingerprint::read);
        if (now, Fingerprint::read(&copy)) != shown {
            self.overlay = Overlay::Conflicts { sel: 0 };
            if self.reload_tree().is_ok()
                && let Some(ci) = self
                    .project
                    .nodes
                    .iter()
                    .position(|n| n.path == copy && n.copy_of.is_some())
            {
                self.show_conflict(ci);
            }
            self.msg = "one of the two has changed since · compare them again, then choose".into();
            return;
        }
        let root = self.project.root.clone();
        self.close_beside_of(&copy);
        let done = match project::settle_compared(&root, &copy, how, shown.0, shown.1) {
            Ok(done) => done,
            Err(e) => {
                self.overlay = Overlay::None;
                self.msg = format!("couldn't settle it: {e}");
                return;
            }
        };
        self.close_if_trashed(&done.moves);
        self.follow_many(&done.moves);
        let m = self.mod_label();
        let (what, said) = match how {
            Settle::TakeCopy => (
                format!("take the {label} of {title}"),
                format!(
                    "{title} has the {label}'s words now, and its own are in its history (H) · {m}Z undoes"
                ),
            ),
            Settle::KeepOriginal => (
                format!("keep {title} over its {label}"),
                format!("kept {title} as it was · the {label} is in the trash · {m}Z undoes"),
            ),
            Settle::KeepBoth => (
                format!("keep both versions of {title}"),
                format!(
                    "kept both · the {label} is a scene of its own, right after it · {m}Z undoes"
                ),
            ),
        };
        let (kept, warning) = (done.kept.clone(), done.warning.clone());
        self.record(TreeStep::Settled {
            what,
            moves: done.moves,
            texts: done.texts,
            links: done.links,
        });
        if let Err(e) = self.reload_tree() {
            self.overlay = Overlay::None;
            self.msg = format!("settled, but couldn't re-read the tree: {e}");
            return;
        }
        if let Some(i) = kept.and_then(|k| self.project.nodes.iter().position(|n| n.path == k)) {
            self.reveal(i);
        }
        // More to settle: back to the list; otherwise done.
        // A warning is read first: the copy it's about is still in the list.
        self.overlay = if warning.is_some() || self.conflicts().is_empty() {
            Overlay::None
        } else {
            Overlay::Conflicts { sel: 0 }
        };
        self.msg = warning.unwrap_or(said);
    }

    /// Settle a copy as it is this moment, without the box.
    #[cfg(test)]
    pub(crate) fn settle_as_it_is(&mut self, copy: PathBuf, how: Settle) {
        let Overlay::Settle { seen, .. } = self.settle_box(copy.clone()) else {
            unreachable!()
        };
        self.settle_copy(copy, how, seen);
    }
}

/// Both versions of a clash, each wrapped in full and scrolled on its own, with
/// the words that differ between them marked.
pub(super) fn draw_merge(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Merge {
        copy,
        pieces,
        choices,
        side,
        scroll,
        ..
    } = &app.overlay
    else {
        return;
    };
    let total = merge::clashes(pieces);
    let Some(clash) = pieces
        .iter()
        .filter_map(|p| match p {
            Piece::Clash(c) => Some(c),
            Piece::Same(_) => None,
        })
        .nth(choices.len())
    else {
        return;
    };
    let box_area = centred(area, 84, area.height.saturating_sub(4).min(32));
    f.render_widget(Clear, box_area);
    let title = if copy.is_some() {
        "MERGE"
    } else {
        "MERGE PRACTICE"
    };
    let block = pane_block(title, true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let iw = inner.width as usize;
    // Title, blank, two headings, blank and hints around the two versions.
    let room = ((inner.height as usize).saturating_sub(6) / 2).max(1);
    let row = |y: usize, h: usize| {
        Rect {
            x: inner.x,
            y: inner.y.saturating_add(y as u16),
            width: inner.width,
            height: h as u16,
        }
        .intersection(inner)
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            format!(
                " Clash {} of {total}: WrOS and Drive changed this paragraph differently.",
                choices.len() + 1
            ),
            Style::default().fg(t.text),
        )),
        row(0, 1),
    );
    let plain = Style::default().fg(t.text);
    let marked = Style::default()
        .fg(t.warn)
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
    let whitespace_only = clash.mine.trim().is_empty() && clash.theirs.trim().is_empty();
    let words = if whitespace_only {
        let show_eol = eol_signature(&clash.mine) != eol_signature(&clash.theirs);
        [
            vec![(
                visible_whitespace_label_with_eol(&clash.mine, show_eol),
                true,
            )],
            vec![(
                visible_whitespace_label_with_eol(&clash.theirs, show_eol),
                true,
            )],
        ]
    } else {
        marked_words(&clash.mine, &clash.theirs)
    };
    let mut panes = [(Rect::default(), 0); 2];
    let mut y = 2;
    for (i, name) in ["1  Yours", "2  Drive's"].into_iter().enumerate() {
        let wrapped = wrap_marked(&words[i], iw.saturating_sub(5), plain, marked);
        let max = wrapped.len().saturating_sub(room);
        let top = scroll[i].min(max);
        let mut head = format!("{} {name}", if *side == i { "▸" } else { " " });
        if max > 0 {
            head += &format!(
                "    lines {}–{} of {}",
                top + 1,
                (top + room).min(wrapped.len()),
                wrapped.len()
            );
        }
        let mut style = Style::default().fg(t.accent);
        if *side == i {
            style = style.add_modifier(Modifier::BOLD);
        }
        f.render_widget(Paragraph::new(Span::styled(head, style)), row(y, 1));
        let pane = row(y + 1, room);
        let shown: Vec<Line> = wrapped
            .into_iter()
            .skip(top)
            .take(room)
            .map(|mut line| {
                line.spans.insert(0, Span::raw("    "));
                line
            })
            .collect();
        f.render_widget(Paragraph::new(shown), pane);
        panes[i] = (pane, max);
        y += 1 + room;
    }
    app.merge_panes.set(panes);
    let hints = if panes.iter().any(|p| p.1 > 0) {
        " 1 yours  2 Drive's  3 both, yours first  tab ↑↓ scroll  esc back"
    } else {
        " 1 yours   2 Drive's   3 both, yours first   esc back"
    };
    f.render_widget(Paragraph::new(hint_line(hints, t)), row(y + 1, 1));
}

/// Each version's words, marked where they differ from the other version.
fn marked_words(mine: &str, theirs: &str) -> [Vec<(String, bool)>; 2] {
    use grimoire_core::history::{Piece as Diff, diff};
    let mut out = [Vec::new(), Vec::new()];
    for piece in diff(mine, theirs) {
        match piece {
            Diff::Same(s) => {
                out[0].push((s.clone(), false));
                out[1].push((s, false));
            }
            Diff::Removed(s) => out[0].push((s, true)),
            Diff::Added(s) => out[1].push((s, true)),
        }
    }
    out
}

/// Word-wrap runs of text at most `width` columns wide, marked runs in their
/// own style. Lines break at spaces and at the text's own line ends; only a
/// word wider than the whole line is cut.
fn wrap_marked(
    runs: &[(String, bool)],
    width: usize,
    plain: Style,
    marked: Style,
) -> Vec<Line<'static>> {
    let width = width.max(4);
    // Words, each made of styled pieces and starting with its space; None is a line end.
    let mut words: Vec<Option<Vec<(String, Style)>>> = vec![Some(Vec::new())];
    for (text, changed) in runs {
        let style = if *changed { marked } else { plain };
        for ch in text.chars() {
            match ch {
                '\n' => words.extend([None, Some(Vec::new())]),
                ' ' | '\t' => words.push(Some(vec![(" ".into(), style)])),
                _ => {
                    let Some(Some(word)) = words.last_mut() else {
                        continue;
                    };
                    match word.last_mut() {
                        Some((piece, s)) if *s == style => piece.push(ch),
                        _ => word.push((ch.to_string(), style)),
                    }
                }
            }
        }
    }
    let mut lines = Vec::new();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used = 0;
    for word in words {
        let Some(mut word) = word else {
            lines.push(Line::from(std::mem::take(&mut spans)));
            used = 0;
            continue;
        };
        let len: usize = word.iter().map(|(p, _)| p.chars().count()).sum();
        if used > 0 && used + len > width {
            lines.push(Line::from(std::mem::take(&mut spans)));
            used = 0;
        }
        // A line never starts with the space between two words.
        if used == 0
            && let Some((first, _)) = word.first_mut()
            && first.starts_with(' ')
        {
            first.remove(0);
        }
        for (mut piece, style) in word {
            while used + piece.chars().count() > width {
                let head: String = piece.chars().take(width - used).collect();
                piece = piece.chars().skip(width - used).collect();
                spans.push(Span::styled(head, style));
                lines.push(Line::from(std::mem::take(&mut spans)));
                used = 0;
            }
            used += piece.chars().count();
            if !piece.is_empty() {
                spans.push(Span::styled(piece, style));
            }
        }
    }
    if !spans.is_empty() || lines.is_empty() {
        lines.push(Line::from(spans));
    }
    lines
}

/// How much longer or shorter the copy is than its scene, in words.
fn difference(app: &App, copy: usize) -> String {
    let theirs = app.project.nodes[copy].words() as i64;
    let Some(orig) = app.original_of(copy) else {
        return "its scene is gone".into();
    };
    let ours = app.project.nodes[orig].words() as i64;
    match theirs - ours {
        0 => "same length".into(),
        d if d > 0 => format!("{d} word{} longer", if d == 1 { "" } else { "s" }),
        d => format!("{} word{} shorter", -d, if d == -1 { "" } else { "s" }),
    }
}

fn modified(app: &App, i: usize) -> String {
    std::fs::metadata(&app.project.nodes[i].path)
        .and_then(|m| m.modified())
        .map(|t| when_label(chrono::DateTime::<chrono::Local>::from(t)))
        .unwrap_or_default()
}

pub(super) fn draw_conflicts(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Conflicts { sel } = &app.overlay else {
        return;
    };
    let list = app.conflicts();
    let rows = list
        .len()
        .min(area.height.saturating_sub(10) as usize)
        .max(1);
    let box_area = centred(area, 78, rows as u16 + 8);
    f.render_widget(Clear, box_area);
    let block = pane_block("SETTLE CONFLICTS", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let iw = inner.width as usize;

    let mut lines = vec![
        Line::from(Span::styled(
            " Two devices wrote the same scene. Each copy below is the version",
            Style::default().fg(t.text),
        )),
        Line::from(Span::styled(
            " that lost. Nothing is gone until you choose, and never after.",
            Style::default().fg(t.dim),
        )),
        Line::from(""),
    ];
    let start = (*sel + 1).saturating_sub(rows);
    for (k, &i) in list.iter().enumerate().skip(start).take(rows) {
        let on = k == *sel;
        let title = app.original_of(i).map_or_else(
            || app.project.nodes[i].title.clone(),
            |o| app.project.nodes[o].title.clone(),
        );
        let label = app.project.nodes[i]
            .copy_of
            .as_ref()
            .map_or("copy", |c| c.source.label());
        let detail = format!("{} · {}", modified(app, i), difference(app, i));
        let left = format!(" {} {title} · {label}", if on { "▸" } else { " " });
        let room = iw.saturating_sub(left.chars().count() + 2);
        lines.push(
            Line::from(vec![
                Span::styled(
                    left,
                    Style::default().fg(if on { t.accent } else { t.text }),
                ),
                Span::styled(
                    format!("  {}", truncate(&detail, room)),
                    Style::default().fg(t.dim),
                ),
            ])
            .style(if on {
                Style::default().bg(t.sel)
            } else {
                Style::default()
            }),
        );
    }
    lines.push(Line::from(""));
    lines.push(hint_line(" ↑↓ choose   ↵ see both   esc close", t));
    f.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn draw_settle(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Settle { copy, sel, .. } = &app.overlay else {
        return;
    };
    let Some(ci) = app.project.nodes.iter().position(|n| &n.path == copy) else {
        return;
    };
    let label = app.project.nodes[ci]
        .copy_of
        .as_ref()
        .map_or("copy", |c| c.source.label());
    let title = app.original_of(ci).map_or_else(
        || app.project.nodes[ci].title.clone(),
        |o| app.project.nodes[o].title.clone(),
    );
    // Low on the screen, so both versions stay readable above it.
    let w = area.width.saturating_sub(4).min(84);
    let h = 11u16.min(area.height);
    let box_area = Rect::new(
        area.x + (area.width.saturating_sub(w)) / 2,
        area.bottom().saturating_sub(h + 1),
        w,
        h,
    );
    f.render_widget(Clear, box_area);
    let block = pane_block("SETTLE", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let iw = inner.width as usize;
    let side = app.beside.as_ref().is_some_and(|b| &b.path == copy);
    let intro = if side {
        format!(
            " {title} on the left, the {label} on the right ({}).",
            difference(app, ci)
        )
    } else {
        format!(" The {label} of {title} ({}).", difference(app, ci))
    };
    let mut choices = vec![
        (
            format!("Take the {label}"),
            "the scene's own words go to its history",
        ),
        (
            "Keep the scene as it is".to_string(),
            "the copy goes to the trash",
        ),
        (
            "Keep both".to_string(),
            "the copy becomes a scene of its own, right after it",
        ),
    ];
    if app.merge_base_of(copy).is_some() {
        choices.push((
            "Merge paragraph by paragraph".to_string(),
            "keep each side's changes; choose where both changed",
        ));
    }
    let mut lines = vec![
        Line::from(Span::styled(
            truncate(&intro, iw),
            Style::default().fg(t.text),
        )),
        Line::from(""),
    ];
    for (k, (what, why)) in choices.iter().enumerate() {
        let on = k == *sel;
        let lead = format!(" {} {}  {what}", if on { "▸" } else { " " }, k + 1);
        let room = iw.saturating_sub(lead.chars().count() + 3);
        lines.push(
            Line::from(vec![
                Span::styled(
                    lead,
                    Style::default().fg(if on { t.accent } else { t.text }),
                ),
                Span::styled(
                    format!(" · {}", truncate(why, room)),
                    Style::default().fg(t.dim),
                ),
            ])
            .style(if on {
                Style::default().bg(t.sel)
            } else {
                Style::default()
            }),
        );
    }
    lines.push(Line::from(""));
    let m = app.mod_label();
    lines.push(hint_line(
        &format!(" ↑↓ choose   ↵ do it   esc back   {m}Z undoes it after"),
        t,
    ));
    f.render_widget(Paragraph::new(lines), inner);
}

fn retire_pending_entry(pending: &mut Vec<crate::sync_service::Pending>, root: &Path, copy: &Path) {
    if copy.exists() {
        // A replacement arrived at the same parked path after Trash took the
        // verified copy: keep the conflict pending for manual settlement, but
        // clear the stale merge base so neither manual nor automatic merge can
        // reuse the earlier copy's base.
        for p in pending.iter_mut() {
            if root.join(&p.parked) == copy {
                p.merge_base = None;
            }
        }
    } else {
        pending.retain(|p| root.join(&p.parked) != copy);
    }
}

fn restore_without_clobber(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::hard_link(from, to)?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

fn eol_signature(text: &str) -> (usize, usize) {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count().saturating_sub(crlf);
    (lf, crlf)
}

#[cfg(test)]
fn visible_whitespace_label(text: &str) -> String {
    visible_whitespace_label_with_eol(text, false)
}

fn visible_whitespace_label_with_eol(text: &str, show_eol: bool) -> String {
    if text.is_empty() {
        return "(empty)".to_owned();
    }
    let (lf, crlf) = eol_signature(text);
    let newlines = lf + crlf;
    let spaces = text.chars().filter(|&c| c == ' ').count();
    let tabs = text.chars().filter(|&c| c == '\t').count();
    let mut parts = Vec::new();
    if newlines > 0 {
        if show_eol {
            if lf > 0 {
                parts.push(format!("{lf} LF"));
            }
            if crlf > 0 {
                parts.push(format!("{crlf} CRLF"));
            }
        } else {
            let word = if newlines == 1 {
                "line break"
            } else {
                "line breaks"
            };
            parts.push(format!("{newlines} {word}"));
        }
    }
    if spaces > 0 {
        let word = if spaces == 1 { "space" } else { "spaces" };
        parts.push(format!("{spaces} {word}"));
    }
    if tabs > 0 {
        let word = if tabs == 1 { "tab" } else { "tabs" };
        parts.push(format!("{tabs} {word}"));
    }
    if parts.is_empty() {
        "(whitespace)".to_owned()
    } else {
        format!("({})", parts.join(", "))
    }
}

#[cfg(test)]
mod conflict_restore_tests {
    use super::*;

    #[test]
    fn restore_without_clobber_preserves_new_arrival() {
        let dir = std::env::temp_dir().join(format!("wros-r264e-noclobber-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let trashed = dir.join("trashed.md");
        let parked = dir.join("parked.md");
        std::fs::write(&trashed, "old drive").unwrap();
        std::fs::write(&parked, "new arrival").unwrap();

        assert!(restore_without_clobber(&trashed, &parked).is_err());
        assert_eq!(std::fs::read_to_string(&parked).unwrap(), "new arrival");
        assert_eq!(std::fs::read_to_string(&trashed).unwrap(), "old drive");

        std::fs::remove_file(&parked).unwrap();
        restore_without_clobber(&trashed, &parked).unwrap();
        assert_eq!(std::fs::read_to_string(&parked).unwrap(), "old drive");
        assert!(!trashed.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn retire_pending_entry_clears_base_when_replacement_exists() {
        let dir =
            std::env::temp_dir().join(format!("wros-r264i-retire-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("scene (from drive).md");
        std::fs::write(&copy, "replacement copy").unwrap();

        let mut pending = vec![crate::sync_service::Pending {
            path: "scene.md".into(),
            parked: "scene (from drive).md".into(),
            merge_base: Some(dir.join("old-base.md").to_string_lossy().into_owned()),
        }];

        // Replacement exists at the same parked path: keep entry, clear merge_base.
        retire_pending_entry(&mut pending, &dir, &copy);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].merge_base, None);

        // No replacement at the parked path: drop the entry completely.
        std::fs::remove_file(&copy).unwrap();
        retire_pending_entry(&mut pending, &dir, &copy);
        assert!(pending.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod whitespace_label_tests {
    use super::*;

    #[test]
    fn whitespace_only_choices_render_visible_labels() {
        assert_eq!(visible_whitespace_label(""), "(empty)");
        assert_eq!(visible_whitespace_label("\n"), "(1 line break)");
        assert_eq!(visible_whitespace_label("\n\n"), "(2 line breaks)");
        assert_eq!(visible_whitespace_label("  \n"), "(1 line break, 2 spaces)");
    }

    #[test]
    fn whitespace_labels_distinguish_lf_and_crlf_when_different() {
        let show = eol_signature("\n\n") != eol_signature("\r\n\r\n");
        assert!(show);
        assert_eq!(visible_whitespace_label_with_eol("\n\n", show), "(2 LF)");
        assert_eq!(
            visible_whitespace_label_with_eol("\r\n\r\n", show),
            "(2 CRLF)"
        );
        let same = eol_signature("\n\n") != eol_signature("\n\n");
        assert!(!same);
        assert_eq!(
            visible_whitespace_label_with_eol("\n\n", same),
            "(2 line breaks)"
        );
    }
}
