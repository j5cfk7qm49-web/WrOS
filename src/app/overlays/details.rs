//! A scene's details, or a notebook entry's, in one box: what the corkboard
//! shows on its card, plus the word target, whether it goes in exports, and
//! the other names the notebook knows someone by. All of it is the scene's
//! frontmatter, written the way it's written by hand.

use super::*;
use grimoire_core::cork::STATUSES;

/// The rows of a Details box, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Status,
    Pov,
    Synopsis,
    Target,
    InExports,
    Aliases,
}

impl App {
    /// Details for the scene being written, or the scene or note the
    /// outline is on.
    pub fn open_details(&mut self) {
        let idx = if self.focus.is_editor() {
            self.open
        } else {
            self.visible.get(self.sel).copied()
        };
        let Some(idx) = idx.filter(|&i| self.project.nodes[i].kind == Kind::Scene) else {
            self.msg = "details are for a scene or a note · pick one in the outline".into();
            return;
        };
        if self.project.nodes[idx].read_only || self.project.nodes[idx].never_read() {
            self.refuse_read_only(idx);
            return;
        }
        let n = &self.project.nodes[idx];
        let get = |k: &str| n.meta(k).unwrap_or_default();
        let manuscript = n.in_manuscript;
        let fields = if manuscript {
            vec![
                Field::Status,
                Field::Pov,
                Field::Synopsis,
                Field::Target,
                Field::InExports,
            ]
        } else {
            vec![Field::Aliases, Field::Synopsis]
        };
        let aliases = n
            .front
            .as_deref()
            .map(grimoire_core::codex::aliases)
            .unwrap_or_default()
            .join(", ");
        self.overlay = Overlay::Details {
            path: n.path.clone(),
            sel: 0,
            fields,
            status: n.status.clone().unwrap_or_default(),
            pov: get("pov"),
            synopsis: get("synopsis"),
            target: line::in_threes(&get("target")),
            compile: n.compile,
            aliases,
        };
    }

    pub(super) fn on_details_key(&mut self, key: Key) {
        let Overlay::Details {
            sel,
            fields,
            status,
            pov,
            synopsis,
            target,
            compile,
            aliases,
            ..
        } = &mut self.overlay
        else {
            return;
        };
        let field = fields[*sel];
        let text = match field {
            Field::Pov => Some(pov),
            Field::Synopsis => Some(synopsis),
            Field::Aliases => Some(aliases),
            _ => None,
        };
        match key {
            Key::Up | Key::BackTab => {
                *sel = (*sel + fields.len() - 1) % fields.len();
                self.caret = None;
            }
            Key::Down | Key::Tab => {
                *sel = (*sel + 1) % fields.len();
                self.caret = None;
            }
            Key::Enter => self.save_details(),
            Key::Esc => {
                self.overlay = Overlay::None;
                self.msg = "details left as they were".into();
            }
            Key::Left | Key::Right | Key::Char(' ') if field == Field::Status => {
                let at = STATUSES
                    .iter()
                    .position(|s| s.eq_ignore_ascii_case(status.trim()));
                let n = STATUSES.len();
                let next = match (at, key) {
                    (None, _) => 0,
                    (Some(i), Key::Left) => (i + n - 1) % n,
                    (Some(i), _) => (i + 1) % n,
                };
                *status = STATUSES[next].to_string();
            }
            Key::Left | Key::Right | Key::Char(' ') if field == Field::InExports => {
                *compile = !*compile;
            }
            _ if field == Field::Target => {
                line::number(target, &mut self.caret, key, 7, &mut false);
            }
            _ => {
                if let Some(t) = text {
                    line::edit(t, &mut self.caret, key, 500, |_| true);
                }
            }
        }
    }

    fn save_details(&mut self) {
        let path = match &self.overlay {
            Overlay::Details { path, .. } => path.clone(),
            _ => return,
        };
        let Some(idx) = self.project.nodes.iter().position(|n| n.path == path) else {
            self.overlay = Overlay::None;
            self.msg = "that scene isn't there any more".into();
            return;
        };
        if self.project.nodes[idx].read_only || self.project.nodes[idx].never_read() {
            self.refuse_read_only(idx);
            return;
        }
        let Overlay::Details {
            status,
            pov,
            synopsis,
            target,
            compile,
            aliases,
            fields,
            ..
        } = std::mem::replace(&mut self.overlay, Overlay::None)
        else {
            return;
        };
        let title = self.project.nodes[idx].title.clone();
        let saved = self.change_details(idx, format!("the details of {title}"), |node| {
            let mut changed = false;
            for f in &fields {
                changed |= match f {
                    Field::Status => set(node, "status", &status),
                    Field::Pov => set(node, "pov", &pov),
                    Field::Synopsis => set(node, "synopsis", &synopsis),
                    Field::Target => {
                        let was = line::in_threes(node.meta("target").unwrap_or_default().trim());
                        was != target && set(node, "target", &target.replace(',', ""))
                    }
                    Field::InExports if node.compile != compile => {
                        node.set_meta("compile", if compile { "true" } else { "false" });
                        node.compile = compile;
                        true
                    }
                    Field::InExports => false,
                    Field::Aliases => {
                        let was = node
                            .front
                            .as_deref()
                            .map(grimoire_core::codex::aliases)
                            .unwrap_or_default();
                        let list: Vec<String> = aliases
                            .split(',')
                            .map(|a| a.trim().to_string())
                            .filter(|a| !a.is_empty())
                            .collect();
                        // As the box showed them: a name with a comma in it is
                        // left alone until somebody types here.
                        let new = aliases.trim() != was.join(", ") && was != list;
                        if new {
                            node.set_meta_list("aliases", &list);
                        }
                        new
                    }
                };
            }
            changed
        });
        if saved {
            if fields.contains(&Field::Aliases) {
                self.rebuild_codex();
            }
            self.msg = format!("{title} · details saved");
        }
    }
}

/// Write one line of what's known about a scene, only when it says something
/// new: a key that nobody set isn't added. Says whether it did.
pub(super) fn set(node: &mut project::Node, key: &str, now: &str) -> bool {
    let new = node.meta(key).unwrap_or_default().trim() != now.trim();
    if new {
        node.set_meta(key, now);
    }
    new
}

pub(super) fn draw_details(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Details {
        path,
        sel,
        fields,
        status,
        pov,
        synopsis,
        target,
        compile,
        aliases,
    } = &app.overlay
    else {
        return;
    };
    let title = app
        .project
        .nodes
        .iter()
        .find(|n| &n.path == path)
        .map(|n| n.title.to_uppercase())
        .unwrap_or_default();
    let box_area = centred(area, 70, fields.len() as u16 * 2 + 6);
    f.render_widget(Clear, box_area);
    let heading = format!("DETAILS · {title}");
    let block = pane_block(&heading, true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    let dim = Style::default().fg(t.dim);
    let mut lines = Vec::new();
    for (i, field) in fields.iter().enumerate() {
        let on = i == *sel;
        let (label, value, about) = match field {
            Field::Status => (
                "Status",
                format!("◂ {} ▸", if status.is_empty() { "none" } else { status }),
                "idea, outline, draft, revised, done",
            ),
            Field::Pov => ("POV", pov.clone(), "whose eyes the scene is seen through"),
            Field::Synopsis => ("Synopsis", synopsis.clone(), "what happens, in a line"),
            Field::Target => (
                "Word target",
                if target.is_empty() {
                    String::new()
                } else {
                    thousands(target.parse().unwrap_or(0))
                },
                "how long you mean it to be",
            ),
            Field::InExports => (
                "In exports",
                if *compile {
                    "◂ yes ▸"
                } else {
                    "◂ no, left out ▸"
                }
                .to_string(),
                "left out of exports, it still stays in the project",
            ),
            Field::Aliases => (
                "Other names",
                aliases.clone(),
                "commas between: the notebook lights these up too",
            ),
        };
        let typed = value.clone();
        let shown: String = {
            let room = (inner.width as usize).saturating_sub(18);
            let n = value.chars().count();
            if n > room {
                format!("…{}", value.chars().skip(n + 1 - room).collect::<String>())
            } else {
                value
            }
        };
        lines.push(
            Line::from(
                vec![
                    Span::styled(
                        if on { " ▸ " } else { "   " },
                        Style::default().fg(if on { t.accent } else { t.dim }),
                    ),
                    Span::styled(format!("{label:<13}"), Style::default().fg(t.text)),
                ]
                .into_iter()
                .chain(
                    if on
                        && matches!(
                            field,
                            Field::Pov | Field::Synopsis | Field::Target | Field::Aliases
                        )
                    {
                        // The box being typed in: its caret, wherever it is.
                        line::spans(
                            &typed,
                            app.caret,
                            (inner.width as usize).saturating_sub(18),
                            Style::default().fg(t.accent),
                            t,
                        )
                    } else {
                        vec![Span::styled(
                            shown,
                            Style::default().fg(if on { t.accent } else { t.text }),
                        )]
                    },
                )
                .collect::<Vec<_>>(),
            )
            .style(if on {
                Style::default().bg(t.sel)
            } else {
                Style::default()
            }),
        );
        lines.push(Line::from(Span::styled(
            format!("                {about}"),
            dim.add_modifier(Modifier::ITALIC),
        )));
    }
    lines.push(Line::from(""));
    lines.push(hint_line(
        " ↑ ↓ move   type, or ← → to change   ↵ save   esc cancel",
        t,
    ));
    f.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_details_never_claim_success() {
        let d = std::env::temp_dir().join(format!("grimoire-details-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let ch = d.join("manuscript/01-Chapter");
        std::fs::create_dir_all(&ch).unwrap();

        // Case 1: invalid UTF-8 scene is refused before opening details.
        let bad_bytes = b"not valid utf8 \xff\xfe\n";
        let bad_path = ch.join("01-Bad.md");
        std::fs::write(&bad_path, bad_bytes).unwrap();

        // Case 2: writable scene turned read-only after typing keeps the form
        // and warns without mutating disk or dirty state.
        let good_path = ch.join("02-Good.md");
        let good_bytes = b"Original prose.\n";
        std::fs::write(&good_path, good_bytes).unwrap();

        let project = project::Project::load(&d).unwrap();
        let mut app = App::new(project).unwrap();
        let bad_idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.path == bad_path)
            .unwrap();
        app.open = Some(bad_idx);
        app.focus = Focus::Editor;
        app.open_details();
        assert!(matches!(app.overlay, Overlay::None));
        assert!(!app.msg.contains("details saved"), "{}", app.msg);
        assert!(!app.project.nodes[bad_idx].dirty);
        assert_eq!(std::fs::read(&bad_path).unwrap(), bad_bytes);

        let good_idx = app
            .project
            .nodes
            .iter()
            .position(|n| n.path == good_path)
            .unwrap();
        app.open = Some(good_idx);
        app.open_details();
        if let Overlay::Details {
            synopsis, compile, ..
        } = &mut app.overlay
        {
            *synopsis = "New synopsis".into();
            *compile = false;
        } else {
            panic!("expected Details overlay");
        }
        // Turn read-only after typing.
        app.project.nodes[good_idx].read_only = true;
        app.save_details();
        assert!(!app.msg.contains("details saved"), "{}", app.msg);
        assert!(!app.project.nodes[good_idx].dirty);
        assert_eq!(std::fs::read(&good_path).unwrap(), good_bytes);
        match &app.overlay {
            Overlay::Details {
                synopsis, compile, ..
            } => {
                assert_eq!(synopsis, "New synopsis");
                assert!(!*compile);
            }
            _ => panic!("expected pending Details form to be preserved"),
        }

        std::fs::remove_dir_all(&d).unwrap();
    }
}
