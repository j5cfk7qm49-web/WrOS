//! Going from desk to desk, and taking a view along.

use super::App;
use super::outline::DeskView;
use super::pair::Command;

impl App {
    /// Go to a desk, or take the view with the keyboard there.
    pub(super) fn desk_command(&mut self, command: Command) {
        if command == Command::ToScreen {
            if !self.pair_modal() {
                let said = self.pair.command(command, self.desk_view);
                self.msg = said.unwrap_or_default().into();
            }
            return;
        }
        let (Command::Desk(desk) | Command::TakeToDesk(desk)) = command else {
            return;
        };
        if self.pair_modal() || !self.prepare_desk(desk) {
            return;
        }
        let there = if matches!(command, Command::Desk(_)) {
            self.pair.go_to_desk(desk, self.desk_view)
        } else {
            self.pair.take_to_desk(desk, self.desk_view)
        };
        match there {
            Ok(Some(view)) => {
                self.msg.clear();
                self.arrive_at_desk(view);
            }
            Ok(None) => self.msg = format!("This is desk {}.", desk + 1),
            Err(why) => self.msg = why,
        }
    }

    /// A view was asked for that is open on another desk. Go there.
    pub(super) fn go_where_it_is(&mut self, view: DeskView) -> bool {
        if !self.pair.available {
            return false;
        }
        let Some(desk) = self.pair.desk_with(view) else {
            return false;
        };
        if self.prepare_desk(desk) && self.pair.switch(self.desk_view, view) {
            self.arrive_at_desk(view);
            self.msg = format!("{} is on desk {}.", view.label(), desk + 1);
        }
        true
    }

    fn prepare_desk(&mut self, desk: usize) -> bool {
        for view in self.pair.views_on(desk) {
            if let Err(error) = self.prepare_paired_view(view) {
                self.msg = format!("Could not open {} · {error}", view.label());
                return false;
            }
        }
        true
    }

    fn arrive_at_desk(&mut self, view: DeskView) {
        self.focus_mode = false;
        self.activate_paired_view(view);
        self.forget_closed_box_views();
        #[cfg(target_os = "linux")]
        {
            if !self.pair.holds(DeskView::Read)
                && let Some(notice) = self.suspend_read_epub()
            {
                self.msg = notice;
            }
            // After a restart, a desk's EPUB opens when the desk does.
            let book = self
                .pair
                .saved
                .as_ref()
                .filter(|layout| layout.holds(DeskView::Read))
                .and_then(|layout| layout.book.clone());
            if book.is_some() && self.paired_epub_hash().is_none() {
                self.restore_paired_epub(book.as_deref());
            }
        }
    }
}
