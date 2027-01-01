//! Help, the tutorial, Music and the pinboard as views of the desk.
//!
//! Each of them is a box everywhere else. A view of one keeps the box's state, and puts it in
//! `overlay` only while it's drawn or gets a key, a click or the wheel. So the box and the view
//! are one piece of code.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use super::outline::DeskView;
use super::pair::{Command, Mode};
use super::{App, Focus, Key, Overlay, Tab, wros};
use crate::theme::Theme;

/// What each view shows, kept while it's open.
#[derive(Default)]
pub(crate) struct BoxViews {
    help: Option<Overlay>,
    tutorial: Option<Overlay>,
    music: Option<Overlay>,
    pins: Option<Overlay>,
    /// The box in `overlay` belongs to a view that is being drawn.
    drawing: bool,
}

impl BoxViews {
    fn state(&mut self, view: DeskView) -> Option<&mut Option<Overlay>> {
        match view {
            DeskView::Help => Some(&mut self.help),
            DeskView::Tutorial => Some(&mut self.tutorial),
            DeskView::Music => Some(&mut self.music),
            DeskView::Pins => Some(&mut self.pins),
            _ => None,
        }
    }
}

impl DeskView {
    /// Is it a box everywhere else?
    pub(crate) fn is_box(self) -> bool {
        matches!(self, Self::Help | Self::Tutorial | Self::Music | Self::Pins)
    }
}

/// How a view starts.
fn fresh(view: DeskView) -> Overlay {
    match view {
        DeskView::Help => Overlay::Help {
            query: String::new(),
            sel: 0,
            reading: false,
            scroll: 0,
            back: None,
        },
        DeskView::Tutorial => Overlay::Deck(wros::Page::Tutorial { sel: 0 }),
        DeskView::Music => Overlay::Player {
            tab: Tab::Queue,
            sel: 0,
            follow: true,
            query: String::new(),
            find: String::new(),
            typing: false,
        },
        DeskView::Pins => Overlay::Pins,
        _ => Overlay::None,
    }
}

/// The view that a box would be.
fn view_of(shown: &Overlay) -> Option<DeskView> {
    match shown {
        Overlay::Help { .. } => Some(DeskView::Help),
        Overlay::Deck(wros::Page::Tutorial { .. } | wros::Page::Lesson { .. }) => {
            Some(DeskView::Tutorial)
        }
        Overlay::Player { .. } => Some(DeskView::Music),
        Overlay::Pins | Overlay::PinCategory { .. } => Some(DeskView::Pins),
        _ => None,
    }
}

impl App {
    /// Is a view of it open, behind a tab or on another desk too?
    pub(crate) fn on_the_desk(&self, view: DeskView) -> bool {
        self.desk_view == view
            || (self.pair.mode != Mode::Solo || self.pair.alone_with_tabs(self.desk_view))
                && self.pair.saved.as_ref().is_some_and(|l| l.holds(view))
            || self.pair.available && self.pair.desk_with(view).is_some()
    }

    /// Get it ready to show. One that is open keeps its place.
    pub(crate) fn prepare_box_view(&mut self, view: DeskView) {
        if self
            .box_views
            .state(view)
            .is_none_or(|state| state.is_some())
        {
            return;
        }
        let over = std::mem::replace(&mut self.overlay, Overlay::None);
        match view {
            DeskView::Help => {
                let topic = self.help_context();
                self.overlay = fresh(view);
                if let Overlay::Help { sel, .. } = &mut self.overlay {
                    *sel = crate::help::index(topic);
                }
            }
            DeskView::Music => self.open_player(),
            DeskView::Pins => {
                let msg = std::mem::take(&mut self.msg);
                self.open_pinboard();
                self.msg = msg;
            }
            _ => self.overlay = fresh(view),
        }
        let state = std::mem::replace(&mut self.overlay, over);
        if let Some(kept) = self.box_views.state(view) {
            *kept = Some(state);
        }
    }

    /// Forget what the closed ones showed.
    pub(crate) fn forget_closed_box_views(&mut self) {
        for view in DeskView::ALL {
            let open = self.desk_view == view || self.pair.holds(view);
            if !open && let Some(state) = self.box_views.state(view) {
                *state = None;
            }
        }
    }

    fn box_state(&mut self, view: DeskView) -> Overlay {
        self.box_views
            .state(view)
            .and_then(|state| state.clone())
            .unwrap_or_else(|| fresh(view))
    }

    /// Give the view what a writer did in it. True if the box closed itself.
    fn box_input(&mut self, view: DeskView, act: impl FnOnce(&mut Self)) -> bool {
        let before = self.box_state(view);
        self.overlay = before.clone();
        act(self);
        let mut after = std::mem::replace(&mut self.overlay, Overlay::None);
        // F1 on a lesson: the lesson is still in its view, so the help has nothing to go back to.
        if let Overlay::Help { back, .. } = &mut after
            && back.as_ref().is_some_and(|b| view_of(b) == Some(view))
        {
            *back = None;
        }
        let stays = view_of(&after) == Some(view);
        let closed = matches!(after, Overlay::None);
        let state = if stays {
            after
        } else {
            // It opened another box, which goes over the view.
            self.overlay = after;
            before
        };
        if let Some(kept) = self.box_views.state(view) {
            *kept = Some(state);
        }
        closed
    }

    pub(crate) fn on_box_view_key(&mut self, event: KeyEvent, key: Key) {
        let view = self.desk_view;
        if event.modifiers == KeyModifiers::CONTROL {
            if event.code == KeyCode::Char('v') {
                self.paste_desk(&self.clipboard_text());
            }
            return;
        }
        let help = |app: &mut Self| {
            if key == Key::Char('?') && app.question_opens_help() {
                app.open_help(None);
            } else {
                app.on_overlay_key(key);
            }
        };
        if !self.box_input(view, help) || self.desk_view != view {
            return;
        }
        if key != Key::Esc {
            // It went somewhere: a lesson to do, or a pin's source. That is in
            // Write, unless the second editor has it open.
            let second =
                view == DeskView::Pins && self.focus == Focus::Secondary && self.second_apart();
            self.switch_desk_view(if second {
                DeskView::Second
            } else {
                DeskView::Write
            });
        } else if self.pair.mode != Mode::Solo || self.pair.alone_with_tabs(view) {
            self.pair_command(Command::Close);
        } else {
            self.switch_desk_view(DeskView::Write);
        }
    }

    /// A click or the wheel.
    pub(crate) fn box_view_pointer(&mut self, act: impl FnOnce(&mut Self)) {
        // A click beside a box closes it. A view has no outside.
        self.box_input(self.desk_view, act);
    }

    pub(crate) fn paste_box_view(&mut self, text: &str) {
        self.box_input(self.desk_view, |app| {
            if app.overlay_takes_text() {
                app.paste_overlay(text);
            }
        });
    }

    pub(crate) fn box_view_takes_text(&self) -> bool {
        let state = match self.desk_view {
            DeskView::Help => &self.box_views.help,
            DeskView::Tutorial => &self.box_views.tutorial,
            DeskView::Music => &self.box_views.music,
            DeskView::Pins => &self.box_views.pins,
            _ => return false,
        };
        state.as_ref().is_some_and(Overlay::takes_text)
    }

    pub(crate) fn draw_box_view(&mut self, f: &mut Frame, area: Rect, t: &Theme) {
        let state = self.box_state(self.desk_view);
        let over = std::mem::replace(&mut self.overlay, state);
        self.box_views.drawing = true;
        super::overlays::draw(f, self, area, area, t);
        self.box_views.drawing = false;
        self.overlay = over;
    }

    pub(crate) fn draws_a_view(&self) -> bool {
        self.box_views.drawing
    }

    /// Where a box goes: in the middle, or all of the view it is.
    pub(crate) fn box_place(&self, area: Rect, width: u16, height: u16) -> Rect {
        if self.box_views.drawing {
            area
        } else {
            crate::ui::centred(area, width, height)
        }
    }

    /// The player keeps its list fresh while it shows.
    pub(crate) fn tick_music_view(&mut self) {
        if self.overlay == Overlay::None
            && self.pair.shown(self.desk_view).contains(&DeskView::Music)
        {
            self.box_input(DeskView::Music, Self::tick_player);
        }
    }

    /// F1 with the help open beside the page: go to it, on the topic for where you were.
    pub(crate) fn help_view_shows(&mut self, topic: Option<&str>) -> bool {
        if self.overlay != Overlay::None || !self.on_the_desk(DeskView::Help) {
            return false;
        }
        let here = self.desk_view == DeskView::Help;
        let id = topic.unwrap_or_else(|| self.help_context());
        self.switch_desk_view(DeskView::Help);
        if self.desk_view == DeskView::Help && (topic.is_some() || !here) {
            self.help_fit.set(super::HelpFit::default());
            let mut state = fresh(DeskView::Help);
            if let Overlay::Help { sel, reading, .. } = &mut state {
                *sel = crate::help::index(id);
                *reading = topic.is_some();
            }
            self.box_views.help = Some(state);
        }
        true
    }
}
