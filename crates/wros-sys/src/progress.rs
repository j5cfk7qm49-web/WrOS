//! Update progress and timing for the system activity line.
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Step {
    Download,
    Verify,
    Unpack,
    Firmware,
    Boot,
}

/// A brief progress record from the update engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchProgress {
    step: Step,
    version: String,
    done: u64,
    total: u64,
}

pub const FETCH_PROGRESS_PATH: &str = "/var/cache/wros-update/online/progress.json";
pub const STAGE_PROGRESS_PATH: &str = "/var/lib/wros-update/public/stage-progress.json";
pub const APPLY_PROGRESS_PATH: &str = "/var/lib/wros-update/public/apply-progress.json";

impl FetchProgress {
    #[must_use]
    pub fn read(path: &str) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::Read::take(file, 4096), &mut text).ok()?;
        Self::parse(&text)
    }

    /// Untrusted numbers: anything odd and the plain busy line is shown instead.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        #[derive(Deserialize)]
        struct Record {
            step: Step,
            version: String,
            done: u64,
            total: u64,
        }
        let record: Record = serde_json::from_str(text).ok()?;
        let version_ok = (record.step != Step::Download || !record.version.is_empty())
            && record.version.len() <= 40
            && record
                .version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".~-+_".contains(c));
        (version_ok && record.done <= record.total).then_some(Self {
            step: record.step,
            version: record.version,
            done: record.done,
            total: record.total,
        })
    }

    pub fn line(&self) -> String {
        match self.step {
            Step::Download => {
                const MB: u64 = 1_000_000;
                let percent = (100 * u128::from(self.done))
                    .checked_div(u128::from(self.total))
                    .unwrap_or(100);
                format!(
                    "Downloading WrOS {}: {} of {} MB ({percent}%)",
                    self.version,
                    if self.done == self.total {
                        self.done.div_ceil(MB)
                    } else {
                        self.done / MB
                    },
                    self.total.div_ceil(MB)
                )
            }
            Step::Verify => "Checking the WrOS update…".into(),
            Step::Unpack => "Unpacking the update into the system store…".into(),
            Step::Firmware => "Preparing firmware for this laptop…".into(),
            Step::Boot => "Setting up the boot entry…".into(),
        }
    }
}

/// How long something has run, for a busy line: nothing for the first two seconds
/// (most requests are done by then), then "0:07", "1:42".
#[must_use]
pub fn elapsed_label(elapsed: std::time::Duration) -> Option<String> {
    let secs = elapsed.as_secs();
    (secs >= 2).then(|| format!("{}:{:02}", secs / 60, secs % 60))
}

#[cfg(test)]
mod progress_tests {
    use super::{FetchProgress, elapsed_label};
    use crate::Request;
    use std::time::Duration;

    #[test]
    fn fetch_progress_is_read_as_untrusted_numbers() {
        let good = FetchProgress::parse(
            r#"{"step":"download","version":"0.1.0~rc20","done":1500000,"total":72400000}"#,
        )
        .unwrap();
        assert_eq!(good.line(), "Downloading WrOS 0.1.0~rc20: 1 of 73 MB (2%)");
        let verify =
            FetchProgress::parse(r#"{"step":"verify","version":"0.1.0~rc20","done":5,"total":5}"#)
                .unwrap();
        assert_eq!(verify.line(), "Checking the WrOS update…");
        for (step, label) in [
            ("unpack", "Unpacking the update into the system store…"),
            ("firmware", "Preparing firmware for this laptop…"),
            ("boot", "Setting up the boot entry…"),
        ] {
            let record = format!(r#"{{"step":"{step}","version":"","done":0,"total":0}}"#);
            assert_eq!(FetchProgress::parse(&record).unwrap().line(), label);
        }
        for bad in [
            r#"{"step":"download","version":"0.1.0~rc20","done":9,"total":5}"#,
            r#"{"step":"other","version":"0.1.0~rc20","done":1,"total":5}"#,
            r#"{"step":"download","version":"\u001b[2J","done":1,"total":5}"#,
            r#"{"step":"download","version":"","done":1,"total":5}"#,
            r#"{"step":"download","version":"1","done":-1,"total":5}"#,
            "not json",
        ] {
            assert_eq!(FetchProgress::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn busy_lines_name_the_request_and_count_once_it_takes_a_while() {
        assert_eq!(
            Request::FetchOnlineUpdate.activity(),
            "Downloading the WrOS update…"
        );
        assert_eq!(elapsed_label(Duration::from_millis(1900)), None);
        assert_eq!(
            elapsed_label(Duration::from_secs(7)).as_deref(),
            Some("0:07")
        );
        assert_eq!(
            elapsed_label(Duration::from_secs(102)).as_deref(),
            Some("1:42")
        );
    }
}
