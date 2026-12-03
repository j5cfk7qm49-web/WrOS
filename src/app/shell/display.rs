//! Display and keyboard settings, including their previews.

use super::{App, Choice, Entry, Key, Overlay, Route, wros};
use std::time::Instant;

pub(super) struct KeyboardWizardForm {
    pub(super) base_index: usize,
    pub(super) alias_name: String,
    pub(super) selected: usize,
}
impl KeyboardWizardForm {
    fn rows(&self, custom_maps: &[wros_sys::keyboard::CustomMapRegistration]) -> Vec<String> {
        let base = wros_sys::keyboard::Layout::ALL[self.base_index].clone();
        let mut rows = vec![
            format!("Base layout: {} · {}", base.label(), base.description()),
            format!("Registered alias name (optional): {}", self.alias_name),
            "Cycle base layout (QWERTY / Colemak / Colemak-DH)".into(),
            "Preview base layout · 15-second hardware-level rollback".into(),
            "Register local alias for this base layout".into(),
            "Cancel and return to Interface settings".into(),
            "Arbitrary keymap compilation stays disabled; custom maps alias verified layouts."
                .into(),
        ];
        for reg in custom_maps {
            rows.push(format!(
                "Registered alias: {} → {}",
                reg.name,
                reg.base.id()
            ));
        }
        rows
    }
}

pub(super) fn display_panel_rows(app: &App, rows: &mut Vec<Entry>) {
    let status = app.deck.snapshot.as_ref();
    rows.extend([
        Entry::info(format!(
            "Brightness: {}",
            status
                .and_then(|s| s.brightness_percent)
                .map_or("unavailable".into(), |p| format!("{p}%"))
        )),
        Entry::new("Brightness -10%", Choice::System(5)),
        Entry::new("Brightness +10%", Choice::System(6)),
        if app.warm_screen_available() {
            Entry::new(
                if app.deck.shell.wayland_display {
                    "Night light and automatic brightness"
                } else {
                    "Warm screen · blue light filter"
                },
                Choice::Open(Route::WarmScreen),
            )
        } else {
            Entry::info("Warm screen · unavailable in this build")
        },
    ]);
    if app.deck.session_settings.is_some() {
        rows.extend([
            Entry::new(
                format!(
                    "Graphical session: {} · from the next login",
                    if app.deck.graphical_chosen {
                        "on"
                    } else {
                        "off"
                    }
                ),
                Choice::GraphicalSession,
            ),
            Entry::info(
                "Graphical writing starts by default. Plain text is available for recovery.",
            ),
        ]);
    }
    if app.deck.boot_settings_available {
        if let Some(status) = &app.deck.boot_status {
            rows.push(Entry::new(
                format!(
                    "Start screen: {}",
                    if status.enabled { "WrOS" } else { "plain text" }
                ),
                Choice::BootScreen(false),
            ));
            rows.push(if status.failed && !status.pending {
                Entry::new("Prepare the start screen again", Choice::BootScreen(true))
            } else {
                Entry::info(status.preparation())
            });
        } else {
            rows.push(Entry::info("Start screen: refresh to read the choice."));
        }
    }
}

pub(super) fn warm_screen_rows(app: &App) -> Vec<Entry> {
    let shell = &app.deck.shell;
    if shell.wayland_display {
        return night_light_rows(app);
    }
    let choice = shell.warmth;
    let status = shell
        .display
        .as_ref()
        .map_or("Not checked; check display support", |s| s.message.as_str());
    vec![
        Entry::new(
            "Check display support and saved settings",
            Choice::WarmStatus,
        ),
        Entry::info(status),
        Entry::info(
            shell
                .display
                .as_ref()
                .map_or("Display support: unknown".into(), |s| {
                    format!(
                        "Display support: {} · saved preference {}",
                        if s.available {
                            "available"
                        } else {
                            "unavailable"
                        },
                        if s.applied {
                            if crate::session::composited() {
                                "accepted for this session"
                            } else {
                                "matches display"
                            }
                        } else {
                            "not applied"
                        }
                    )
                }),
        ),
        Entry::new(
            format!("Filter: {}", if choice.enabled { "on" } else { "off" }),
            Choice::WarmToggle,
        ),
        Entry::new(
            format!("Temperature: {} K · warmer -100 K", choice.kelvin),
            Choice::WarmAdjust(-100, 0),
        ),
        Entry::new("Temperature: cooler +100 K", Choice::WarmAdjust(100, 0)),
        Entry::new(
            format!("Strength: {}% · decrease 10%", choice.strength),
            Choice::WarmAdjust(0, -10),
        ),
        Entry::new("Strength: increase 10%", Choice::WarmAdjust(0, 10)),
        Entry::new("Preview choice · keep within 15 seconds", Choice::WarmApply),
        Entry::info("1000–6500 K; 2200 K is very warm. Changes apply only after Preview."),
        Entry::info("Off restores the original color curves. Unsupported drivers stay unchanged."),
    ]
}

fn night_light_rows(app: &App) -> Vec<Entry> {
    use wros_sys::Request;
    let shell = &app.deck.shell;
    let night = shell.night;
    let status = shell.night_status.as_ref();
    let mut rows = vec![
        Entry::new("Read saved display settings", Choice::WarmStatus),
        Entry::info(status.map_or("Reading the night light settings…", |s| {
            s.message.as_str()
        })),
        Entry::new(
            format!("Night light: {}", if night.enabled { "on" } else { "off" }),
            Choice::WarmToggle,
        ),
    ];
    for (day, label, temperature) in [
        (true, "Day temperature", night.day_kelvin),
        (false, "Night temperature", night.night_kelvin),
    ] {
        rows.extend([
            Entry::new(
                format!("{label}: {temperature} K · warmer −100 K"),
                Choice::NightAdjust { day, kelvin: -100 },
            ),
            Entry::new(
                format!("{label}: cooler +100 K"),
                Choice::NightAdjust { day, kelvin: 100 },
            ),
        ]);
    }
    rows.extend([
        Entry::new(
            format!("Strength: {}% · decrease 10%", night.strength),
            Choice::WarmAdjust(0, -10),
        ),
        Entry::new("Strength: increase 10%", Choice::WarmAdjust(0, 10)),
        Entry::new("Preview choice · keep within 15 seconds", Choice::WarmApply),
    ]);
    if let Some(status) = status {
        if status.brightness_available || status.automatic {
            rows.push(Entry::new(
                if status.automatic {
                    "Automatic brightness: on · turn off"
                } else {
                    "Automatic brightness: off · allow screen-content adjustment"
                },
                Choice::Read(Request::AutomaticBrightness {
                    enabled: !status.automatic,
                    webcam: false,
                }),
            ));
        } else {
            rows.push(Entry::info(
                "Automatic brightness: off · backlight unavailable",
            ));
        }
        if status.automatic && status.paused {
            rows.push(Entry::new(
                "Paused after manual brightness · resume automatic adjustment",
                Choice::Read(Request::AutomaticBrightness {
                    enabled: true,
                    webcam: status.webcam,
                }),
            ));
        }
        rows.push(
            if status.automatic && (status.brightness_available || status.webcam) {
                Entry::new(
                    if status.webcam {
                        "Webcam for room light: on · turn off"
                    } else {
                        "Webcam for room light: off · allow camera access"
                    },
                    Choice::Read(Request::AutomaticBrightness {
                        enabled: true,
                        webcam: !status.webcam,
                    }),
                )
            } else {
                Entry::info("Webcam for room light: off")
            },
        );
    }
    rows
}

pub(super) fn warm_preview_rows(app: &App) -> Vec<Entry> {
    vec![
        Entry::info(format!(
            "Temporary display preview · {} seconds remaining",
            app.deck
                .shell
                .warm_preview
                .as_ref()
                .map_or(0, |(_, end)| end
                    .saturating_duration_since(Instant::now())
                    .as_secs())
        )),
        Entry::new(
            "Cancel and restore previous colors",
            Choice::WarmResolve(false),
        ),
        Entry::new("Keep these display settings", Choice::WarmResolve(true)),
        Entry::info(if app.deck.shell.wayland_display {
            "The display service restores unconfirmed changes if WrOS exits."
        } else {
            "The independent system timer restores unconfirmed changes if WrOS exits."
        }),
    ]
}

pub(super) fn keyboard_rows() -> Vec<Entry> {
    vec![
        Entry::new(
            "Keyboard layout · QWERTY / Colemak / Colemak-DH",
            Choice::System(4),
        ),
        Entry::new(
            "First-run keyboard layout wizard · registered maps only",
            Choice::KeyboardWizardOpen,
        ),
        Entry::new("Keyboard shortcuts", Choice::System(11)),
    ]
}

pub(super) fn keyboard_wizard_rows(app: &App) -> Vec<Entry> {
    app.deck
        .shell
        .keyboard_wizard
        .as_ref()
        .map(|form| {
            form.rows(&app.deck.shell.custom_keymaps)
                .into_iter()
                .map(Entry::info)
                .collect()
        })
        .unwrap_or_default()
}

impl App {
    pub(in crate::app) fn warm_screen_available(&self) -> bool {
        self.deck.shell.wayland_display
            || !self.deck.graphical_session
            || crate::session::native()
            || cfg!(all(target_os = "linux", feature = "compositor-warmth"))
    }

    pub(in crate::app) fn request_display_status(&mut self) {
        self.deck.request(if self.deck.shell.wayland_display {
            wros_sys::Request::NightLightStatus
        } else {
            wros_sys::Request::DisplayStatus
        });
    }

    pub(super) fn preview_display(&mut self) {
        use wros_sys::Request;
        let shell = &self.deck.shell;
        let request = if shell.wayland_display {
            shell
                .night_status
                .as_ref()
                .filter(|s| s.available)
                .map(|_| Request::NightLightPreview(shell.night))
        } else {
            shell
                .display
                .as_ref()
                .filter(|s| s.available)
                .map(|_| Request::DisplayPreview(shell.warmth))
        };
        if let Some(request) = request {
            self.deck.request(request);
            self.deck.shell.warm_wait = self.deck.busy;
        } else {
            self.deck
                .shell
                .notices
                .push("Display support is unavailable or unchecked; colors unchanged.");
        }
    }

    pub(super) fn resolve_warm_preview(&mut self, keep: bool) {
        if self.deck.busy {
            return;
        }
        if let Some((token, _)) = self.deck.shell.warm_preview.take() {
            self.deck.request(if keep {
                wros_sys::Request::DisplayConfirm(token)
            } else {
                wros_sys::Request::DisplayCancel(token)
            });
        }
        self.deck.shell.nav.back();
    }

    pub(crate) fn paste_keyboard_wizard(&mut self, text: &str) {
        let Some(form) = &mut self.deck.shell.keyboard_wizard else {
            return;
        };
        if form.selected != 1 {
            return;
        }
        if form.alias_name.len() + text.len() <= 32 && !text.chars().any(char::is_control) {
            form.alias_name.push_str(text);
        }
    }

    pub(super) fn on_keyboard_wizard_key(&mut self, key: Key) {
        let Some(form) = &mut self.deck.shell.keyboard_wizard else {
            return;
        };
        match key {
            Key::Home => form.selected = 0,
            Key::Esc => {
                self.deck.shell.keyboard_wizard = None;
                self.deck.shell.nav.back();
            }
            Key::Tab | Key::Down => form.selected = (form.selected + 1) % 6,
            Key::Up => {
                form.selected = if form.selected == 0 {
                    5
                } else {
                    form.selected - 1
                };
            }
            Key::Backspace if form.selected == 1 => {
                form.alias_name.pop();
            }
            Key::Delete if form.selected == 1 => {
                form.alias_name.clear();
            }
            Key::Char(c) if !c.is_control() && form.selected == 1 => {
                self.paste_keyboard_wizard(&c.to_string());
            }
            Key::Enter if form.selected == 0 || form.selected == 2 => {
                form.base_index = (form.base_index + 1) % wros_sys::keyboard::Layout::ALL.len();
            }
            Key::Enter if form.selected == 1 => {
                form.selected = 4;
            }
            Key::Enter if form.selected == 3 => {
                if self.deck.busy {
                    return;
                }
                let base = wros_sys::keyboard::Layout::ALL[form.base_index].clone();
                self.deck.shell.external = true;
                self.deck.request(wros_sys::Request::KeyboardPreview(base));
                if self.deck.busy {
                    self.overlay = Overlay::Deck(wros::Page::KeyboardWait);
                }
            }
            Key::Enter if form.selected == 4 => {
                let base = wros_sys::keyboard::Layout::ALL[form.base_index].clone();
                let name = form.alias_name.trim().to_string();
                match wros_sys::keyboard::CustomMapRegistration::new(&name, base.clone()) {
                    Ok(reg) => {
                        self.deck
                            .shell
                            .custom_keymaps
                            .retain(|existing| existing.name != reg.name);
                        self.deck.shell.custom_keymaps.push(reg);
                        self.deck.note =
                            format!("Registered keyboard alias '{name}' for {}.", base.id());
                        self.deck.shell.notices.push(&self.deck.note);
                    }
                    Err(err) => {
                        self.deck.note = format!("Unavailable: {err}");
                        self.deck.shell.notices.push(&self.deck.note);
                    }
                }
            }
            Key::Enter if form.selected == 5 => {
                self.deck.shell.keyboard_wizard = None;
                self.deck.shell.nav.back();
            }
            _ => {}
        }
    }
}
