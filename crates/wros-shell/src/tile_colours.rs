//! The four colours of the W r O S tiles and the bar's controls (#184), shared with the start-up
//! mark (#178): the theme's moon, foliage, sun and bloom, made vivid and kept at least 30 degrees
//! of hue apart. One copy, so the app, the greeter and start-up always agree.

use crate::grimoire_theme::Theme;
use ratatui::style::Color;

pub type Rgb = [u8; 3];

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn byte(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Hue in degrees, saturation and value in 0..1.
pub fn hsv([r, g, b]: Rgb) -> (f32, f32, f32) {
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

/// At least 30 degrees between two hues.
pub fn apart(a: f32, b: f32) -> bool {
    ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs() >= 30.0
}

fn rgb(c: Color) -> Rgb {
    match c {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => [255; 3],
    }
}

/// W, r, O, S (and Wi-Fi, sound, battery, clock): moon, foliage, sun and bloom, made vivid; a
/// colour within 30 degrees of an earlier one moves to the nearest hue that is not.
pub fn tile_colours(theme: &Theme) -> [Rgb; 4] {
    let mut colours = [[0; 3]; 4];
    let mut hues = [0.0; 4];
    for (i, role) in [theme.moon, theme.foliage, theme.sun, theme.bloom]
        .into_iter()
        .enumerate()
    {
        let (h, s, v) = hsv(rgb(role));
        let found = std::iter::once(0)
            .chain((1..=180i16).flat_map(|d| [d, -d]))
            .map(|d| (h + f32::from(d)).rem_euclid(360.0))
            .map(|hue| (hue, vivid(hue, s, v)))
            .find(|&(hue, ink)| {
                hues[..i].iter().all(|&previous| apart(hue, previous))
                    && colours[..i]
                        .iter()
                        .all(|&previous| apart(hsv(ink).0, hsv(previous).0))
            });
        // Three earlier colours can't cover the wheel; keep the vivid colour if they somehow do.
        let (hue, ink) = found.unwrap_or((h, vivid(h, s, v)));
        colours[i] = ink;
        hues[i] = hue;
    }
    colours
}

/// `#rrggbb`, as the boot theme and start-up palette store colours.
pub fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The boot theme's keys for the four tile colours, in W r O S order.
pub const BOOT_KEYS: [&str; 4] = ["tile_w", "tile_r", "tile_o", "tile_s"];

/// The theme's config plus the four tile colours, for `/etc/wros/boot-theme.toml`: start-up
/// (Plymouth) and the greeter draw the same mark as the app without repeating the colour rule.
/// A preset's roles are written out too (its name alone used to leave Plymouth on Grimoire's
/// colours); readers still take a preset from its name.
pub fn boot_config(theme: &Theme) -> String {
    use crate::grimoire_theme::{ROLES, default_theme, hex_of, to_config};
    let fallback;
    let theme = if theme.is_light() {
        fallback = default_theme();
        &fallback
    } else {
        theme
    };
    let mut out = to_config(theme);
    if theme.name != "Custom" {
        for (i, role) in ROLES.iter().enumerate() {
            out.push_str(&format!("{role} = \"{}\"\n", hex_of(theme.role(i))));
        }
    }
    for (key, ink) in BOOT_KEYS.iter().zip(tile_colours(theme)) {
        out.push_str(&format!("{key} = \"{}\"\n", hex(ink)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grimoire_theme::{default_theme, from_config, presets};

    #[test]
    fn grimoire_tiles_match_the_start_up_defaults() {
        // nixos/scripts/wros-plymouth-plan and wros-initrd-append fall back to these.
        let tiles = tile_colours(&default_theme()).map(hex);
        assert_eq!(tiles, ["#4a76f8", "#4af863", "#f8ba4a", "#f84a84"]);
    }

    #[test]
    fn the_boot_config_reads_back_as_the_same_theme_with_tile_keys() {
        for theme in presets() {
            let config = boot_config(&theme);
            let expected = if theme.is_light() {
                default_theme()
            } else {
                theme
            };
            assert_eq!(from_config(&config).name, expected.name);
            for (key, ink) in BOOT_KEYS.iter().zip(tile_colours(&expected)) {
                assert!(
                    config.contains(&format!("{key} = \"{}\"\n", hex(ink))),
                    "{config}"
                );
            }
        }
    }
}
