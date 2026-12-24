//! Words that couldn't be saved last time, offered back on launch.

use super::*;

impl App {
    pub(super) fn on_recover_key(&mut self, key: Key) {
        let Overlay::Recover { items, sel } = &mut self.overlay else {
            return;
        };
        if list_nav(key, sel, RECOVER_CHOICES.len(), LIST) {
            return;
        }
        match (key, *sel) {
            (Key::Enter, 0) => {
                let items = std::mem::take(items);
                self.overlay = Overlay::None;
                let (mut restored, mut orphans) = (0, 0);
                let root = self.project.root.clone();
                let mut left = 0;
                // Copies left where the next save of their scene would clear them.
                let mut stuck = 0;
                // Copies whose words are safe once this save goes through.
                let mut settled = Vec::new();
                let mut seen = std::collections::BTreeSet::new();
                // The newest copy becomes the scene. Older ones go into its history first, or stay
                // set aside if that fails: saving the scene clears its ordinary copy.
                let mut held = std::collections::BTreeSet::new();
                for it in &items {
                    // One whose scene isn't in the project is kept in the Trash below. A scene
                    // whose file went while this was open is still in it, and is saved again.
                    // One that can't be changed keeps all its copies, and is counted below.
                    let changes = self
                        .project
                        .nodes
                        .iter()
                        .any(|n| n.path == it.scene && !n.read_only && !n.never_read());
                    if seen.insert(it.scene.clone()) || !changes {
                        continue;
                    }
                    if history::snapshot(&root, &it.scene, &it.text, None).is_ok()
                        && grimoire_core::recovery::make_sure(
                            &root,
                            &history::dir_for(&root, &it.scene),
                        )
                        .is_ok()
                    {
                        settled.push(it);
                    } else if grimoire_core::recovery::decide_later(&root, it).is_ok() {
                        left += 1;
                    } else {
                        stuck += 1;
                        held.insert(it.scene.clone());
                    }
                }
                seen.clear();
                for it in &items {
                    let Some(idx) = self.project.nodes.iter().position(|n| n.path == it.scene)
                    else {
                        // Its scene is gone (deleted or renamed elsewhere):
                        // the words are kept as a file in the Trash, to
                        // read, copy from, or restore.
                        if grimoire_core::recovery::keep_orphan(&root, it).is_ok() {
                            orphans += 1;
                        }
                        continue;
                    };
                    if self.project.nodes[idx].read_only || self.project.nodes[idx].never_read() {
                        left += 1;
                        continue;
                    }
                    if !seen.insert(it.scene.clone()) {
                        continue;
                    }
                    // The saved version goes into the history before this replaces it. If it can't,
                    // these words wait: the scene can have been written since, or be another one.
                    let replaceable = match std::fs::read_to_string(&it.scene) {
                        Ok(saved) => {
                            history::snapshot(&root, &it.scene, &saved, None).is_ok()
                                && grimoire_core::recovery::make_sure(
                                    &root,
                                    &history::dir_for(&root, &it.scene),
                                )
                                .is_ok()
                        }
                        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                    };
                    // So do any that another window kept there since these were listed: the save
                    // below clears them.
                    let kept = grimoire_core::recovery::keep_unlisted(&root, &it.scene, &items);
                    if !replaceable || held.contains(&it.scene) || kept.is_err() {
                        left += 1;
                        if grimoire_core::recovery::decide_later(&root, it).is_err() {
                            stuck += 1;
                        }
                        continue;
                    }
                    if it.set_aside {
                        settled.push(it);
                    } else {
                        grimoire_core::recovery::taken_up(&root, it);
                    }
                    let (front, body) = grimoire_core::project::split_frontmatter(&it.text);
                    self.project.nodes[idx].front = front;
                    self.project.nodes[idx].body = body;
                    self.update_document_editor(idx);
                    self.mark_changed(idx);
                    restored += 1;
                }
                let saved = self.commit_saves();
                if saved && self.project.dirty_count() == 0 {
                    let uncleared = settled
                        .into_iter()
                        .filter(|it| grimoire_core::recovery::settle(&root, it).is_err())
                        .count();
                    if orphans > 0 {
                        let _ = self.reload_tree();
                    }
                    self.msg = match (restored, orphans) {
                        (0, 0) => "nothing was restored".into(),
                        (0, n) if n > 0 => format!(
                            "kept the words of {n} scene{} that {} gone · they're in the Trash",
                            if n == 1 { "" } else { "s" },
                            if n == 1 { "is" } else { "are" }
                        ),
                        (r, 0) => format!(
                            "restored {r} scene{} · the saved version is in its history",
                            if r == 1 { "" } else { "s" }
                        ),
                        (r, n) => format!(
                            "restored {r} scene{} · {n} more whose scene is gone {} in the Trash",
                            if r == 1 { "" } else { "s" },
                            if n == 1 { "is" } else { "are" }
                        ),
                    };
                    if uncleared > 0 {
                        self.msg.push_str(&format!(
                            " · {uncleared} recovered cop{} couldn't be cleared and will be offered again",
                            if uncleared == 1 { "y" } else { "ies" }
                        ));
                    }
                    if left > 0 {
                        self.msg.push_str(&format!(
                            " · {left} draft(s) left in recovery: the scene can't be read, or its history can't be written"
                        ));
                    }
                }
                // Whatever else happened: the next save of that scene would clear its words.
                if stuck > 0 {
                    self.msg.push_str(&format!(
                        " · {stuck} recovered cop{} couldn't be moved · open this project again to decide, before you edit there",
                        if stuck == 1 { "y" } else { "ies" }
                    ));
                }
            }
            (Key::Enter, 1) => {
                // Set aside, not destroyed: the recovered copies go to the
                // trash, where they can still be opened and copied from.
                let root = self.project.root.clone();
                let mut failed = 0;
                for it in items.iter() {
                    // Another window can have cleared the file. The words are still here.
                    if project::trash(&root, &it.file).is_err()
                        && grimoire_core::recovery::keep_orphan(&root, it).is_err()
                    {
                        failed += 1;
                    }
                }
                self.overlay = Overlay::None;
                if let Err(e) = self.reload_tree() {
                    self.msg = format!("couldn't re-read the tree: {e}");
                } else if failed > 0 {
                    self.msg = format!(
                        "kept the saved versions · {failed} recovered cop{} couldn't be moved and will be offered again",
                        if failed == 1 { "y" } else { "ies" }
                    );
                } else {
                    self.msg =
                        "kept the saved versions · the recovered words are in the trash".into();
                }
            }
            (Key::Enter, _) | (Key::Esc, _) => {
                let root = self.project.root.clone();
                // Out of the way of the scene's own saves, which clear its usual copy.
                let failed = items
                    .iter()
                    .filter(|it| grimoire_core::recovery::decide_later(&root, it).is_err())
                    .count();
                self.overlay = Overlay::None;
                self.msg = if failed == 0 {
                    "left for now · offered again next time".into()
                } else {
                    format!(
                        "couldn't set aside {failed} recovered cop{} · open this project again to decide, before you edit {}",
                        if failed == 1 { "y" } else { "ies" },
                        if failed == 1 {
                            "that scene"
                        } else {
                            "those scenes"
                        }
                    )
                };
            }
            _ => {}
        }
    }
}

pub(super) fn draw_recover(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Recover { items, sel } = &app.overlay else {
        return;
    };
    let h = (items.len() as u16).min(8) + 10;
    let box_area = centred(area, 70, h);
    f.render_widget(Clear, box_area);
    let block = pane_block("RECOVERED WORDS", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let dim = Style::default().fg(t.dim);
    let mut lines = vec![
        Line::from(Span::styled(
            " These changes were never saved last time. They're safe:",
            Style::default().fg(t.text),
        )),
        Line::from(""),
    ];
    for it in items.iter().take(8) {
        let when = it.when.map(|w| {
            let dt: chrono::DateTime<chrono::Local> = w.into();
            format!(" · {}", when_label(dt))
        });
        lines.push(Line::from(vec![
            Span::styled(" · ", Style::default().fg(t.dim)),
            Span::styled(it.title.clone(), Style::default().fg(t.accent)),
            Span::styled(
                if it.scene.exists() {
                    format!(
                        "  {} words kept, {} in the saved version{}",
                        thousands(it.recovered_words),
                        thousands(it.saved_words),
                        when.unwrap_or_default()
                    )
                } else {
                    // Deleted or renamed since: there's no saved version
                    // to weigh these against.
                    format!(
                        "  {} words kept, and its scene is gone{}",
                        thousands(it.recovered_words),
                        when.unwrap_or_default()
                    )
                },
                dim,
            ),
        ]));
    }
    if items.len() > 8 {
        lines.push(Line::from(Span::styled(
            format!("   and {} more", items.len() - 8),
            dim,
        )));
    }
    lines.push(Line::from(""));
    for (i, choice) in crate::app::RECOVER_CHOICES.iter().enumerate() {
        let on = i == *sel;
        lines.push(Line::from(vec![
            Span::styled(
                if on { " ▸ " } else { "   " },
                Style::default().fg(t.accent),
            ),
            Span::styled(
                choice.to_string(),
                if on {
                    Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(t.text)
                },
            ),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(" ↑↓", key_style(t)),
        Span::styled(" choose   ", dim),
        Span::styled("↵", key_style(t)),
        Span::styled(" do it   ", dim),
        Span::styled("esc", key_style(t)),
        Span::styled(" decide later", dim),
    ]));
    f.render_widget(Paragraph::new(lines), inner);
}
