//! PDF and audio metadata review UI in the Read desk.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use chrono::Utc;
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::bounded_store::{MediaDestination as FilingDestination, MediaImport};
use grimoire_brain::library::{Edition, EditionKey, MediaKind};
use grimoire_core::editor::Editor;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};

use super::super::epub::edit;
use super::super::{App, CataloguePick, ReadDesk, Theme, draw_draft};
use crate::catalogue::review::{
    FieldKind, FileStatus, LookupPlan, ReviewForm, ReviewLookup, StagedMedia,
};
use crate::catalogue::{Fetch, SearchStatus};

#[derive(Clone, Debug)]
pub(crate) struct MediaTarget {
    pub(crate) project: PathBuf,
    pub(crate) purpose: MediaPurpose,
}

#[derive(Clone, Debug)]
pub(crate) enum MediaPurpose {
    Add(Option<EditionKey>),
}

pub(super) struct PdfReview {
    drop_entry: Option<crate::app::overlays::import::inbox::DropEntry>,
    project: PathBuf,
    staged: StagedMedia,
    stage: Stage,
    lookup: ReviewLookup,
    online: bool,
    selected: usize,
    refresh_dest: bool,
    notice: String,
}

enum Stage {
    Destination {
        filter: Editor,
        editions: Vec<(EditionKey, Edition)>,
    },
    Review {
        destination: MediaDestination,
        editing: Option<(FieldKind, Editor)>,
    },
    LookupPreview {
        destination: MediaDestination,
        editor: Editor,
        plan: Result<LookupPlan, String>,
    },
    LookupResults {
        destination: MediaDestination,
    },
}

enum MediaDestination {
    New(Box<ReviewForm>),
    Existing(EditionKey, Box<Edition>, bool),
}

impl MediaDestination {
    fn form_mut(&mut self) -> Option<&mut ReviewForm> {
        match self {
            Self::New(form) => Some(form),
            Self::Existing(..) => None,
        }
    }

    fn keep_confirmed(&self) -> bool {
        match self {
            Self::New(form) => form.keep_blocked_confirmed,
            Self::Existing(_, _, confirmed) => *confirmed,
        }
    }

    fn confirm_keep(&mut self) {
        match self {
            Self::New(form) => form.keep_blocked_confirmed = true,
            Self::Existing(_, _, confirmed) => *confirmed = true,
        }
    }
}

impl PdfReview {
    pub(super) fn new(
        project: PathBuf,
        staged: StagedMedia,
        purpose: MediaPurpose,
        store: &mut PagedBrain,
        fetch: Arc<dyn Fetch>,
        online: bool,
    ) -> anyhow::Result<Self> {
        let lookup = ReviewLookup::new(fetch, online, staged.media.sha256.clone());
        let stage = match purpose {
            MediaPurpose::Add(Some(key)) => {
                let edition = store
                    .edition(key)
                    .map_err(anyhow::Error::msg)?
                    .context("The selected edition is gone")?;
                Stage::Review {
                    destination: MediaDestination::Existing(key, Box::new(edition), false),
                    editing: None,
                }
            }
            MediaPurpose::Add(None) => {
                let editions = store.find_editions("", 120).map_err(anyhow::Error::msg)?;
                Stage::Destination {
                    filter: Editor::from_text(""),
                    editions,
                }
            }
        };
        Ok(Self {
            drop_entry: None,
            project,
            staged,
            stage,
            lookup,
            online,
            selected: 0,
            refresh_dest: false,
            notice: String::new(),
        })
    }

    pub(super) fn editing(&self) -> bool {
        matches!(
            self.stage,
            Stage::Destination { .. }
                | Stage::Review {
                    editing: Some(_),
                    ..
                }
                | Stage::LookupPreview { .. }
        )
    }

    fn active_editor(&mut self) -> Option<&mut Editor> {
        match &mut self.stage {
            Stage::Destination { filter, .. } => Some(filter),
            Stage::Review {
                editing: Some((_, editor)),
                ..
            } => Some(editor),
            Stage::LookupPreview { editor, .. } => Some(editor),
            _ => None,
        }
    }

    pub(super) fn title(&self) -> &str {
        &self.staged.media.name
    }

    pub(super) fn paste(&mut self, text: &str) {
        let is_dest = matches!(self.stage, Stage::Destination { .. });
        let is_preview = matches!(self.stage, Stage::LookupPreview { .. });
        if let Some(editor) = self.active_editor() {
            let clean: String = text.chars().filter(|ch| !ch.is_control()).collect();
            editor.insert_str(&clean);
            self.refresh_dest |= is_dest;
        }
        if is_preview {
            self.refresh_preview_plan();
        }
    }

    pub(super) fn edit_history(&mut self, redo: bool) {
        let is_dest = matches!(self.stage, Stage::Destination { .. });
        let is_preview = matches!(self.stage, Stage::LookupPreview { .. });
        if let Some(editor) = self.active_editor() {
            if redo {
                editor.redo();
            } else {
                editor.undo();
            }
            self.refresh_dest |= is_dest;
        }
        if is_preview {
            self.refresh_preview_plan();
        }
    }

    pub(super) fn scroll(&mut self, down: bool) {
        match &mut self.stage {
            Stage::Destination { editions, .. } => {
                let len = editions.len() + 1;
                move_sel(&mut self.selected, len, down);
            }
            Stage::Review {
                destination: MediaDestination::New(_),
                editing: None,
            } => {
                move_sel(&mut self.selected, FieldKind::ALL.len(), down);
            }
            Stage::LookupResults { .. } => {
                self.lookup.move_selection(down);
            }
            _ => {}
        }
    }

    pub(super) fn poll(&mut self, store: &mut PagedBrain) -> Option<String> {
        if std::mem::take(&mut self.refresh_dest)
            && let Stage::Destination { filter, editions } = &mut self.stage
            && let Ok(found) = store.find_editions(&filter.text(), 120)
        {
            *editions = found;
            self.selected = 0;
        }

        let sha = self.staged.media.sha256.clone();
        let ticked = match &mut self.stage {
            Stage::Review { destination, .. }
            | Stage::LookupPreview { destination, .. }
            | Stage::LookupResults { destination } => {
                if let Some(form) = destination.form_mut() {
                    self.lookup.tick(form, &sha, Instant::now())
                } else {
                    false
                }
            }
            Stage::Destination { .. } => false,
        };
        if ticked && let Some(msg) = self.lookup.take_notice() {
            self.notice = msg.clone();
            return Some(msg);
        }
        None
    }

    fn refresh_preview_plan(&mut self) {
        if let Stage::LookupPreview { editor, plan, .. } = &mut self.stage {
            *plan = LookupPlan::from_input(&editor.text());
        }
    }

    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let (title, lines, footer, selectable, sel_pos): (&str, Vec<String>, String, bool, usize) =
            match &self.stage {
                Stage::Destination { editions, .. } => {
                    let kind = media_word(self.staged.media.kind);
                    let mut rows = vec!["New work and edition".into()];
                    rows.extend(
                        editions
                            .iter()
                            .map(|(_, edition)| format!("{} · {}", edition.title(), edition.label)),
                    );
                    (
                        if kind == "PDF" {
                            "Add a PDF to…"
                        } else {
                            "Add an audio file to…"
                        },
                        rows,
                        "Type to filter editions · ↑↓ Choose · Enter Continue · Esc Cancel".into(),
                        true,
                        self.selected,
                    )
                }
                Stage::Review {
                    destination: MediaDestination::Existing(_, edition, confirmed),
                    ..
                } => {
                    let kind = media_word(self.staged.media.kind);
                    let mut rows = vec![
                        format!("File · {}", self.staged.media.name),
                        format!("Status · {}", self.staged.status.summary()),
                        format!("Edition · {} ({})", edition.title(), edition.label),
                        "Existing edition credits stay unchanged unless edited in Library.".into(),
                    ];
                    if self.staged.status.requires_keep_confirmation() {
                        rows.push(if *confirmed {
                            "Keep file · Confirmed".into()
                        } else {
                            if matches!(self.staged.status, FileStatus::MetadataUnavailable { .. })
                            {
                                "Keep file · Press K to confirm keeping this unverified PDF".into()
                            } else {
                                "Keep file · Press K to confirm keeping this blocked PDF".into()
                            }
                        });
                    }
                    let footer = if self.staged.status.requires_keep_confirmation() && !*confirmed {
                        "K Keep file · Esc Cancel".into()
                    } else {
                        format!("Enter Attach {kind} · Esc Cancel")
                    };
                    (
                        if kind == "PDF" {
                            "Review PDF attachment"
                        } else {
                            "Review audio attachment"
                        },
                        rows,
                        footer,
                        false,
                        0,
                    )
                }
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing,
                } => {
                    let kind = media_word(self.staged.media.kind);
                    let mut rows = Vec::new();
                    for field_kind in FieldKind::ALL {
                        let field = form.field(field_kind);
                        let val = if field.value.is_empty() {
                            "(blank)"
                        } else {
                            &field.value
                        };
                        let mut row =
                            format!("{} · {val} [{}]", field_kind.label(), field.source.label());
                        if let Some((alt_src, alt_val)) = field.alternatives.first() {
                            row.push_str(&format!(" · also {}: {alt_val}", alt_src.label()));
                        }
                        rows.push(row);
                    }
                    rows.push(format!("File · {}", self.staged.media.name));
                    rows.push(format!("Status · {}", self.staged.status.summary()));
                    if let Some(file_date) = &form.file_date {
                        rows.push(format!(
                            "File created · {file_date} (describes file, not publication)"
                        ));
                    }
                    if self.staged.status.requires_keep_confirmation() {
                        rows.push(if form.keep_blocked_confirmed {
                            "Keep file · Confirmed".into()
                        } else {
                            if matches!(self.staged.status, FileStatus::MetadataUnavailable { .. })
                            {
                                "Keep file · Press K to confirm keeping this unverified PDF".into()
                            } else {
                                "Keep file · Press K to confirm keeping this blocked PDF".into()
                            }
                        });
                    }
                    if let Some(status_line) = self.lookup_status_line() {
                        rows.push(status_line);
                    }
                    let footer = if let Some((field_kind, _)) = editing {
                        format!("Editing {} · Enter Apply · Esc Back", field_kind.label())
                    } else {
                        let mut parts = vec!["↑↓ Field", "E Edit"];
                        if form
                            .field(FieldKind::ALL[self.selected.min(FieldKind::ALL.len() - 1)])
                            .has_disagreement()
                        {
                            parts.push("Tab Swap source");
                        }
                        parts.push("L Look up details…");
                        if !self.lookup.candidates().is_empty() {
                            parts.push("C Candidates");
                        }
                        if self.staged.status.requires_keep_confirmation()
                            && !form.keep_blocked_confirmed
                        {
                            parts.push("K Keep file");
                        }
                        parts.push("Enter Save");
                        parts.push("Esc Cancel");
                        parts.join(" · ")
                    };
                    (
                        if kind == "PDF" {
                            "Review PDF details"
                        } else {
                            "Review audio details"
                        },
                        rows,
                        footer,
                        editing.is_none(),
                        self.selected,
                    )
                }
                Stage::LookupPreview { plan, .. } => {
                    let mut rows = vec!["Confirm what goes online before searching:".into()];
                    match plan {
                        Ok(plan) => {
                            rows.push(format!("Provider · {}", plan.providers));
                            rows.push(format!("Fields sent · {}", plan.sent_fields));
                        }
                        Err(error) => {
                            rows.push(format!("Query · {error}"));
                        }
                    }
                    rows.push(
                        "File bytes, local paths, hashes, notes and selections stay on this laptop."
                            .into(),
                    );
                    (
                        "Look up details…",
                        rows,
                        "Edit query · Enter Look up · Esc Back".into(),
                        false,
                        0,
                    )
                }
                Stage::LookupResults { .. } => {
                    if let Some((work, editions, loading)) = self.lookup.editions() {
                        let mut rows: Vec<String> = editions
                            .iter()
                            .map(|hit| {
                                let title = hit
                                    .record
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Untitled");
                                let year = hit
                                    .record
                                    .get("issued")
                                    .and_then(|v| v["date-parts"][0][0].as_i64())
                                    .map(|y| format!(" ({y})"))
                                    .unwrap_or_default();
                                let pub_name = hit
                                    .record
                                    .get("publisher")
                                    .and_then(|v| v.as_str())
                                    .map(|p| format!(" · {p}"))
                                    .unwrap_or_default();
                                format!("{title}{year}{pub_name}")
                            })
                            .collect();
                        if rows.is_empty() {
                            rows.push(if loading {
                                "Loading editions from Open Library…".into()
                            } else {
                                "No editions returned.".into()
                            });
                        }
                        let work_title = work
                            .record
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Editions");
                        let _ = work_title;
                        (
                            "Choose an Open Library edition",
                            rows,
                            "↑↓ Choose · Enter Apply · Esc Back".into(),
                            !editions.is_empty(),
                            self.lookup.edition_selected(),
                        )
                    } else {
                        let rows: Vec<String> = self
                            .lookup
                            .candidates()
                            .iter()
                            .map(|cand| {
                                let title = cand
                                    .hit
                                    .record
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Untitled");
                                let tag = if cand.conflicting_id {
                                    "conflicting ID"
                                } else if cand.exact_id_match {
                                    "exact ID"
                                } else {
                                    cand.provider
                                };
                                let diffs = if cand.differences.is_empty() {
                                    "matches current fields".into()
                                } else {
                                    let names: Vec<_> = cand
                                        .differences
                                        .iter()
                                        .map(|d| format!("{}: {}", d.field.label(), d.suggested))
                                        .collect();
                                    format!("differs · {}", names.join("; "))
                                };
                                let editions_note = cand
                                    .hit
                                    .work
                                    .as_ref()
                                    .map(|_| " · → editions")
                                    .unwrap_or("");
                                format!("{title} [{tag}] · {diffs}{editions_note}")
                            })
                            .collect();
                        (
                            "Catalogue candidates",
                            if rows.is_empty() {
                                vec!["No candidates to choose.".into()]
                            } else {
                                rows
                            },
                            "↑↓ Choose · → Editions · Enter Apply (keeps typed fields) · Esc Back"
                                .into(),
                            !self.lookup.candidates().is_empty(),
                            self.lookup.selected(),
                        )
                    }
                }
            };

        let [head, body, field, foot] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(u16::from(self.editing())),
            Constraint::Length(2),
        ])
        .areas(area);

        frame.render_widget(
            Paragraph::new(title).style(Style::default().fg(theme.accent)),
            head,
        );
        let room = usize::from(body.height).max(1);
        let start = if selectable {
            sel_pos.saturating_add(1).saturating_sub(room)
        } else {
            0
        };
        let rendered: Vec<Line> = lines
            .into_iter()
            .enumerate()
            .skip(start)
            .take(room)
            .map(|(index, text)| {
                let style = if selectable && index == sel_pos {
                    Style::default().fg(theme.accent).bg(theme.sel)
                } else {
                    Style::default().fg(theme.text)
                };
                Line::styled(text, style)
            })
            .collect();
        frame.render_widget(Paragraph::new(rendered), body);
        frame.render_widget(
            Paragraph::new(footer)
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(theme.dim)),
            foot,
        );
        if let Some(editor) = self.active_editor() {
            draw_draft(frame, editor, field, Style::default().fg(theme.text), true);
        }
    }

    fn lookup_status_line(&self) -> Option<String> {
        if self.lookup.is_resolving() {
            return Some("Catalogue · Resolving author names…".into());
        }
        match self.lookup.status() {
            SearchStatus::Off => Some("Catalogue · Online lookup is off".into()),
            SearchStatus::Idle => None,
            SearchStatus::Searching => Some(format!(
                "Catalogue · Searching {}…",
                self.lookup
                    .active_plan()
                    .map_or("catalogues", |p| p.providers)
            )),
            SearchStatus::Offline => {
                Some("Catalogue · Offline; local form is still ready to save".into())
            }
            SearchStatus::Error(err) => Some(format!("Catalogue · {err}")),
            SearchStatus::Done => {
                let count = self.lookup.candidates().len();
                if count == 0 {
                    Some("Catalogue · No matches found; local form is ready to save".into())
                } else if count == 1 && !self.notice.is_empty() {
                    Some(format!("Catalogue · {} (press C to inspect)", self.notice))
                } else {
                    Some(format!(
                        "Catalogue · {count} candidate{} found (press C to review)",
                        if count == 1 { "" } else { "s" }
                    ))
                }
            }
        }
    }
}

fn move_sel(sel: &mut usize, len: usize, down: bool) {
    if len == 0 {
        *sel = 0;
        return;
    }
    *sel = if down {
        sel.saturating_add(1).min(len - 1)
    } else {
        sel.saturating_sub(1)
    };
}

fn media_word(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Pdf => "PDF",
        MediaKind::Audio => "audio file",
        MediaKind::Epub => "EPUB",
    }
}

impl App {
    pub(in crate::app) fn set_pdf_drop(
        &mut self,
        entry: crate::app::overlays::import::inbox::DropEntry,
    ) {
        if let Some(review) = &mut self.commonplace.read.pdf.review {
            review.drop_entry = Some(entry);
        }
    }
    pub(crate) fn review_staged_media(&mut self, target: MediaTarget, staged: StagedMedia) {
        if target.project != self.project.root {
            self.msg = "Project changed. Import cancelled.".into();
            return;
        }
        let Some(store) = &mut self.commonplace.store else {
            self.msg = "Commonplace is unavailable".into();
            return;
        };
        match PdfReview::new(
            target.project,
            staged,
            target.purpose,
            store,
            Arc::clone(&self.catalogue_fetch),
            self.catalogue_on,
        ) {
            Ok(review) => {
                self.commonplace.read.pdf.review = Some(review);
                self.msg.clear();
            }
            Err(error) => self.msg = error.to_string(),
        }
    }

    pub(super) fn on_pdf_review_key(&mut self, key: KeyEvent) -> bool {
        if self.commonplace.read.pdf.review.is_none() {
            return false;
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return true;
        }
        let result = self.handle_pdf_review_key(key.code);
        if let Err(error) = result {
            self.msg = error.to_string();
        }
        true
    }

    fn handle_pdf_review_key(&mut self, code: KeyCode) -> anyhow::Result<()> {
        let Some(mut review) = self.commonplace.read.pdf.review.take() else {
            return Ok(());
        };
        if !review.project.as_os_str().is_empty() && review.project != self.project.root {
            review.lookup.close();
            self.msg = "Project changed. Import cancelled.".into();
            return Ok(());
        }
        let store = self
            .commonplace
            .store
            .as_mut()
            .context("Commonplace is unavailable")?;
        let fetch = Arc::clone(&self.catalogue_fetch);
        let book_root = self.project.root.clone();
        self.msg.clear();

        let keep = match (review.stage, code) {
            // Destination picker
            (Stage::Destination { .. }, KeyCode::Esc) => {
                review.lookup.close();
                self.msg = "Import cancelled".into();
                return Ok(());
            }
            (Stage::Destination { filter, editions }, KeyCode::Enter) => {
                let destination = if review.selected == 0 {
                    let form = ReviewForm::from_local(
                        &review.staged.media.name,
                        review.staged.media.kind,
                        review.staged.metadata.as_ref(),
                    );
                    MediaDestination::New(Box::new(form))
                } else {
                    let (key, edition) = editions
                        .get(review.selected - 1)
                        .cloned()
                        .context("Choose an edition")?;
                    MediaDestination::Existing(key, Box::new(edition), false)
                };
                review.selected = 0;
                let _ = filter;
                Stage::Review {
                    destination,
                    editing: None,
                }
            }
            (Stage::Destination { filter, editions }, KeyCode::Up | KeyCode::Down) => {
                move_sel(
                    &mut review.selected,
                    editions.len() + 1,
                    code == KeyCode::Down,
                );
                Stage::Destination { filter, editions }
            }
            (
                Stage::Destination {
                    mut filter,
                    mut editions,
                },
                code,
            ) => {
                let before = filter.text();
                edit(&mut filter, code);
                if filter.text() != before {
                    editions = store
                        .find_editions(&filter.text(), 120)
                        .map_err(anyhow::Error::msg)?;
                    review.selected = 0;
                }
                Stage::Destination { filter, editions }
            }

            // Inline field editing in Review
            (
                Stage::Review {
                    destination,
                    editing: Some(_),
                },
                KeyCode::Esc,
            ) => Stage::Review {
                destination,
                editing: None,
            },
            (
                Stage::Review {
                    mut destination,
                    editing: Some((field_kind, editor)),
                },
                KeyCode::Enter,
            ) => {
                if let Some(form) = destination.form_mut()
                    && let Err(error) = form.edit_field(field_kind, &editor.text())
                {
                    self.msg = error;
                    review.stage = Stage::Review {
                        destination,
                        editing: Some((field_kind, editor)),
                    };
                    self.commonplace.read.pdf.review = Some(review);
                    return Ok(());
                }
                Stage::Review {
                    destination,
                    editing: None,
                }
            }
            (
                Stage::Review {
                    destination,
                    editing: Some((field_kind, mut editor)),
                },
                code,
            ) => {
                edit(&mut editor, code);
                Stage::Review {
                    destination,
                    editing: Some((field_kind, editor)),
                }
            }

            // Main Review screen
            (Stage::Review { .. }, KeyCode::Esc) => {
                review.lookup.close();
                self.msg = "Import cancelled".into();
                return Ok(());
            }
            (
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing: None,
                },
                KeyCode::Up | KeyCode::Down,
            ) => {
                move_sel(
                    &mut review.selected,
                    FieldKind::ALL.len(),
                    code == KeyCode::Down,
                );
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing: None,
                }
            }
            (
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing: None,
                },
                KeyCode::Char('e' | 'E'),
            ) => {
                let kind = FieldKind::ALL[review.selected.min(FieldKind::ALL.len() - 1)];
                let initial = form.field(kind).value.clone();
                let mut editor = Editor::from_text(&initial);
                editor.scene_end();
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing: Some((kind, editor)),
                }
            }
            (
                Stage::Review {
                    destination: MediaDestination::New(mut form),
                    editing: None,
                },
                KeyCode::Tab,
            ) => {
                let kind = FieldKind::ALL[review.selected.min(FieldKind::ALL.len() - 1)];
                if form.cycle_alternative(kind) {
                    self.msg = format!(
                        "{} switched to {}",
                        kind.label(),
                        form.field(kind).source.label()
                    );
                }
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing: None,
                }
            }
            (
                Stage::Review {
                    mut destination,
                    editing: None,
                },
                KeyCode::Char('k' | 'K'),
            ) => {
                if review.staged.status.requires_keep_confirmation() {
                    destination.confirm_keep();
                    self.msg = "Keep file confirmed. Press Enter to save.".into();
                }
                Stage::Review {
                    destination,
                    editing: None,
                }
            }
            (
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing: None,
                },
                KeyCode::Char('l' | 'L'),
            ) => {
                if !review.online {
                    self.msg =
                        "Online catalogue lookup is off · Settings › Writing › Manuscript".into();
                    Stage::Review {
                        destination: MediaDestination::New(form),
                        editing: None,
                    }
                } else {
                    let plan = LookupPlan::from_form(&form);
                    let mut editor = Editor::from_text(&plan.query);
                    editor.scene_end();
                    let validated = LookupPlan::from_input(&plan.query);
                    Stage::LookupPreview {
                        destination: MediaDestination::New(form),
                        editor,
                        plan: validated,
                    }
                }
            }
            (
                Stage::Review {
                    destination: MediaDestination::New(form),
                    editing: None,
                },
                KeyCode::Char('c' | 'C'),
            ) => {
                if review.lookup.candidates().is_empty() {
                    self.msg = "No catalogue candidates yet. Press L to look up details.".into();
                    Stage::Review {
                        destination: MediaDestination::New(form),
                        editing: None,
                    }
                } else {
                    Stage::LookupResults {
                        destination: MediaDestination::New(form),
                    }
                }
            }
            (
                Stage::Review {
                    destination,
                    editing: None,
                },
                KeyCode::Enter | KeyCode::Char('s' | 'S'),
            ) => {
                if review.staged.status.requires_keep_confirmation()
                    && !destination.keep_confirmed()
                {
                    self.msg = if matches!(
                        review.staged.status,
                        FileStatus::MetadataUnavailable { .. }
                    ) {
                        "WrOS could not verify that this PDF opens. Press K to confirm Keep file first."
                            .into()
                    } else {
                        "Reading is blocked for this PDF. Press K to confirm Keep file first."
                            .into()
                    };
                    Stage::Review {
                        destination,
                        editing: None,
                    }
                } else {
                    self.commonplace
                        .read
                        .filing
                        .project
                        .clone_from(&review.project);
                    match commit_staged_media(
                        store,
                        &mut self.commonplace.read,
                        &mut review.staged,
                        &destination,
                        review.drop_entry.clone(),
                    ) {
                        Ok(CommitOutcome::Saved(notice)) => {
                            if let Some(entry) = review.drop_entry {
                                entry.record_saved(store, &review.staged.media.sha256);
                            }
                            review.lookup.close();
                            self.msg = notice;
                            return Ok(());
                        }
                        Ok(CommitOutcome::PendingDuplicate(notice)) => {
                            review.lookup.close();
                            self.msg = notice;
                            return Ok(());
                        }
                        Err(error) => {
                            self.msg = error;
                            Stage::Review {
                                destination,
                                editing: None,
                            }
                        }
                    }
                }
            }
            (
                Stage::Review {
                    destination,
                    editing: None,
                },
                _,
            ) => Stage::Review {
                destination,
                editing: None,
            },

            // LookupPreview (explicit opt-in before network)
            (Stage::LookupPreview { destination, .. }, KeyCode::Esc) => Stage::Review {
                destination,
                editing: None,
            },
            (
                Stage::LookupPreview {
                    destination,
                    editor,
                    plan,
                },
                KeyCode::Enter,
            ) => match plan {
                Ok(plan) => {
                    let providers = plan.providers;
                    let plan = match &destination {
                        MediaDestination::New(form) => plan.with_form_snapshot(form),
                        MediaDestination::Existing { .. } => plan,
                    };
                    match review.lookup.start(plan, Instant::now()) {
                        Ok(()) => {
                            self.msg = format!("Looking up details in {providers}…");
                            Stage::Review {
                                destination,
                                editing: None,
                            }
                        }
                        Err(error) => {
                            self.msg = error;
                            Stage::Review {
                                destination,
                                editing: None,
                            }
                        }
                    }
                }
                Err(error) => {
                    self.msg = error.clone();
                    Stage::LookupPreview {
                        destination,
                        editor,
                        plan: Err(error),
                    }
                }
            },
            (
                Stage::LookupPreview {
                    destination,
                    mut editor,
                    ..
                },
                code,
            ) => {
                edit(&mut editor, code);
                let plan = LookupPlan::from_input(&editor.text());
                Stage::LookupPreview {
                    destination,
                    editor,
                    plan,
                }
            }

            // LookupResults (candidate selection + Open Library edition picking)
            (Stage::LookupResults { destination }, KeyCode::Esc) => {
                if review.lookup.close_editions() {
                    Stage::LookupResults { destination }
                } else {
                    Stage::Review {
                        destination,
                        editing: None,
                    }
                }
            }
            (Stage::LookupResults { destination }, KeyCode::Up | KeyCode::Down) => {
                review.lookup.move_selection(code == KeyCode::Down);
                Stage::LookupResults { destination }
            }
            (Stage::LookupResults { destination }, KeyCode::Right) => {
                if !review.lookup.open_editions(Instant::now()) {
                    self.msg = "No separate editions list for this result".into();
                }
                Stage::LookupResults { destination }
            }
            (Stage::LookupResults { mut destination }, KeyCode::Enter) => {
                if let Some((hit, provider)) = review.lookup.selected_hit() {
                    match CataloguePick::start(hit, &fetch, &book_root) {
                        Ok(CataloguePick::Ready(record)) => {
                            if let Some(form) = destination.form_mut() {
                                review.lookup.apply_ready(form, &record, provider);
                                self.msg =
                                    format!("Applied {provider} details (typed fields kept)");
                            } else {
                                review.lookup.cancel_resolve();
                            }
                            Stage::Review {
                                destination,
                                editing: None,
                            }
                        }
                        Ok(CataloguePick::Resolving(rx)) => {
                            review.lookup.begin_resolve(provider, rx);
                            self.msg = "Resolving author names…".into();
                            Stage::Review {
                                destination,
                                editing: None,
                            }
                        }
                        Err(error) => {
                            self.msg = error.to_string();
                            Stage::LookupResults { destination }
                        }
                    }
                } else {
                    Stage::Review {
                        destination,
                        editing: None,
                    }
                }
            }
            (Stage::LookupResults { destination }, _) => Stage::LookupResults { destination },
        };

        review.stage = keep;
        self.commonplace.read.pdf.review = Some(review);
        Ok(())
    }
}

enum CommitOutcome {
    Saved(String),
    PendingDuplicate(String),
}

fn commit_staged_media(
    store: &mut PagedBrain,
    read: &mut ReadDesk,
    staged: &mut StagedMedia,
    destination: &MediaDestination,
    drop_entry: Option<crate::app::overlays::import::inbox::DropEntry>,
) -> Result<CommitOutcome, String> {
    let pending = staged
        .staged
        .as_ref()
        .ok_or("Staged file is no longer available")?;
    let dest = match destination {
        MediaDestination::New(form) => {
            FilingDestination::New(form.to_edition(Utc::now().timestamp())?)
        }
        MediaDestination::Existing(key, _, _) => FilingDestination::Existing(*key),
    };
    let key = match store
        .import_media_staged(dest, pending, false)
        .map_err(|e| e.to_string())?
    {
        MediaImport::Duplicate { key, title } => {
            if let MediaDestination::Existing(target, _, _) = destination {
                read.offer_shared_file(
                    staged.staged.take().ok_or("The staged copy is missing")?,
                    *target,
                    key,
                    title,
                    drop_entry,
                );
                return Ok(CommitOutcome::PendingDuplicate(
                    "This file is already in Commonplace".into(),
                ));
            }
            read.select_filed_edition(store, key)
                .map_err(|e| e.to_string())?;
            return Ok(CommitOutcome::Saved(format!(
                "Already in Library · {title}"
            )));
        }
        MediaImport::Saved { key, .. } => key,
    };
    read.select_filed_edition(store, key)
        .map_err(|e| e.to_string())?;
    let kind = media_word(staged.media.kind);
    Ok(CommitOutcome::Saved(format!(
        "{kind} saved · {}",
        staged.media.name
    )))
}

/// Check whether `path` is an absolute path to a reviewable PDF or audio file.
pub(super) fn reviewable_attach_path(input: &str) -> Option<PathBuf> {
    let path = Path::new(input.trim());
    (path.is_absolute() && crate::catalogue::review::is_reviewable_media(path))
        .then(|| path.to_path_buf())
}

#[cfg(test)]
impl App {
    pub(crate) fn review_candidates_providers(&self) -> Vec<&'static str> {
        self.commonplace
            .read
            .pdf
            .review
            .as_ref()
            .map(|r| r.lookup.candidates().iter().map(|c| c.provider).collect())
            .unwrap_or_default()
    }

    pub(crate) fn wait_retired_review_resolves(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<(), String> {
        self.commonplace
            .read
            .pdf
            .review
            .as_mut()
            .map(|r| r.lookup.wait_retired_resolves(timeout))
            .unwrap_or(Ok(()))
    }
}

#[cfg(test)]
mod rc36_cr249_035_tests {
    use super::*;
    use std::fs;

    #[test]
    fn rc36_cr249_035_duplicate_dialog_returns_pending_outcome() {
        let _serial = crate::pdf_reader::PDF_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::TempDir::new().unwrap();
        let lib = dir.path().join("library");
        let cache = dir.path().join("cache");
        fs::create_dir_all(&lib).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let mut store = PagedBrain::open_library(&lib, &cache).unwrap();
        let make_edition = |title: &str, ts: i64| {
            let rec = serde_json::json!({ "id": title, "type": "book", "title": title })
                .as_object()
                .cloned()
                .unwrap();
            grimoire_brain::library::Edition::new(rec, ts)
        };
        let key_a = store
            .create_work(
                grimoire_brain::model::Place::default(),
                make_edition("Edition A", 1),
            )
            .unwrap();
        let key_b = store
            .create_work(
                grimoire_brain::model::Place::default(),
                make_edition("Edition B", 2),
            )
            .unwrap();
        let pdf = dir.path().join("same.pdf");
        fs::write(
            &pdf,
            b"%PDF-1.4
1 0 obj<<>>endobj
trailer<<>>
%%EOF
",
        )
        .unwrap();
        let first = crate::catalogue::review::stage_local_media(
            &lib,
            &pdf,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        store
            .import_media_staged(
                FilingDestination::Existing(key_a),
                first.staged.as_ref().unwrap(),
                false,
            )
            .unwrap();
        // The first staged copy holds the staging lock until it is released.
        drop(first);
        let mut second = crate::catalogue::review::stage_local_media(
            &lib,
            &pdf,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        let mut read = ReadDesk::default();
        let dest = MediaDestination::Existing(key_b, Box::new(make_edition("Edition B", 2)), false);
        let outcome = commit_staged_media(&mut store, &mut read, &mut second, &dest, None).unwrap();
        assert!(
            matches!(outcome, CommitOutcome::PendingDuplicate(_)),
            "attaching a duplicate PDF to a different edition must return PendingDuplicate, not Saved"
        );
    }
}
