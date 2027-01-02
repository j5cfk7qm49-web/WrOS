#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::to_u16;
use chrono::{DateTime, Local};
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::graph::OperationId;
use grimoire_brain::graph::study::{
    CardConflict, ConflictVersions, DueCard, QueryFilterResult, StudyError, StudyFilter,
    StudySession,
};
use grimoire_brain::model::NodeId;
use grimoire_brain::review::Card;
use grimoire_brain::schema::SavedQuery;
use grimoire_core::editor::Editor;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use super::outline::{commands, draw_draft};
use super::{App, Theme};

#[derive(Clone, Debug)]
enum StudyFilterSource {
    Saved {
        label: String,
        query: SavedQuery,
    },
    Query {
        label: String,
        result: QueryFilterResult,
        item_column: Option<usize>,
    },
}

impl StudyFilterSource {
    fn label(&self) -> &str {
        match self {
            Self::Saved { label, .. } | Self::Query { label, .. } => label,
        }
    }
}

#[derive(Clone, Debug)]
struct ConflictOption {
    label: String,
    /// What the conflict list shows for this version.
    display: String,
    /// The note text saved when this version is picked.
    text: String,
    preferred_cards: Option<Vec<Card>>,
}

struct ConflictReview {
    item: NodeId,
    versions: ConflictVersions,
    options: Vec<ConflictOption>,
    page_start: usize,
    attached_reviews: usize,
    editor: Editor,
    preferred_cards: Option<Vec<Card>>,
    /// The text of the version picked with a number key, when that version
    /// carries a card set. Saving that text unchanged keeps its cards as
    /// they are.
    picked_text: Option<String>,
    /// True when the writer picked an earlier version whose text/card-set pair
    /// was superseded by incoming edits. The draft text is retained, but saving
    /// requires picking a fresh version or explicitly choosing to rebuild cards.
    superseded_pick: bool,
    /// The draft kept when a pick was superseded, set only when that draft
    /// was the picked version's text unchanged. B may save it even when it
    /// is blank, which is how a picked no-cards version resolves.
    superseded_draft: Option<String>,
    editing: bool,
    multi_token: bool,
}

fn preserve_conflict_draft(prev: ConflictReview, updated: &mut ConflictReview) {
    let draft_text = prev.editor.text();
    // Whether the picked text/card-set pair is still on offer, apart from
    // whether the draft is still that text.
    let pick_still_offered = prev.preferred_cards.is_some()
        && prev.picked_text.as_deref().is_some_and(|picked| {
            updated
                .options
                .iter()
                .any(|opt| opt.text == picked && opt.preferred_cards == prev.preferred_cards)
        });
    let draft_unchanged = prev.picked_text.as_deref() == Some(draft_text.as_str());
    updated.editor = prev.editor;
    if pick_still_offered && draft_unchanged {
        updated.picked_text = prev.picked_text;
        updated.preferred_cards = prev.preferred_cards;
        updated.superseded_pick = false;
        updated.superseded_draft = None;
    } else {
        // An edited draft no longer saves the exact card set, but its pick
        // was only superseded if incoming edits removed that pair.
        let newly_superseded = prev.picked_text.is_some() && !pick_still_offered;
        updated.superseded_draft = if newly_superseded && draft_unchanged {
            Some(draft_text)
        } else if prev.superseded_pick {
            prev.superseded_draft
        } else {
            None
        };
        updated.picked_text = None;
        updated.preferred_cards = None;
        updated.superseded_pick = prev.superseded_pick || newly_superseded;
    }
}

impl ConflictReview {
    fn from_conflict(conflict: &CardConflict) -> Self {
        let mut options = Vec::new();
        let mut matched_card_origins = BTreeSet::new();
        if let Some(token_alts) = conflict.text_alternatives.first() {
            for version in token_alts {
                let preferred_cards = conflict
                    .card_set_alternatives
                    .iter()
                    .find(|cards| cards.origin == version.origin)
                    .map(|cards| {
                        matched_card_origins.insert(cards.origin);
                        cards.value.clone()
                    });
                let display = if preferred_cards.as_ref().is_some_and(Vec::is_empty) {
                    format!("{} (no cards)", version.value)
                } else {
                    version.value.clone()
                };
                options.push(ConflictOption {
                    label: origin_label(version.origin),
                    display,
                    text: version.value.clone(),
                    preferred_cards,
                });
            }
        }
        // Offer every saved card set whose origin did not pair with a competing
        // text option (for example, an explicitly empty set saved for a quote
        // containing `::`, or competing card sets when the note text is settled).
        for version in &conflict.card_set_alternatives {
            if matched_card_origins.contains(&version.origin) {
                continue;
            }
            let text = conflict
                .card_set_texts
                .get(&version.origin)
                .cloned()
                .unwrap_or_else(|| conflict.body.clone());
            let display = if version.value.is_empty() {
                if text.is_empty() {
                    "(no cards)".to_owned()
                } else {
                    format!("{text} (no cards)")
                }
            } else {
                version
                    .value
                    .iter()
                    .map(|card| {
                        if card.answer.is_empty() {
                            format!("{} ::", card.prompt)
                        } else {
                            format!("{} :: {}", card.prompt, card.answer)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            options.push(ConflictOption {
                label: origin_label(version.origin),
                display,
                text,
                preferred_cards: Some(version.value.clone()),
            });
        }
        let editor = Editor::from_text(
            options
                .first()
                .map(|opt| opt.text.as_str())
                .unwrap_or_default(),
        );
        let preferred_cards = options.first().and_then(|opt| opt.preferred_cards.clone());
        let picked_text = preferred_cards
            .is_some()
            .then(|| options.first().map(|opt| opt.text.clone()))
            .flatten();
        Self {
            item: conflict.item,
            versions: conflict.versions(),
            options,
            page_start: 0,
            attached_reviews: conflict.attached_events.len(),
            editor,
            preferred_cards,
            picked_text,
            superseded_pick: false,
            superseded_draft: None,
            editing: false,
            multi_token: conflict.multi_token,
        }
    }

    fn summary_text(&self) -> String {
        let mut out = String::from("Card conflict · resolve before grading");
        if self.attached_reviews == 1 {
            out.push_str(" (1 prior review kept)");
        } else if self.attached_reviews > 1 {
            out.push_str(&format!(" ({} prior reviews kept)", self.attached_reviews));
        }
        out.push('\n');
        if self.options.len() > 9 {
            out.push_str(&format!(
                "\nVersions {}–{} of {} · [ previous · ] next",
                self.page_start + 1,
                (self.page_start + 9).min(self.options.len()),
                self.options.len()
            ));
        }
        for (idx, option) in self
            .options
            .iter()
            .skip(self.page_start)
            .take(9)
            .enumerate()
        {
            out.push_str(&format!(
                "\n{}. [{}] {}",
                idx + 1,
                option.label,
                option.display
            ));
        }
        if self.superseded_pick {
            out.push_str(
                "\n\nYour earlier version pick was superseded, so its card set is gone. Your draft text is kept. Pick a version (1-9), or press B to save this draft and rebuild cards from it (if editing, press Esc first). If every saved version has no cards, the item stays card-free.",
            );
        }
        if self.multi_token {
            out.push_str(
                "\n\nThis note has more than one text part, so Study cannot save a resolution here. Press S to set it aside for this session and study your other due cards.",
            );
        }
        out
    }
}

fn origin_label(origin: OperationId) -> String {
    let (device, clock) = match origin {
        OperationId::Legacy(op) => (op.device, op.clock),
        OperationId::Graph(op) => (op.device, op.clock),
    };
    format!("device {device} · time {clock}")
}

/// A grade this long after the last one asks whether the date is right. A card graded on a wrong
/// future date is scheduled from that date, and stays hidden until it comes round.
const DATE_JUMP: i64 = 60 * 24 * 60 * 60;

/// A grade waiting for the writer to say whether today's date is right.
struct DateQuestion {
    card: DueCard,
    grade: u8,
    now: DateTime<Local>,
    last: DateTime<Local>,
    /// `last` is when a card was graded, not just when a note was saved.
    graded: bool,
}

impl DateQuestion {
    fn text(&self) -> String {
        let day = |date: &DateTime<Local>| date.format("%-d %B %Y").to_string();
        format!(
            "Is today really {}?\n\n{} on {}. Study counts from today's date, so a card graded on the wrong day can stay hidden for a long time.",
            day(&self.now),
            if self.graded {
                "You last studied"
            } else {
                "You last saved a note"
            },
            day(&self.last)
        )
    }
}

#[derive(Default)]
pub(super) struct StudyDesk {
    date_question: Option<DateQuestion>,
    #[cfg(test)]
    pub(super) clock: Option<DateTime<Local>>,
    filter: Option<StudyFilterSource>,
    due: Vec<DueCard>,
    conflicted: Vec<CardConflict>,
    conflict: Option<ConflictReview>,
    deferred_conflicts: BTreeMap<NodeId, ConflictVersions>,
    pub(super) all_due: u64,
    reviewed: u64,
    revealed: bool,
    input: Option<Editor>,
    scroll: u16,
}

impl StudyDesk {
    /// Close a conflict once `keep` has the text written for it. Its versions are in the library.
    pub(super) fn put_away(&mut self, keep: &mut impl FnMut(Option<String>) -> bool) -> bool {
        let unsaved = |c: &ConflictReview| {
            let text = c.editor.text();
            let known = c.options.iter().any(|option| option.text == text);
            (!known && !text.trim().is_empty()).then_some(text)
        };
        super::outline::put_away(&mut self.conflict, unsaved, keep)
    }

    pub(super) fn has_input(&self) -> bool {
        self.input.is_some()
            || self.date_question.is_some()
            || self.conflict.as_ref().is_some_and(|c| c.editing)
    }

    /// Close what is only being asked or typed. It needs no library, so it works while that can't
    /// be opened.
    fn cancel(&mut self) -> Option<String> {
        if self.date_question.take().is_some() {
            return Some(
                "Grade not saved · set the date in Settings › System › Date and time".into(),
            );
        }
        if self.input.take().is_none()
            && let Some(conflict) = &mut self.conflict
        {
            conflict.editing = false;
        }
        None
    }

    fn now(&self) -> DateTime<Local> {
        #[cfg(test)]
        if let Some(clock) = self.clock {
            return clock;
        }
        Local::now()
    }

    /// `now` is the time that was checked, so a clock that moves meanwhile changes nothing.
    fn save_grade(
        &mut self,
        store: &mut PagedBrain,
        grade: u8,
        now: DateTime<Local>,
    ) -> anyhow::Result<Option<String>> {
        let Some(card) = self.due.first() else {
            return Ok(None);
        };
        store
            .study_grade_card(card.key, grade, now.fixed_offset())
            .map_err(anyhow::Error::msg)?;
        self.reviewed = self.reviewed.saturating_add(1);
        self.revealed = false;
        self.scroll = 0;
        self.refresh(store)?;
        Ok(Some(format!("Grade {grade} saved")))
    }

    fn deferred_count(&self) -> usize {
        self.conflicted
            .iter()
            .filter(|c| self.deferred_conflicts.contains_key(&c.item))
            .count()
    }

    fn open_session(
        &self,
        store: &mut PagedBrain,
        now: i64,
        filter: Option<&StudyFilterSource>,
    ) -> anyhow::Result<StudySession> {
        match filter {
            None => store
                .study_session(now, StudyFilter::All)
                .map_err(anyhow::Error::msg),
            Some(StudyFilterSource::Saved { query, .. }) => store
                .study_session_for_saved_query(now, Some(query))
                .map_err(anyhow::Error::msg),
            Some(StudyFilterSource::Query {
                result,
                item_column,
                ..
            }) => store
                .study_session(
                    now,
                    StudyFilter::Query {
                        result: result.clone(),
                        item_column: *item_column,
                    },
                )
                .map_err(anyhow::Error::msg),
        }
    }

    pub(super) fn refresh(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        let now = self.now().timestamp();
        let all = store
            .study_session(now, StudyFilter::All)
            .map_err(anyhow::Error::msg)?;
        let current = match &self.filter {
            Some(filter) => self.open_session(store, now, Some(filter))?,
            None => all.clone(),
        };
        let next_card = current
            .next_due()
            .map(|c| (c.key, c.prompt.as_str(), c.answer.as_str()));
        let prev_card = self
            .due
            .first()
            .map(|c| (c.key, c.prompt.as_str(), c.answer.as_str()));
        if prev_card != next_card {
            self.revealed = false;
            self.scroll = 0;
        }
        let active_conflicts: BTreeMap<NodeId, ConflictVersions> = all
            .conflicted()
            .iter()
            .map(|c| (c.item, c.versions()))
            .collect();
        self.deferred_conflicts
            .retain(|item, versions| active_conflicts.get(item) == Some(versions));
        self.all_due = all.due_count() as u64;
        self.due = current.due_cards().to_vec();
        // The grade was for one card. If that card changed or went, so does the question.
        if let Some(question) = &self.date_question
            && self.due.first().is_none_or(|due| {
                due.key != question.card.key
                    || due.prompt != question.card.prompt
                    || due.answer != question.card.answer
            })
        {
            self.date_question = None;
        }
        self.conflicted = current.conflicted().to_vec();
        let next_conflict = self
            .conflicted
            .iter()
            .find(|c| !self.deferred_conflicts.contains_key(&c.item));
        match next_conflict {
            Some(first) => {
                if let Some(existing) = &mut self.conflict
                    && existing.item == first.item
                {
                    if existing.versions == first.versions() {
                        existing.attached_reviews = first.attached_events.len();
                    } else {
                        let prev =
                            std::mem::replace(existing, ConflictReview::from_conflict(first));
                        preserve_conflict_draft(prev, existing);
                        self.revealed = false;
                        self.scroll = 0;
                    }
                } else {
                    self.conflict = Some(ConflictReview::from_conflict(first));
                    self.scroll = 0;
                }
            }
            None => {
                self.conflict = None;
            }
        }
        // A conflict comes before any grade.
        if self.conflict.is_some() {
            self.date_question = None;
        }
        Ok(())
    }

    pub(super) fn paste(&mut self, text: &str) {
        if let Some(input) = &mut self.input {
            let clean: String = text.chars().filter(|c| !c.is_control()).collect();
            input.insert_str(&clean);
        } else if let Some(conflict) = &mut self.conflict
            && conflict.editing
        {
            let clean: String = text
                .replace("\r\n", "\n")
                .chars()
                .filter_map(|c| match c {
                    '\n' | '\r' => Some('\n'),
                    '\t' => Some(' '),
                    c if c.is_control() => None,
                    c => Some(c),
                })
                .collect();
            conflict.editor.insert_str(&clean);
        }
    }

    pub(super) fn edit_history(&mut self, redo: bool) {
        let editor = if let Some(input) = &mut self.input {
            Some(input)
        } else if let Some(conflict) = &mut self.conflict
            && conflict.editing
        {
            Some(&mut conflict.editor)
        } else {
            None
        };
        if let Some(editor) = editor {
            if redo {
                editor.redo();
            } else {
                editor.undo();
            }
        }
    }

    pub(super) fn scroll(&mut self, down: bool) {
        self.scroll = if down {
            self.scroll.saturating_add(1)
        } else {
            self.scroll.saturating_sub(1)
        };
    }

    fn apply_filter(
        &mut self,
        store: &mut PagedBrain,
        next: Option<StudyFilterSource>,
    ) -> anyhow::Result<()> {
        let previous = std::mem::replace(&mut self.filter, next);
        if let Err(error) = self.refresh(store) {
            self.filter = previous;
            return Err(error);
        }
        self.input = None;
        self.reviewed = 0;
        self.revealed = false;
        self.scroll = 0;
        Ok(())
    }

    fn set_filter(&mut self, store: &mut PagedBrain) -> anyhow::Result<()> {
        let Some(input) = &self.input else {
            return Ok(());
        };
        let value = input.text();
        let value = value.trim();
        let next = if value.is_empty() {
            None
        } else if let Some(tag) = value.strip_prefix('#') {
            Some(StudyFilterSource::Saved {
                label: value.to_owned(),
                query: SavedQuery::Tagged(commands::find_tag(store, tag)?),
            })
        } else {
            let note = commands::find_note(store, value)?;
            let query = store
                .details(note)
                .map_err(anyhow::Error::msg)?
                .query
                .ok_or_else(|| anyhow::anyhow!("That note does not have a saved search"))?;
            Some(StudyFilterSource::Saved {
                label: value.to_owned(),
                query,
            })
        };
        self.apply_filter(store, next)
    }

    fn save_conflict_resolution(&mut self, store: &mut PagedBrain) -> anyhow::Result<String> {
        self.save_conflict_resolution_as(store, false)
    }

    /// `rebuild` is the writer's explicit B on a superseded pick: save the
    /// kept draft and rebuild cards from it.
    fn save_conflict_resolution_as(
        &mut self,
        store: &mut PagedBrain,
        rebuild: bool,
    ) -> anyhow::Result<String> {
        let Some(conflict) = &self.conflict else {
            return Ok(String::new());
        };
        if conflict.superseded_pick && !rebuild {
            anyhow::bail!(
                "Earlier version pick was superseded; pick a version (1-9) or press B to rebuild cards from your draft (if editing, press Esc first)"
            );
        }
        let text = conflict.editor.text();
        let exact_card_set_pick = matches!(
            (&conflict.picked_text, &conflict.preferred_cards),
            (Some(picked), Some(_)) if *picked == text
        );
        let matches_blank_option = text.trim().is_empty()
            && conflict
                .options
                .iter()
                .any(|opt| opt.text.trim().is_empty() && opt.text == text);
        let rebuilds_kept_blank_draft = rebuild
            && conflict.superseded_pick
            && conflict.superseded_draft.as_deref() == Some(text.as_str());
        if text.trim().is_empty()
            && !exact_card_set_pick
            && !matches_blank_option
            && !rebuilds_kept_blank_draft
        {
            anyhow::bail!("Card text cannot be blank");
        }
        let outcome = match (&conflict.picked_text, &conflict.preferred_cards) {
            (Some(picked), Some(cards)) if *picked == text => store
                .pick_card_set_version_for_versions(
                    conflict.item,
                    &text,
                    cards,
                    &conflict.versions,
                ),
            _ => store.resolve_card_conflict_for_versions(
                conflict.item,
                &text,
                conflict.preferred_cards.as_deref(),
                &conflict.versions,
            ),
        };
        if let Err(error) = outcome {
            if matches!(
                error.downcast_ref::<StudyError>(),
                Some(StudyError::ConflictVersionsChanged(_))
            ) {
                let previous = self.conflict.take();
                self.revealed = false;
                self.scroll = 0;
                self.refresh(store)?;
                if let (Some(prev), Some(updated)) = (previous, &mut self.conflict)
                    && updated.item == prev.item
                {
                    preserve_conflict_draft(prev, updated);
                }
                anyhow::bail!("Newer versions arrived; review the updated conflict before saving");
            }
            return Err(anyhow::Error::msg(error));
        }
        self.conflict = None;
        self.revealed = false;
        self.scroll = 0;
        self.refresh(store)?;
        Ok("Conflict resolved".into())
    }

    fn key(&mut self, store: &mut PagedBrain, key: KeyEvent) -> anyhow::Result<Option<String>> {
        if key.modifiers == KeyModifiers::CONTROL
            && key.code == KeyCode::Char('s')
            && self.conflict.as_ref().is_some_and(|c| c.editing)
        {
            return Ok(Some(self.save_conflict_resolution(store)?));
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return Ok(None);
        }
        if key.code == KeyCode::Esc && self.has_input() {
            return Ok(self.cancel());
        }
        if let Some(question) = &self.date_question {
            let grade = question.grade;
            let (asked, last) = (question.now.date_naive(), question.last);
            let now = self.now();
            return match key.code {
                // The date moved again while the question was up. Ask about the one it is now.
                KeyCode::Char('y' | 'Y')
                    if key.kind == KeyEventKind::Press
                        && now.date_naive() != asked
                        && now.timestamp().saturating_sub(last.timestamp()) > DATE_JUMP =>
                {
                    if let Some(question) = &mut self.date_question {
                        question.now = now;
                    }
                    Ok(Some("The date has changed · check it again".into()))
                }
                KeyCode::Char('y' | 'Y') if key.kind == KeyEventKind::Press => {
                    // The card can have changed in the desk's other half. That drops the question.
                    self.refresh(store)?;
                    if self.date_question.take().is_none() {
                        return Ok(Some(
                            "Grade not saved · the card or the date has changed since".into(),
                        ));
                    }
                    self.save_grade(store, grade, now)
                }
                KeyCode::Char('n' | 'N') => Ok(self.cancel()),
                KeyCode::Up | KeyCode::Down => {
                    self.scroll(key.code == KeyCode::Down);
                    Ok(None)
                }
                _ => Ok(None),
            };
        }
        if let Some(input) = &mut self.input {
            match key.code {
                KeyCode::Enter => self.set_filter(store)?,
                KeyCode::Char(c) if !c.is_control() => input.insert(c),
                KeyCode::Left => input.left(),
                KeyCode::Right => input.right(),
                KeyCode::Home => input.scene_start(),
                KeyCode::End => input.scene_end(),
                KeyCode::Backspace => input.backspace(),
                KeyCode::Delete => input.delete(),
                _ => {}
            }
            return Ok(None);
        }
        if let Some(conflict) = &mut self.conflict {
            if conflict.editing {
                match key.code {
                    KeyCode::Enter => {
                        return Ok(Some(self.save_conflict_resolution(store)?));
                    }
                    KeyCode::Char(c) if !c.is_control() => conflict.editor.insert(c),
                    KeyCode::Left => conflict.editor.left(),
                    KeyCode::Right => conflict.editor.right(),
                    KeyCode::Home => conflict.editor.scene_start(),
                    KeyCode::End => conflict.editor.scene_end(),
                    KeyCode::Backspace => conflict.editor.backspace(),
                    KeyCode::Delete => conflict.editor.delete(),
                    _ => {}
                }
                return Ok(None);
            }
            match key.code {
                KeyCode::Char(c @ ('[' | ']')) if conflict.options.len() > 9 => {
                    if c == '[' {
                        conflict.page_start = conflict.page_start.saturating_sub(9);
                    } else if conflict.page_start + 9 < conflict.options.len() {
                        conflict.page_start += 9;
                    }
                    self.scroll = 0;
                    return Ok(None);
                }
                KeyCode::Char(c @ '1'..='9') => {
                    let idx = conflict.page_start + (u32::from(c) - u32::from('1')) as usize;
                    if let Some(option) = conflict.options.get(idx).cloned() {
                        conflict.editor = Editor::from_text(&option.text);
                        conflict.picked_text = option
                            .preferred_cards
                            .is_some()
                            .then(|| option.text.clone());
                        conflict.preferred_cards = option.preferred_cards;
                        conflict.superseded_pick = false;
                        conflict.superseded_draft = None;
                        conflict.editing = true;
                        return Ok(Some(format!(
                            "Picked version {}. Edit or press Enter to save",
                            idx + 1
                        )));
                    }
                    return Ok(Some("Resolve the conflict before grading".into()));
                }
                KeyCode::Char('0') => {
                    return Ok(Some("Resolve the conflict before grading".into()));
                }
                KeyCode::Char('e') => {
                    conflict.editing = true;
                    return Ok(None);
                }
                KeyCode::Char('b') if conflict.superseded_pick => {
                    // The pick stays superseded until the save succeeds, so a
                    // failed save keeps B on offer.
                    return Ok(Some(self.save_conflict_resolution_as(store, true)?));
                }
                KeyCode::Char('s') if key.kind == KeyEventKind::Press => {
                    let item = conflict.item;
                    let versions = conflict.versions.clone();
                    self.deferred_conflicts.insert(item, versions);
                    self.conflict = None;
                    self.scroll = 0;
                    self.refresh(store)?;
                    let msg = if self.conflict.is_some() {
                        "Conflict set aside for this session · next conflict ready"
                    } else if !self.due.is_empty() {
                        "Conflict set aside for this session"
                    } else {
                        "Conflict set aside · no ready cards due"
                    };
                    return Ok(Some(msg.into()));
                }
                KeyCode::Char('r') => {
                    self.refresh(store)?;
                    return Ok(Some(format!("Refreshed · {} due", self.due.len())));
                }
                KeyCode::Char('f') => {
                    self.input = Some(Editor::from_text(
                        self.filter.as_ref().map_or("", StudyFilterSource::label),
                    ));
                }
                KeyCode::Up => self.scroll(false),
                KeyCode::Down => self.scroll(true),
                _ => {}
            }
            return Ok(None);
        }
        match key.code {
            KeyCode::Char('s')
                if key.kind == KeyEventKind::Press && !self.deferred_conflicts.is_empty() =>
            {
                let in_view: BTreeSet<NodeId> = self.conflicted.iter().map(|c| c.item).collect();
                let restored = in_view
                    .iter()
                    .filter(|id| self.deferred_conflicts.remove(id).is_some())
                    .count();
                if restored == 0 {
                    let outside = self.deferred_conflicts.len();
                    let msg = if outside == 1 {
                        "1 set-aside conflict is outside the current filter".to_owned()
                    } else {
                        format!("{outside} set-aside conflicts are outside the current filter")
                    };
                    return Ok(Some(msg));
                }
                self.revealed = false;
                self.scroll = 0;
                self.refresh(store)?;
                if self.conflict.is_some() {
                    return Ok(Some("Showing set-aside conflicts".into()));
                }
            }
            KeyCode::Char('r') => {
                self.refresh(store)?;
                return Ok(Some(format!("Refreshed · {} due", self.due.len())));
            }
            KeyCode::Char('f') => {
                self.input = Some(Editor::from_text(
                    self.filter.as_ref().map_or("", StudyFilterSource::label),
                ));
            }
            KeyCode::Char(' ') | KeyCode::Enter if !self.due.is_empty() => {
                self.revealed = true;
                self.scroll = 0;
            }
            KeyCode::Up => self.scroll(false),
            KeyCode::Down => self.scroll(true),
            KeyCode::Char(c @ '0'..='5') if key.kind == KeyEventKind::Press && self.revealed => {
                let grade = u8::try_from(u32::from(c) - u32::from('0')).unwrap_or(0);
                let now = self.now();
                let last = store.last_studied().map_err(anyhow::Error::msg)?;
                if let Some((last, graded)) = last
                    && let Some(card) = self.due.first().cloned()
                    && now.timestamp().saturating_sub(last) > DATE_JUMP
                    && let Some(last) = DateTime::from_timestamp(last, 0)
                {
                    self.scroll = 0;
                    self.date_question = Some(DateQuestion {
                        card,
                        grade,
                        now,
                        last: last.with_timezone(&Local),
                        graded,
                    });
                    return Ok(None);
                }
                return self.save_grade(store, grade, now);
            }
            _ => {}
        }
        Ok(None)
    }
}

impl App {
    pub(super) fn on_study_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Esc && !self.commonplace.study.has_input() {
            self.open_menu();
            return;
        }
        if let Some(store) = &mut self.commonplace.store {
            self.msg = match self.commonplace.study.key(store, key) {
                Ok(message) => message.unwrap_or_default(),
                Err(error) => format!("Study · {error}"),
            };
        } else if key.code == KeyCode::Esc {
            self.msg = self.commonplace.study.cancel().unwrap_or_default();
        }
    }

    /// Filter Study by a query evaluation result pinned to the current Brain revision.
    /// Rejects cancelled, incomplete, truncated, or stale results with a plain message.
    #[allow(dead_code)]
    pub(crate) fn set_study_query_filter(
        &mut self,
        label: String,
        result: QueryFilterResult,
        item_column: Option<usize>,
    ) -> anyhow::Result<()> {
        let store = self
            .commonplace
            .store
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Open Study first"))?;
        let outcome = self.commonplace.study.apply_filter(
            store,
            Some(StudyFilterSource::Query {
                label,
                result,
                item_column,
            }),
        );
        if let Err(ref error) = outcome {
            self.msg = format!("Study · {error}");
        }
        outcome
    }
}

pub(crate) fn info(app: &App) -> String {
    let desk = &app.commonplace.study;
    let dot = crate::ui::info_separator(app.linux_console);
    let filter = desk
        .filter
        .as_ref()
        .map_or("All cards", StudyFilterSource::label);
    let remaining = desk.due.len() as u64;
    let mut info = format!("Study{dot}{filter}{dot}{remaining} due");
    let deferred = desk.deferred_count();
    if desk.conflict.is_some() {
        let count = desk.conflicted.len().saturating_sub(deferred);
        let word = if count == 1 { "conflict" } else { "conflicts" };
        info.push_str(&format!("{dot}{count} {word}"));
    } else if !desk.due.is_empty() {
        let current = desk.reviewed.saturating_add(1);
        let total = desk.reviewed.saturating_add(remaining);
        info.push_str(&format!("{dot}Card {current} of {total}"));
    }
    if deferred > 0 {
        info.push_str(&format!("{dot}{deferred} set aside"));
    }
    if remaining != desk.all_due {
        info.push_str(&format!("{dot}{} left today", desk.all_due));
    }
    info
}

pub(crate) fn draw(frame: &mut Frame, app: &mut App, area: Rect, theme: &Theme) {
    let desk = &mut app.commonplace.study;
    let panel = Block::new()
        .borders(Borders::TOP | Borders::LEFT | Borders::RIGHT)
        .border_style(Style::default().fg(theme.border));
    let inner = panel.inner(area);
    frame.render_widget(panel, area);
    if inner.is_empty() {
        return;
    }
    let conflict_editing = desk.conflict.as_ref().is_some_and(|c| c.editing);
    let [entry, body, controls] = Layout::vertical([
        Constraint::Length(u16::from(desk.input.is_some() || conflict_editing)),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let deferred = desk.deferred_count();
    let message = if desk.date_question.is_some() {
        "Y Yes, save the grade · N No, I'll fix the date"
    } else if desk.input.is_some() {
        "Enter a #tag or saved search title · empty for all"
    } else if let Some(conflict) = &desk.conflict {
        if conflict.editing {
            "Enter/Ctrl-S Save resolution · Esc Back"
        } else if conflict.superseded_pick {
            "1–9 Pick version · E Edit · B Rebuild cards · S Set aside · ↑↓ Scroll · F Filter"
        } else {
            "1–9 Pick version · E Edit · S Set aside · ↑↓ Scroll · F Filter"
        }
    } else if desk.revealed {
        if deferred > 0 {
            "0–5 Grade · S Review conflicts · ↑↓ Scroll · F Filter"
        } else {
            "0–5 Grade · ↑↓ Scroll · F Filter"
        }
    } else if !desk.due.is_empty() {
        if deferred > 0 {
            "Enter Reveal · S Review conflicts · ↑↓ Scroll · F Filter"
        } else {
            "Enter Reveal · ↑↓ Scroll · F Filter"
        }
    } else if deferred > 0 {
        "S Review conflicts · F Filter · R Refresh"
    } else {
        "F Filter · R Refresh"
    };
    frame.render_widget(
        Paragraph::new(message).style(Style::default().fg(theme.dim)),
        controls,
    );
    if let Some(input) = &mut desk.input {
        draw_draft(frame, input, entry, Style::default().fg(theme.text), true);
    } else if let Some(conflict) = &mut desk.conflict
        && conflict.editing
    {
        draw_draft(
            frame,
            &mut conflict.editor,
            entry,
            Style::default().fg(theme.text),
            true,
        );
    }
    let text = if let Some(question) = &desk.date_question {
        question.text()
    } else if let Some(conflict) = &desk.conflict {
        conflict.summary_text()
    } else {
        match desk.due.first() {
            Some(card) if desk.revealed => format!("{}\n\n{}", card.prompt, card.answer),
            Some(card) => card.prompt.clone(),
            None if deferred > 0 => {
                let word = if deferred == 1 {
                    "conflict"
                } else {
                    "conflicts"
                };
                format!(
                    "No ready cards due. {deferred} {word} set aside for this session; press S to review."
                )
            }
            None => "No cards due.".into(),
        }
    };
    let width = body.width.max(1);
    let content = Paragraph::new(text)
        .wrap(Wrap { trim: false })
        .style(Style::default().fg(theme.text));
    let max_scroll = content
        .line_count(width)
        .saturating_sub(usize::from(body.height));
    desk.scroll = desk.scroll.min(to_u16(max_scroll));
    frame.render_widget(content.scroll((desk.scroll, 0)), body);
}
