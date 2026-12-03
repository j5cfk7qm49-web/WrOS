//! Two one-cell symbols carry the clock face through Ratatui's normal buffer diff.
//! Their zero-width variation selectors hold three dial steps and four RGB inks.

// With an ordinary font the left cell still looks like a clock.
const LEFT: char = '◷';
const RIGHT: char = ' ';
const RIM: [(usize, usize); 12] = [
    (2, 0),
    (3, 0),
    (3, 1),
    (3, 2),
    (3, 3),
    (2, 3),
    (1, 3),
    (0, 3),
    (0, 2),
    (0, 1),
    (0, 0),
    (1, 0),
];
const MINUTE: [(usize, usize); 12] = [
    (6, 3),
    (8, 3),
    (9, 5),
    (9, 6),
    (9, 8),
    (8, 9),
    (6, 9),
    (5, 9),
    (3, 8),
    (3, 6),
    (3, 5),
    (5, 3),
];

/// Palette order: hours, seconds, quarter ticks, centre and minute dot.
pub fn symbols(hour: u8, minute: u8, second: u8, inks: [[u8; 3]; 4]) -> [String; 2] {
    let steps = [hour % 12, ((minute + 2) / 5) % 12, second / 5];
    let data: String = steps
        .into_iter()
        .chain(inks.into_iter().flatten())
        .map(|byte| {
            let code = match byte {
                0..=15 => 0xFE00 + u32::from(byte),
                _ => 0xE0100 + u32::from(byte - 16),
            };
            char::from_u32(code).unwrap_or('\u{FE00}')
        })
        .collect();
    [format!("{LEFT}{data}"), format!("{RIGHT}{data}")]
}

/// The decoded pixels of one clock cell, also used by the owner-preview capture.
pub struct ClockCell {
    right: bool,
    hours: usize,
    minute: (usize, usize),
    seconds: usize,
    inks: [[u8; 3]; 4],
}

impl ClockCell {
    pub fn decode(symbol: &str) -> Option<Self> {
        // Even the shortest selector takes three bytes.
        if symbol.len() < 46 {
            return None;
        }
        let mut chars = symbol.chars();
        let right = match chars.next()? {
            LEFT => false,
            RIGHT => true,
            _ => return None,
        };
        let mut data = [0; 15];
        for byte in &mut data {
            let code = chars.next()? as u32;
            *byte = u8::try_from(match code {
                0xFE00..=0xFE0F => code - 0xFE00,
                0xE0100..=0xE01EF => code - 0xE0100 + 16,
                _ => return None,
            })
            .ok()?;
        }
        let [h, m, s, hr, hg, hb, sr, sg, sb, qr, qg, qb, mr, mg, mb] = data;
        if h >= 12 || s >= 12 || chars.next().is_some() {
            return None;
        }
        Some(Self {
            right,
            hours: usize::from(h),
            minute: *MINUTE.get(usize::from(m))?,
            seconds: usize::from(s),
            inks: [[hr, hg, hb], [sr, sg, sb], [qr, qg, qb], [mr, mg, mb]],
        })
    }

    pub fn pixel(&self, x: usize, y: usize) -> Option<[u8; 3]> {
        if x >= 8 || y >= 16 {
            return None;
        }
        let x = x + 8 * usize::from(self.right);
        let (mx, my) = self.minute;
        if (mx..mx + 2).contains(&x) && (my..my + 2).contains(&y) || (x, y) == (7, 7) {
            return Some(self.inks[3]);
        }
        if matches!((x, y), (7, 4) | (10, 7) | (7, 10) | (4, 7)) {
            return Some(self.inks[2]);
        }
        let position = RIM.iter().position(|&p| p == (x / 4, y / 4))?;
        match (x % 4, y % 4) {
            (3, _) | (_, 3) => None,
            (1, 1) => (position <= self.seconds).then_some(self.inks[1]),
            _ => (position < self.hours).then_some(self.inks[0]),
        }
    }
}
