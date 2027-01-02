//! The scene as Typst. It is the same text as on the page, written another
//! way: each change here is a change there, with the same Undo.

use super::kit::Sheet;
use super::*;
use grimoire_core::typst_shades::{self, Mistake, Shade};
use grimoire_core::typst_text;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::ops::Range;

/// How long something that can't be read waits.
const PAUSE: std::time::Duration = std::time::Duration::from_secs(1);
/// Columns for the number of a line.
const NUMBERS: u16 = 6;

pub(crate) struct Source {
    pub(crate) editor: Editor,
    /// The scene, and the text that this is the source of.
    scene: PathBuf,
    text: String,
    /// The colours of each line, in letters.
    shades: Vec<Vec<(usize, usize, Shade)>>,
    /// What Typst can't read: its line, and why.
    mistakes: Vec<(usize, Mistake)>,
    /// Something typed that isn't on the page yet, since when.
    waits: Option<Instant>,
    /// The page changed while this draft was waiting. Leave it here to copy.
    detached: bool,
    recovered: bool,
    /// Where the words are on the screen, and how many rows it has.
    area: std::cell::Cell<Rect>,
    /// The row at the top of it.
    top: std::cell::Cell<usize>,
}

impl Source {
    fn of(scene: &Path, text: &str) -> Source {
        let mut source = Source {
            scene: scene.to_path_buf(),
            editor: Editor::from_text(&typst_text::to_typst(text)),
            text: text.to_string(),
            shades: Vec::new(),
            mistakes: Vec::new(),
            waits: None,
            detached: false,
            recovered: false,
            area: std::cell::Cell::new(Rect::default()),
            top: std::cell::Cell::new(0),
        };
        source.read();
        source
    }

    /// Colour it, and look for mistakes.
    fn read(&mut self) {
        let typst = self.editor.text();
        let (shades, mistakes) = typst_shades::read(&typst);
        let mut starts = vec![0];
        starts.extend(typst.match_indices('\n').map(|(i, _)| i + 1));
        let line_of = |byte: usize| starts.partition_point(|&s| s <= byte) - 1;
        let lines = &self.editor.lines;
        self.shades = vec![Vec::new(); lines.len()];
        for (Range { start, end }, shade) in shades {
            for line in line_of(start)..=line_of(end) {
                let words = &lines[line];
                let from = start.saturating_sub(starts[line]).min(words.len());
                let to = (end - starts[line]).min(words.len());
                if from < to {
                    let letters = |byte: usize| words[..byte].chars().count();
                    self.shades[line].push((letters(from), letters(to), shade));
                }
            }
        }
        self.mistakes = mistakes
            .into_iter()
            .map(|m| (line_of(m.at.start.min(typst.len())), m))
            .collect();
    }

    /// The source without the spaces at the ends of its lines, which say
    /// nothing in Typst. Between two words typed there is always one.
    fn said(&self) -> String {
        let lines = self.editor.lines.iter().zip(&self.shades);
        let said: Vec<&str> = lines
            .map(|(line, shades)| {
                let words = line.trim_end_matches(' ');
                let end = words.chars().count();
                let kept = |&(from, to, shade): &(usize, usize, Shade)| {
                    from <= end && end < to && matches!(shade, Shade::Quiet | Shade::Value)
                };
                if shades.iter().any(kept) { line } else { words }
            })
            .collect();
        said.join("\n")
    }

    fn width(&self) -> usize {
        usize::from(self.area.get().width).max(1)
    }
}

/// How many lines stand above the paragraph that line `line` is in, when the
/// lines above it are written the other way.
fn same_place(lines: &[String], line: usize, other: impl Fn(&str) -> String) -> usize {
    if line == 0 {
        return 0;
    }
    // A word stands for the line itself, so that the empty ones above it count.
    let above = lines[..line].join("\n") + "\na";
    other(&above).split('\n').count() - 1
}

impl App {
    /// The scene's source, over its page.
    pub(crate) fn open_source(&mut self) {
        let Some(open) = self.open.filter(|_| self.focus.is_editor()) else {
            self.msg = "open a scene first, then its source".into();
            return;
        };
        if self.project.nodes[open].read_only || self.project.nodes[open].never_read() {
            self.msg = "This scene can only be read. Its source can't be edited.".into();
            return;
        }
        self.flush();
        self.editor.end_undo_group();
        let mut source = Source::of(&self.project.nodes[open].path, &self.editor.text());
        let line = same_place(&self.editor.lines, self.editor.cy, typst_text::to_typst);
        source.editor.place(line, 0);
        self.source = Some(source);
        self.overlay = Overlay::Source;
    }

    fn close_source(&mut self) {
        let warned = self.source.as_ref().is_some_and(|s| s.detached);
        self.page_follows_source();
        if !warned && self.source.as_ref().is_some_and(|s| s.detached) {
            return;
        }
        self.overlay = Overlay::None;
        if let Some(source) = self.source.take() {
            self.editor.end_undo_group();
            let (lines, at) = (&source.editor.lines, source.editor.cy);
            self.editor
                .place(same_place(lines, at, typst_text::to_working), 0);
        }
        self.last_caret = None;
    }

    /// The scene changed under it: Undo, or another laptop.
    pub(crate) fn follow_scene_in_source(&mut self) {
        let text = self.editor.text();
        if let Some(source) = &mut self.source
            && !source.detached
            && source.waits.is_none()
            && source.text != text
        {
            source.editor.follow(&typst_text::to_typst(&text));
            source.text = text;
            source.read();
        }
    }

    pub(crate) fn on_source_key(&mut self, k: KeyEvent) {
        self.follow_scene_in_source();
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let Some(source) = &mut self.source else {
            self.overlay = Overlay::None;
            return;
        };
        if source.detached
            && k.code != KeyCode::Esc
            && !(ctrl && matches!(k.code, KeyCode::Char('a' | 'A' | 'c' | 'C')))
        {
            return;
        }
        let (width, height) = (source.width(), source.area.get().height.max(1));
        let editor = &mut source.editor;
        match k.code {
            KeyCode::Esc => return self.close_source(),
            KeyCode::Char(c) if ctrl => match c.to_ascii_lowercase() {
                's' => {
                    self.page_follows_source();
                    if self.source.as_ref().is_some_and(|s| s.detached) {
                        return;
                    }
                    return self.save();
                }
                'z' if !shift && c == 'z' => {
                    self.page_follows_source();
                    if self.source.as_ref().is_some_and(|s| s.detached) {
                        return;
                    }
                    self.undo();
                    return self.follow_scene_in_source();
                }
                'z' | 'y' => {
                    self.page_follows_source();
                    if self.source.as_ref().is_some_and(|s| s.detached) {
                        return;
                    }
                    self.redo();
                    return self.follow_scene_in_source();
                }
                'a' => return editor.select_all(),
                'v' => return self.paste_clipboard(),
                letter @ ('c' | 'x') => {
                    let words = editor.selected_text().unwrap_or_default();
                    if words.is_empty() {
                        self.msg = "nothing selected".into();
                        return;
                    }
                    self.clip = words.clone();
                    let copied = !self.background || copy_to_clipboard(&words);
                    if letter == 'c' || !copied {
                        self.msg = if copied {
                            "copied".into()
                        } else {
                            "copied for Ctrl-V here · could not share it with the system clipboard"
                                .into()
                        };
                        return;
                    }
                    if let Some(source) = &mut self.source {
                        source.editor.delete_selection();
                    }
                }
                _ => return,
            },
            KeyCode::Char(_) if alt => return,
            KeyCode::Char(c) => {
                editor.delete_selection();
                editor.insert(c);
            }
            KeyCode::Enter => {
                editor.delete_selection();
                editor.newline();
            }
            KeyCode::Tab => {
                editor.delete_selection();
                editor.insert_str("  ");
            }
            KeyCode::Backspace | KeyCode::Delete => {
                let back = k.code == KeyCode::Backspace;
                if !editor.delete_selection() {
                    match (back, ctrl || alt) {
                        (true, true) => editor.delete_word_back(),
                        (true, false) => editor.backspace(),
                        (false, true) => editor.delete_word_forward(),
                        (false, false) => editor.delete(),
                    }
                }
            }
            code => {
                if shift {
                    editor.extend_from_here();
                } else {
                    editor.clear_selection();
                }
                let rows = editor.layout(width);
                match code {
                    KeyCode::Left if ctrl || alt => editor.word_left(),
                    KeyCode::Right if ctrl || alt => editor.word_right(),
                    KeyCode::Home if ctrl => editor.scene_start(),
                    KeyCode::End if ctrl => editor.scene_end(),
                    KeyCode::Left => editor.left(),
                    KeyCode::Right => editor.right(),
                    KeyCode::Up => editor.up(&rows),
                    KeyCode::Down => editor.down(&rows),
                    KeyCode::Home => editor.home(&rows),
                    KeyCode::End => editor.end(&rows),
                    KeyCode::PageUp => (0..height).for_each(|_| editor.up(&rows)),
                    KeyCode::PageDown => (0..height).for_each(|_| editor.down(&rows)),
                    _ => {}
                }
                return;
            }
        }
        self.source_changed();
    }

    /// The wheel, a hint in the foot, or a key from a terminal that has no more
    /// to say about it.
    pub(super) fn on_source_plain_key(&mut self, key: Key) {
        let code = match key {
            Key::Esc => KeyCode::Esc,
            Key::Up => KeyCode::Up,
            Key::Down => KeyCode::Down,
            _ => return,
        };
        self.on_source_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    /// Something was typed here. Half a sign (`*wor`) can't be read, so the
    /// page takes it over when it can be, or at the next pause.
    fn source_changed(&mut self) {
        let Some(source) = &mut self.source else {
            return;
        };
        source.read();
        source.waits.get_or_insert_with(Instant::now);
        if source.mistakes.is_empty() {
            self.page_follows_source();
        }
    }

    /// Nothing typed here waits for long.
    pub(crate) fn source_tick(&mut self) {
        let waited = self.source.as_ref().and_then(|s| s.waits);
        if waited.is_some_and(|since| since.elapsed() > PAUSE) {
            self.page_follows_source();
        }
    }

    /// What was typed here, on the page as well.
    pub(crate) fn page_follows_source(&mut self) {
        let Some(source) = &mut self.source else {
            return;
        };
        if source.waits.take().is_none() {
            return;
        }
        // It is only ever about the scene it was opened for, wherever that is
        // by now.
        let here = self.open.map(|i| self.project.nodes[i].path.as_path());
        if here != Some(source.scene.as_path())
            || self.editor.text() != source.text
            || self.open.is_some_and(|i| {
                let node = &self.project.nodes[i];
                node.read_only || node.never_read()
            })
        {
            source.detached = true;
            self.clip = source.editor.text();
            self.msg = "The scene changed. Your source edits were kept off the page.".into();
            return;
        }
        let text = typst_text::to_working(&source.said());
        if text != source.text {
            source.text.clone_from(&text);
            self.editor.follow(&text);
            self.flush();
        }
    }

    /// The window can disappear before the writer sees the warning in Source.
    pub(crate) fn keep_detached_source(&mut self) -> bool {
        if let Some(source) = &mut self.source
            && source.detached
            && !source.recovered
        {
            if let Err(e) =
                grimoire_core::recovery::keep_apart(&self.project, "Source", &source.editor.text())
            {
                self.msg = format!("Couldn't keep the source edits: {e}");
                return false;
            }
            source.recovered = true;
        }
        true
    }

    pub(crate) fn paste_source(&mut self, text: &str) {
        self.follow_scene_in_source();
        if let Some(source) = &mut self.source
            && !source.detached
        {
            source.editor.replace_selection_with(text);
            self.source_changed();
        }
    }

    /// The pointer in the source: a click, or a drag.
    pub(crate) fn source_pointer(&mut self, x: u16, y: u16, drag: bool) -> bool {
        let Some(source) = &mut self.source else {
            return false;
        };
        let r = source.area.get();
        if r.is_empty() || (!drag && !hit(r, x, y)) {
            return false;
        }
        let (x, y) = (x.clamp(r.x, r.right() - 1), y.clamp(r.y, r.bottom() - 1));
        let rows = source.editor.layout(source.width());
        let row = source.top.get() + usize::from(y - r.y);
        let col = usize::from(x - r.x);
        if drag {
            source.editor.drag(&rows, row, col);
        } else {
            source.editor.click(&rows, row, col);
        }
        true
    }
}

pub(crate) fn draw(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Some(source) = &app.source else {
        return;
    };
    let title = format!("{} · source", app.open_title());
    let body = Sheet {
        title: &title,
        says: "",
        foot: "^Z undo  ^S save  F1 help  Esc the page",
        width: area.width,
        rows: area.height,
    }
    .open(f, app, area, t);
    let [words, foot] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas::<2>(body);
    let [numbers, words] =
        Layout::horizontal([Constraint::Length(NUMBERS), Constraint::Min(1)]).areas::<2>(words);
    source.area.set(words);

    let editor = &source.editor;
    let rows = editor.layout(source.width());
    let (at, col) = editor.cursor_vis(&rows);
    let height = usize::from(words.height);
    let scroll = (source.top.get().min(at)).max((at + 1).saturating_sub(height));
    source.top.set(scroll);
    let mut shown = Vec::new();
    let mut counted = Vec::new();
    for &row in rows.iter().skip(scroll).take(height) {
        let wrong = source.mistakes.iter().any(|(line, _)| *line == row.line);
        counted.push(Line::from(Span::styled(
            if row.start == 0 {
                format!("{:>4}", row.line + 1)
            } else {
                String::new()
            },
            Style::default().fg(if wrong { t.warn } else { t.dim }),
        )));
        let letters: Vec<char> = (editor.lines[row.line].chars())
            .skip(row.start)
            .take(row.end - row.start)
            .collect();
        let mut styles = vec![Style::default().fg(t.text); letters.len()];
        for &(from, to, shade) in &source.shades[row.line] {
            for i in from.max(row.start)..to.min(row.end) {
                let style = &mut styles[i - row.start];
                *style = match shade {
                    Shade::Mark => style.fg(t.dim),
                    Shade::Quiet => style.fg(t.dim),
                    Shade::Strong => style.add_modifier(Modifier::BOLD),
                    Shade::Emph => style.add_modifier(Modifier::ITALIC),
                    Shade::Heading => style.fg(t.accent).add_modifier(Modifier::BOLD),
                    Shade::Call => style.fg(t.moon),
                    Shade::Value => style.fg(t.sun),
                };
            }
        }
        if let Some((from, to)) = editor.row_selection(row) {
            for style in &mut styles[from - row.start..to - row.start] {
                *style = style.bg(t.sel);
            }
        }
        shown.push(Line::from(
            letters
                .iter()
                .zip(styles)
                .map(|(c, style)| Span::styled(c.to_string(), style))
                .collect::<Vec<_>>(),
        ));
    }
    f.render_widget(Paragraph::new(counted), numbers);
    f.render_widget(Paragraph::new(shown), words);
    let said = match source.mistakes.first() {
        _ if source.detached => Span::styled(
            "The scene changed. Copy your edits with Ctrl-A, Ctrl-C before closing.",
            Style::default().fg(t.warn),
        ),
        Some((line, m)) => {
            let more = match source.mistakes.len() {
                1 => String::new(),
                n => format!(" · {} more", n - 1),
            };
            Span::styled(
                format!(
                    "Line {}: {}{more}. Until it's put right, this part prints as you see it here.",
                    line + 1,
                    m.says
                ),
                Style::default().fg(t.warn),
            )
        }
        None => Span::styled(
            "Typst. What you change here changes on the page.",
            Style::default().fg(t.dim),
        ),
    };
    f.render_widget(Paragraph::new(said), foot);
    if (scroll..scroll + height).contains(&at) {
        f.set_cursor_position((
            words.x + (col as u16).min(words.width.saturating_sub(1)),
            words.y + (at - scroll) as u16,
        ));
    }
}
