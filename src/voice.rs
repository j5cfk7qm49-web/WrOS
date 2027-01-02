//! Reading a scene aloud, a sentence at a time, with the sentence being read
//! highlighted on the page. Hearing prose catches what the eye skips.
//!
//! The voice is whatever the computer has: Piper (natural, and offline) when
//! it's installed with a voice, otherwise the system's own — `say` on a Mac,
//! Speech Dispatcher or eSpeak on Linux, the Windows voice. Grimoire only
//! hands it text; nothing leaves the computer.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

/// One sentence of the scene: where it sits in the editor (a line and a
/// char range in it), and the words that are said.
#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Words that end in a full stop without ending the sentence.
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "mt", "jr", "sr", "prof", "vs", "etc", "e.g", "i.e",
];

/// The scene's sentences, in order. Notes (`%% … %%`) and Markdown's marks
/// aren't said, a `[[link]]` is said as its words (`name` knows what a link
/// to a file is called), and a sentence with nothing left to say is skipped.
pub fn sentences(lines: &[String], name: impl Fn(&str) -> String) -> Vec<Sentence> {
    let mut out = Vec::new();
    let marks = grimoire_core::notes::line_spans(lines);
    for (line, (text, marks)) in lines.iter().zip(marks).enumerate() {
        let mut chars: Vec<char> = text.chars().collect();
        // Mask notes before splitting sentences, without shifting source offsets.
        for (start, end, kind) in marks {
            if kind == grimoire_core::notes::MarkKind::Note {
                chars[start..end].fill(' ');
            }
        }
        let heard = heard(&chars, &name);
        let (mut start, mut from, mut i) = (0, 0, 0);
        while i < heard.len() {
            match sentence_end(&heard, from, i) {
                Ok(next) => {
                    // What isn't said and comes before the next character is this one's.
                    let end = heard.get(next).map_or(chars.len(), |h| h.at);
                    push(&mut out, line, &chars, start, end, &name);
                    (start, from, i) = (end, next, next);
                }
                Err(next) => i = next,
            }
        }
        push(&mut out, line, &chars, start, chars.len(), &name);
    }
    out
}

/// A character that is said, and its place in the line. A link's words all have
/// the place of the link.
struct Heard {
    c: char,
    at: usize,
    linked: bool,
}

/// What is said of a line: no marks, and a link as its words.
fn heard(chars: &[char], name: impl Fn(&str) -> String) -> Vec<Heard> {
    let mut out = Vec::new();
    let mut at = 0;
    // From here on no link ends.
    let mut unfinished = chars.len();
    while at < chars.len() {
        let mut link = None;
        if at < unfinished && chars[at..].starts_with(&['[', '[']) {
            link = link_end(chars, at);
            if link.is_none() {
                unfinished = at;
            }
        }
        let end = link.unwrap_or(at + 1);
        if link.is_some() {
            // Only the innermost opener belongs to the link, even in [[[...]].
            let inner = chars[at..end - 2]
                .windows(2)
                .rposition(|w| w == ['[', '['])
                .unwrap_or(0);
            for (i, &c) in chars[at..at + inner].iter().enumerate() {
                if !matches!(c, '*' | '_' | '#') {
                    out.push(Heard {
                        c,
                        at: at + i,
                        linked: false,
                    });
                }
            }
            at += inner;
            if grimoire_core::prose::picture_prefix(chars[..at].iter().rev().copied()) {
                // The literal prefix already emitted the bang. Keep it with
                // the brackets for both the spoken words and their range.
                out.pop();
                at -= 1;
            }
        }
        let mut said: String = chars[at..end].iter().collect();
        if link.is_some() {
            said = grimoire_core::prose::without_links(&said, &name).into_owned();
        }
        let linked = link.is_some();
        let said = said.chars().filter(|c| !matches!(c, '*' | '_' | '#'));
        out.extend(said.map(|c| Heard { c, at, linked }));
        at = end;
    }
    out
}

fn push(
    out: &mut Vec<Sentence>,
    line: usize,
    chars: &[char],
    start: usize,
    end: usize,
    name: impl Fn(&str) -> String,
) {
    let raw: String = chars[start..end].iter().collect();
    let said = grimoire_core::prose::without_links(&raw, name).replace(['*', '_', '#'], "");
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    if said.chars().any(char::is_alphanumeric) {
        let lead = raw.chars().take_while(|c| c.is_whitespace()).count();
        out.push(Sentence {
            line,
            start: start + lead,
            end: end - raw.chars().rev().take_while(|c| c.is_whitespace()).count(),
            text: said,
        });
    }
}

/// Where the `[[link]]` that begins at `i` ends.
fn link_end(chars: &[char], i: usize) -> Option<usize> {
    let inside = &chars[i + 2..];
    let len = inside.windows(2).position(|w| {
        #[cfg(test)]
        LINK_STEPS.set(LINK_STEPS.get() + 1);
        w == [']', ']']
    })?;
    Some(i + 2 + len + 2)
}

#[cfg(test)]
thread_local! {
    static LINK_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SIGN_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn decimal_digit(c: &char) -> bool {
    // Zeroes of the Unicode 16 decimal digit sets. This excludes fractions and superscripts.
    const ZEROES: &[u32] = &[
        0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
        0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x10d40, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450,
        0x114d0, 0x11650, 0x116c0, 0x116d0, 0x116da, 0x11730, 0x118e0, 0x11950, 0x11bf0, 0x11c50,
        0x11d50, 0x11da0, 0x11f50, 0x16130, 0x16a60, 0x16ac0, 0x16b50, 0x16d70, 0x1ccf0, 0x1d7ce,
        0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e5f1, 0x1e950, 0x1fbf0,
    ];
    let code = u32::from(*c);
    ZEROES
        .partition_point(|&zero| zero <= code)
        .checked_sub(1)
        .is_some_and(|at| code - ZEROES[at] < 10)
}

/// The end of the sentence that began at `start`, or the next place to check for one.
fn sentence_end(heard: &[Heard], start: usize, i: usize) -> Result<usize, usize> {
    let sign = |c: char| matches!(c, '.' | '!' | '?' | '…' | '\u{964}' | '؟' | '۔');
    // Pages in Chinese and Japanese have no spaces to wait for.
    let wide = |c: char| matches!(c, '。' | '！' | '？' | '．' | '｡');
    let closing = |c: char| {
        matches!(
            c,
            '"' | '\'' | '”' | '’' | '“' | '‘' | '»' | '«' | '›' | '‹' | ')' | ']'
        ) || matches!(c, '」' | '』' | '）' | '》' | '〉' | '】')
    };
    let c = heard[i].c;
    // No sentence ends in a link.
    if heard[i].linked || !sign(c) && !wide(c) {
        return Err(i + 1);
    }
    let digit = |at: usize| heard.get(at).is_some_and(|h| decimal_digit(&h.c));
    if c == '．' && i > 0 && digit(i - 1) && digit(i + 1) {
        return Err(i + 1);
    }
    let run = |from: usize, of: &dyn Fn(char) -> bool| {
        let rest = heard[from..].iter();
        from + rest.take_while(|h| !h.linked && of(h.c)).count()
    };
    let signs = run(i, &|c| {
        #[cfg(test)]
        SIGN_STEPS.set(SIGN_STEPS.get() + 1);
        sign(c) || wide(c)
    });
    let end = run(signs, &closing);
    let space = |h: &Heard| h.c.is_whitespace();
    if !heard.get(end).is_none_or(space) && !heard[i..signs].iter().any(|h| wide(h.c)) {
        return Err(signs);
    }
    // French has a space before the mark that closes: « Oui. »
    let gap = run(end, &char::is_whitespace);
    if gap > end && run(gap, &|c| matches!(c, '»' | '›')) > gap {
        return Ok(run(gap, &closing));
    }
    if c != '.' {
        return Ok(end);
    }
    // The last word before the full stop, and the one before it in the same sentence.
    let mut words = heard[start..i].rsplit(space);
    let word: String = words
        .next()
        .unwrap_or_default()
        .iter()
        .map(|h| h.c)
        .collect();
    let previous = words.find(|w| !w.is_empty());
    let opening = ['"', '“', '„', '«', '(', '\'', '‘'];
    let word = word.trim_start_matches(opening);
    let small = word.to_lowercase();
    // The first two characters of what follows.
    let next = heard[end..].iter().skip_while(|h| space(h));
    let next: Vec<char> = next.take(2).map(|h| h.c).collect();
    // `No. 7` is a number, and `No. Never.` is an answer.
    let number = small == "no" && next.first().is_some_and(decimal_digit);
    // The initials of J. R. Finch, but not the end of `It was I.`
    let initial = previous.is_some_and(|w| {
        let mut w = w.iter().map(|h| h.c).skip_while(|c| opening.contains(c));
        w.next().is_some_and(char::is_uppercase) && w.next() == Some('.') && w.next().is_none()
    });
    let paired = end == signs && matches!(next[..], [c, '.'] if c.is_uppercase()) || initial;
    let name_at_start = previous.is_none()
        && end == signs
        && matches!(next[..], [a, b] if a.is_uppercase() && (b.is_alphabetic() || matches!(b, '\'' | '’')));
    let initials = (word.contains('.') || paired || name_at_start)
        && word
            .split('.')
            .all(|w| w.chars().count() == 1 && w.chars().all(char::is_uppercase));
    if number || initials || ABBREVIATIONS.contains(&small.as_str()) {
        Err(i + 1)
    } else {
        Ok(end)
    }
}

/// A voice to read with.
#[derive(Debug, Clone, PartialEq)]
pub enum Engine {
    /// Piper, with one of its voice models.
    Piper { program: PathBuf, model: PathBuf },
    /// macOS's own voice.
    Say,
    /// Linux's Speech Dispatcher (`spd-say`), with whatever voice it's set to.
    SpeechDispatcher,
    /// eSpeak NG.
    Espeak,
    /// The Windows voice, through PowerShell.
    Windows,
    /// Says nothing, and moves on only when told: for tests, which must
    /// never make a sound.
    Silent,
}

impl Engine {
    /// How the choice is kept in settings.toml.
    pub fn key(&self) -> String {
        match self {
            Engine::Piper { model, .. } => model.display().to_string(),
            Engine::Say => "say".into(),
            Engine::SpeechDispatcher => "spd-say".into(),
            Engine::Espeak => "espeak-ng".into(),
            Engine::Windows => "windows".into(),
            Engine::Silent => "silent".into(),
        }
    }

    pub fn name(&self) -> String {
        match self {
            Engine::Piper { model, .. } => {
                // "en_US-lessac-high" is "Lessac (Piper, high quality)".
                let stem = model
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mut bits = stem.split('-');
                let _lang = bits.next();
                let who = bits.next().unwrap_or(&stem);
                let quality = bits.next().unwrap_or("");
                let who = who
                    .split('_')
                    .map(|w| {
                        let mut c = w.chars();
                        c.next()
                            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                if quality.is_empty() {
                    format!("{who} (Piper)")
                } else {
                    format!("{who} (Piper, {quality} quality)")
                }
            }
            Engine::Say => "The Mac's voice".into(),
            Engine::SpeechDispatcher => "Speech Dispatcher".into(),
            Engine::Espeak => "eSpeak".into(),
            Engine::Windows => "The Windows voice".into(),
            Engine::Silent => "Silent".into(),
        }
    }
}

/// A program on the PATH, or in the usual place `pipx` and `pip --user` put
/// them.
fn program(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain([grimoire_core::paths::home().join(".local").join("bin")])
        .map(|d| d.join(&exe))
        .find(|p| p.is_file())
}

/// Piper voice models: an `.onnx` with its `.onnx.json` beside it, in the
/// places voices are usually downloaded to.
fn piper_voices() -> Vec<PathBuf> {
    let home = grimoire_core::paths::home();
    let roots = [
        grimoire_core::paths::data_dir().join("voices"),
        home.join(".local/share/piper-voices"),
        home.join(".local/share/piper"),
        home.join("piper-voices"),
        home.join("Models"),
        home.join("models"),
    ];
    let mut out = Vec::new();
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && depth > 0 {
                walk(&p, depth - 1, out);
            } else if p.extension().is_some_and(|x| x == "onnx") {
                let config = p.with_extension("onnx.json");
                // A Piper voice's config names its phonemes; other models don't.
                if std::fs::read_to_string(&config).is_ok_and(|c| c.contains("\"espeak\"")) {
                    out.push(p);
                }
            }
        }
    }
    for r in roots {
        walk(&r, 3, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

/// Every voice this computer has, the most natural first.
pub fn available() -> Vec<Engine> {
    let mut out = Vec::new();
    if let Some(piper) = program("piper") {
        for model in piper_voices() {
            out.push(Engine::Piper {
                program: piper.clone(),
                model,
            });
        }
    }
    if cfg!(target_os = "macos") {
        out.push(Engine::Say);
    }
    if cfg!(windows) {
        out.push(Engine::Windows);
    }
    if cfg!(all(unix, not(target_os = "macos"))) {
        if program("spd-say").is_some() {
            out.push(Engine::SpeechDispatcher);
        }
        if program("espeak-ng").is_some() {
            out.push(Engine::Espeak);
        }
    }
    out
}

/// The voice to read with: the one chosen in Settings if it's still here,
/// otherwise the most natural one available.
pub fn choose(setting: &str) -> Option<Engine> {
    let all = available();
    all.iter()
        .find(|e| !setting.is_empty() && e.key() == setting)
        .or(all.first())
        .cloned()
}

/// What to do when there's no voice at all.
pub fn how_to_get_one() -> &'static str {
    if cfg!(target_os = "macos") || cfg!(windows) {
        "no voice to read with was found"
    } else {
        "no voice to read with yet · install espeak-ng, or Piper for a natural one (Help › Revision)"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Sentence `i` has started.
    Reading(usize),
    /// The last sentence is done.
    Done,
    Failed(String),
}

enum Cmd {
    Pause,
    Resume,
    Jump(usize),
    Stop,
}

/// A reading in progress, on a thread of its own. Dropping it stops it.
pub struct Reader {
    tx: Sender<Cmd>,
    rx: Receiver<Event>,
    pub paused: bool,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Reader {
    /// `speed` is how fast to read: 1.0 is the voice's own pace.
    pub fn start(engine: Engine, texts: Vec<String>, from: usize, speed: f32) -> Reader {
        let (tx, cmds) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = match engine {
                Engine::Silent => silent(&texts, from, &cmds, &events),
                Engine::Piper { program, model } => {
                    piper(&program, &model, &texts, from, speed, &cmds, &events)
                }
                Engine::Windows => windows(&texts, from, speed, &cmds, &events),
                other => one_at_a_time(&other, &texts, from, speed, &cmds, &events),
            };
            if let Err(e) = result {
                let _ = events.send(Event::Failed(e));
            }
        });
        Reader {
            tx,
            rx,
            paused: false,
            worker: Some(worker),
        }
    }

    pub fn pause_or_resume(&mut self) {
        self.paused = !self.paused;
        let _ = self
            .tx
            .send(if self.paused { Cmd::Pause } else { Cmd::Resume });
    }

    pub fn jump(&mut self, i: usize) {
        let _ = self.tx.send(Cmd::Jump(i));
    }

    pub fn events(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Reader {
    /// Stops the voice and gives it a moment to hush and clear its files
    /// away, so quitting mid-sentence leaves nothing talking and no audio of
    /// the book in the temp folder. Never waits long: a voice that won't
    /// answer mustn't hold up closing.
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(worker) = self.worker.take() {
            let until = std::time::Instant::now() + Duration::from_millis(600);
            while !worker.is_finished() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

const POLL: Duration = Duration::from_millis(25);

fn silent(
    texts: &[String],
    from: usize,
    cmds: &Receiver<Cmd>,
    events: &Sender<Event>,
) -> Result<(), String> {
    let _ = events.send(Event::Reading(from));
    while let Ok(cmd) = cmds.recv() {
        match cmd {
            Cmd::Jump(j) if j < texts.len() => {
                let _ = events.send(Event::Reading(j));
            }
            Cmd::Jump(_) => {
                let _ = events.send(Event::Done);
                return Ok(());
            }
            Cmd::Stop => return Ok(()),
            Cmd::Pause | Cmd::Resume => {}
        }
    }
    Ok(())
}

/// Voices that say one thing and exit: a process per sentence, the text on
/// its standard input.
fn one_at_a_time(
    engine: &Engine,
    texts: &[String],
    from: usize,
    speed: f32,
    cmds: &Receiver<Cmd>,
    events: &Sender<Event>,
) -> Result<(), String> {
    let spawn = |text: &str| -> Result<Child, String> {
        let mut c = match engine {
            // Each voice counts its pace its own way: words a minute for
            // `say` and espeak-ng, -100 to 100 for Speech Dispatcher.
            Engine::Say => {
                let mut c = Command::new("say");
                c.args(["-r", &format!("{:.0}", 175.0 * speed)]);
                c
            }
            Engine::SpeechDispatcher => {
                let mut c = Command::new("spd-say");
                c.args(["-w", "-e"]);
                c.args([
                    "-r",
                    &format!("{:.0}", ((speed - 1.0) * 100.0).clamp(-100.0, 100.0)),
                ]);
                c
            }
            _ => {
                let mut c = Command::new("espeak-ng");
                c.arg("--stdin");
                c.args(["-s", &format!("{:.0}", 175.0 * speed)]);
                c
            }
        };
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("couldn't start the voice ({e})"))?;
        let Some(mut input) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("no input to the voice".into());
        };
        if let Err(e) = writeln!(input, "{text}").and_then(|()| input.flush()) {
            drop(input);
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the voice stopped ({e})"));
        }
        Ok(child)
    };
    // Speech Dispatcher keeps talking after its client is gone.
    let hush = |child: &mut Option<Child>| {
        if let Some(mut c) = child.take() {
            let _ = c.kill();
            let _ = c.wait();
            if *engine == Engine::SpeechDispatcher {
                let _ = Command::new("spd-say").arg("-C").status();
            }
        }
    };
    let (mut i, mut paused, mut child): (usize, bool, Option<Child>) = (from, false, None);
    loop {
        while let Ok(cmd) = cmds.try_recv() {
            match cmd {
                // Paused mid-sentence, it starts that sentence again.
                Cmd::Pause => {
                    hush(&mut child);
                    paused = true;
                }
                Cmd::Resume => paused = false,
                Cmd::Jump(j) => {
                    hush(&mut child);
                    i = j;
                    if paused && j < texts.len() {
                        let _ = events.send(Event::Reading(j));
                    }
                }
                Cmd::Stop => {
                    hush(&mut child);
                    return Ok(());
                }
            }
        }
        if !paused && child.is_none() {
            if i >= texts.len() {
                let _ = events.send(Event::Done);
                return Ok(());
            }
            let _ = events.send(Event::Reading(i));
            child = Some(spawn(&texts[i])?);
        }
        if let Some(c) = &mut child {
            match c.try_wait() {
                Ok(Some(status)) => {
                    child = None;
                    if !status.success() {
                        return Err(match status.code() {
                            Some(code) => format!("the voice stopped (exit {code})"),
                            None => "the voice stopped".into(),
                        });
                    }
                    i += 1;
                }
                Ok(None) => {}
                Err(e) => {
                    hush(&mut child);
                    return Err(format!("the voice stopped ({e})"));
                }
            }
        }
        std::thread::sleep(POLL);
    }
}

/// The Windows voice, kept open in one PowerShell: it says each line it's
/// given and answers `done`.
fn poll_done(done: &Receiver<()>) -> Result<bool, String> {
    match done.try_recv() {
        Ok(()) => Ok(true),
        Err(mpsc::TryRecvError::Empty) => Ok(false),
        Err(mpsc::TryRecvError::Disconnected) => Err("the voice stopped".into()),
    }
}

#[expect(
    clippy::expect_used,
    reason = "the speech process is opened before its input is used"
)]
fn windows(
    texts: &[String],
    from: usize,
    speed: f32,
    cmds: &Receiver<Cmd>,
    events: &Sender<Event>,
) -> Result<(), String> {
    // The Windows voice counts its pace from -10 to 10, 0 being its own.
    let rate = ((speed - 1.0) * 10.0).round().clamp(-10.0, 10.0) as i32;
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
        $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = {rate}; {LOOP}"
    );
    const LOOP: &str = "\
        while ($null -ne ($l = [Console]::In.ReadLine())) { $s.Speak($l); [Console]::Out.WriteLine('done'); [Console]::Out.Flush() }";
    struct Voice {
        child: Child,
        input: ChildStdin,
        done: Receiver<()>,
    }
    let open = || -> Result<Voice, String> {
        let mut child = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("couldn't start the Windows voice ({e})"))?;
        let input = child.stdin.take().ok_or("no input to the voice")?;
        let output = child.stdout.take().ok_or("no answer from the voice")?;
        let (tx, done) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(output).lines() {
                if line.is_err() || tx.send(()).is_err() {
                    break;
                }
            }
        });
        Ok(Voice { child, input, done })
    };
    let close = |v: &mut Option<Voice>| {
        if let Some(mut v) = v.take() {
            let _ = v.child.kill();
            let _ = v.child.wait();
        }
    };
    let (mut i, mut paused, mut speaking) = (from, false, false);
    let mut voice: Option<Voice> = None;
    loop {
        while let Ok(cmd) = cmds.try_recv() {
            match cmd {
                Cmd::Pause => {
                    close(&mut voice);
                    speaking = false;
                    paused = true;
                }
                Cmd::Resume => paused = false,
                Cmd::Jump(j) => {
                    close(&mut voice);
                    speaking = false;
                    i = j;
                    if paused && j < texts.len() {
                        let _ = events.send(Event::Reading(j));
                    }
                }
                Cmd::Stop => {
                    close(&mut voice);
                    return Ok(());
                }
            }
        }
        if speaking && let Some(v) = voice.as_ref() {
            match poll_done(&v.done) {
                Ok(true) => {
                    speaking = false;
                    i += 1;
                }
                Ok(false) => {}
                Err(e) => {
                    close(&mut voice);
                    return Err(e);
                }
            }
        }
        if !paused && !speaking {
            if i >= texts.len() {
                close(&mut voice);
                let _ = events.send(Event::Done);
                return Ok(());
            }
            if voice.is_none() {
                voice = Some(open()?);
            }
            let v = voice.as_mut().expect("just opened");
            // One line each: the voice reads to the end of the line.
            writeln!(v.input, "{}", texts[i].replace(['\r', '\n'], " "))
                .and_then(|()| v.input.flush())
                .map_err(|e| format!("the voice stopped ({e})"))?;
            let _ = events.send(Event::Reading(i));
            speaking = true;
        }
        std::thread::sleep(POLL);
    }
}

/// A window that was closed, or a crash, mid-sentence leaves that reading's
/// audio behind. Anything of ours over half a day old goes.
#[cfg(feature = "audio")]
fn sweep_stale_voice_dirs() {
    let old = Duration::from_secs(12 * 60 * 60);
    for entry in std::fs::read_dir(std::env::temp_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with("grimoire-voice-"));
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > old);
        if ours && stale && entry.path().is_dir() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Piper, kept running with the voice loaded, writes each line it's given
/// to a WAV file of its own in a folder; Grimoire plays them in order. After
/// each sentence it's also given a word to say that's never played: its file
/// appearing means the sentence's is finished.
#[cfg(feature = "audio")]
fn piper(
    program: &Path,
    model: &Path,
    texts: &[String],
    from: usize,
    speed: f32,
    cmds: &Receiver<Cmd>,
    events: &Sender<Event>,
) -> Result<(), String> {
    // The speakers first: with none (a remote shell, say) nothing has been
    // started yet that would need stopping.
    let device = rodio::DeviceSinkBuilder::open_default_sink()
        .map_err(|e| format!("no audio output available ({e})"))?;
    let player = rodio::Player::connect_new(device.mixer());
    sweep_stale_voice_dirs();
    let dir = std::env::temp_dir().join(format!(
        "grimoire-voice-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    // The scene, read aloud, is in it for a while: only this person can look.
    #[allow(unused_mut, reason = "changed on Unix only")]
    let mut make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(&dir)
        .map_err(|e| format!("couldn't make room for the voice ({e})"))?;
    let mut child = match Command::new(program)
        .arg("-m")
        .arg(model)
        .arg("-d")
        .arg(&dir)
        // Piper stretches each sound: under 1 is quicker, over 1 slower.
        .arg("--length-scale")
        .arg(format!("{:.2}", 1.0 / speed.clamp(0.5, 2.0)))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("couldn't start Piper ({e})"));
        }
    };
    let Some(mut input) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        return Err("no input to Piper".to_string());
    };

    let files = |dir: &Path| -> Vec<PathBuf> {
        let mut v: Vec<(u128, PathBuf)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let n = p.file_stem()?.to_str()?.parse::<u128>().ok()?;
                (p.extension()? == "wav").then_some((n, p))
            })
            .collect();
        v.sort();
        v.into_iter().map(|(_, p)| p).collect()
    };

    let result = (|| {
        let mut sent: Vec<usize> = Vec::new();
        let (mut i, mut paused) = (from, false);
        let mut playing: Option<usize> = None;
        loop {
            while let Ok(cmd) = cmds.try_recv() {
                match cmd {
                    Cmd::Pause => {
                        player.pause();
                        paused = true;
                    }
                    Cmd::Resume => {
                        player.play();
                        paused = false;
                    }
                    Cmd::Jump(j) => {
                        player.clear();
                        playing = None;
                        i = j;
                        if paused && j < texts.len() {
                            let _ = events.send(Event::Reading(j));
                        }
                    }
                    Cmd::Stop => return Ok(()),
                }
            }
            // Keep the voice a couple of sentences ahead of what's heard.
            for (k, text) in texts.iter().enumerate().skip(i).take(3) {
                if !sent.contains(&k) {
                    writeln!(input, "{}\na", text.replace(['\r', '\n'], " "))
                        .and_then(|()| input.flush())
                        .map_err(|e| format!("Piper stopped ({e})"))?;
                    sent.push(k);
                }
            }
            if child.try_wait().ok().flatten().is_some() {
                return Err("Piper stopped: is the voice file whole?".to_string());
            }
            if playing.is_some() && player.empty() {
                playing = None;
                i += 1;
            }
            if playing.is_none() && i >= texts.len() {
                let _ = events.send(Event::Done);
                return Ok(());
            }
            if playing.is_none() && !paused {
                let pair = sent.iter().position(|&k| k == i).unwrap_or(usize::MAX);
                let made = files(&dir);
                if let (Some(wav), Some(_after)) = (made.get(2 * pair), made.get(2 * pair + 1)) {
                    let file = std::fs::File::open(wav).map_err(|e| e.to_string())?;
                    let sound = rodio::Decoder::new(std::io::BufReader::new(file))
                        .map_err(|e| format!("couldn't play the voice ({e})"))?;
                    player.append(sound);
                    player.play();
                    playing = Some(i);
                    let _ = events.send(Event::Reading(i));
                }
            }
            std::thread::sleep(POLL);
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(not(feature = "audio"))]
fn piper(
    _program: &Path,
    _model: &Path,
    _texts: &[String],
    _from: usize,
    _speed: f32,
    _cmds: &Receiver<Cmd>,
    _events: &Sender<Event>,
) -> Result<(), String> {
    Err("this build has no audio, so Piper can't be heard".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(lines: &[&str]) -> Vec<String> {
        let lines: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
        let name = |file: &str| file.replace("characters/01-old-tom", "Old Tom");
        sentences(&lines, name)
            .into_iter()
            .map(|s| s.text)
            .collect()
    }

    #[test]
    fn r15_picture_marks_stay_with_their_highlight() {
        for prefix in ["雨。", "雨。 ", "[[draft 雨。"] {
            for (mark, spoken) in [("!", "![[images/map|Map]] Next."), ("", "Map Next.")] {
                let line = format!("{prefix}{mark}[[images/map|Map]] Next.");
                let end = line.chars().count();
                let parts = sentences(&[line], str::to_owned);
                assert_eq!(parts.len(), 2);
                assert_eq!(parts[0].text, prefix.trim_end());
                assert_eq!(parts[0].end, prefix.trim_end().chars().count());
                assert_eq!(parts[1].start, prefix.chars().count());
                assert_eq!(parts[1].end, end);
                assert_eq!(parts[1].text, spoken);
            }
        }
        assert_eq!(said(&["Wait![[map|Map]] Next."]), ["Wait!Map Next."]);
    }

    #[test]
    fn r14_only_the_inner_link_protects_sentence_breaks() {
        let prefix = "[[draft First. ";
        let line = format!("{prefix}[[people|Rain. Snow]] came.");
        let parts = sentences(&[line], str::to_owned);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].text, "[[draft First.");
        assert_eq!(parts[1].start, prefix.len());
        assert_eq!(parts[1].text, "Rain. Snow came.");
    }

    #[test]
    fn r4_app_unfinished_links_are_read_without_repeated_scans() {
        let line = "[[draft ".repeat(1000) + "here. Two.";
        LINK_STEPS.set(0);
        assert_eq!(
            said(&[&line, "[[Tide|Rain]]."]),
            [&line[..line.len() - 5], "Two.", "Rain."]
        );
        assert!(LINK_STEPS.get() <= line.len() * 2, "{}", LINK_STEPS.get());
    }

    #[test]
    fn a_link_before_an_unfinished_one_is_still_a_link() {
        assert_eq!(
            said(&["Ask Dr. [[draft. notes|*]] [[unfinished"]),
            ["Ask Dr. [[unfinished"]
        );
    }

    #[test]
    fn r4_app_fullwidth_decimals_stay_in_the_sentence() {
        assert_eq!(
            said(&["価格は３．１４円。次はどうする？"]),
            ["価格は３．１４円。", "次はどうする？"]
        );
    }

    #[test]
    fn r4_app_formatted_numbers_stay_with_their_abbreviation() {
        for mark in ["*", "**", "_", "__"] {
            assert_eq!(
                said(&[&format!("Room No. {mark}7{mark}. No. Never.")]),
                ["Room No. 7.", "No.", "Never."]
            );
        }
    }

    #[test]
    fn r5_read_aloud_keeps_abbreviations_with_decimal_digits() {
        for digit in ['٧', '७', '৭', '𝟟', '７'] {
            let sentence = format!("Room No. {digit} is ready.");
            assert_eq!(said(&[&sentence]), [sentence]);
        }
        assert_eq!(
            said(&["No. ² is an exponent."]),
            ["No.", "² is an exponent."]
        );
        assert_eq!(said(&["No. Never."]), ["No.", "Never."]);
    }

    #[test]
    fn r5_read_aloud_keeps_abbreviations_with_spoken_link_numbers() {
        let named = |_: &str| "७".to_owned();
        for link in [
            "[[rooms/seven|٧]]",
            "[[rooms/seven|**٧**]]",
            "[[rooms/seven]]",
        ] {
            let raw = format!("Room No. {link} is ready.");
            let sentences = sentences(std::slice::from_ref(&raw), named);
            assert_eq!(sentences.len(), 1, "{sentences:?}");
            assert_eq!(sentences[0].end, raw.chars().count());
        }
        assert_eq!(said(&["No. [[rooms/seven|Never]]."]), ["No.", "Never."]);
    }

    #[test]
    fn r5_read_aloud_checks_a_rejected_punctuation_run_once() {
        let first = "Wait".to_owned() + &"!?".repeat(1000) + "now.";
        SIGN_STEPS.set(0);
        assert_eq!(
            said(&[&format!("{first} Next?! Yes.")]),
            [&first, "Next?!", "Yes."]
        );
        assert!(SIGN_STEPS.get() < 4 * first.len(), "{}", SIGN_STEPS.get());
    }

    #[test]
    fn r2_app_quoted_initials() {
        assert_eq!(
            said(&["We saw “J. R. Finch” today."]),
            ["We saw “J. R. Finch” today."]
        );
    }
    #[test]
    fn r2_app_initial_i() {
        assert_eq!(said(&["I. M. Finch left."]), ["I. M. Finch left."]);
    }
    #[test]
    fn r2_app_after_guillemets() {
        assert_eq!(
            said(&["(« Oui. ») Elle sortit."]),
            ["(« Oui. »)", "Elle sortit."]
        );
    }
    #[test]
    fn prose_splits_into_sentences_quotes_and_all() {
        assert_eq!(
            said(&[
                "The rain had stopped. \"You're early,\" said a voice. Mr. Oren waited!",
                "",
                "Was it *really* nine? %% check the time %% It was…",
            ]),
            [
                "The rain had stopped.",
                "\"You're early,\" said a voice.",
                "Mr. Oren waited!",
                "Was it really nine?",
                "It was…",
            ]
        );
    }

    #[test]
    fn a_sentence_knows_where_it_is_on_the_page() {
        let lines = vec!["One. Two three.".to_string()];
        let s = sentences(&lines, str::to_string);
        assert_eq!((s[1].line, s[1].start, s[1].end), (0, 5, 15));
        assert_eq!(&lines[0][5..15], "Two three.");
    }

    #[test]
    fn a_note_on_its_own_is_never_said() {
        assert_eq!(
            said(&["%% fix this later %%", "Then she left."]),
            ["Then she left."]
        );
    }

    #[test]
    fn note_punctuation_never_splits_prose_or_leaks_into_speech() {
        let lines = [
            "She waited. %% Check the map. Ask Bob! %% Then she left.",
            "Before. %% A note begins.",
            "Private words.",
            "%% Café opened.",
        ]
        .map(str::to_string);
        let spoken = sentences(&lines, str::to_string);
        assert_eq!(
            spoken.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            ["She waited.", "Then she left.", "Before.", "Café opened."]
        );
        assert_eq!((spoken[3].line, spoken[3].start, spoken[3].end), (3, 3, 15));
    }

    #[test]
    fn a_link_is_read_as_its_words() {
        assert_eq!(
            said(&[
                "Then [[Mara]] saw [[characters/02-finch|Vess]]. [[St. Anne. The wall|It]] fell.",
                "He met [[characters/01-old-tom]] there."
            ]),
            ["Then Mara saw Vess.", "It fell.", "He met Old Tom there."]
        );
    }

    #[test]
    fn a_page_without_spaces_is_not_one_sentence() {
        assert_eq!(
            said(&["雨が止んだ。「早いね。」と声がした。本当に？"]),
            ["雨が止んだ。", "「早いね。」", "と声がした。", "本当に？"]
        );
        assert_eq!(said(&["वह गया। वह आया।"]), ["वह गया।", "वह आया।"]);
        assert_eq!(said(&["„Ja.“ Sie ging."]), ["„Ja.“", "Sie ging."]);
        assert_eq!(
            said(&["« Oui. » Elle sortit."]),
            ["« Oui. »", "Elle sortit."]
        );
    }

    #[test]
    fn a_single_initial_stays_with_the_name_it_starts() {
        assert_eq!(
            said(&["J. Smith arrived. It was I. Then we left."]),
            ["J. Smith arrived.", "It was I.", "Then we left."]
        );
        assert_eq!(said(&["\"J. Smith arrived.\""]), ["\"J. Smith arrived.\""]);
        assert_eq!(said(&["I. Smith left."]), ["I. Smith left."]);
    }

    /// A sentence is split by the words that are said, not by the signs in the text.
    #[test]
    fn a_linked_or_marked_title_stays_with_the_name() {
        let named = |_: &str| "Dr".to_owned();
        for raw in [
            "[[titles/doctor|Dr]]. Finch arrived.",
            "[[titles/doctor]]. Finch arrived.",
            "So **[[titles/doctor|the good Dr]]**. Finch arrived.",
            "*Dr*. Finch arrived.",
            "[[people/j|J]]. R. Finch arrived.",
            "J. [[people/finch|Finch]] arrived.",
            "So J. [[people/r|R]]. Finch arrived.",
            "J. *Finch* arrived.",
            "J. O’Brien arrived.",
            "The [[rooms/no|No]]. 7 is free.",
        ] {
            let found = sentences(&[raw.to_owned()], named);
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!((found[0].start, found[0].end), (0, raw.chars().count()));
        }
        assert_eq!(
            said(&["It was [[people/wren|Wren]]. Finch arrived."]),
            ["It was Wren.", "Finch arrived."]
        );
    }

    #[test]
    fn what_is_not_said_never_moves_the_end_of_a_sentence() {
        for (raw, all) in [
            ("**J.** Smith arrived.", &["J. Smith arrived."][..]),
            ("価格は３．[[digits|１４]]円。", &["価格は３．１４円。"]),
            ("[[digits|３]]．１４円。", &["３．１４円。"]),
            ("First.[[draft|*]] Second.", &["First.", "Second."]),
            // A sign in a link still ends nothing, and no link is cut in two.
            ("So [[a|Oh! No.]] Yes.", &["So Oh! No. Yes."]),
            ("Stop.[[a|Now! Go]] on.", &["Stop.Now! Go on."]),
            ("Stop![[a|! Go]] on.", &["Stop!! Go on."]),
        ] {
            assert_eq!(said(&[raw]), all, "{raw}");
        }
        // With a mark, a link that says nothing, or a letter that's a link
        // in any place, the same sentences are said.
        for plain in [
            "Was it J. R. Finch, of No. 7? \"No. It was I.\" E.L. Marsh left.",
            "I. Smith saw Dr. O’Brien. « Oui. » Elle sortit! And… then?",
            "価格は３．１４円。「はい。」下へ。Yes. No. Never.",
        ] {
            let all = said(&[plain]);
            assert!(all.len() > 3, "{all:?}");
            for (at, c) in plain.char_indices() {
                let (before, after) = plain.split_at(at);
                for mark in ["**", "_", "[[a|*]]"] {
                    let raw = format!("{before}{mark}{after}");
                    assert_eq!(said(&[&raw]), all, "{raw}");
                }
                if c.is_alphanumeric() {
                    let after = &after[c.len_utf8()..];
                    let raw = format!("{before}[[a|{c}]]{after}");
                    assert_eq!(said(&[&raw]), all, "{raw}");
                }
            }
        }
    }

    #[test]
    fn desk_fix_plan_b() {
        assert_eq!(
            said(&["She chose plan B. Then she left."]),
            ["She chose plan B.", "Then she left."]
        );
    }
    #[test]
    fn a_full_stop_is_not_always_an_end() {
        assert_eq!(
            said(&["Was it J. R. Finch, of No. 7? \"No. It was I.\" E.L. Marsh left."]),
            [
                "Was it J. R. Finch, of No. 7?",
                "\"No.",
                "It was I.\"",
                "E.L. Marsh left."
            ]
        );
    }

    #[test]
    fn voices_are_named_for_people() {
        let e = Engine::Piper {
            program: "piper".into(),
            model: "/v/en_US-lessac-high.onnx".into(),
        };
        assert_eq!(e.name(), "Lessac (Piper, high quality)");
        assert_eq!(e.key(), "/v/en_US-lessac-high.onnx");
    }
}

/// Piper end to end, with sound going nowhere:
///
///     ALSA_CONFIG_PATH=<a config whose default PCM is `type null`> \
///     GRIMOIRE_VOICE_TEST=/path/to/en_US-voice.onnx \
///     cargo test --bin grimoire piper_reads -- --ignored
#[cfg(all(test, feature = "audio"))]
#[test]
#[ignore]
fn piper_reads_every_sentence_in_order() {
    let Ok(model) = std::env::var("GRIMOIRE_VOICE_TEST") else {
        return;
    };
    assert!(
        std::env::var("ALSA_CONFIG_PATH").is_ok(),
        "only with the null ALSA config: this must never reach real speakers"
    );
    let program = program("piper").expect("piper on the PATH");
    let texts: Vec<String> = ["The rain had stopped.", "Oren was late.", "She waited."]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let r = Reader::start(
        Engine::Piper {
            program,
            model: model.into(),
        },
        texts,
        0,
        1.0,
    );
    let mut seen = Vec::new();
    let give_up = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < give_up {
        for e in r.events() {
            seen.push(e.clone());
            if matches!(e, Event::Done | Event::Failed(_)) {
                assert_eq!(
                    seen,
                    [
                        Event::Reading(0),
                        Event::Reading(1),
                        Event::Reading(2),
                        Event::Done
                    ]
                );
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("no end: {seen:?}");
}

#[cfg(test)]
#[test]
fn poll_done_errors_when_voice_channel_disconnects() {
    let (tx, rx) = mpsc::channel();
    assert_eq!(poll_done(&rx), Ok(false));
    tx.send(()).unwrap();
    assert_eq!(poll_done(&rx), Ok(true));
    drop(tx);
    assert!(poll_done(&rx).is_err());
}

#[cfg(all(test, unix))]
#[test]
fn nrev_143_004_espeak_nonzero_exit_fails_without_advancing_scene() {
    struct PathGuard(Option<std::ffi::OsString>);
    impl Drop for PathGuard {
        fn drop(&mut self) {
            unsafe {
                match &self.0 {
                    Some(prev) => std::env::set_var("PATH", prev),
                    None => std::env::remove_var("PATH"),
                }
            }
        }
    }

    let bin_dir = tempfile::tempdir().unwrap();
    let fake = bin_dir.path().join("espeak-ng");
    crate::test_program::write(&fake, "#!/bin/sh\ncat >/dev/null\nexit 1\n");

    let prev_path = std::env::var_os("PATH");
    let mut joined = bin_dir.path().as_os_str().to_os_string();
    if let Some(ref prev) = prev_path {
        joined.push(":");
        joined.push(prev);
    }
    let _guard = PathGuard(prev_path);
    unsafe {
        std::env::set_var("PATH", &joined);
    }

    // 1. Direct Reader check: two sentences with fake espeak-ng exiting 1.
    let texts = vec![
        "First sentence.".to_string(),
        "Second sentence.".to_string(),
    ];
    let reader = Reader::start(Engine::Espeak, texts.clone(), 0, 1.0);
    let mut seen = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        for ev in reader.events() {
            let terminal = matches!(ev, Event::Done | Event::Failed(_));
            seen.push(ev);
            if terminal {
                break;
            }
        }
        if seen
            .iter()
            .any(|ev| matches!(ev, Event::Done | Event::Failed(_)))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        seen.iter().any(|ev| matches!(ev, Event::Failed(_))),
        "expected Event::Failed from nonzero espeak-ng exit, got {seen:?}"
    );
    assert!(
        !seen.contains(&Event::Reading(1)),
        "must fail before second sentence, got {seen:?}"
    );
    assert!(
        !seen.contains(&Event::Done),
        "must not emit Event::Done on failure, got {seen:?}"
    );

    // 2. End-to-end App check: two sentences plus a queued scene stay on scene 1.
    let proj_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(proj_dir.path().join("manuscript/01-chapter")).unwrap();
    std::fs::write(
        proj_dir.path().join("manuscript/01-chapter/01-scene.md"),
        "First sentence. Second sentence.\n",
    )
    .unwrap();
    std::fs::write(
        proj_dir.path().join("manuscript/01-chapter/02-scene.md"),
        "Next scene.\n",
    )
    .unwrap();
    let project = grimoire_core::project::Project::load(proj_dir.path()).unwrap();
    let mut app = crate::app::App::with(
        project,
        crate::app::Setup {
            music: crate::music::Config::default(),
            theme: crate::theme::default_theme(),
            settings: grimoire_core::settings::Settings::default(),
            background: false,
        },
    )
    .unwrap();
    let scene1 = app
        .project
        .nodes
        .iter()
        .position(|n| n.path.ends_with("01-scene.md"))
        .unwrap();
    assert_eq!(app.open, Some(scene1));
    app.start_manuscript_reading();
    let reading = app.reading.as_mut().unwrap();
    assert_eq!(reading.queue.len(), 1);
    reading.engine = Engine::Espeak;
    reading.reader = Reader::start(Engine::Espeak, texts, 0, 1.0);

    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while app.reading.is_some() && std::time::Instant::now() < deadline {
        app.tick_reading();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.reading.is_none(), "reading should stop after failure");
    assert_eq!(
        app.open,
        Some(scene1),
        "original scene must remain open when voice fails"
    );
    assert!(
        app.msg.contains("the voice stopped"),
        "expected failure message, got {:?}",
        app.msg
    );

    // 3. Intentional pause, jump and stop never emit Event::Failed.
    crate::test_program::write(&fake, "#!/bin/sh\ncat >/dev/null\nsleep 5\n");
    let mut reader = Reader::start(
        Engine::Espeak,
        vec!["First sentence.".into(), "Second sentence.".into()],
        0,
        1.0,
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut started = false;
    while !started && std::time::Instant::now() < deadline {
        for ev in reader.events() {
            assert!(
                !matches!(ev, Event::Failed(_)),
                "unexpected failure: {ev:?}"
            );
            if ev == Event::Reading(0) {
                started = true;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(started, "expected Reading(0) before pause/jump/stop");
    reader.pause_or_resume();
    reader.jump(1);
    reader.pause_or_resume();
    std::thread::sleep(Duration::from_millis(60));
    let _ = reader.tx.send(Cmd::Stop);
    std::thread::sleep(Duration::from_millis(60));
    for ev in reader.events() {
        assert!(
            !matches!(ev, Event::Failed(_)),
            "intentional pause/jump/stop must not emit Event::Failed, got {ev:?}"
        );
    }
}
