//! About WrOS: what it is, the credit to GrimoireTUI and the studio that
//! makes it (with a way to its site), and the license.

use super::*;
use ratatui::layout::Alignment;

/// The studio that makes Grimoire, and where to find it.
pub(crate) const STUDIO: &str = "Catfinity Studios";
pub(crate) const STUDIO_URL: &str = "https://catfinity.com";
/// The studio's game, and its page: everyone who opens About meets it.
pub(crate) const GAME_URL: &str = "https://catfinity.com/catfinity/";
/// Where a donation goes.
pub(crate) const KOFI_URL: &str = "https://ko-fi.com/F2F21E0DK0";
const SITE: &str = "grimoiretui.com";
const SOURCE: &str = "github.com/kelsierbot/GrimoireTUI";

impl App {
    pub(crate) fn open_about(&mut self) {
        self.overlay = Overlay::About;
    }

    pub(super) fn on_about_key(&mut self, key: Key) {
        match key {
            Key::Enter | Key::Char('o') => self.open_studio_site(),
            Key::Char('c') => self.open_game(),
            Key::Char('d') => self.overlay = Overlay::Donate,
            Key::Char('l') => self.open_help(Some("license")),
            Key::Esc | Key::Char('q') => self.overlay = Overlay::None,
            _ => {}
        }
    }

    pub(super) fn on_donate_key(&mut self, key: Key) {
        match key {
            Key::Enter | Key::Char('o') => self.open_kofi(),
            Key::Esc | Key::Char('q') => self.overlay = Overlay::None,
            _ => {}
        }
    }

    /// The Ko-fi page, in the browser.
    pub(crate) fn open_kofi(&mut self) {
        self.open_external(KOFI_URL, "opening Ko-fi, thank you");
    }

    /// Catfinity, the studio's idle cat RPG, in the browser.
    pub(crate) fn open_game(&mut self) {
        self.open_external(GAME_URL, "opening Catfinity, the idle cat RPG");
    }

    /// The studio's site, in the browser; a click on the link lands here too.
    pub(crate) fn open_studio_site(&mut self) {
        self.open_external(
            STUDIO_URL,
            &format!("opening {}", STUDIO_URL.trim_start_matches("https://")),
        );
    }

    /// Hand an address or a folder to the system, without waiting for it. If
    /// that fails, [`tick_openers`](Self::tick_openers) says so. Tests never
    /// launch anything; they read `last_opened`.
    pub(super) fn open_external(&mut self, target: &str, message: &str) {
        self.last_opened = Some(target.to_owned());
        self.msg = message.to_owned();
        if cfg!(test) {
            return;
        }
        let mut cmd = if cfg!(target_os = "macos") {
            std::process::Command::new("open")
        } else if cfg!(windows) {
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", "start", ""]);
            c
        } else {
            std::process::Command::new("xdg-open")
        };
        cmd.arg(target);
        self.openers.push(wait_for_opener(cmd, target.to_owned()));
    }

    /// Say when something handed to the system couldn't be opened.
    pub(crate) fn tick_openers(&mut self) {
        self.openers.retain(|rx| match rx.try_recv() {
            Ok(why) => {
                self.msg = why;
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
        });
    }
}

/// Run `cmd` and wait for it on a thread of its own, so nothing is left behind
/// when it ends. Something arrives only when it failed.
fn wait_for_opener(
    mut cmd: std::process::Command,
    target: String,
) -> std::sync::mpsc::Receiver<String> {
    use std::process::Stdio;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let why = match cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) if status.success() => return,
            Ok(status) => status.to_string(),
            Err(e) => e.to_string(),
        };
        let _ = tx.send(format!("couldn't open {target} ({why})"));
    });
    rx
}

#[cfg(all(test, unix))]
mod opener_tests {
    #[test]
    fn unsuccessful_launcher_is_reaped_and_reported() {
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "exit 7"]);
        let error = super::wait_for_opener(cmd, "project folder".into())
            .recv()
            .unwrap();
        assert!(error.contains("project folder") && error.contains('7'));
        let mut fine = std::process::Command::new("sh");
        fine.args(["-c", "exit 0"]);
        assert!(super::wait_for_opener(fine, String::new()).recv().is_err());
    }
}

pub(super) fn draw_about(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let version = env!("CARGO_PKG_VERSION");
    let dim = Style::default().fg(t.dim);
    let text = Style::default().fg(t.text);
    let accent = Style::default().fg(t.accent);
    let centre =
        |s: String, st: Style| Line::from(Span::styled(s, st)).alignment(Alignment::Center);

    let mut lines: Vec<Line> = vec![
        Line::from(""),
        centre("W r O S".into(), accent.add_modifier(Modifier::BOLD)),
        centre("a computer for writing".into(), dim),
        centre(format!("built on GrimoireTUI {version}"), text),
        Line::from(""),
        centre("GrimoireTUI is by Josh King and".into(), dim),
        centre(STUDIO.into(), text.add_modifier(Modifier::BOLD)),
        centre(
            format!("↗ {}", STUDIO_URL.trim_start_matches("https://")),
            accent.add_modifier(Modifier::UNDERLINED),
        ),
        centre("makers of Catfinity, an idle cat RPG".into(), dim),
        centre(
            "↗ play Catfinity on iPhone & Android".into(),
            accent.add_modifier(Modifier::UNDERLINED),
        ),
        Line::from(""),
        centre(SITE.into(), dim),
        centre(SOURCE.into(), dim),
        Line::from(""),
        centre("MIT License: free for commercial use,".into(), dim),
        centre("with credit. Donations welcome, never needed.".into(), dim),
        Line::from(""),
        hint_line(" ↵ studio  c Catfinity  d donate  l license  esc close", t)
            .alignment(Alignment::Center),
    ];
    // The WrOS logo heads it when there's room.
    let logo = wros_shell::logo::compact();
    let art_h = if area.height >= lines.len() as u16 + logo.len() as u16 + 6 {
        logo.len() as u16 + 1
    } else {
        0
    };
    let w = 56u16.min(area.width);
    let box_area = centred(area, w, lines.len() as u16 + art_h + 2);
    f.render_widget(Clear, box_area);
    let block = pane_block("About WrOS", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    if art_h > 0 {
        let art = Rect::new(inner.x, inner.y + 1, inner.width, art_h - 1);
        let rows: Vec<Line> = logo.iter().map(|row| centre(row.clone(), accent)).collect();
        f.render_widget(Paragraph::new(rows), art);
    }
    let body = Rect::new(
        inner.x,
        inner.y + art_h,
        inner.width,
        inner.height.saturating_sub(art_h),
    );
    // Where the links sit, for a click: the studio, then its game.
    let link_row = 7u16;
    app.about_link
        .set(Rect::new(body.x, body.y + link_row, body.width, 1));
    app.about_game_link
        .set(Rect::new(body.x, body.y + link_row + 2, body.width, 1));
    lines.truncate(body.height as usize);
    f.render_widget(Paragraph::new(lines), body);
}

pub(super) fn draw_donate(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let dim = Style::default().fg(t.dim);
    let text = Style::default().fg(t.text);
    let accent = Style::default().fg(t.accent);
    let centre = |s: &str, st: Style| {
        Line::from(Span::styled(s.to_string(), st)).alignment(Alignment::Center)
    };
    let lines: Vec<Line> = vec![
        Line::from(""),
        centre("♥  Support Grimoire", accent.add_modifier(Modifier::BOLD)),
        Line::from(""),
        centre("Grimoire is free, and a donation is never", text),
        centre("required. But it is appreciated: it goes", text),
        centre("toward Grimoire's development.", text),
        Line::from(""),
        centre(
            "↗ ko-fi.com/F2F21E0DK0",
            accent.add_modifier(Modifier::UNDERLINED),
        ),
        Line::from(""),
        centre("Thank you for writing with it.", dim),
        Line::from(""),
        hint_line(" ↵ open Ko-fi   esc close", t).alignment(Alignment::Center),
    ];
    let box_area = centred(area, 52u16.min(area.width), lines.len() as u16 + 2);
    f.render_widget(Clear, box_area);
    let block = pane_block("DONATE", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    // Where the link sits, for a click.
    app.about_link
        .set(Rect::new(inner.x, inner.y + 7, inner.width, 1));
    f.render_widget(Paragraph::new(lines), inner);
}
