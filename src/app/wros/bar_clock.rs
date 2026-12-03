//! The bar follows the same solar events as os/scripts/wros-night-light.
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeDelta, TimeZone, Timelike, Utc};
use std::path::{Path, PathBuf};

const FALLBACK: (f32, f32) = (7.0, 19.0);
const SKY: [[u8; 3]; 9] = [
    [0x3a, 0x48, 0xff],
    [0x3f, 0x7d, 0xff],
    [0xc6, 0x5c, 0xff],
    [0xff, 0x4f, 0xa0],
    [0xff, 0x4a, 0x3a],
    [0xff, 0x8a, 0x1a],
    [0xff, 0xc2, 0x1a],
    [0x3f, 0xe0, 0xb0],
    [0x2f, 0xb6, 0xff],
];

#[derive(Default)]
pub(crate) struct Clock {
    date: Option<NaiveDate>,
    zone: Option<PathBuf>,
    day: Option<(f32, f32)>,
    pub(crate) face: Option<Face>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) hour: u8,
    pub(crate) minute: u8,
    pub(crate) second: u8,
    pub(crate) sky: [u8; 3],
}

impl Face {
    pub(crate) fn at(time: NaiveTime, day: Option<(f32, f32)>) -> Self {
        let small = |n| u8::try_from(n).unwrap_or_default();
        let (hour, minute, second) = (
            small(time.hour()),
            small(time.minute()),
            small(time.second() / 5 * 5),
        );
        Self {
            hour,
            minute,
            second,
            sky: sky(
                f32::from(hour) + f32::from(minute) / 60.0 + f32::from(second) / 3600.0,
                day.unwrap_or(FALLBACK),
            ),
        }
    }
}

impl Clock {
    pub(super) fn tick(&mut self, now: DateTime<Local>) {
        let date = now.date_naive();
        let time = now.time();
        if self.date == Some(date)
            && self.face.is_some_and(|f| {
                u32::from(f.hour) == time.hour()
                    && u32::from(f.minute) == time.minute()
                    && u32::from(f.second) / 5 == time.second() / 5
            })
        {
            return;
        }
        // Follow a timezone change without re-reading the table or recomputing events each tick.
        let zone = Path::new("/etc/localtime").canonicalize().ok();
        if self.date != Some(date) || self.zone != zone {
            self.date = Some(date);
            self.day = zone
                .as_deref()
                .and_then(location)
                .and_then(|point| day(date, point, &Local));
            self.zone = zone;
        }
        self.face = Some(Face::at(time, self.day));
    }
}

fn coordinate(value: &str, degree_digits: usize) -> Option<f64> {
    let (sign, value) = value.split_at_checked(1)?;
    let (degrees, tail) = value.split_at_checked(degree_digits)?;
    let (minutes, seconds) = tail.split_at_checked(2)?;
    let number = |s: &str| s.parse::<u32>().ok().map(f64::from);
    let seconds = if seconds.is_empty() {
        0.0
    } else {
        number(seconds)?
    };
    Some(
        if sign == "-" { -1.0 } else { 1.0 }
            * (number(degrees)? + number(minutes)? / 60.0 + seconds / 3600.0),
    )
}

fn location(target: &Path) -> Option<(f64, f64)> {
    // NixOS points into tzdata's zoneinfo tree, the same tree used by night light.
    let zoneinfo = target
        .ancestors()
        .filter(|p| p.file_name().is_some_and(|n| n == "zoneinfo"))
        .last()?;
    let zone = target.strip_prefix(zoneinfo).ok()?.to_str()?;
    let table = std::fs::read_to_string(zoneinfo.join("zone.tab")).ok()?;
    for row in table
        .lines()
        .filter(|row| !row.trim().is_empty() && !row.starts_with('#'))
    {
        let mut fields = row.split('\t').skip(1);
        let (Some(point), Some(name)) = (fields.next(), fields.next()) else {
            continue;
        };
        if zone == name {
            let split = point.get(1..)?.find(['+', '-'])? + 1;
            let (lat, lon) = point.split_at(split);
            return Some((coordinate(lat, 2)?, coordinate(lon, 3)?));
        }
    }
    None
}

/// The 90.833° zenith approximation, using the UTC day nearest the expected solar event.
fn solar_time(date: NaiveDate, (lat, lon): (f64, f64), rising: bool) -> Option<DateTime<Utc>> {
    let lon_hour = lon / 15.0;
    let expected = if rising { 6.0 } else { 18.0 } - lon_hour;
    let day = f64::from(date.ordinal()) + expected / 24.0;
    let anomaly = 0.9856 * day - 3.289;
    let sun = (anomaly
        + 1.916 * anomaly.to_radians().sin()
        + 0.020 * (2.0 * anomaly).to_radians().sin()
        + 282.634)
        .rem_euclid(360.0)
        .to_radians();
    let ascension = (0.91764 * sun.sin())
        .atan2(sun.cos())
        .to_degrees()
        .rem_euclid(360.0);
    let declination = (0.39782 * sun.sin()).asin();
    let lat = lat.to_radians();
    let hour_cos = (90.833_f64.to_radians().cos() - declination.sin() * lat.sin())
        / (declination.cos() * lat.cos());
    if !(-1.0..=1.0).contains(&hour_cos) {
        return None;
    }
    let hour = hour_cos.acos().to_degrees();
    let mean =
        (if rising { 360.0 - hour } else { hour } + ascension) / 15.0 - 0.06571 * day - 6.622;
    let utc = expected + (mean - lon_hour - expected + 12.0).rem_euclid(24.0) - 12.0;
    #[allow(clippy::cast_possible_truncation)]
    let millis = (utc * 3_600_000.0).round() as i64;
    Some(date.and_time(NaiveTime::MIN).and_utc() + TimeDelta::milliseconds(millis))
}

#[allow(clippy::cast_precision_loss)]
fn hours(time: NaiveTime) -> f32 {
    time.num_seconds_from_midnight() as f32 / 3600.0
        + time.nanosecond() as f32 / 3_600_000_000_000.0
}

fn day(date: NaiveDate, point: (f64, f64), zone: &impl TimeZone) -> Option<(f32, f32)> {
    let event = |rising| {
        let local = solar_time(date, point, rising)?.with_timezone(zone);
        let days = i16::try_from((local.date_naive() - date).num_days()).ok()?;
        Some(hours(local.time()) + f32::from(days) * 24.0)
    };
    Some((event(true)?, event(false)?))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn sky(t: f32, (rise, set): (f32, f32)) -> [u8; 3] {
    let smooth = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let step = 8.0 * smooth((t - (rise - 2.0)) / 4.0).min(smooth(((set + 2.0) - t) / 4.0));
    let start = step as usize;
    let end = (start + 1).min(8);
    std::array::from_fn(|i| {
        let (a, b) = (f32::from(SKY[start][i]), f32::from(SKY[end][i]));
        (a + (b - a) * step.fract()).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn sky_is_night_red_at_sunrise_and_blue_at_midday() {
        assert_eq!(sky(0.0, FALLBACK), [0x3a, 0x48, 0xff]);
        assert_eq!(sky(7.0, FALLBACK), [0xff, 0x4a, 0x3a]);
        assert_eq!(sky(12.0, FALLBACK), [0x2f, 0xb6, 0xff]);
        assert_eq!(sky(19.0, FALLBACK), [0xff, 0x4a, 0x3a]);
        assert_eq!(sky(22.0, FALLBACK), [0x3a, 0x48, 0xff]);
        assert_eq!(
            Face::at(NaiveTime::from_hms_milli_opt(6, 12, 25, 0).unwrap(), None),
            Face::at(NaiveTime::from_hms_milli_opt(6, 12, 29, 999).unwrap(), None)
        );
    }

    #[test]
    fn solar_schedule_matches_the_night_light() {
        // Rows from tzdata's zone.tab. The expected local event times came from
        // location and solar_time in os/scripts/wros-night-light with the same tzdata.
        let root = tempfile::tempdir().unwrap();
        let zones = root.path().join("zoneinfo");
        std::fs::create_dir(&zones).unwrap();
        std::fs::write(
            zones.join("zone.tab"),
            concat!(
                "# Locations for the clock parity test\n",
                "US\t+340308-1181434\tAmerica/Los_Angeles\tPacific\n",
                "NP\t+2743+08519\tAsia/Kathmandu\n",
                "NZ\t-3652+17446\tPacific/Auckland\tmost of New Zealand\n",
                "SJ\t+7800+01600\tArctic/Longyearbyen\n",
            ),
        )
        .unwrap();
        for (i, (name, date, offset_minutes, expected, known)) in [
            (
                "America/Los_Angeles",
                "2026-12-21",
                -480,
                ("06:54:34", "16:47:39"),
                true,
            ),
            (
                "America/Los_Angeles",
                "2026-06-21",
                -420,
                ("05:41:54", "20:07:31"),
                true,
            ),
            (
                "Asia/Kathmandu",
                "2026-03-20",
                345,
                ("06:08:31", "18:14:46"),
                true,
            ),
            (
                "Pacific/Auckland",
                "2024-02-29",
                780,
                ("07:05:29", "20:00:55"),
                true,
            ),
            (
                "Arctic/Longyearbyen",
                "2026-06-21",
                120,
                ("07:00:00", "19:00:00"),
                true,
            ),
            ("Etc/UTC", "2026-03-20", 0, ("07:00:00", "19:00:00"), false),
        ]
        .into_iter()
        .enumerate()
        {
            let target = zones.join(name);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(&target, []).unwrap();
            let localtime = root.path().join(format!("localtime-{i}"));
            std::os::unix::fs::symlink(target, &localtime).unwrap();
            let point = location(&localtime.canonicalize().unwrap());
            assert_eq!(point.is_some(), known, "{name}");
            let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
            let offset = FixedOffset::east_opt(offset_minutes * 60).unwrap();
            let actual = point.and_then(|point| day(date, point, &offset));
            if matches!(name, "Arctic/Longyearbyen" | "Etc/UTC") {
                assert!(actual.is_none(), "{name}");
            }
            let (rise, set) = actual.unwrap_or(FALLBACK);
            for (event, want) in [(rise, expected.0), (set, expected.1)] {
                let want = hours(NaiveTime::parse_from_str(want, "%H:%M:%S").unwrap());
                assert!(
                    (event - want).abs() <= 1.0 / 60.0,
                    "{name} {date}: {event} vs {want}"
                );
            }
        }
    }
}
