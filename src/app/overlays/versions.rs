//! A scene's kept versions, with what changed since each.

use super::*;

impl App {
    pub(super) fn on_history_key(&mut self, key: Key) {
        let Overlay::History {
            scene,
            versions,
            older,
            sel,
            scroll,
            ..
        } = &mut self.overlay
        else {
            return;
        };
        // PgUp/PgDn scroll the changes, so only ↑↓ and j/k move the list.
        let mut next = *sel;
        if list_nav(key, &mut next, versions.len(), LINES) {
            while matches!(versions.get(next), Some(HistoryItem::Session(_))) {
                let before = next;
                list_nav(key, &mut next, versions.len(), LINES);
                if next == before {
                    return;
                }
            }
            *sel = next;
            *scroll = 0;
            // The last row asks for the next page of saved copies.
            if next + 1 == versions.len()
                && let Some(last) = older.take()
            {
                let (copies, next_older) = saved_copies(&self.project.root, scene, Some(&last));
                versions.extend(copies);
                *older = next_older;
            }
            return;
        }
        match key {
            Key::PageDown | Key::Char(' ') if !versions.is_empty() => *scroll += 10,
            Key::PageUp => *scroll = scroll.saturating_sub(10),
            Key::Enter => {
                if let Some(HistoryItem::Version { text, .. }) = versions.get(*sel) {
                    let (scene, text) = (scene.clone(), text.clone());
                    self.overlay = Overlay::None;
                    if scene == self.project.root.join(grimoire_core::sources::FILENAME) {
                        self.preview_sources_restore(&text);
                    } else {
                        self.restore_version(&scene, &text);
                    }
                }
            }
            Key::Esc => self.overlay = Overlay::None,
            _ => {}
        }
    }
}

pub(super) fn draw_history(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::History {
        scene,
        title,
        versions,
        older,
        timeline,
        sel,
        scroll,
    } = &app.overlay
    else {
        return;
    };
    let box_area = centred(
        area,
        area.width.saturating_sub(4).min(118),
        area.height.saturating_sub(2).min(40),
    );
    f.render_widget(Clear, box_area);
    let count = versions
        .iter()
        .filter(|item| matches!(item, HistoryItem::Version { .. }))
        .count();
    let head = format!(
        "HISTORY · {} · {count}{} version{}",
        title.to_uppercase(),
        if older.is_some() { "+" } else { "" },
        if count == 1 && older.is_none() {
            ""
        } else {
            "s"
        }
    );
    let block = pane_block(&head, true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let dim = Style::default().fg(t.dim);
    let notice = match timeline {
        HistoryTimeline::Reading(_) => Some("Reading the timeline…"),
        HistoryTimeline::Unavailable => Some("Timeline unavailable; showing saved copies."),
        _ => None,
    };
    let inner = if let Some(notice) = notice {
        let [status, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
        f.render_widget(
            Paragraph::new(Line::styled(format!(" {notice}"), dim)),
            status,
        );
        rest
    } else {
        inner
    };
    let list_width = if versions.iter().any(|item| {
        matches!(
            item,
            HistoryItem::Version {
                from_timeline: true,
                ..
            }
        )
    }) {
        inner.width.saturating_sub(32).clamp(36, 52)
    } else {
        36
    };
    let [list_area, _, diff_area] = Layout::horizontal([
        Constraint::Length(list_width),
        Constraint::Length(2),
        Constraint::Min(20),
    ])
    .areas(inner);
    let Some(HistoryItem::Version {
        when, label, text, ..
    }) = versions.get(*sel)
    else {
        let mut lines = Vec::new();
        if !matches!(timeline, HistoryTimeline::Reading(_)) {
            lines.push(Line::styled(" No versions yet.", dim));
        }
        lines.push(hint_line("esc close", t));
        f.render_widget(Paragraph::new(lines), inner);
        return;
    };
    let live_node = app.project.nodes.iter().find(|n| &n.path == scene);
    let current = live_node.map(|n| n.body.clone()).unwrap_or_default();
    let now_words = grimoire_core::notes::count_words(&current) as i64;

    // The versions, newest first.
    let room = list_area.height.saturating_sub(3) as usize;
    let start = sel.saturating_sub(room.saturating_sub(1));
    let mut left: Vec<Line> = vec![
        Line::from(Span::styled(" kept versions · length vs now", dim)),
        Line::from(""),
    ];
    for (i, item) in versions.iter().enumerate().skip(start).take(room) {
        let (when, label, text, from_timeline) = match item {
            HistoryItem::Session(label) => {
                left.push(Line::styled(
                    truncate(&format!(" ─ {label}"), list_area.width as usize),
                    dim,
                ));
                continue;
            }
            HistoryItem::Version {
                when,
                label,
                text,
                from_timeline,
            } => (when, label, text, *from_timeline),
        };
        let on = i == *sel;
        let (time, detail) = if from_timeline || label.is_some() {
            let time = format!("{}  ", when.format("%d %b %H:%M"));
            let room = (list_area.width as usize).saturating_sub(3 + time.len());
            (time, truncate(label.as_deref().unwrap_or_default(), room))
        } else {
            let body = project::split_frontmatter(text).1;
            let words = grimoire_core::notes::count_words(&body) as i64;
            (
                format!("{:<17}", when_label(*when)),
                truncate(&length_vs_now(words - now_words), 16),
            )
        };
        let row = Line::from(vec![
            Span::styled(
                if on { " ▸ " } else { "   " },
                Style::default().fg(t.accent),
            ),
            Span::styled(
                time,
                Style::default().fg(if on { t.accent } else { t.text }),
            ),
            Span::styled(detail, dim),
        ]);
        left.push(if on {
            row.style(Style::default().bg(t.sel))
        } else {
            row
        });
    }
    f.render_widget(Paragraph::new(left), list_area);

    // What changed between that version and now.
    let (old_front, old) = project::split_frontmatter(text);
    let is_sources = *scene == app.project.root.join(grimoire_core::sources::FILENAME);
    let front_differs =
        !is_sources && live_node.is_some_and(|n| old_front.as_deref() != n.front.as_deref());
    let words = grimoire_core::notes::count_words(&old);
    let pieces = grimoire_core::history::diff(&old, &current);
    let width = diff_area.width.saturating_sub(1) as usize;
    let (mut body, first_change) = diff_lines(&pieces, width, t);
    let mut header = vec![Line::from(vec![
        Span::styled(
            format!("{} · {} words", when_label(*when), thousands(words)),
            Style::default().fg(t.accent),
        ),
        Span::styled(
            format!("  ·  now {} words", thousands(now_words as usize)),
            dim,
        ),
    ])];
    if front_differs {
        header.extend(
            wrap_words(
                "Warning: restoring also replaces scene details (front matter).",
                width,
            )
            .into_iter()
            .map(|row| Line::styled(row, Style::default().fg(t.warn))),
        );
    }
    if let Some(label) = label {
        header.extend(
            wrap_words(label, width)
                .into_iter()
                .map(|row| Line::styled(row, dim)),
        );
    }
    header.extend([
        Line::from(vec![
            Span::styled(
                "struck",
                Style::default()
                    .fg(t.warn)
                    .add_modifier(Modifier::CROSSED_OUT),
            ),
            Span::styled(" was in this version and is gone now · ", dim),
            Span::styled(
                "underlined",
                Style::default()
                    .fg(t.accent)
                    .add_modifier(Modifier::UNDERLINED),
            ),
            Span::styled(" is new since", dim),
        ]),
        Line::from(""),
    ]);
    let room = (diff_area.height as usize).saturating_sub(header.len() + 2);
    let top = first_change.saturating_sub(2) + *scroll;
    let top = top.min(body.len().saturating_sub(1));
    let mut lines = header;
    let body_same = pieces
        .iter()
        .all(|p| matches!(p, grimoire_core::history::Piece::Same(_)));
    if body_same {
        if front_differs {
            lines.extend(
                wrap_words(
                    "body matches now, but scene details (front matter) differ",
                    width,
                )
                .into_iter()
                .map(|row| Line::styled(row, Style::default().fg(t.warn))),
            );
        } else {
            lines.push(Line::from(Span::styled(
                "identical to the scene as it is now",
                dim,
            )));
        }
    } else {
        lines.extend(body.drain(..).skip(top).take(room));
    }
    while lines.len() < (diff_area.height as usize).saturating_sub(1) {
        lines.push(Line::from(""));
    }
    lines.push(hint_line(
        "↑↓ pick a version   PgUp PgDn scroll   ↵ restore it   esc close",
        t,
    ));
    f.render_widget(Paragraph::new(lines), diff_area);
}

/// Is there anything different at all?
pub(super) fn changed(pieces: &[grimoire_core::history::Piece]) -> bool {
    pieces
        .iter()
        .any(|p| !matches!(p, grimoire_core::history::Piece::Same(_)))
}

/// What's different between two versions of a scene, laid out by
/// [`diff_lines`], under the words for its two marks. It opens where the
/// first change is; `scroll` is how far somebody has read on from there,
/// down or up.
pub(super) fn draw_changes(
    f: &mut Frame,
    app: &App,
    page: Rect,
    (body, first, changed): (Vec<Line>, usize, bool),
    [gone, new, same]: [&str; 3],
    scroll: isize,
    t: &Theme,
) {
    let marks = if changed {
        let struck = Style::default().fg(t.warn);
        let under = Style::default().fg(t.accent);
        Line::from(vec![
            Span::styled(gone, struck.add_modifier(Modifier::CROSSED_OUT)),
            Span::raw("   "),
            Span::styled(new, under.add_modifier(Modifier::UNDERLINED)),
        ])
    } else {
        Line::styled(same, Style::default().fg(t.dim))
    };
    f.render_widget(marks, kit::line_of(page, 0));
    let text = kit::below(page, HEAD);
    let (len, room) = (body.len(), text.height as usize);
    let last = len.saturating_sub(room);
    let opens = first.saturating_sub(2).min(last);
    app.reads
        .set((-(opens as isize), last as isize - opens as isize));
    let top = (opens as isize + scroll).clamp(0, last as isize) as usize;
    let shown: Vec<Line> = body.into_iter().skip(top).take(room).collect();
    f.render_widget(Paragraph::new(shown), text);
    kit::thumb(f, text, top, len, t);
}

/// The keys that read on in a text with changes, never past either end.
pub(super) fn read_on_key(key: Key, scroll: &mut isize, (up, down): (isize, isize)) {
    let by = match key {
        Key::Down | Key::Char('j') => 3,
        Key::Up | Key::Char('k') => -3,
        Key::PageDown | Key::Char(' ') => 10,
        Key::PageUp => -10,
        Key::Home => up - down,
        Key::End => down - up,
        _ => 0,
    };
    *scroll = ((*scroll).clamp(up, down) + by).clamp(up, down);
}

/// The rows over the words: the marks and an empty one.
pub(super) const HEAD: u16 = 2;

/// A kept version's length against the scene now, in 16 columns or fewer:
/// "6 words shorter", "1,204 words longer", "12,345 shorter", "same length".
pub(super) fn length_vs_now(delta: i64) -> String {
    let n = thousands(delta.unsigned_abs() as usize);
    let (way, one) = match delta {
        0 => return "same length".into(),
        d if d < 0 => ("shorter", "word"),
        _ => ("longer", "word"),
    };
    let plural = if delta.unsigned_abs() == 1 {
        one.to_string()
    } else {
        format!("{one}s")
    };
    let long = format!("{n} {plural} {way}");
    if long.chars().count() <= 16 {
        long
    } else {
        format!("{n} {way}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_history_diff_80x24(app: &mut App, from_timeline: bool) -> String {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| {
                crate::ui::draw(frame, app, None);
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let diff_x: u16 = if from_timeline { 47 } else { 41 };
        let mut out = String::new();
        for y in 2..22u16 {
            for x in diff_x..77u16 {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn history_warns_on_metadata_only_restore() {
        let dir = tempfile::TempDir::new().unwrap();
        let proj_dir = dir.path().join("project");
        std::fs::create_dir_all(&proj_dir).unwrap();
        grimoire_core::project::scaffold(&proj_dir).unwrap();
        let project = grimoire_core::project::Project::load(&proj_dir).unwrap();
        let mut app = App::new(project).unwrap();
        let idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.kind == grimoire_core::project::Kind::Scene)
            .unwrap();
        let scene = app.project.nodes[idx].path.clone();
        let title = app.project.nodes[idx].title.clone();
        app.project.nodes[idx].front =
            Some("title: Opening\nsynopsis: Updated synopsis\ncompile: true\n".into());
        app.project.nodes[idx].body = "The rain tapped on the glass.\n".into();
        let now = chrono::Local::now();

        // 1. Equal body, different synopsis (plain version).
        app.overlay = Overlay::History {
            scene: scene.clone(),
            title: title.clone(),
            versions: vec![HistoryItem::Version {
                when: now,
                label: None,
                text: "---\ntitle: Opening\nsynopsis: Old synopsis\ncompile: true\n---\n\nThe rain tapped on the glass.\n".into(),
                from_timeline: false,
            }],
            older: None,
            timeline: HistoryTimeline::Off,
            sel: 0,
            scroll: 0,
        };
        let screen = render_history_diff_80x24(&mut app, false);
        assert!(
            screen.contains("Warning: restoring also replaces scene details"),
            "expected metadata warning, got: {screen}"
        );
        assert!(
            !screen.contains("identical to the scene as it is now"),
            "must not claim identical when front matter differs: {screen}"
        );

        // 2. Equal body, missing header (plain version).
        app.overlay = Overlay::History {
            scene: scene.clone(),
            title: title.clone(),
            versions: vec![HistoryItem::Version {
                when: now,
                label: None,
                text: "The rain tapped on the glass.\n".into(),
                from_timeline: false,
            }],
            older: None,
            timeline: HistoryTimeline::Off,
            sel: 0,
            scroll: 0,
        };
        let screen = render_history_diff_80x24(&mut app, false);
        assert!(
            screen.contains("Warning: restoring also replaces scene details"),
            "expected warning when header is missing: {screen}"
        );
        assert!(!screen.contains("identical to the scene as it is now"));

        // 3. Equal body, compile flag changed (timeline version with long label).
        let long_label = "Long timeline label ".repeat(8);
        app.overlay = Overlay::History {
            scene: scene.clone(),
            title: title.clone(),
            versions: vec![HistoryItem::Version {
                when: now,
                label: Some(long_label),
                text: "---\ntitle: Opening\nsynopsis: Updated synopsis\ncompile: false\n---\n\nThe rain tapped on the glass.\n".into(),
                from_timeline: true,
            }],
            older: None,
            timeline: HistoryTimeline::Ready,
            sel: 0,
            scroll: 0,
        };
        let screen = render_history_diff_80x24(&mut app, true);
        assert!(
            screen.contains("Warning: restoring also replaces scene details"),
            "warning must remain visible on timeline version with long label: {screen}"
        );
        assert!(!screen.contains("identical to the scene as it is now"));

        // 4. Equal body and equal header: identical, no warning.
        app.overlay = Overlay::History {
            scene: scene.clone(),
            title: title.clone(),
            versions: vec![HistoryItem::Version {
                when: now,
                label: None,
                text: "---\ntitle: Opening\nsynopsis: Updated synopsis\ncompile: true\n---\n\nThe rain tapped on the glass.\n".into(),
                from_timeline: false,
            }],
            older: None,
            timeline: HistoryTimeline::Off,
            sel: 0,
            scroll: 0,
        };
        let screen = render_history_diff_80x24(&mut app, false);
        assert!(
            screen.contains("identical to the scene as it is now"),
            "identical header and body should say identical: {screen}"
        );
        assert!(!screen.contains("Warning: restoring also replaces scene details"));

        // 5. Body and header both changed: persistent warning plus body diff.
        app.overlay = Overlay::History {
            scene: scene.clone(),
            title: title.clone(),
            versions: vec![HistoryItem::Version {
                when: now,
                label: None,
                text: "---\ntitle: Opening\nsynopsis: Old synopsis\ncompile: false\n---\n\nThe wind shook the door.\n".into(),
                from_timeline: false,
            }],
            older: None,
            timeline: HistoryTimeline::Off,
            sel: 0,
            scroll: 0,
        };
        let screen = render_history_diff_80x24(&mut app, false);
        assert!(
            screen.contains("Warning: restoring also replaces scene details"),
            "body-plus-header change must still show persistent warning: {screen}"
        );
        assert!(!screen.contains("identical to the scene as it is now"));

        // 6. Missing scene renders cleanly without warning.
        app.overlay = Overlay::History {
            scene: proj_dir.join("manuscript/99-Missing.md"),
            title: "Missing".into(),
            versions: vec![HistoryItem::Version {
                when: now,
                label: None,
                text: "---\ntitle: Missing\n---\n\nOld words.\n".into(),
                from_timeline: false,
            }],
            older: None,
            timeline: HistoryTimeline::Off,
            sel: 0,
            scroll: 0,
        };
        let screen = render_history_diff_80x24(&mut app, false);
        assert!(!screen.contains("Warning: restoring also replaces scene details"));
    }

    #[test]
    fn a_version_says_how_its_length_compares_with_now() {
        assert_eq!(length_vs_now(0), "same length");
        assert_eq!(length_vs_now(-6), "6 words shorter");
        assert_eq!(length_vs_now(1), "1 word longer");
        assert_eq!(length_vs_now(12), "12 words longer");
        assert_eq!(length_vs_now(-12_345), "12,345 shorter");
        for d in [-99_999i64, -999, 7, 99_999] {
            assert!(length_vs_now(d).chars().count() <= 16, "{d}");
        }
    }
}
