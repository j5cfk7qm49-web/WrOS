use super::Theme;
use crate::theme::contrast;
use ratatui::style::Color;

pub(super) type Rgb = [u8; 3];
pub(super) const BLACK: Rgb = [0; 3];
pub(super) const WHITE: Rgb = [255; 3];

pub(super) fn rgb(c: Color) -> Option<Rgb> {
    match c {
        Color::Rgb(r, g, b) => Some([r, g, b]),
        _ => None,
    }
}

pub(super) fn colour([r, g, b]: Rgb) -> Color {
    Color::Rgb(r, g, b)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn byte(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

pub(super) fn mix(a: Rgb, b: Rgb, part: f32) -> Rgb {
    std::array::from_fn(|i| byte(f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * part))
}

fn ratio(a: Rgb, b: Rgb) -> f32 {
    contrast(colour(a), colour(b)).unwrap_or(1.0)
}

fn hsv([r, g, b]: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = [r, g, b].map(f32::from);
    let value = r.max(g).max(b);
    let chroma = value - r.min(g).min(b);
    let hue = if chroma == 0.0 {
        0.0
    } else if value == r {
        (g - b) / chroma
    } else if value == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    (
        hue.rem_euclid(6.0) * 60.0,
        if value == 0.0 { 0.0 } else { chroma / value },
        value / 255.0,
    )
}

fn vivid(hue: f32, saturation: f32, value: f32) -> Rgb {
    let h = hue / 60.0;
    let v = (value * 255.0).round().max((0.97_f32 * 255.0).ceil());
    let s = saturation.max(0.7);
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let raw = match h {
        h if h < 1.0 => [c, x, 0.0],
        h if h < 2.0 => [x, c, 0.0],
        h if h < 3.0 => [0.0, c, x],
        h if h < 4.0 => [0.0, x, c],
        h if h < 5.0 => [x, 0.0, c],
        _ => [c, 0.0, x],
    };
    // Round the minimum down so even an 8-bit swatch keeps the saturation floor.
    raw.map(|k| {
        byte(if k == 0.0 {
            (v * (1.0 - s)).floor()
        } else {
            v - c + k
        })
    })
}

fn apart(a: f32, b: f32) -> bool {
    ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs() >= 30.0
}

fn bar_colours(theme: &Theme) -> [Rgb; 4] {
    let mut colours = [BLACK; 4];
    let mut hues = [0.0; 4];
    for (i, role) in [theme.moon, theme.foliage, theme.sun, theme.bloom]
        .into_iter()
        .enumerate()
    {
        let (h, s, v) = hsv(rgb(role).unwrap_or(WHITE));
        let (hue, ink) = std::iter::once(0)
            .chain((1..=180i16).flat_map(|d| [d, -d]))
            .map(|d| (h + f32::from(d)).rem_euclid(360.0))
            .map(|hue| (hue, vivid(hue, s, v)))
            .find(|&(hue, ink)| {
                hues[..i].iter().all(|&previous| apart(hue, previous))
                    && colours[..i]
                        .iter()
                        .all(|&previous| apart(hsv(ink).0, hsv(previous).0))
            })
            .unwrap_or_else(|| unreachable!("three earlier colours cannot cover the hue wheel"));
        colours[i] = ink;
        hues[i] = hue;
    }
    colours
}

/// Move as little as possible toward the contrast endpoint.
fn adjust(ink: Rgb, end: Rgb, ground: Rgb, contrast: f32) -> Rgb {
    if ratio(ink, ground) >= contrast {
        return ink;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..12 {
        let mid = (low + high) / 2.0;
        if ratio(mix(ink, end, mid), ground) >= contrast {
            high = mid;
        } else {
            low = mid;
        }
    }
    mix(ink, end, high)
}

pub(super) struct BarColours {
    pub(super) bar: Rgb,
    pub(super) light: bool,
    pub(super) icon_cap: Rgb,
    pub(super) value_cap: Rgb,
    pub(super) controls: [Rgb; 4],
}

impl BarColours {
    pub(super) fn new(theme: &Theme, bar: Rgb) -> Self {
        let light = ratio(bar, BLACK) >= 9.0; // (0.4 + 0.05) / 0.05
        let icon_cap = mix(bar, BLACK, if light { 0.12 } else { 0.35 });
        let value_cap = if light {
            mix(bar, BLACK, 0.08)
        } else {
            mix(bar, WHITE, 0.16)
        };
        let mut colours = Self {
            bar,
            light,
            icon_cap,
            value_cap,
            controls: bar_colours(theme),
        };
        colours.controls = colours.controls.map(|ink| colours.icon_ink(ink));
        colours
    }

    pub(super) fn icon_ink(&self, ink: Rgb) -> Rgb {
        if self.light {
            adjust(ink, BLACK, self.icon_cap, 3.0)
        } else {
            ink
        }
    }

    pub(super) fn value_ink(&self, text: Color) -> Rgb {
        let preferred = if self.light { BLACK } else { WHITE };
        let end = if ratio(preferred, self.value_cap) >= 4.5 {
            preferred
        } else if self.light {
            WHITE
        } else {
            BLACK
        };
        adjust(rgb(text).unwrap_or(end), end, self.value_cap, 4.5)
    }

    pub(super) fn hover_ink(&self, control: Rgb) -> Rgb {
        let dark = mix(self.bar, BLACK, 0.55);
        [dark, [5; 3], BLACK, WHITE]
            .into_iter()
            .find(|&ink| ratio(ink, control) >= 4.5)
            .unwrap_or(WHITE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_vivid_separated_and_keep_readable_cap_text() {
        for theme in crate::theme::presets() {
            let bar = rgb(theme.border).unwrap();
            let cap = BarColours::new(&theme, bar);
            assert!(!cap.light, "{}", theme.name);
            assert!(
                ratio(cap.value_ink(theme.text), cap.value_cap) >= 4.5,
                "{}",
                theme.name
            );
            for (i, ink) in cap.controls.into_iter().enumerate() {
                let (h, s, v) = hsv(ink);
                assert!(s >= 0.7 && v >= 0.97, "{} #{i}: {s}, {v}", theme.name);
                for prior in &cap.controls[..i] {
                    assert!(
                        apart(h, hsv(*prior).0),
                        "{} #{i}: {h} vs {}",
                        theme.name,
                        hsv(*prior).0
                    );
                }
                assert!(ratio(cap.hover_ink(ink), ink) >= 4.5, "{} #{i}", theme.name);
            }
        }
    }

    #[test]
    fn custom_hues_search_in_order_and_a_light_bar_darkens_the_ink() {
        let mut theme = crate::theme::default_theme();
        theme.moon = Color::Rgb(190, 190, 190);
        theme.foliage = theme.moon;
        theme.sun = theme.moon;
        theme.bloom = theme.moon;
        let vivid = bar_colours(&theme);
        for ((ink, expected), i) in vivid.into_iter().zip([0.0_f32, 30.0, 330.0, 60.0]).zip(0..) {
            assert!(
                (hsv(ink).0 - expected).abs() <= 1.0,
                "slot {i}: {}",
                hsv(ink).0
            );
        }
        let bar = [222, 216, 201];
        let cap = BarColours::new(&theme, bar);
        assert!(cap.light);
        assert_eq!(
            (cap.icon_cap, cap.value_cap),
            ([195, 190, 177], [204, 199, 185])
        );
        for (ink, bright) in cap.controls.into_iter().zip(vivid) {
            assert!(ratio(ink, cap.icon_cap) >= 3.0);
            assert!(ratio(cap.hover_ink(ink), ink) >= 4.5);
            assert!(hsv(ink).2 < hsv(bright).2);
            assert!((hsv(ink).0 - hsv(bright).0).abs() < 1.0);
        }
    }
}
