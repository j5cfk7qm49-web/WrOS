//! Find and replace, in the scene (a bar under the prose) and across the book.

use super::*;

impl App {
    pub(super) fn on_find_key(&mut self, key: Key) {
        let Overlay::Find {
            query,
            with,
            on_with,
            from,
        } = &mut self.overlay
        else {
            return;
        };
        let (q, from_pos) = (query.clone(), *from);
        match key {
            // The box's own keys: typing, and mending what's typed.
            Key::Char(_)
            | Key::Backspace
            | Key::Delete
            | Key::Left
            | Key::Right
            | Key::Home
            | Key::End => {
                if *on_with {
                    let w = with.get_or_insert_with(String::new);
                    line::edit(w, &mut self.caret, key, 200, |_| true);
                } else {
                    line::edit(query, &mut self.caret, key, 200, |_| true);
                    if *query != q {
                        let q = query.clone();
                        self.find_step(&q, true, Some(from_pos));
                    }
                }
            }
            Key::Tab | Key::BackTab => {
                if with.is_none() {
                    *with = Some(String::new());
                }
                *on_with = !*on_with;
                self.caret = None;
            }
            Key::Enter if *on_with => {
                let w = with.clone().unwrap_or_default();
                self.replace_current(&q, &w);
            }
            Key::Enter | Key::Down => self.find_step(&q, true, None),
            Key::Up => self.find_step(&q, false, None),
            Key::Esc => {
                self.overlay = Overlay::None;
                self.focus = self.editor_focus();
            }
            _ => {}
        }
    }

    pub(super) fn on_find_book_key(&mut self, key: Key) {
        let Overlay::FindBook {
            query,
            with,
            on_with,
            hits,
            sel,
            confirm,
        } = &mut self.overlay
        else {
            return;
        };
        if *confirm {
            match key {
                Key::Char('y') | Key::Char('Y') => {
                    let q = query.clone();
                    let w = with.clone().unwrap_or_default();
                    let reviewed = hits.clone();
                    let opts = self.find_opts;
                    self.replace_in_book_reviewed(&q, &w, &reviewed, opts);
                }
                _ => *confirm = false,
            }
            return;
        }
        let mut changed = false;
        match key {
            // Home and End stay with the list of matches underneath.
            Key::Char(_) | Key::Backspace | Key::Delete | Key::Left | Key::Right => {
                if *on_with {
                    let w = with.get_or_insert_with(String::new);
                    line::edit(w, &mut self.caret, key, 200, |_| true);
                } else {
                    let before = query.clone();
                    line::edit(query, &mut self.caret, key, 200, |_| true);
                    changed = *query != before;
                }
            }
            Key::Tab | Key::BackTab => {
                if with.is_none() {
                    *with = Some(String::new());
                }
                *on_with = !*on_with;
                self.caret = None;
            }
            k if list_nav(k, sel, hits.len(), TYPED) => {}
            // Like the bar in a scene: Enter in the replace box changes the
            // highlighted match and leaves the rest (Ctrl-R is all of them).
            Key::Enter if *on_with => {
                if let (Some(h), Some(w)) = (hits.get(*sel).cloned(), with.clone()) {
                    let q = query.clone();
                    self.replace_hit(&h, &q, &w);
                    changed = true;
                }
            }
            Key::Enter => {
                if let Some(h) = hits.get(*sel).cloned() {
                    self.go_to_search_hit(&h);
                }
            }
            Key::Esc => {
                self.overlay = Overlay::None;
                self.book_find = None;
            }
            _ => {}
        }
        if changed
            && let Overlay::FindBook {
                query,
                hits,
                sel,
                on_with,
                ..
            } = &mut self.overlay
        {
            *hits = search::book(&self.project, &self.parents, query, self.find_opts);
            // A new search starts at the top; after changing one match the
            // highlight stays, on the next one down.
            *sel = if *on_with {
                (*sel).min(hits.len().saturating_sub(1))
            } else {
                0
            };
        }
    }
}

pub(super) fn draw_find(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Find {
        query,
        with,
        on_with,
        ..
    } = &app.overlay
    else {
        return;
    };
    let editor = app.rect_editor;
    let h = if with.is_some() { 5 } else { 4 };
    let w = editor.width.saturating_add(4).min(area.width);
    let bar = Rect {
        x: editor.x.saturating_sub(2),
        y: (editor.y + editor.height).saturating_sub(h).max(area.y),
        width: w,
        height: h,
    };
    f.render_widget(Clear, bar);
    let block = Block::default()
        .borders(Borders::TOP | Borders::BOTTOM)
        .border_style(Style::default().fg(t.accent));
    let inner = block.inner(bar);
    f.render_widget(block, bar);
    let field = |label: &str, text: &str, active: bool| {
        let mut spans = vec![Span::styled(
            format!(" {label:>7} ▸ "),
            Style::default().fg(if active { t.accent } else { t.dim }),
        )];
        if active {
            let room = text.chars().count() + 1;
            spans.extend(line::spans(
                text,
                app.caret,
                room,
                Style::default().fg(t.text),
                t,
            ));
        } else {
            spans.push(Span::styled(
                format!("{text} "),
                Style::default().fg(t.text),
            ));
        }
        spans
    };
    let m = app.mod_label();
    let mut first = field("find", query, !*on_with);
    let pos = app.find_position(query);
    first.push(Span::styled(
        format!("  {pos}"),
        Style::default().fg(if pos == "no matches" { t.warn } else { t.sun }),
    ));
    first.extend(hint_spans(
        &format!("   ↵ next  ↑ previous  Tab replace  {m}F whole project  esc close"),
        t,
    ));
    let mut lines = vec![Line::from(first)];
    if let Some(w) = with {
        let mut second = field("replace", w, *on_with);
        second.extend(hint_spans(
            &format!("   ↵ replace this one  {m}R replace all in this scene"),
            t,
        ));
        lines.push(Line::from(second));
    }
    lines.push(find_opts_line(app, t));
    f.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn draw_find_book(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::FindBook {
        query,
        with,
        on_with,
        hits,
        sel,
        confirm,
    } = &app.overlay
    else {
        return;
    };
    let box_area = centred(
        area,
        area.width.saturating_sub(4).min(110),
        area.height.saturating_sub(2).min(38),
    );
    f.render_widget(Clear, box_area);
    let (plan, scenes) = plan_find_rows(hits);
    let head = if query.is_empty() {
        "FIND IN THE PROJECT".to_string()
    } else {
        format!(
            "FIND IN THE PROJECT · {} match{} in {} scene{}",
            hits.len(),
            if hits.len() == 1 { "" } else { "es" },
            scenes,
            if scenes == 1 { "" } else { "s" }
        )
    };
    let block = pane_block(&head, true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let iw = inner.width as usize;
    let dim = Style::default().fg(t.dim);
    let field = |label: &str, text: &str, active: bool| {
        let mut spans = vec![Span::styled(
            format!(" {label:>7} ▸ "),
            Style::default().fg(if active { t.accent } else { t.dim }),
        )];
        if active {
            let room = text.chars().count() + 1;
            spans.extend(line::spans(
                text,
                app.caret,
                room,
                Style::default().fg(t.text),
                t,
            ));
        } else {
            spans.push(Span::styled(
                format!("{text} "),
                Style::default().fg(t.text),
            ));
        }
        Line::from(spans)
    };
    let mut lines = vec![field("find", query, !*on_with)];
    if let Some(w) = with {
        lines.push(field("replace", w, *on_with));
    }
    lines.push(find_opts_line(app, t));
    lines.push(Line::from(Span::styled(
        "─".repeat(iw),
        Style::default().fg(t.border),
    )));

    // Results, grouped under the scene they're in, scrolled to keep
    // the selection in view. Only build snippets for the visible window.
    let room = (inner.height as usize).saturating_sub(lines.len() + 2);
    let match_bg = blend(t.border, t.sun, 0.45);
    let snippet_room = iw.saturating_sub(10);
    if query.is_empty() {
        lines.push(hint_line(" type to search every scene and note", t));
    } else if hits.is_empty() {
        lines.push(Line::from(Span::styled(" nothing found", dim)));
    }
    for &row in visible_find_rows(&plan, *sel, room) {
        match row {
            FindRow::Header { hit, count } => {
                let h = &hits[hit];
                lines.push(Line::from(vec![
                    Span::styled(
                        format!(" {}", truncate(&h.place, iw.saturating_sub(8))),
                        Style::default().fg(t.accent),
                    ),
                    Span::styled(format!("  {count}"), dim),
                ]));
            }
            FindRow::Hit(i) => {
                let h = &hits[i];
                let (ellipsis, before, hit, after) = build_hit_snippet(h, snippet_room);
                let on = i == *sel;
                let line = Line::from(vec![
                    Span::styled(
                        if on { "  ▸ " } else { "    " },
                        Style::default().fg(t.accent),
                    ),
                    Span::styled(
                        format!("{}{before}", if ellipsis { "…" } else { "" }),
                        Style::default().fg(t.text),
                    ),
                    Span::styled(hit, Style::default().fg(t.text).bg(match_bg)),
                    Span::styled(after, Style::default().fg(t.text)),
                ]);
                lines.push(if on {
                    line.style(Style::default().bg(t.sel))
                } else {
                    line
                });
            }
        }
    }
    while lines.len() < (inner.height as usize).saturating_sub(1) {
        lines.push(Line::from(""));
    }
    let m = app.mod_label();
    lines.push(if *confirm {
                Line::from(
                    [
                        vec![Span::styled(
                            format!(" Replace {} match{} ({}) in {} scene{} with “{}”? ", hits.len(), if hits.len() == 1 { "" } else { "es" }, app.find_opts_label(), scenes, if scenes == 1 { "" } else { "s" }, with.clone().unwrap_or_default()),
                            Style::default().fg(t.warn),
                        )],
                        hint_spans("y replace   any other key cancels", t),
                    ]
                    .concat(),
                )
            } else if with.is_some() {
                hint_line(&format!(" ↑↓ choose   ↵ go to it, or in replace: change this one   Tab switch   {m}R all   esc close"), t)
            } else {
                hint_line(" ↑↓ choose   ↵ go to it   Tab replace   esc close", t)
            });
    f.render_widget(Paragraph::new(lines), inner);
}

/// How the find bar is matching, and the two keys that change it. Loosened
/// settings show in the warning colour: they're the ones that can surprise.
pub(super) fn find_opts_line(app: &App, t: &Theme) -> Line<'static> {
    let o = app.find_opts;
    let setting = |on: bool, yes: &str, no: &str| {
        Span::styled(
            if on { yes.to_string() } else { no.to_string() },
            Style::default().fg(if on { t.dim } else { t.warn }),
        )
    };
    Line::from(
        [
            vec![
                Span::styled("  ", Style::default().fg(t.dim)),
                setting(o.whole_words, "whole words", "inside words too"),
                Span::styled(" · ", Style::default().fg(t.dim)),
                setting(o.match_case, "exact case", "any case"),
            ],
            hint_spans("   ^W/^E change", t),
        ]
        .concat(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindRow {
    Header { hit: usize, count: usize },
    Hit(usize),
}

/// Group hits by scene in a single pass, counting each group once.
fn plan_find_rows(hits: &[search::Hit]) -> (Vec<FindRow>, usize) {
    let mut rows = Vec::with_capacity(hits.len());
    let mut scenes = 0usize;
    let mut i = 0usize;
    while i < hits.len() {
        let path = hits[i].path.as_path();
        let mut end = i + 1;
        while end < hits.len() && hits[end].path.as_path() == path {
            end += 1;
        }
        scenes += 1;
        rows.push(FindRow::Header {
            hit: i,
            count: end - i,
        });
        for idx in i..end {
            rows.push(FindRow::Hit(idx));
        }
        i = end;
    }
    (rows, scenes)
}

fn visible_find_rows(plan: &[FindRow], sel: usize, room: usize) -> &[FindRow] {
    if plan.is_empty() || room == 0 {
        return &[];
    }
    let sel_row = plan
        .iter()
        .position(|r| matches!(r, FindRow::Hit(i) if *i == sel))
        .unwrap_or(0);
    let start = sel_row.saturating_sub(room.saturating_sub(2));
    let end = (start + room).min(plan.len());
    &plan[start..end]
}

fn build_hit_snippet(h: &search::Hit, room: usize) -> (bool, String, String, String) {
    let lead = h.start.saturating_sub(room / 3);
    let mut it = h.text.chars().skip(lead);
    let before_len = h.start.saturating_sub(lead);
    let hit_len = h.end.saturating_sub(h.start);
    let before: String = it.by_ref().take(before_len).collect();
    let hit: String = it.by_ref().take(hit_len).collect();
    let after_room = room.saturating_sub(before_len + hit_len);
    let after: String = it.take(after_room).collect();
    (lead > 0, before, hit, after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn dense_find_book_builds_only_visible_snippets_at_last_page() {
        let shared: Arc<str> = Arc::from("“café” a ".repeat(1000));
        let path = PathBuf::from("manuscript/01-Chapter/01-Scene.md");
        let hits: Vec<search::Hit> = (0..1000)
            .map(|k| search::Hit {
                path: path.clone(),
                place: "Chapter › Scene".into(),
                line: 0,
                start: k * 9 + 7,
                end: k * 9 + 8,
                text: Arc::clone(&shared),
            })
            .collect();

        let (plan, scenes) = plan_find_rows(&hits);
        assert_eq!(scenes, 1);
        assert_eq!(plan.len(), 1001);

        let room = 20;
        let last_sel = hits.len() - 1;
        let visible = visible_find_rows(&plan, last_sel, room);
        assert!(visible.len() <= room);

        let mut built = 0usize;
        for &row in visible {
            if let FindRow::Hit(idx) = row {
                let (ellipsis, _before, hit, _after) = build_hit_snippet(&hits[idx], 60);
                assert!(ellipsis);
                assert_eq!(hit, "a");
                built += 1;
            }
        }
        assert!(built > 0 && built <= room);
    }
}
