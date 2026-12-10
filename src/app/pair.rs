//! Local state and commands for a pair of desk views.
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::outline::DeskView;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Orientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub views: [DeskView; 2],
    pub orientation: Orientation,
    // Permille lets drag retain the position of an individual pixel.
    pub ratio: u16,
    pub focus: DeskView,
    pub book: Option<String>,
}

impl Pair {
    pub fn new(first: DeskView, second: DeskView) -> Self {
        Self {
            views: [first, second],
            orientation: Orientation::Horizontal,
            ratio: 500,
            focus: first,
            book: None,
        }
    }

    fn valid(&self) -> bool {
        self.views[0] != self.views[1]
            && self.views.contains(&self.focus)
            && (1..1000).contains(&self.ratio)
            && self
                .book
                .as_ref()
                .is_none_or(|hash| hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
    }

    pub fn focus_slot(&self) -> usize {
        usize::from(self.views[1] == self.focus)
    }

    pub fn minimum(&self) -> u32 {
        match self.orientation {
            Orientation::Horizontal => 34 * 8,
            Orientation::Vertical => 10 * 16,
        }
    }

    pub fn first_pixels(&self, total: u32) -> Option<u32> {
        let minimum = self.minimum();
        (total >= minimum * 2).then(|| {
            let pixels = (u64::from(total) * u64::from(self.ratio) + 500) / 1000;
            u32::try_from(pixels)
                .unwrap_or(total)
                .clamp(minimum, total - minimum)
        })
    }

    pub fn fits(&self, width: u32, height: u32) -> bool {
        let (x, y) = match self.orientation {
            Orientation::Horizontal => (2, 1),
            Orientation::Vertical => (1, 2),
        };
        width >= x * 34 * 8 && height >= y * 10 * 16
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    fn orientation(self) -> Orientation {
        match self {
            Self::Left | Self::Right => Orientation::Horizontal,
            Self::Up | Self::Down => Orientation::Vertical,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    PairWith(DeskView),
    Other,
    Swap,
    Close,
    Split(Orientation),
    Preset(u16),
    Move(Direction),
    Focus,
}

impl Command {
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::PairWith(DeskView::Write) => ("Pair with Write", ""),
            Self::PairWith(DeskView::Read) => ("Pair with read", ""),
            Self::PairWith(DeskView::Outline) => ("Pair with Outline", ""),
            Self::PairWith(DeskView::Study) => ("Pair with Study", ""),
            Self::Other => ("Focus other view", "Ctrl+Alt+Tab"),
            Self::Swap => ("Swap sides", "Ctrl+Alt+S"),
            Self::Close => ("Close side-by-side", ""),
            Self::Split(Orientation::Horizontal) => ("Split left-right", ""),
            Self::Split(Orientation::Vertical) => ("Split top-bottom", ""),
            Self::Preset(500) => ("Set split to 50:50", ""),
            Self::Preset(600) => ("Set split to 60:40", ""),
            Self::Preset(_) => ("Set split to 70:30", ""),
            Self::Move(Direction::Left) => ("Move divider left", "Ctrl+Alt+Left"),
            Self::Move(Direction::Right) => ("Move divider right", "Ctrl+Alt+Right"),
            Self::Move(Direction::Up) => ("Move divider up", "Ctrl+Alt+Up"),
            Self::Move(Direction::Down) => ("Move divider down", "Ctrl+Alt+Down"),
            Self::Focus => ("Toggle focus mode", "Ctrl+D"),
        }
    }

    pub fn from_key(key: KeyEvent) -> Option<Self> {
        if key.modifiers != KeyModifiers::CONTROL | KeyModifiers::ALT {
            return None;
        }
        Some(match key.code {
            KeyCode::Tab => Self::Other,
            KeyCode::Char('s') => Self::Swap,
            KeyCode::Left => Self::Move(Direction::Left),
            KeyCode::Right => Self::Move(Direction::Right),
            KeyCode::Up => Self::Move(Direction::Up),
            KeyCode::Down => Self::Move(Direction::Down),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Solo,
    Pair,
    Focus,
}

#[derive(Default)]
pub struct State {
    pub available: bool,
    pub saved: Option<Pair>,
    pub mode: Mode,
    pub pending: bool,
    pub outline_ready: bool,
    project: PathBuf,
    confirmed: Option<Pair>,
    explained: bool,
}

pub const UNAVAILABLE: &str = "Side-by-side is unavailable. Switch views to keep working.";

impl State {
    pub fn use_project(&mut self, root: &Path) -> bool {
        if self.project == root {
            return false;
        }
        self.project = root.to_owned();
        self.outline_ready = false;
        self.saved = load(root);
        self.confirmed = self.saved.clone();
        self.mode = if self.available && self.saved.is_some() {
            Mode::Pair
        } else {
            Mode::Solo
        };
        self.pending = self.mode == Mode::Pair;
        true
    }

    pub fn confirmation(&mut self) -> io::Result<()> {
        self.pending = false;
        if self.saved != self.confirmed {
            save(&self.project, self.saved.as_ref())?;
            self.confirmed = self.saved.clone();
        }
        Ok(())
    }

    pub fn failed(&mut self) {
        self.pending = false;
        self.mode = Mode::Solo;
        self.saved.clone_from(&self.confirmed);
    }

    pub fn switch(&mut self, current: DeskView, view: DeskView) -> bool {
        if !self.available {
            return false;
        }
        if let Some(pair) = &mut self.saved
            && pair.views.contains(&view)
        {
            if self.mode == Mode::Solo {
                self.mode = Mode::Pair;
            }
            if !self.pending && current == view && pair.focus == view {
                return false;
            }
            pair.focus = view;
            self.pending = true;
            return true;
        }
        if self.mode != Mode::Solo {
            self.mode = Mode::Solo;
            self.pending = true;
        }
        false
    }

    pub fn choices(&self, current: DeskView) -> Vec<Command> {
        // Foot owns the only surface. The terminal app cannot tile another one.
        if std::env::var_os("WROS_SESSION").is_some_and(|kind| kind == "foot") {
            return Vec::new();
        }
        let mut rows: Vec<_> = DeskView::ALL
            .iter()
            .copied()
            .filter(|v| *v != current)
            .map(Command::PairWith)
            .collect();
        if let Some(pair) = &self.saved
            && self.available
        {
            rows.extend([
                Command::Other,
                Command::Swap,
                Command::Close,
                Command::Split(Orientation::Horizontal),
                Command::Split(Orientation::Vertical),
                Command::Preset(500),
                Command::Preset(600),
                Command::Preset(700),
                Command::Focus,
            ]);
            for direction in [
                Direction::Left,
                Direction::Right,
                Direction::Up,
                Direction::Down,
            ] {
                if direction.orientation() == pair.orientation {
                    rows.push(Command::Move(direction));
                }
            }
        }
        rows
    }

    pub fn command(&mut self, command: Command, current: DeskView) -> Option<&'static str> {
        if !self.available {
            return if std::mem::replace(&mut self.explained, true) {
                None
            } else {
                Some(UNAVAILABLE)
            };
        }
        if let Command::PairWith(other) = command {
            if current == other {
                return None;
            }
            if let Some(pair) = &mut self.saved
                && let Some(slot) = pair.views.iter().position(|v| *v == current)
            {
                pair.views[1 - slot] = other;
                pair.focus = current;
            } else {
                self.saved = Some(Pair::new(current, other));
            }
            self.mode = Mode::Pair;
            self.pending = true;
            return None;
        }
        let Some(pair) = &mut self.saved else {
            return None;
        };
        match command {
            Command::Other => pair.focus = pair.views[1 - pair.focus_slot()],
            Command::Swap => pair.views.swap(0, 1),
            Command::Close => {
                self.saved = None;
                self.mode = Mode::Solo;
            }
            Command::Split(orientation) => pair.orientation = orientation,
            Command::Preset(ratio) => pair.ratio = ratio,
            Command::Move(direction) => {
                if pair.orientation != direction.orientation() {
                    return None;
                }
                pair.ratio = if matches!(direction, Direction::Left | Direction::Up) {
                    pair.ratio.saturating_sub(50).max(1)
                } else {
                    (pair.ratio + 50).min(999)
                };
            }
            Command::Focus => {
                self.mode = if self.mode == Mode::Focus {
                    Mode::Pair
                } else {
                    Mode::Focus
                }
            }
            Command::PairWith(_) => return None,
        }
        if self.mode == Mode::Solo && self.saved.is_some() {
            self.mode = Mode::Pair;
        }
        self.pending = true;
        None
    }

    pub fn drag(&mut self, ratio: u16) {
        if let Some(pair) = &mut self.saved {
            pair.ratio = ratio.clamp(1, 999);
            self.pending = true;
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u8,
    pair: Option<Pair>,
}

fn path(root: &Path) -> PathBuf {
    let key = grimoire_core::projects_shelf::project_id_of(root).unwrap_or_else(|| {
        let path = root.canonicalize().unwrap_or_else(|_| root.to_owned());
        format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
    });
    grimoire_core::paths::data_dir()
        .join("desk-pairs")
        .join(format!("{key}.json"))
}

fn load(root: &Path) -> Option<Pair> {
    load_record(&path(root))
}

fn load_record(path: &Path) -> Option<Pair> {
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut record = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(1025)
        .read_to_end(&mut record)
        .ok()?;
    if record.len() > 1024 {
        return None;
    }
    let record: Record = serde_json::from_slice(&record).ok()?;
    (record.version == 1)
        .then_some(record.pair)
        .flatten()
        .filter(Pair::valid)
}

fn save(root: &Path, pair: Option<&Pair>) -> io::Result<()> {
    save_record(&path(root), pair)
}

fn save_record(path: &Path, pair: Option<&Pair>) -> io::Result<()> {
    let record = Record {
        version: 1,
        pair: pair.cloned(),
    };
    let bytes = serde_json::to_string(&record).map_err(io::Error::other)?;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("invalid desktop layout path"))?;
    std::fs::create_dir_all(dir)?;
    grimoire_core::atomic::write_io(path, bytes.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_fit_in_both_axes_and_clamping_keeps_the_requested_ratio() {
        let mut pair = Pair::new(DeskView::Read, DeskView::Outline);
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            pair.orientation = orientation;
            let extent = if orientation == Orientation::Horizontal {
                960
            } else {
                560
            };
            assert!(pair.fits(960, 560));
            for ratio in [500, 600, 700] {
                pair.ratio = ratio;
                assert_eq!(
                    pair.first_pixels(extent),
                    Some(extent * u32::from(ratio) / 1000)
                );
            }
            let minimum = pair.minimum();
            assert_eq!(pair.first_pixels(minimum * 2 - 1), None);
            assert_eq!(pair.first_pixels(minimum * 2), Some(minimum));
            assert_eq!(pair.ratio, 700);
        }
    }

    #[test]
    fn local_records_remember_each_projects_order_ratio_focus_and_book() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("first.json");
        let second = tmp.path().join("second.json");
        let mut pair = Pair::new(DeskView::Study, DeskView::Read);
        pair.orientation = Orientation::Vertical;
        pair.ratio = 729;
        pair.focus = DeskView::Read;
        pair.book = Some("a".repeat(64));
        save_record(&first, Some(&pair)).unwrap();
        let other = Pair::new(DeskView::Write, DeskView::Outline);
        save_record(&second, Some(&other)).unwrap();
        assert_eq!(load_record(&first), Some(pair));
        assert_eq!(load_record(&second), Some(other.clone()));
        save_record(&first, None).unwrap();
        assert_eq!(load_record(&first), None);
        assert_eq!(load_record(&second), Some(other));
    }

    #[test]
    fn wrong_axis_keys_keep_the_ratio_and_swap_retains_focus() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::PairWith(DeskView::Read), DeskView::Write);
        state.command(Command::Preset(600), DeskView::Write);
        state.command(Command::Move(Direction::Up), DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().ratio, 600);
        state.command(Command::Move(Direction::Right), DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().ratio, 650);
        state.command(Command::Swap, DeskView::Write);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.views, [DeskView::Read, DeskView::Write]);
        assert_eq!(pair.focus_slot(), 1);
        state.command(Command::Focus, DeskView::Write);
        assert_eq!(state.mode, Mode::Focus);
        state.command(Command::Focus, DeskView::Write);
        assert_eq!(state.mode, Mode::Pair);
    }

    const TEST_DIR: &str = "GRIMOIRE_PAIR_TEST_DIR";

    fn with_isolated_data_dir(test: &str, run: impl FnOnce(&Path)) {
        // paths::set_data_dir is process-wide. Give each persistence test its
        // own child process and temporary data directory so parallel tests
        // cannot redirect or remove data_dir mid-test.
        if let Some(base) = std::env::var_os(TEST_DIR) {
            let base = PathBuf::from(base);
            grimoire_core::paths::set_data_dir(base.join("data"));
            run(&base);
        } else {
            let base = tempfile::tempdir().unwrap();
            let (_, module) = module_path!().split_once("::").unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &format!("{module}::{test}"), "--nocapture"])
                .env(TEST_DIR, base.path())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }

    #[test]
    fn presets_and_drag_ratios_survive_swap_and_orientation_changes() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::PairWith(DeskView::Read), DeskView::Write);

        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            state.command(Command::Split(orientation), DeskView::Write);
            let choices = state.choices(DeskView::Write);
            for preset in [500, 600, 700] {
                assert!(choices.contains(&Command::Preset(preset)));
                state.command(Command::Preset(preset), DeskView::Write);
                let pair = state.saved.as_ref().unwrap();
                assert_eq!(pair.orientation, orientation);
                assert_eq!(pair.ratio, preset);
                let extent = if orientation == Orientation::Horizontal {
                    960
                } else {
                    560
                };
                assert_eq!(
                    pair.first_pixels(extent),
                    Some(extent * u32::from(preset) / 1000)
                );
            }
            if orientation == Orientation::Horizontal {
                assert!(choices.contains(&Command::Move(Direction::Left)));
                assert!(choices.contains(&Command::Move(Direction::Right)));
                assert!(!choices.contains(&Command::Move(Direction::Up)));
                assert!(!choices.contains(&Command::Move(Direction::Down)));
            } else {
                assert!(choices.contains(&Command::Move(Direction::Up)));
                assert!(choices.contains(&Command::Move(Direction::Down)));
                assert!(!choices.contains(&Command::Move(Direction::Left)));
                assert!(!choices.contains(&Command::Move(Direction::Right)));
            }
        }

        // Ratio survives swap and orientation flips for both preset and dragged values.
        state.command(Command::Preset(600), DeskView::Write);
        state.command(Command::Swap, DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().ratio, 600);
        state.command(Command::Split(Orientation::Horizontal), DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().ratio, 600);

        state.drag(635);
        assert!(state.pending);
        state.command(Command::Swap, DeskView::Write);
        state.command(Command::Split(Orientation::Vertical), DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().ratio, 635);
    }

    #[test]
    fn swap_moves_views_by_content_and_focus_follows_the_view() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::PairWith(DeskView::Read), DeskView::Write);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.views, [DeskView::Write, DeskView::Read]);
        assert_eq!(pair.focus, DeskView::Write);
        assert_eq!(pair.focus_slot(), 0);

        // Swap moves Write to slot 1 and Read to slot 0; focus follows Write.
        state.command(Command::Swap, DeskView::Write);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.views, [DeskView::Read, DeskView::Write]);
        assert_eq!(pair.focus, DeskView::Write);
        assert_eq!(pair.focus_slot(), 1);

        // Focus other view moves focus to Read (slot 0), then swap moves Read to slot 1.
        state.command(Command::Other, DeskView::Write);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.focus, DeskView::Read);
        assert_eq!(pair.focus_slot(), 0);

        state.command(Command::Swap, DeskView::Read);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.views, [DeskView::Write, DeskView::Read]);
        assert_eq!(pair.focus, DeskView::Read);
        assert_eq!(pair.focus_slot(), 1);

        // Pairing from slot 1 replaces slot 0 while keeping focus on current.
        state.command(Command::PairWith(DeskView::Outline), DeskView::Read);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.views, [DeskView::Outline, DeskView::Read]);
        assert_eq!(pair.focus, DeskView::Read);
        assert_eq!(pair.focus_slot(), 1);
    }

    #[test]
    fn focus_mode_toggles_and_preserves_pair_state() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::PairWith(DeskView::Read), DeskView::Write);
        state.command(Command::Split(Orientation::Vertical), DeskView::Write);
        state.command(Command::Preset(700), DeskView::Write);
        state.pending = false;

        state.command(Command::Focus, DeskView::Write);
        assert_eq!(state.mode, Mode::Focus);
        assert!(state.pending);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.orientation, Orientation::Vertical);
        assert_eq!(pair.ratio, 700);
        assert_eq!(pair.focus, DeskView::Write);

        // Switching focus inside focus mode moves focus to the other view and stays in focus mode.
        state.command(Command::Other, DeskView::Write);
        assert_eq!(state.mode, Mode::Focus);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Read);

        // Leaving focus mode restores Mode::Pair with the same layout and focus.
        state.command(Command::Focus, DeskView::Read);
        assert_eq!(state.mode, Mode::Pair);
        let pair = state.saved.as_ref().unwrap();
        assert_eq!(pair.orientation, Orientation::Vertical);
        assert_eq!(pair.ratio, 700);
        assert_eq!(pair.focus, DeskView::Read);
    }

    #[test]
    fn opening_a_third_view_solos_and_returning_restores_the_pair() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::PairWith(DeskView::Read), DeskView::Write);
        state.command(Command::Split(Orientation::Vertical), DeskView::Write);
        state.command(Command::Preset(600), DeskView::Write);
        state.command(Command::Other, DeskView::Write);
        state.pending = false;

        // Switching to a third view solos it without discarding the saved pair.
        assert!(!state.switch(DeskView::Read, DeskView::Outline));
        assert_eq!(state.mode, Mode::Solo);
        assert!(state.pending);
        let saved = state.saved.clone().unwrap();
        assert_eq!(saved.views, [DeskView::Write, DeskView::Read]);
        assert_eq!(saved.orientation, Orientation::Vertical);
        assert_eq!(saved.ratio, 600);

        // Switching to a fourth view stays solo and still keeps the saved pair.
        state.pending = false;
        assert!(!state.switch(DeskView::Outline, DeskView::Study));
        assert_eq!(state.mode, Mode::Solo);
        assert!(!state.pending);
        assert_eq!(state.saved.as_ref(), Some(&saved));

        // Returning to either view in the pair restores Mode::Pair with the same arrangement.
        assert!(state.switch(DeskView::Study, DeskView::Write));
        assert_eq!(state.mode, Mode::Pair);
        assert!(state.pending);
        let restored = state.saved.as_ref().unwrap();
        assert_eq!(restored.views, [DeskView::Write, DeskView::Read]);
        assert_eq!(restored.orientation, Orientation::Vertical);
        assert_eq!(restored.ratio, 600);
        assert_eq!(restored.focus, DeskView::Write);
    }

    #[test]
    fn narrow_screen_bounds_suspend_pair_and_widening_keeps_ratio() {
        let mut pair = Pair::new(DeskView::Write, DeskView::Read);
        pair.ratio = 700;

        // Horizontal minimums: 2 * (34 * 8) = 544 wide, 10 * 16 = 160 tall.
        assert!(pair.fits(544, 160));
        assert!(!pair.fits(543, 160));
        assert!(!pair.fits(544, 159));
        assert_eq!(pair.first_pixels(543), None);
        // Tight width clamps to total - minimum without mutating pair.ratio.
        assert_eq!(pair.first_pixels(600), Some(600 - 272));
        assert_eq!(pair.ratio, 700);
        // Widening resumes with the exact requested ratio.
        assert_eq!(pair.first_pixels(1000), Some(700));

        // Vertical minimums: 34 * 8 = 272 wide, 2 * (10 * 16) = 320 tall.
        pair.orientation = Orientation::Vertical;
        assert!(pair.fits(272, 320));
        assert!(!pair.fits(271, 320));
        assert!(!pair.fits(272, 319));
        assert_eq!(pair.first_pixels(319), None);
        assert_eq!(pair.first_pixels(360), Some(360 - 160));
        assert_eq!(pair.ratio, 700);
        assert_eq!(pair.first_pixels(1000), Some(700));
    }

    #[test]
    fn switching_projects_and_restarting_restores_each_projects_arrangement() {
        with_isolated_data_dir(
            "switching_projects_and_restarting_restores_each_projects_arrangement",
            |base| {
                let alpha = base.join("alpha");
                let beta = base.join("beta");
                std::fs::create_dir_all(&alpha).unwrap();
                std::fs::create_dir_all(&beta).unwrap();
                assert!(path(&alpha).starts_with(base.join("data")));
                assert!(path(&beta).starts_with(base.join("data")));

                let mut state = State {
                    available: true,
                    ..State::default()
                };
                assert!(state.use_project(&alpha));
                assert_eq!(state.mode, Mode::Solo);
                state.command(Command::PairWith(DeskView::Read), DeskView::Write);
                state.command(Command::Split(Orientation::Vertical), DeskView::Write);
                state.command(Command::Preset(600), DeskView::Write);
                state.command(Command::Other, DeskView::Write);
                state.saved.as_mut().unwrap().book = Some("b".repeat(64));
                let alpha_pair = state.saved.clone().unwrap();
                state.confirmation().unwrap();
                assert!(!state.pending);
                assert!(path(&alpha).is_file());

                // Switching to beta starts solo, then saves its own distinct arrangement.
                assert!(state.use_project(&beta));
                assert_eq!(state.mode, Mode::Solo);
                assert_eq!(state.saved, None);
                state.command(Command::PairWith(DeskView::Outline), DeskView::Study);
                state.command(Command::Preset(700), DeskView::Study);
                let beta_pair = state.saved.clone().unwrap();
                state.confirmation().unwrap();
                assert!(path(&beta).is_file());

                // Switching back to alpha restores alpha's arrangement.
                assert!(state.use_project(&alpha));
                assert_eq!(state.mode, Mode::Pair);
                assert!(state.pending);
                assert_eq!(state.saved.as_ref(), Some(&alpha_pair));
                assert!(!state.use_project(&alpha));

                // A fresh State (restart) restores each project's persisted arrangement.
                let mut restarted = State {
                    available: true,
                    ..State::default()
                };
                assert!(restarted.use_project(&alpha));
                assert_eq!(restarted.mode, Mode::Pair);
                assert_eq!(restarted.saved.as_ref(), Some(&alpha_pair));
                assert!(restarted.use_project(&beta));
                assert_eq!(restarted.mode, Mode::Pair);
                assert_eq!(restarted.saved.as_ref(), Some(&beta_pair));
            },
        );
    }

    #[test]
    fn closing_companion_leaves_solo_and_ignores_stale_pair_commands() {
        with_isolated_data_dir(
            "closing_companion_leaves_solo_and_ignores_stale_pair_commands",
            |base| {
                let project = base.join("closing");
                std::fs::create_dir_all(&project).unwrap();
                let record_path = path(&project);
                assert!(record_path.starts_with(base.join("data")));

                let mut state = State {
                    available: true,
                    ..State::default()
                };
                state.use_project(&project);
                state.command(Command::PairWith(DeskView::Read), DeskView::Write);
                state.confirmation().unwrap();
                let saved_before_close: Record =
                    serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
                assert_eq!(saved_before_close.version, 1);
                assert!(saved_before_close.pair.is_some());

                state.command(Command::Close, DeskView::Write);
                assert_eq!(state.saved, None);
                assert_eq!(state.mode, Mode::Solo);
                assert!(state.pending);
                state.confirmation().unwrap();
                assert!(!state.pending);

                // Prove the closed state was actually written to disk (not a missing file).
                let saved_after_close: Record = serde_json::from_slice(
                    &std::fs::read(&record_path).expect("closed record must exist on disk"),
                )
                .unwrap();
                assert_eq!(saved_after_close.version, 1);
                assert_eq!(saved_after_close.pair, None);

                // Non-PairWith commands and drags after closing are no-ops.
                for cmd in [
                    Command::Other,
                    Command::Swap,
                    Command::Close,
                    Command::Split(Orientation::Vertical),
                    Command::Preset(600),
                    Command::Move(Direction::Right),
                    Command::Focus,
                ] {
                    assert_eq!(state.command(cmd, DeskView::Write), None);
                    assert_eq!(state.mode, Mode::Solo);
                    assert_eq!(state.saved, None);
                    assert!(!state.pending);
                }
                state.drag(600);
                assert_eq!(state.saved, None);
                assert!(!state.pending);

                // Restarting after close stays solo.
                let mut restarted = State {
                    available: true,
                    ..State::default()
                };
                restarted.use_project(&project);
                assert_eq!(restarted.saved, None);
                assert_eq!(restarted.mode, Mode::Solo);
            },
        );
    }

    #[test]
    fn invalid_records_and_unconfirmed_failures_are_rejected_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let record_path = tmp.path().join("bad.json");
        for bad in [
            r#"{"version":2,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":500,"focus":"write","book":null}}"#,
            r#"{"version":1,"pair":{"views":["write","write"],"orientation":"horizontal","ratio":500,"focus":"write","book":null}}"#,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":500,"focus":"outline","book":null}}"#,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":0,"focus":"write","book":null}}"#,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":1000,"focus":"write","book":null}}"#,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":500,"focus":"write","book":"not-a-hash"}}"#,
        ] {
            std::fs::write(&record_path, bad).unwrap();
            assert_eq!(load_record(&record_path), None, "{bad}");
        }
        std::fs::write(&record_path, vec![b' '; 1025]).unwrap();
        assert_eq!(load_record(&record_path), None);

        // Failed transaction rolls back unconfirmed edits to confirmed state and goes solo.
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::PairWith(DeskView::Read), DeskView::Write);
        state.failed();
        assert_eq!(state.mode, Mode::Solo);
        assert!(!state.pending);
        assert_eq!(state.saved, None);
    }
}
