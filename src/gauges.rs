//! Wi-Fi, volume, battery and the clock at the right of the bottom bar (#81),
//! and the screen light for a moment after its key. Read every 30 seconds on a
//! thread of its own, so a slow sound helper never holds up typing; Settings
//! updates them at once when it changes one, and the brightness and volume keys
//! (#80) within half a second. The graphical session shows symbols; the text
//! console, whose font has few of them, shows words.

pub use crate::wifi::Wifi;

/// Below this, the battery shows even in focus mode.
pub const LOW_BATTERY: u8 = 15;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gauges {
    pub battery: Option<u8>,
    pub charging: bool,
    pub battery_minutes: Option<u64>,
    pub light: Option<u8>,
    pub volume: Option<u8>,
    pub muted: bool,
    /// `None` where the kernel doesn't report Wi-Fi at all.
    pub wifi: Option<Wifi>,
    /// Radio state is independent of whether a network is connected.
    pub wifi_radio: Option<bool>,
}

/// One thing at the right of the bottom bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Wifi,
    Volume,
    Light,
    Battery,
    Clock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Widget {
    Wifi,
    Sound,
    Battery,
    Clock,
}

impl Widget {
    pub(crate) fn colour_slot(self) -> usize {
        self as usize
    }
}

impl Item {
    pub fn widget(self) -> Option<Widget> {
        match self {
            Self::Wifi => Some(Widget::Wifi),
            Self::Volume => Some(Widget::Sound),
            Self::Battery => Some(Widget::Battery),
            Self::Clock => Some(Widget::Clock),
            Self::Light => None,
        }
    }
}

/// How long the light shows after a brightness key.
pub const LIGHT_SHOWN: std::time::Duration = std::time::Duration::from_secs(4);

impl Gauges {
    pub fn low_battery(&self) -> bool {
        !self.charging && self.battery.is_some_and(|b| b < LOW_BATTERY)
    }

    /// The right of the bottom bar, left to right: Wi-Fi, volume, the light
    /// (only while `light` says a brightness key was just pressed), battery
    /// and the clock. Focus mode shows only a low battery. `console` spells
    /// them in words for the text console's font.
    pub fn items(
        &self,
        focus: bool,
        console: bool,
        light: bool,
        clock: &str,
    ) -> Vec<(Item, String)> {
        let battery = |b: u8| {
            let plus = if self.charging { "+" } else { "" };
            if console {
                format!("Bat {b}%{plus}")
            } else {
                format!("{b}%")
            }
        };
        if focus {
            return match self.battery {
                Some(b) if self.low_battery() => vec![(Item::Battery, battery(b))],
                _ => vec![],
            };
        }
        let mut out = vec![];
        if let Some(wifi) = self.wifi {
            out.push((
                Item::Wifi,
                if console {
                    match wifi {
                        Wifi::Off => "Wi-Fi off".into(),
                        Wifi::Signal { thirds, .. } => format!("Wi-Fi {thirds}/3"),
                        Wifi::Connected => "Wi-Fi on".into(),
                    }
                } else {
                    String::new()
                },
            ));
        }
        if self.muted {
            out.push((Item::Volume, if console { "Vol muted" } else { "" }.into()));
        } else if let Some(v) = self.volume {
            out.push((
                Item::Volume,
                if console {
                    format!("Vol {v}%")
                } else {
                    format!("{v}%")
                },
            ));
        }
        if light && let Some(l) = self.light {
            out.push((
                Item::Light,
                if console {
                    format!("Light {l}%")
                } else {
                    format!("☀{l}%")
                },
            ));
        }
        if let Some(b) = self.battery {
            out.push((Item::Battery, battery(b)));
        }
        if !clock.is_empty() {
            out.push((Item::Clock, clock.to_string()));
        }
        out
    }
}

/// The available font fixes the amount of room that each cap takes.
#[derive(Clone, Copy)]
pub(crate) enum BarStyle {
    Console { cue: bool },
    Symbols,
    Native,
}

impl BarStyle {
    pub(crate) fn console(self) -> bool {
        matches!(self, Self::Console { .. })
    }

    pub(crate) fn icon_width(self, item: Item, gauges: Gauges) -> usize {
        match self {
            Self::Native => 2,
            Self::Symbols => ratatui::text::Span::raw(gauges.symbol(item)).width(),
            Self::Console { .. } => 0,
        }
    }

    pub(crate) fn console_cue(self) -> &'static str {
        if matches!(self, Self::Console { cue: true }) {
            " ▴"
        } else {
            ""
        }
    }
}

impl Gauges {
    pub(crate) fn symbol(self, item: Item) -> &'static str {
        match item {
            Item::Wifi if self.wifi == Some(Wifi::Off) => "⊘",
            Item::Wifi => "▂▄▆",
            Item::Volume if self.muted => "♪×",
            Item::Volume => "♪",
            Item::Battery => "▮",
            _ => "",
        }
    }

    /// Two successive private-use characters hold the left and right bitmaps
    /// in wros-graphics/bar-icons.hex.
    pub(crate) fn level_icon(self, item: Item) -> Option<[char; 2]> {
        let slot = match item {
            Item::Wifi => match self.wifi? {
                Wifi::Off => 0,
                Wifi::Connected => 1,
                Wifi::Signal { quarters, .. } => 1 + u32::from(quarters),
            },
            Item::Battery if self.charging => 16,
            // The mock-up rounds the only half-column tie (50%) to four columns.
            Item::Battery => 6 + (9 * u32::from(self.battery?.min(100)) + 49) / 100,
            Item::Volume if self.muted => 21,
            Item::Volume => match self.volume? {
                0 => 17,
                1..=33 => 18,
                34..=66 => 19,
                _ => 20,
            },
            _ => return None,
        };
        let first = 0xE140 + 2 * slot;
        Some([char::from_u32(first)?, char::from_u32(first + 1)?])
    }
}

/// Keep what fits in `room` cells, including the single gap after each item.
pub(crate) fn fit(
    mut items: Vec<(Item, String)>,
    room: usize,
    style: BarStyle,
    gauges: Gauges,
) -> Vec<(Item, String)> {
    for drop in [
        Item::Clock,
        Item::Light,
        Item::Volume,
        Item::Wifi,
        Item::Battery,
    ] {
        if items
            .iter()
            .map(|(item, text)| item_width(*item, text, style, gauges))
            .sum::<usize>()
            <= room
        {
            break;
        }
        items.retain(|(item, _)| *item != drop);
    }
    items
}

pub(crate) fn item_width(item: Item, text: &str, style: BarStyle, gauges: Gauges) -> usize {
    let extra = match (item, style) {
        (Item::Light, _) => 0,
        (_, BarStyle::Console { cue }) => 2 + 2 * usize::from(cue),
        // Leading half block, icon, padding, join, value, padding, cue, trailing half block.
        _ => style.icon_width(item, gauges) + 6,
    };
    ratatui::text::Span::raw(text).width() + extra + 1
}

/// The gauges now. Battery and light come from the kernel's status files; the
/// volume from the WrOS sound helper, which needs no privileges.
#[cfg(target_os = "linux")]
pub fn read() -> Gauges {
    use wros_sys::{Backend, Reply, Request};
    let sys = std::path::Path::new("/sys");
    let (battery, charging) = wros_sys::linux::battery(sys);
    let mut gauges = Gauges {
        battery,
        charging: charging.unwrap_or(false),
        battery_minutes: battery_minutes(sys),
        light: wros_sys::linux::brightness(sys),
        wifi: crate::wifi::read(),
        wifi_radio: wifi_radio(sys),
        ..Gauges::default()
    };
    if let Ok(Reply::Audio(audio)) = wros_sys::linux::Linux::default().request(Request::AudioStatus)
        && audio.available
    {
        gauges.volume = audio.volume_percent;
        gauges.muted = audio.muted;
    }
    gauges
}

#[cfg(target_os = "linux")]
fn battery_minutes(sys: &std::path::Path) -> Option<u64> {
    use std::fs;

    fs::read_dir(sys.join("class/power_supply"))
        .ok()?
        .flatten()
        .find_map(|entry| {
            let path = entry.path();
            let read = |key| fs::read_to_string(path.join(key)).ok();
            if read("type")?.trim() != "Battery" || read("status")?.trim() != "Discharging" {
                return None;
            }
            let number = |key| read(key)?.trim().parse::<u64>().ok();
            let estimate = |amount, rate| {
                number(amount)?
                    .saturating_mul(60)
                    .checked_div(number(rate)?)
            };
            number("time_to_empty_now")
                .filter(|&seconds| seconds > 0)
                .map(|seconds| seconds / 60)
                .or_else(|| estimate("energy_now", "power_now"))
                .or_else(|| estimate("charge_now", "current_now"))
        })
}

#[cfg(target_os = "linux")]
fn wifi_radio(sys: &std::path::Path) -> Option<bool> {
    use std::fs;

    fs::read_dir(sys.join("class/rfkill"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if fs::read_to_string(path.join("type")).ok()?.trim() != "wlan" {
                return None;
            }
            match fs::read_to_string(path.join("soft")).ok()?.trim() {
                "0" => Some(true),
                "1" => Some(false),
                _ => None,
            }
        })
        .reduce(|a, b| a || b)
}

/// Touched by `/usr/libexec/wros-media-key` after a brightness or volume key (#80).
#[cfg(target_os = "linux")]
const KEYS_CHANGED: &str = "/run/wros-keys/changed";

/// True once when the key marker's time differs from the one last seen.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn marker_moved(
    seen: &mut Option<std::time::SystemTime>,
    now: Option<std::time::SystemTime>,
) -> bool {
    let moved = now != *seen;
    *seen = now;
    moved
}

/// Reads the gauges now and every 30 seconds after, until the receiver is gone.
/// A brightness or volume key reads them again within half a second.
#[cfg(target_os = "linux")]
pub fn watch() -> std::sync::mpsc::Receiver<Gauges> {
    use std::time::Duration;
    const EVERY: Duration = Duration::from_secs(30);
    const LOOK: Duration = Duration::from_millis(500);
    let modified = || {
        std::fs::metadata(KEYS_CHANGED)
            .and_then(|m| m.modified())
            .ok()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut seen = modified();
        while tx.send(read()).is_ok() {
            let mut waited = Duration::ZERO;
            while waited < EVERY {
                std::thread::sleep(LOOK);
                waited += LOOK;
                if marker_moved(&mut seen, modified()) {
                    break;
                }
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(items: Vec<(Item, String)>) -> Vec<String> {
        items.into_iter().map(|(_, s)| s).collect()
    }

    #[test]
    fn the_bar_shows_symbols_and_the_console_words() {
        let gauges = Gauges {
            battery: Some(76),
            charging: true,
            light: Some(50),
            volume: Some(70),
            muted: false,
            wifi: Some(Wifi::from_link(40.0)),
            ..Gauges::default()
        };
        assert_eq!(
            texts(gauges.items(false, false, false, "14:07")),
            ["", "70%", "76%", "14:07"]
        );
        assert_eq!(
            texts(gauges.items(false, true, false, "14:07")),
            ["Wi-Fi 2/3", "Vol 70%", "Bat 76%+", "14:07"]
        );
        let muted = Gauges {
            charging: false,
            muted: true,
            wifi: Some(Wifi::Off),
            ..gauges
        };
        assert_eq!(texts(muted.items(false, false, false, "")), ["", "", "76%"]);
        assert!(Gauges::default().items(false, false, false, "").is_empty());
    }

    #[test]
    fn brightness_shows_briefly_after_its_key() {
        let gauges = Gauges {
            light: Some(40),
            battery: Some(90),
            ..Gauges::default()
        };
        assert_eq!(texts(gauges.items(false, false, false, "")), ["90%"]);
        assert_eq!(texts(gauges.items(false, false, true, "")), ["☀40%", "90%"]);
    }

    #[test]
    fn narrow_screens_drop_clock_then_volume_then_wifi() {
        let gauges = Gauges {
            battery: Some(76),
            volume: Some(70),
            wifi: Some(Wifi::from_link(60.0)),
            ..Gauges::default()
        };
        let all = gauges.items(false, false, false, "14:07");
        let order = |room| -> Vec<Item> {
            fit(all.clone(), room, BarStyle::Native, gauges)
                .into_iter()
                .map(|(i, _)| i)
                .collect()
        };
        assert_eq!(
            order(100),
            [Item::Wifi, Item::Volume, Item::Battery, Item::Clock]
        );
        assert_eq!(order(33), [Item::Wifi, Item::Volume, Item::Battery]);
        assert_eq!(order(21), [Item::Wifi, Item::Battery]);
        assert_eq!(order(12), [Item::Battery]);
        assert_eq!(order(2), Vec::<Item>::new());
    }

    #[test]
    fn level_icons_change_at_the_gauge_boundaries() {
        let slot = |gauges: Gauges, item| {
            let [left, right] = gauges.level_icon(item).unwrap();
            assert_eq!(right as u32, left as u32 + 1);
            (left as u32 - 0xE140) / 2
        };
        for (link, expected) in [
            (0.0, 0),
            (0.01, 2),
            (17.49, 2),
            (17.5, 3),
            (34.99, 3),
            (35.0, 4),
            (52.49, 4),
            (52.5, 5),
            (70.0, 5),
        ] {
            assert_eq!(
                slot(
                    Gauges {
                        wifi: Some(Wifi::from_link(link)),
                        ..Gauges::default()
                    },
                    Item::Wifi
                ),
                expected
            );
        }
        assert_eq!(
            slot(
                Gauges {
                    wifi: Some(Wifi::Connected),
                    ..Gauges::default()
                },
                Item::Wifi
            ),
            1
        );

        for (level, cols) in [
            (0, 0),
            (5, 0),
            (6, 1),
            (12, 1),
            (39, 4),
            (49, 4),
            (50, 4),
            (51, 5),
            (72, 6),
            (100, 9),
        ] {
            assert_eq!(
                slot(
                    Gauges {
                        battery: Some(level),
                        ..Gauges::default()
                    },
                    Item::Battery
                ),
                6 + cols
            );
        }
        for (cols, threshold) in (1..=9).zip([6, 17, 28, 39, 51, 62, 73, 84, 95]) {
            for (level, expected) in [(threshold - 1, cols - 1), (threshold, cols)] {
                let gauges = Gauges {
                    battery: Some(level),
                    ..Gauges::default()
                };
                assert_eq!(slot(gauges, Item::Battery), 6 + expected);
            }
        }
        assert_eq!(
            slot(
                Gauges {
                    battery: Some(72),
                    charging: true,
                    ..Gauges::default()
                },
                Item::Battery
            ),
            16
        );

        for (level, expected) in [
            (0, 17),
            (1, 18),
            (33, 18),
            (34, 19),
            (66, 19),
            (67, 20),
            (100, 20),
        ] {
            assert_eq!(
                slot(
                    Gauges {
                        volume: Some(level),
                        ..Gauges::default()
                    },
                    Item::Volume
                ),
                expected
            );
        }
        assert_eq!(
            slot(
                Gauges {
                    volume: Some(70),
                    muted: true,
                    ..Gauges::default()
                },
                Item::Volume
            ),
            21
        );
    }

    #[test]
    fn a_key_press_is_noticed_once_and_a_missing_marker_is_not_a_press() {
        use std::time::{Duration, SystemTime};
        let mut seen = None;
        assert!(!marker_moved(&mut seen, None));
        let first = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        assert!(marker_moved(&mut seen, Some(first)));
        assert!(!marker_moved(&mut seen, Some(first)));
        assert!(marker_moved(
            &mut seen,
            Some(first + Duration::from_millis(1))
        ));
    }

    #[test]
    fn focus_mode_shows_only_a_low_battery_that_is_not_charging() {
        let low = Gauges {
            battery: Some(12),
            light: Some(50),
            ..Gauges::default()
        };
        assert_eq!(texts(low.items(true, false, false, "14:07")), ["12%"]);
        assert_eq!(texts(low.items(true, true, false, "14:07")), ["Bat 12%"]);
        assert!(
            Gauges {
                charging: true,
                ..low
            }
            .items(true, false, false, "")
            .is_empty()
        );
        assert!(
            Gauges {
                battery: Some(LOW_BATTERY),
                ..low
            }
            .items(true, false, false, "")
            .is_empty()
        );
    }
}
