//! What a part or a chapter is called.
//!
//! A scene has its title inside its file. A part and a chapter are folders, so
//! their title is the folder's name: `02-The-Long-Way` is "The Long Way".

use std::fs;
use std::path::Path;

/// The title of the part or chapter in the folder `dir`.
pub(crate) fn of_folder(dir: &Path) -> String {
    from_name(&name_of(dir))
}

/// The title of whatever is at `path`: a part, a chapter or a scene.
pub(crate) fn of(path: &Path) -> String {
    if path.is_dir() {
        return of_folder(path);
    }
    let front = fs::read_to_string(path)
        .ok()
        .and_then(|raw| crate::project::front_title(&raw));
    front.unwrap_or_else(|| of_file(path))
}

/// The title a scene's or a note's file name says, for one that has no title
/// inside.
pub fn of_file(path: &Path) -> String {
    let name = name_of(path);
    from_name(name.strip_suffix(".md").unwrap_or(&name))
}

fn name_of(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

const BETWEEN: [char; 3] = ['-', '_', ' '];

/// The number in front of a name that puts it in order, how many digits it
/// has, and the name without it: `07-Low-Tide.md` is (7, 2, "Low-Tide.md").
///
/// A number that belongs to the name isn't one: a date (`2024-12-24 Diary`),
/// a year (`1984`, `1984 notes`), `3rd Street`, `1.5 Miles`. Grimoire never
/// makes such a name, but other apps do, and moving or renaming the file must
/// not take the date away.
pub(crate) fn order_number(name: &str) -> Option<(usize, usize, &str)> {
    let stem = name.strip_suffix(".md").unwrap_or(name);
    let width = stem
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(stem.len());
    let number: usize = stem[..width].parse().ok()?;
    let after = &stem[width..];
    let from_zero = stem.starts_with('0');
    if !from_zero {
        let year = width == 4 && (1000..3000).contains(&number);
        if date_at_start(stem).is_some() || (year && (after.is_empty() || after.starts_with(' '))) {
            return None;
        }
    }
    let rest = if after.is_empty() || after.starts_with(BETWEEN) {
        after
    } else {
        // `01. The Storm`, `3) The Storm`, `01TheStorm`.
        match after.strip_prefix(['.', ')']) {
            Some(r) if !r.starts_with(|c: char| c.is_ascii_digit()) => r,
            // `0.5 Miles`
            Some(_) if width == 1 && after.starts_with('.') => return None,
            _ if from_zero => after,
            _ => return None,
        }
    };
    let rest = rest.trim_start_matches(BETWEEN);
    Some((number, width, &name[stem.len() - rest.len()..]))
}

/// How long the date at the start of `name` is, if there is one there:
/// `2024-12-24` or `20241224`.
fn date_at_start(name: &str) -> Option<usize> {
    let bytes = name.as_bytes();
    let (month, day, end) = match bytes.get(4)? {
        b'-' | b'_' | b'.' | b' ' if bytes.get(7) == bytes.get(4) => (5, 8, 10),
        _ => (4, 6, 8),
    };
    let number = |from: usize, to: usize| -> Option<u32> {
        let digits = bytes.get(from..to)?;
        digits.iter().try_fold(0, |n, b| {
            b.is_ascii_digit().then(|| n * 10 + u32::from(b - b'0'))
        })
    };
    let a_day = (1000..3000).contains(&number(0, 4)?)
        && (1..=12).contains(&number(month, month + 2)?)
        && (1..=31).contains(&number(day, end)?)
        && !bytes.get(end).is_some_and(u8::is_ascii_digit);
    a_day.then_some(end)
}

/// A name in the Trash without the time it went there, and without the count
/// that keeps two apart that went in the same second:
/// `1727380000-2-01-Scene-One.md` was `01-Scene-One.md`.
pub(crate) fn without_stamp(name: &str) -> &str {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some((stamp, rest)) = name.split_once('-') else {
        return name;
    };
    if stamp.len() < 9 || !number(stamp) {
        return name;
    }
    match rest.split_once('-') {
        Some((count, rest))
            if (count.len() == 1 && number(count))
                || count.strip_prefix('#').is_some_and(number) =>
        {
            rest
        }
        _ => rest,
    }
}

/// `02-The-Long-Way` → `The-Long-Way`: the name without the number that puts
/// it in order. A name that's nothing but a number keeps it.
fn after_number(name: &str) -> &str {
    let name = without_stamp(name);
    match order_number(name) {
        Some((_, _, rest)) if !rest.is_empty() => rest,
        _ => name,
    }
}

/// The title a name on disk says. The first number is its place, and so is
/// one after it that starts with a zero (`01-02-The-Storm`). Any other number
/// is the writer's: `01-24-Hours-Later` is "24 Hours Later".
pub(crate) fn from_name(name: &str) -> String {
    let mut rest = after_number(name);
    while rest.starts_with('0') && after_number(rest) != rest {
        rest = after_number(rest);
    }
    spoken(rest)
}

/// `The-Long-Way` → "The Long Way". A name in small letters only gets its
/// capitals; one with capitals has the ones the writer typed. A date stays
/// the way it's written.
pub(crate) fn spoken(name: &str) -> String {
    let (date, name) = name.split_at(date_at_start(name).unwrap_or(0));
    let small = !name.chars().any(char::is_uppercase);
    let words: Vec<String> = name
        .split(BETWEEN)
        .filter(|w| !w.is_empty())
        .map(|w| {
            if small {
                crate::project::capital(w)
            } else {
                w.to_string()
            }
        })
        .collect();
    let words = crate::project::rejoin_numbers(&words);
    let gap = if date.is_empty() || words.is_empty() {
        ""
    } else {
        " "
    };
    format!("{date}{gap}{words}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folders_name_is_read_the_way_it_was_typed() {
        for (name, title) in [
            ("01-The-Archive", "The Archive"),
            ("01-the-archive", "The Archive"),
            ("07-Chapter-Twenty-Seven", "Chapter Twenty-Seven"),
            ("02-The-Road-to-Nowhere", "The Road to Nowhere"),
            ("01-24-Hours-Later", "24 Hours Later"),
            ("03-1943", "1943"),
            ("01-02-The-Storm", "The Storm"),
            ("12 The Storm", "The Storm"),
            ("12", "12"),
            ("The_Storm", "The Storm"),
            ("02-St.-Mary's", "St. Mary's"),
            // In the Trash.
            ("1727380000-12-Chapter-Twelve", "Chapter Twelve"),
            ("1727380000-2-12-Chapter-Twelve", "Chapter Twelve"),
            ("1727380000-The-Archive", "The Archive"),
            // From another app.
            ("2024-12-24", "2024-12-24"),
            ("2024-12-24 Diary", "2024-12-24 Diary"),
            ("03-2024-12-24 Diary", "2024-12-24 Diary"),
            ("20241224 Diary", "20241224 Diary"),
            ("2024-13-24 Diary", "13 24 Diary"),
            ("1984", "1984"),
            ("1984 notes", "1984 Notes"),
            ("1001-the-storm", "The Storm"),
            ("202412241530 The Storm", "The Storm"),
            ("3rd Street", "3rd Street"),
            ("1.5 Miles", "1.5 Miles"),
            ("01. The Storm", "The Storm"),
            ("3) The Storm", "The Storm"),
            ("01TheStorm", "TheStorm"),
            ("0", "0"),
            ("", ""),
        ] {
            assert_eq!(from_name(name), title, "{name}");
        }
    }

    #[test]
    fn a_decimal_below_one_belongs_to_the_name() {
        assert_eq!(order_number("0.5-Miles.md"), None);
        for (name, title) in [
            ("0.5-Miles", "0.5 Miles"),
            ("03-0.5-Miles", "0.5 Miles"),
            ("01.The-Storm", "The Storm"),
            ("01TheStorm", "TheStorm"),
        ] {
            assert_eq!(from_name(name), title, "{name}");
        }
    }
}

#[cfg(test)]
mod r2_tests {
    use super::*;

    #[test]
    fn r2_a_double_digit_trash_counter_is_unambiguous() {
        assert_eq!(
            of_file(Path::new("1727380000-#10-12-Chapter-Twelve.md")),
            "Chapter Twelve"
        );
        assert_eq!(
            without_stamp("1727380000-12-Chapter-Twelve"),
            "12-Chapter-Twelve"
        );
    }
}
