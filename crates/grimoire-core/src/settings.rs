//! Small preferences that aren't a theme or a music source.
//! `~/.config/grimoire/settings.toml`, one `key = value` per line.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Underline misspellings as you write. On unless turned off.
    pub spellcheck: bool,
    /// A symbol beside each row of the tree. Off unless turned on.
    pub icons: bool,
    /// The widest a line of prose runs, in columns, centred in the editor.
    /// 0 lets it fill the pane.
    pub line_width: usize,
    /// In focus mode, the line being written stays near the middle of the
    /// screen. On unless turned off.
    pub typewriter: bool,
    /// Italics are italic while you type. Off, the page shows their signs.
    pub formatting: bool,
    /// How a heading looks while you type.
    pub headings: Headings,
    /// The outline stays beside the page. Off, the chapter has the screen.
    pub outline_beside: bool,
    /// Play a chime at the end of each Pomodoro phase. On unless turned off.
    pub pomodoro_chime: bool,
    /// The voice *Read aloud* uses: a Piper voice's file, `say`, `spd-say`,
    /// `espeak-ng` or `windows`. Empty picks the most natural one there is.
    pub voice: String,
    /// Which English spellcheck knows: `en_US`, `en_GB`, `en_CA`, `en_AU`.
    pub spelling: String,
    /// Search online catalogues from @ and Add a source. On unless turned off.
    pub catalogue_search: bool,
    /// How fast *Read aloud* reads: 1.0 is the voice's own pace, from half
    /// that to twice it.
    pub voice_speed: f32,
}

/// The slowest and fastest *Read aloud* goes.
pub const VOICE_SPEEDS: (f32, f32) = (0.5, 2.0);

/// A comfortable measure for prose: about twelve words a line.
pub const LINE_WIDTH: usize = 72;

/// How a heading looks in the text while you type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Headings {
    #[default]
    Bold,
    /// The screen's own letters, twice as large.
    Big,
    /// The book's letters.
    Book,
}

impl Headings {
    pub fn name(self) -> &'static str {
        match self {
            Headings::Bold => "bold",
            Headings::Big => "big",
            Headings::Book => "book",
        }
    }

    fn named(name: &str) -> Headings {
        match name {
            "big" => Headings::Big,
            "book" => Headings::Book,
            _ => Headings::Bold,
        }
    }

    pub fn next(self) -> Headings {
        match self {
            Headings::Bold => Headings::Big,
            Headings::Big => Headings::Book,
            Headings::Book => Headings::Bold,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            spellcheck: true,
            icons: false,
            line_width: LINE_WIDTH,
            typewriter: true,
            formatting: true,
            headings: Headings::Bold,
            outline_beside: true,
            pomodoro_chime: true,
            voice: String::new(),
            spelling: "en_US".into(),
            catalogue_search: true,
            voice_speed: 1.0,
        }
    }
}

fn path() -> PathBuf {
    crate::paths::home()
        .join(".config")
        .join("grimoire")
        .join("settings.toml")
}

/// What a line sets: without its quotes, and without the remark after it. A
/// `#` in quotes or in the middle of a word is the value's own.
fn value(text: &str) -> &str {
    let text = text.trim();
    if let Some((quoted, _)) = text.strip_prefix('"').and_then(|t| t.split_once('"')) {
        return quoted;
    }
    let remark = text
        .match_indices('#')
        .find(|(i, _)| *i == 0 || text[..*i].ends_with(char::is_whitespace));
    remark.map_or(text, |(i, _)| text[..i].trim_end())
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read_to_string(path())
            .map(|s| Settings::parse(&s))
            .unwrap_or_default()
    }

    fn parse(s: &str) -> Settings {
        let mut out = Settings::default();
        for line in s.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = value(v);
            match k.trim() {
                "spellcheck" => out.spellcheck = v.trim() != "false",
                "icons" => out.icons = v.trim() == "true",
                "line_width" => {
                    if let Ok(n) = v.trim().parse() {
                        out.line_width = n;
                    }
                }
                "typewriter" => out.typewriter = v.trim() != "false",
                "formatting" => out.formatting = v.trim() != "false",
                "headings" => out.headings = Headings::named(v.trim().trim_matches('"')),
                "outline_beside" => out.outline_beside = v.trim() != "false",
                "pomodoro_chime" => out.pomodoro_chime = v.trim() != "false",
                "voice" => out.voice = v.trim().trim_matches('"').to_string(),
                "spelling" => out.spelling = v.trim().trim_matches('"').to_string(),
                "catalogue_search" => out.catalogue_search = v.trim() != "false",
                "voice_speed" => {
                    if let Ok(n) = v.trim().parse::<f32>()
                        && n.is_finite()
                    {
                        out.voice_speed = n.clamp(VOICE_SPEEDS.0, VOICE_SPEEDS.1);
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::atomic::write_io(&p, self.to_text().as_bytes())
    }

    fn to_text(&self) -> String {
        format!(
            "spellcheck = {}\nicons = {}\n\
             # Widest a line of prose runs, in columns; 0 fills the pane.\n\
             line_width = {}\ntypewriter = {}\npomodoro_chime = {}\n\
             # Formatting shows while you type; false shows its signs.\n\
             formatting = {}\n\
             # Headings while you type: bold, big or book.\n\
             headings = \"{}\"\n\
             # The outline stays beside the page; false gives the chapter the screen.\n\
             outline_beside = {}\n\
             # The voice for Read aloud; empty picks the most natural one.\n\
             voice = \"{}\"\n\
             # Which English spellcheck knows: en_US, en_GB, en_CA or en_AU.\n\
             spelling = {}\n\
             catalogue_search = {}\n\
             # How fast Read aloud reads: 1.0 is the voice's own pace (0.5 to 2.0).\n\
             voice_speed = {:.1}\n",
            self.spellcheck,
            self.icons,
            self.line_width,
            self.typewriter,
            self.pomodoro_chime,
            self.formatting,
            self.headings.name(),
            self.outline_beside,
            self.voice.replace('"', ""),
            self.spelling,
            self.catalogue_search,
            self.voice_speed
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellcheck_is_on_unless_switched_off() {
        assert!(Settings::default().spellcheck);
        assert!(Settings::parse("").spellcheck);
        assert!(!Settings::parse("spellcheck = false\n").spellcheck);
        assert!(Settings::parse("spellcheck = true\n").spellcheck);
    }

    #[test]
    fn catalogue_search_defaults_on_and_round_trips() {
        assert!(Settings::default().catalogue_search);
        assert!(Settings::parse("spellcheck = false\n").catalogue_search);
        for (text, enabled) in [
            ("catalogue_search = false\n", false),
            ("catalogue_search = true\n", true),
        ] {
            let settings = Settings::parse(text);
            assert_eq!(settings.catalogue_search, enabled);
            assert_eq!(Settings::parse(&settings.to_text()), settings);
        }
    }

    #[test]
    fn tree_icons_are_off_unless_switched_on() {
        assert!(!Settings::default().icons);
        assert!(!Settings::parse("spellcheck = false\n").icons);
        let both = Settings::parse("spellcheck = false\nicons = true\n");
        assert!(both.icons && !both.spellcheck);
    }

    #[test]
    fn line_width_defaults_to_a_readable_measure() {
        assert_eq!(Settings::parse("").line_width, LINE_WIDTH);
        assert_eq!(Settings::parse("line_width = 0\n").line_width, 0);
        assert_eq!(Settings::parse("line_width = 88\n").line_width, 88);
        // Nonsense keeps the default rather than collapsing to nothing.
        assert_eq!(
            Settings::parse("line_width = wide\n").line_width,
            LINE_WIDTH
        );
    }

    #[test]
    fn typewriter_is_on_unless_switched_off() {
        assert!(Settings::parse("").typewriter);
        assert!(!Settings::parse("typewriter = false\n").typewriter);
    }

    #[test]
    fn pomodoro_chime_defaults_on_and_round_trips() {
        assert!(Settings::parse("typewriter = false\n").pomodoro_chime);
        for enabled in [false, true] {
            let settings = Settings::parse(&format!("pomodoro_chime = {enabled}\n"));
            assert_eq!(settings.pomodoro_chime, enabled);
            assert_eq!(Settings::parse(&settings.to_text()), settings);
        }
    }

    #[test]
    fn a_remark_after_a_value_is_no_part_of_it() {
        let text = "spellcheck = false # mine\n\
             icons = true # yes\n\
             line_width = 60 # narrow\n\
             formatting = false # show the signs\n\
             headings = \"book\" # as printed\n\
             outline_beside = false\t# more room\n\
             voice = \"/voices/#1 low.onnx\" # the \"low\" one\n\
             spelling = en_GB # not en_US\n\
             voice_speed = 1.5 # quick\n";
        let s = Settings::parse(text);
        assert!(!s.spellcheck && s.icons && !s.formatting && !s.outline_beside);
        assert_eq!((s.line_width, s.headings), (60, Headings::Book));
        assert_eq!(s.voice, "/voices/#1 low.onnx");
        assert_eq!((s.spelling.as_str(), s.voice_speed), ("en_GB", 1.5));
        // Without quotes, a sign inside a name is the name's.
        assert_eq!(Settings::parse("voice = low#1\n").voice, "low#1");
    }

    #[test]
    fn every_setting_survives_a_save() {
        let s = Settings {
            spellcheck: false,
            icons: true,
            line_width: 60,
            typewriter: false,
            formatting: false,
            headings: Headings::Book,
            outline_beside: false,
            pomodoro_chime: false,
            voice: "/home/me/voices/en_US-lessac-high.onnx".into(),
            spelling: "en_GB".into(),
            catalogue_search: false,
            voice_speed: 1.3,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        // A pace outside what a voice can do is brought back inside it.
        assert_eq!(Settings::parse("voice_speed = 9").voice_speed, 2.0);
        assert_eq!(Settings::parse("voice_speed = nonsense").voice_speed, 1.0);
    }
}
