//! grimoire — a terminal writing desk for novels.

// The usual `println!` stops the program when nobody reads what it says any
// more, as in `grimoire export | head -1`. These go on, and the files are made.
#[cfg(not(test))]
macro_rules! print {
    ($($words:tt)*) => {{
        use std::io::Write as _;
        let _ = write!(std::io::stdout(), $($words)*);
    }};
}
#[cfg(not(test))]
macro_rules! println {
    ($($words:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($words)*);
    }};
}
#[cfg(not(test))]
macro_rules! eprintln {
    ($($words:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($words)*);
    }};
}

mod app;
mod backup_service;
mod battery;
mod book_file;
mod books;
mod bring_back;
mod catalogue;
mod chime;
#[cfg(target_os = "linux")]
mod console_lock;
mod copies;
mod display;
mod drive_shelf;
#[cfg(target_os = "linux")]
mod epub_image;
mod gauges;
mod geometry;
mod help;
mod hint;
mod library;
mod lid;
#[cfg(target_os = "linux")]
mod live_installer;
mod media_keys;
mod motion;
mod music;
mod music_view;
#[cfg(target_os = "linux")]
mod page_worker;
mod palette;
#[cfg(target_os = "linux")]
mod pdf_reader;
mod scene;
mod scenery;
mod session;
mod shutdown;
mod sync_service;
#[cfg(feature = "test-driver")]
mod test_driver;
#[cfg(all(test, unix))]
#[path = "../tests/support/program.rs"]
mod test_program;
mod text;
mod theme;
mod ui;
mod visualizer;
mod viz_view;
mod voice;
mod wifi;
#[cfg(target_os = "linux")]
mod worker_pipe;
mod wros_cli;
mod wros_cli_bundle;

#[cfg(test)]
mod shots;
mod splash;
#[cfg(target_os = "linux")]
mod standard_colours;
#[cfg(test)]
mod ui_tests;

use anyhow::{Context, Result};
#[cfg(not(target_os = "linux"))]
use ratatui::crossterm::event;
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
    KeyboardEnhancementFlags, ModifierKeyCode, MouseButton, MouseEventKind,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use app::{App, Focus, Key, Overlay};
use grimoire_core::project::{self, Project};
use grimoire_core::{export, export_print, manuscript};

/// How often we wake to repaint. Also the animation clock.
const TICK: Duration = Duration::from_millis(250);
/// Repaint rate while the spectrum is on screen, fast enough to keep up with a beat.
const FAST_TICK: Duration = Duration::from_millis(33);
/// How often to redraw while the Rainbow theme's colours flow: often enough
/// that the sweep glides rather than steps.
const RAINBOW_TICK: Duration = Duration::from_millis(80);

/// A path the way a shell takes it back: whole, and as one word.
fn shell_path(path: &Path) -> Result<String> {
    let absolute = std::path::absolute(path)?;
    let value = absolute
        .to_str()
        .context("the path cannot be represented in a terminal command")?;
    Ok(format!("'{}'", value.replace('\'', "'\\''")))
}

/// What stands after `grimoire`. A name in a very old encoding is told, where
/// `std::env::args` would crash.
fn arguments() -> Result<std::vec::IntoIter<String>> {
    let mut all = Vec::new();
    for word in std::env::args_os().skip(1) {
        all.push(word.into_string().map_err(|word| {
            anyhow::anyhow!(
                "This name has a letter in it that can't be read: {}\n\
                 Give the file or folder a new name, then try again.",
                word.to_string_lossy()
            )
        })?);
    }
    Ok(all.into_iter())
}

fn main() -> Result<()> {
    let mut args = arguments()?;
    let first = args.next();
    if first.as_deref() == Some("--wros-renderers") && args.next().is_none() {
        println!(
            "{}",
            serde_json::json!({"console": true, "wayland": cfg!(target_os = "linux")})
        );
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if first.as_deref() == Some(wros_input::WORKER_ARGUMENT) {
        let parent = args.next().and_then(|value| value.parse::<u32>().ok());
        if let Some(parent) = parent {
            // Before any project, configuration, rescue or App initialization.
            if args.next().is_none() && wros_input::worker_main(parent).is_ok() {
                return Ok(());
            }
        }
        eprintln!("WrOS input reader unavailable");
        std::process::exit(1);
    }
    if matches!(first.as_deref(), Some("writingdeck" | "wros")) {
        return wros_cli::command(args);
    }
    #[cfg(target_os = "linux")]
    if first.as_deref() == Some("--wros-reset-gamma") && args.next().is_none() {
        // Said in the journal either way, so a sign-in screen that still shows a colour table
        // left in the hardware can be told apart from one where this never ran.
        return match standard_colours::reset() {
            Ok(outputs) => {
                eprintln!("wros-reset-gamma: standard colours sent to {outputs} output(s)");
                Ok(())
            }
            Err(error) => {
                eprintln!("wros-reset-gamma: not done: {error:#}");
                Err(error)
            }
        };
    }

    if let Some(want @ ("compile" | "index")) = first.as_deref() {
        let (root, _) = resolve_project(args.next().map(PathBuf::from))?;
        let project = Project::load(&root).context("loading project")?;
        if want == "index" {
            let p = manuscript::write_project_file(&project)?;
            println!("Project map written to {}", pretty(&p));
        } else {
            let c = manuscript::compile(&project)?;
            println!("Compiled {}", pretty(&c.path));
            if let Some(old) = &c.kept {
                println!("{}", grimoire_core::made::kept_line(old));
            }
            for warning in export::citation_warnings(&project) {
                eprintln!("Citation: {warning}");
            }
            println!(
                "  {} chapters · {} scenes · {} words{}",
                c.chapters,
                c.scenes,
                c.words,
                if c.skipped > 0 {
                    format!(" · {} skipped (compile: false)", c.skipped)
                } else {
                    String::new()
                }
            );
            println!("\nFor DOCX or EPUB:  grimoire export");
        }
        return Ok(());
    }

    if first.as_deref() == Some("export") {
        return export_command(args);
    }

    if first.as_deref() == Some("music-setup") {
        let wros = music::on_wros();
        music::migrate_off_spotify(&grimoire_core::paths::home(), wros);
        return match args.next().as_deref() {
            None => music::setup_for(music::Config::load().source),
            Some(name) => match music::Source::parse(name) {
                Some(s) if !s.available(wros) => anyhow::bail!("{}", music::SPOTIFY_UNAVAILABLE),
                Some(s) => music::setup_for(s),
                None => anyhow::bail!(
                    "unknown source '{name}'\n\n  files · youtube-music · spotify · jellyfin · plex"
                ),
            },
        };
    }

    if first.as_deref() == Some("music-auth") {
        let cfg = music::Config::load();
        let host = args.next().unwrap_or(cfg.host);
        let port = args.next().and_then(|p| p.parse().ok()).unwrap_or(cfg.port);
        return music::authenticate(&host, port);
    }

    if matches!(first.as_deref(), Some("-V") | Some("--version")) {
        println!(
            "grimoire {} · made by Catfinity Studios, makers of Catfinity · https://catfinity.com",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }

    // `grimoire help` too, unless there's a project in a folder called that.
    let asked_for_help = match first.as_deref() {
        Some("-h") | Some("--help") => true,
        Some("help") => !Path::new("help").exists(),
        _ => false,
    };
    if asked_for_help {
        println!("grimoire: a terminal writing desk for projects\n");
        println!("usage:");
        println!("  grimoire                    open your current manuscript");
        println!("  grimoire <dir>              open a specific one");
        println!("  grimoire new [dir]         start a new one: a novel, or add");
        println!("                              --short-story, --poetry, --memoir,");
        println!("                              --non-fiction, --article, --essay or --blank");
        println!("  grimoire import <draft>     bring in a draft (Word, Markdown or");
        println!("                              text) as a new project beside it");
        println!("  grimoire where [dir]        say where your project is kept");
        println!("  grimoire copy [dir]         the whole project as one .zip, to keep or");
        println!("                              send, in ~/Documents/Copies");
        println!("  grimoire <copy.zip>         open a copy as a project of its own");
        println!("  grimoire index              refresh project.md, the project map");
        println!("  grimoire compile            assemble the manuscript");
        println!("  grimoire export [dir]       DOCX + EPUB into exports/; pick formats");
        println!("                              with --docx --pdf --epub --paperback");
        println!("                              --md, a trim with --trim 6x9, parts");
        println!("                              with --parts 1,3, or a sample with");
        println!("                              --chapters 1-3 or --words 10000");
        println!("  grimoire --version          which version, and who made it");
        println!(
            "  grimoire wros help          WrOS appliance status, safe demo and local comparison (alias: writingdeck)"
        );
        println!("  grimoire music-setup <src>  connect music: files | youtube-music |");
        println!("                              spotify | jellyfin | plex");
        println!("  grimoire music-auth         re-pair only");
        println!();
        println!("With no arguments grimoire opens the current directory if it is a");
        println!("manuscript, otherwise the last one you had open, otherwise it creates");
        println!("{}.", pretty(&default_root()));
        return Ok(());
    }

    // Where the project is, without opening it: the answer to "where did I
    // put that?" from any terminal.
    if first.as_deref() == Some("where") {
        let Some(root) = project_in_hand(args.next().map(PathBuf::from)) else {
            println!("No project has been opened on this computer yet.");
            println!(
                "New projects are kept in {}.",
                pretty(&grimoire_core::shelf::home())
            );
            return Ok(());
        };
        let facts = grimoire_core::shelf::facts(&root);
        let title = books::title(&root);
        println!("{title}");
        println!("  {}", root.display());
        println!(
            "  a folder of plain text files: {} files, {} KB",
            facts.files,
            facts.bytes.div_ceil(1024)
        );
        let copies = grimoire_core::shelf::copies_dir(&grimoire_core::shelf::home());
        match grimoire_core::shelf::newest_copy(&copies, &title, &root) {
            Some((file, _)) => println!("  newest copy: {}", file.display()),
            None => println!("  no copy saved yet · grimoire copy makes one"),
        }
        return Ok(());
    }

    // The whole project as one file, to keep somewhere safe or to send.
    if first.as_deref() == Some("copy") {
        let dir = args.next();
        if dir.as_deref().is_some_and(|s| s.starts_with('-')) || args.next().is_some() {
            anyhow::bail!("usage: grimoire copy [project folder]");
        }
        let dir = dir.map(PathBuf::from);
        let root = project_in_hand(dir).context(
            "which project? No project has been opened here yet\n\n  grimoire copy <project folder>",
        )?;
        let into = grimoire_core::shelf::copies_dir(&books::documents());
        let file = grimoire_core::shelf::save_copy(
            &root,
            &books::title(&root),
            &into,
            chrono::Local::now().date_naive(),
        )?;
        println!("Saved a copy of {}:", books::title(&root));
        println!("  {}", file.display());
        println!(
            "Open it on any computer with:  grimoire {}",
            shell_path(&file)?
        );
        return Ok(());
    }

    if first.as_deref() == Some("import") {
        let Some(draft) = args.next().map(PathBuf::from) else {
            anyhow::bail!(
                "which draft?\n\n  grimoire import <draft.docx|.md|.txt> [project folder]"
            );
        };
        let destination = args.next();
        anyhow::ensure!(
            args.next().is_none(),
            "import takes a draft and one project folder"
        );
        let book = grimoire_core::import::read(&draft)?;
        let dir = match destination {
            Some(d) => PathBuf::from(d),
            None => books::beside(draft.parent().unwrap_or(Path::new(".")), &book.title),
        };
        if dir.exists() && std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
            anyhow::bail!(
                "{} already has things in it\n\n  grimoire import {} <another folder>",
                pretty(&dir),
                shell_path(&draft)?
            );
        }
        grimoire_core::import::make_book(&dir, &book)?;
        if let Err(e) = book_file::give(&dir) {
            println!("Its book file couldn't be made: {e:#}");
        }
        println!("Brought in {}: {}", book.title, books::tally(&book));
        if !book.before.trim().is_empty() {
            println!("What came before the first chapter is in Notes.");
        }
        println!("Open it with:  grimoire {}", shell_path(&dir)?);
        return Ok(());
    }

    if first.as_deref() == Some("new") {
        // A template flag can go before or after the folder.
        let mut shape = project::Template::Novel;
        let mut dir = None;
        for a in args {
            match project::Template::parse(&a).filter(|_| a.starts_with("--")) {
                Some(t) => shape = t,
                None if a.starts_with("--") => anyhow::bail!(
                    "unknown shape {a}\n\n  grimoire new [--short-story | --poetry | --memoir | --non-fiction | --article | --essay | --blank] <dir>"
                ),
                None if dir.is_some() => anyhow::bail!("new takes one project folder"),
                None => dir = Some(PathBuf::from(a)),
            }
        }
        // No folder named: in the books folder, never over a book there.
        let dir =
            dir.unwrap_or_else(|| grimoire_core::shelf::unique(&books::documents(), "New Project"));
        grimoire_core::projects_shelf::check_project_destination(&dir)?;
        // The scaffold makes the folder itself, after its own check. An empty folder made here
        // first can look like another project's manuscript.
        shape.scaffold(&dir, None)?;
        println!("Started a manuscript in {}", pretty(&dir));
        if let Err(e) = book_file::give(&dir) {
            println!("Its book file couldn't be made: {e:#}");
        }
        println!("Open it with:  grimoire {}", shell_path(&dir)?);
        return Ok(());
    }

    // A mistyped option isn't a book to open (or to offer to make).
    if let Some(option) = first.as_deref().filter(|a| a.starts_with('-')) {
        anyhow::bail!("there's no option '{option}' · grimoire --help lists what there is");
    }
    anyhow::ensure!(
        args.next().is_none(),
        "give one project folder or copy to open"
    );
    // A .zip copy opens as a project of its own, in the projects
    // folder; the copy is left as it was.
    let mut from_copy = None;
    let first = match first.map(PathBuf::from) {
        Some(p) if grimoire_core::shelf::is_copy(&p) => {
            let root = grimoire_core::shelf::open_copy(&p, &grimoire_core::shelf::home())?;
            from_copy = Some(format!(
                "opened the copy as a project of its own · it lives in {}",
                pretty(&root)
            ));
            Some(root)
        }
        other => other,
    };
    // The very first start makes a project, and says hello.
    let had_one = is_project(&default_root());
    let (root, opening_msg) = resolve_project(first)?;
    let first_start = !had_one && root == default_root();
    let opening_msg = from_copy.or(opening_msg);
    remember(&root);

    let stranded = project::restore_stranded(&root);
    let project = Project::load(&root).context("loading project")?;
    let mut app = App::new(project)?;
    app.linux_console = std::env::var("TERM").as_deref() == Ok("linux");
    #[cfg(feature = "test-driver")]
    if let Some(helper) = std::env::var_os("WROS_TEST_SYNC_HELPER") {
        app.deck.shell.backup.sync.script = Some(helper.into());
    }
    if let Some(m) = opening_msg {
        app.msg = m;
    }
    if !stranded.is_empty() {
        app.msg = App::stranded_note(&stranded);
    }
    if first_start {
        app.greet();
    }

    let mut terminal =
        display::init().context("this needs a real terminal — grimoire cannot run in a pipe")?;

    // Linux virtual consoles do not provide a real alternate screen. Clear
    // once so login/splash text cannot survive in cells absent from frame one.
    terminal.clear().context("clearing the writing console")?;
    app.linux_console &= !display::graphical(&terminal);
    app.dress_editors();
    app.console_bar_cue = app.linux_console && display::console_has_bar_cue();
    app.tile_glyphs = display::graphical(&terminal);

    // Cmd/Super only reaches a TUI when the terminal speaks the Kitty keyboard
    // protocol. Ghostty, Kitty, WezTerm and foot do; Apple Terminal does not.
    // Ctrl is always accepted, so this only ever adds a second option.
    //
    // We push the flags unconditionally — terminals that don't understand the
    // sequence ignore it. We deliberately do NOT call
    // supports_keyboard_enhancement(): it queries the terminal and blocks for a
    // full 2s when nothing answers, which is most of them.
    //
    // Mouse capture goes in a call of its own, first. Windows refuses the
    // keyboard flags outright, and inside one execute! that error would stop
    // the mouse being turned on at all.
    let _ = execute!(std::io::stdout(), EnableMouseCapture);
    // A paste arrives as one piece instead of a burst of keystrokes, so it
    // lands as one undo step. Windows' legacy console refuses this; that's fine.
    let _ = execute!(std::io::stdout(), EnableBracketedPaste, EnableFocusChange);
    let enhanced = execute!(
        std::io::stdout(),
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES),
    )
    .is_ok();
    app.alt_menus = display::graphical(&terminal);
    // The ⌘ labels are for a Mac; on WrOS Super has a job of its own.
    app.super_keys =
        cfg!(target_os = "macos") && (display::graphical(&terminal) || cmd_is_reachable());

    shutdown::install();
    let in_terminal = || std::io::IsTerminal::is_terminal(&std::io::stdin());
    let started_in_terminal = !display::graphical(&terminal) && in_terminal();
    let mut sync_after_close = false;
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(&mut terminal, &mut app, &mut sync_after_close)
    }));
    let res = match res {
        Ok(r) => r,
        Err(_) => {
            // ratatui's panic hook has already put the terminal back and
            // printed the panic. Keep every unsaved word before leaving.
            let kept = app.rescue_all();
            reset_terminal_modes(&mut std::io::stdout(), enhanced);
            let _ = display::suspend(&mut terminal);
            ratatui::restore();
            eprintln!("\nWrOS hit a bug and closed.");
            eprintln!("{}", words_after_a_crash(kept));
            std::process::exit(101);
        }
    };

    app.pins.flush();
    let res = match res {
        // A closed terminal can fail a read or a drawing before its signal arrives. It leaves as
        // it would for the signal.
        Err(_) if started_in_terminal && !in_terminal() => {
            sync_after_close = save_on_the_way_out(&mut app);
            Ok(())
        }
        // The terminal or the window failed: what couldn't be saved is kept.
        res => res.map_err(|e| {
            let kept = app.rescue_all();
            e.context(words_after_a_crash(kept))
        }),
    };
    reset_terminal_modes(&mut std::io::stdout(), enhanced);
    let _ = display::suspend(&mut terminal);
    // `ratatui::restore` and `println!` panic when the terminal is gone.
    let _ = ratatui::try_restore();
    if let Some(words) = app.parting_words() {
        let _ = std::io::Write::write_all(&mut std::io::stdout(), format!("{words}\n").as_bytes());
    }
    // Dropping the terminal panics too, when it can't show the cursor in one that's gone.
    let terminal = match terminal.show_cursor() {
        Ok(()) => Some(terminal),
        Err(_) => {
            std::mem::forget(terminal);
            None
        }
    };
    if sync_after_close {
        drop(terminal);
        // Give the closed desk the same upper bound as a waiting power action.
        app.finish_sync_after_close(Instant::now() + Duration::from_secs(10 * 60));
    }
    // Queued work needs to drain before the process exits, after the UI closes.
    if let Some(timeline) = app.timeline.take() {
        timeline.finish();
    }
    if let Some(book) = app.book_file.take() {
        book.finish(book_file::WAIT);
    }
    if res.is_ok() && RESTART_APP.load(std::sync::atomic::Ordering::SeqCst) {
        return restart_app();
    }
    res
}

/// What became of the words that weren't saved when WrOS closed on its own.
fn words_after_a_crash(kept: bool) -> &'static str {
    if kept {
        "Anything unsaved was kept, and will be offered back the next time you open this project."
    } else {
        "Not every unsaved scene could be kept. Look in the project's scenes and in .grimoire/recovery."
    }
}

/// Hand the terminal back the way it was: no half-drawn frame held, its own
/// keys and mouse, and a cursor.
fn reset_terminal_modes(out: &mut impl std::io::Write, enhanced: bool) {
    use ratatui::crossterm::{cursor::Show, terminal::EndSynchronizedUpdate};
    let _ = execute!(out, EndSynchronizedUpdate);
    let _ = execute!(out, DisableBracketedPaste, DisableFocusChange);
    let _ = execute!(out, DisableMouseCapture);
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, Show);
}

/// Set when an installed app-only update means the running binary is the old one.
static RESTART_APP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Replace this process with the newly installed app, keeping the login session:
/// the session runs `exec /usr/bin/grimoire`, so exiting would end it. The old
/// binary's path now names a deleted file, so the installed path is used.
#[cfg(unix)]
fn restart_app() -> Result<()> {
    use std::os::unix::process::CommandExt;
    let installed = Path::new(wros_sys::paths::GRIMOIRE);
    let program = if installed_session() && installed.is_file() {
        installed.to_path_buf()
    } else {
        std::env::current_exe().context("finding the writing app")?
    };
    let error = std::process::Command::new(program)
        .args(std::env::args_os().skip(1))
        .exec();
    Err(error).context("starting the updated writing app; log in again to use it")
}

fn installed_session() -> bool {
    grimoire_core::env_setting("OS").is_some()
}

#[cfg(not(unix))]
fn restart_app() -> Result<()> {
    Ok(())
}

const EXPORT_USAGE: &str = "grimoire export [dir] [--docx] [--pdf] [--paperback [--trim 6x9]] \
[--epub] [--md] [--parts 1,3] [--chapters 1-3 | --words 10000]";

/// `grimoire export [dir] [--docx] [--pdf] [--paperback [--trim 6x9]] [--epub]
/// [--md] [--parts 1,3] [--chapters 1-3 | --words 10000]`. With no format
/// named it writes DOCX and EPUB. A sample (`--chapters`, `--words`) is what
/// an agent asks for; `--trim` alone implies `--paperback`.
fn export_command(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut dir = None;
    let (mut docx, mut epub, mut markdown, mut pdf) = (false, false, false, false);
    let mut paperback = false;
    let mut trim = None;
    let mut scope = export::Scope::Whole;
    let mut numbers: Option<Vec<usize>> = None;
    let parse_trim = |s: &str| {
        export_print::Trim::parse(s).with_context(|| {
            format!("--trim takes 5x8, 5.25x8, 5.5x8.5 or 6x9, not '{s}'\n\n  {EXPORT_USAGE}")
        })
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--docx" => docx = true,
            "--pdf" => pdf = true,
            "--chapters" => {
                let list = args.next().with_context(|| {
                    format!("--chapters needs a range, like --chapters 1-3\n\n  {EXPORT_USAGE}")
                })?;
                scope = chapter_range(&list)?;
            }
            "--words" => {
                let n = args.next().with_context(|| {
                    format!("--words needs a number, like --words 10000\n\n  {EXPORT_USAGE}")
                })?;
                scope = export::Scope::Words(
                    n.replace(',', "")
                        .parse()
                        .map_err(|_| anyhow::anyhow!("--words takes a number, not '{n}'"))?,
                );
            }
            "--epub" => epub = true,
            "--md" | "--markdown" => markdown = true,
            "--paperback" | "--print" => paperback = true,
            "--trim" => {
                let t = args.next().with_context(|| {
                    format!("--trim needs a size, like --trim 6x9\n\n  {EXPORT_USAGE}")
                })?;
                trim = Some(parse_trim(&t)?);
            }
            s if s.starts_with("--trim=") => trim = Some(parse_trim(&s["--trim=".len()..])?),
            "--parts" => {
                let list = args.next().with_context(|| {
                    format!("--parts needs numbers, like --parts 1,3\n\n  {EXPORT_USAGE}")
                })?;
                numbers = Some(part_numbers(&list)?);
            }
            s if s.starts_with("--parts=") => numbers = Some(part_numbers(&s["--parts=".len()..])?),
            s if s.starts_with('-') => anyhow::bail!("unknown option '{s}'\n\n  {EXPORT_USAGE}"),
            _ if dir.is_none() => dir = Some(PathBuf::from(a)),
            _ => anyhow::bail!(
                "one project at a time, and '{a}' is a second folder\n\n  {EXPORT_USAGE}"
            ),
        }
    }
    // A trim size is only for the paperback, so asking for one asks for it.
    paperback |= trim.is_some();
    let (root, _) = resolve_project(dir)?;
    let project = Project::load(&root).context("loading project")?;
    if !(docx || epub || markdown || pdf || paperback) {
        (docx, epub) = (true, !project.meta.uses_mla());
    }

    // 1-based on the command line; node indices underneath.
    let parts = match numbers {
        None => None,
        Some(numbers) => {
            let all = export::parts(&project);
            let noun = project.meta.part_noun();
            if all.is_empty() {
                anyhow::bail!("this project has no {noun}s to choose from, so leave out --parts");
            }
            let mut chosen = Vec::new();
            for n in numbers {
                match all.get(n.wrapping_sub(1)) {
                    Some((idx, _)) => chosen.push(*idx),
                    None => anyhow::bail!(
                        "there is no {noun} {n}. This project has {}:\n{}",
                        all.len(),
                        all.iter()
                            .enumerate()
                            .map(|(i, (_, t))| format!("  {}  {t}", i + 1))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ),
                }
            }
            Some(chosen)
        }
    };

    let out = export::export(
        &project,
        &export::ExportOptions {
            docx,
            pdf,
            epub,
            markdown,
            paperback,
            paperback_pdf: true,
            trim,
            parts,
            scope,
        },
    )?;
    for f in &out.files {
        println!("Wrote {}", pretty(f));
    }
    for old in &out.kept {
        println!("{}", grimoire_core::made::kept_line(old));
    }
    for n in &out.notes {
        eprintln!("{n}");
    }
    if !out.tks.is_empty() {
        eprintln!(
            "Note: {} TK{} still in the text:",
            out.tks.len(),
            if out.tks.len() == 1 { " is" } else { "s are" }
        );
        for t in out.tks.iter().take(10) {
            eprintln!("  {t}");
        }
    }
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    println!(
        "  {} · about {} words · {}",
        plural(out.chapters, "chapter"),
        manuscript::commas(manuscript::rounded_words(out.words)),
        plural(out.pages, "page")
    );
    // Said last, and as a failure: a script has to know. The other files stay.
    if let Some(why) = out.pdf_error {
        anyhow::bail!("No PDF: {why}");
    }
    Ok(())
}

/// "1-3", "3" or "2–5" into a chapter range.
fn chapter_range(list: &str) -> Result<export::Scope> {
    let bad = || anyhow::anyhow!("--chapters takes a range like 1-3, not '{list}'");
    let norm = list.replace('–', "-");
    let (a, b) = match norm.split_once('-') {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (norm.trim(), norm.trim()),
    };
    let (from, to): (usize, usize) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
    if from == 0 || to < from {
        return Err(bad());
    }
    Ok(export::Scope::Chapters { from, to })
}

/// "1,3" or "1-3" into part numbers.
fn part_numbers(list: &str) -> Result<Vec<usize>> {
    let bad = || anyhow::anyhow!("--parts takes numbers like 1,3 or 2-3, not '{list}'");
    let mut out = Vec::new();
    for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match item.split_once('-') {
            Some((a, b)) => {
                let (a, b): (usize, usize) = (
                    a.trim().parse().map_err(|_| bad())?,
                    b.trim().parse().map_err(|_| bad())?,
                );
                if a > b {
                    return Err(bad());
                }
                out.extend(a..=b);
            }
            None => out.push(item.parse().map_err(|_| bad())?),
        }
    }
    if out.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

use books::{default_root, is_book as is_project, pretty};
use grimoire_core::paths::home;

fn last_opened() -> Option<PathBuf> {
    books::last(&books::state_path())
}

fn remember(root: &Path) {
    books::remember(&books::state_path(), root);
}

/// The project a command means when it's given a folder, or none: that
/// folder, else the folder you're standing in, else the one last open.
/// Never makes a project; `None` if there isn't one.
fn project_in_hand(arg: Option<PathBuf>) -> Option<PathBuf> {
    let real = |p: PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
    if let Some(p) = arg {
        return is_project(&p).then(|| real(p));
    }
    let cwd = std::env::current_dir().ok()?;
    if is_project(&cwd) {
        return Some(real(cwd));
    }
    books::last(&books::state_path()).filter(|p| is_project(p))
}

/// Find the project to open and bring it into the current shape first.
fn resolve_project(arg: Option<PathBuf>) -> Result<(PathBuf, Option<String>)> {
    let (root, msg) = find_project(arg)?;
    // Something the upgrade can't reach (a folder not downloaded yet) mustn't
    // keep the book shut: open it as it is and try again next time.
    let done = project::upgrade(&root).unwrap_or_else(|e| {
        vec![format!(
            "not all of it could be brought up to date yet ({e:#})"
        )]
    });
    let msg = match (msg, done.is_empty()) {
        (msg, true) => msg,
        (Some(m), false) => Some(format!("{m} · {}", done.join(" · "))),
        (None, false) => Some(format!("project updated: {}", done.join(" · "))),
    };
    Ok((root, msg))
}

fn find_project(arg: Option<PathBuf>) -> Result<(PathBuf, Option<String>)> {
    grimoire_core::book_copy::recover_replacements(&books::documents());
    if let Some(p) = arg {
        let abs = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if !abs.exists() {
            anyhow::bail!(
                "{} does not exist\n\n  grimoire new {}   start a manuscript there\n  grimoire                  open your current one",
                pretty(&abs),
                pretty(&p)
            );
        }
        if !is_project(&abs) {
            anyhow::bail!(
                "{} is not a manuscript (no manuscript/ directory inside it)\n\n  grimoire new {}   start one there",
                pretty(&abs),
                pretty(&p)
            );
        }
        return Ok((abs, None));
    }

    let cwd = std::env::current_dir()?;
    if is_project(&cwd) {
        return Ok((cwd, None));
    }
    if let Some(last) = last_opened()
        && is_project(&last)
    {
        return Ok((last, None));
    }

    let root = default_root();
    if is_project(&root) {
        return Ok((root, None));
    }
    std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
    project::scaffold(&root)?;
    // Without it the project works as an old one does, and can move later.
    let _ = book_file::give(&root);
    Ok((
        root.clone(),
        Some(format!("new manuscript at {}", pretty(&root))),
    ))
}

/// Whether this terminal is one that can actually deliver Cmd, decided from
/// the environment so startup stays instant. If a Super-modified key ever
/// arrives we believe the evidence over this guess.
fn cmd_is_reachable() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let prog = std::env::var("TERM_PROGRAM")
        .unwrap_or_default()
        .to_lowercase();
    let term = std::env::var("TERM").unwrap_or_default();
    matches!(prog.as_str(), "ghostty" | "wezterm")
        || term.contains("kitty")
        || std::env::var("KITTY_WINDOW_ID").is_ok()
}

fn draw_frame(
    terminal: &mut display::Terminal,
    paint: impl FnOnce(&mut ratatui::Frame),
) -> std::io::Result<()> {
    use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};

    // The graphical backend presents whole frames. On terminals, hold the
    // update and hide the cursor while it visits the cells being repainted.
    if display::graphical(terminal) {
        return terminal.draw(paint).map(|_| ());
    }
    let mut stdout = std::io::stdout();
    execute!(stdout, BeginSynchronizedUpdate)?;
    let drawn = terminal
        .hide_cursor()
        .and_then(|()| terminal.draw(paint).map(|_| ()));
    let ended = execute!(stdout, EndSynchronizedUpdate);
    drawn.and(ended)
}

fn run(terminal: &mut display::Terminal, app: &mut App, sync_after_close: &mut bool) -> Result<()> {
    let mut confirm_quit = false;
    let mut last_frame = Instant::now();
    let mut first_screen = true;
    let mut motion = motion::Motion::default();
    let graphical = display::graphical(terminal);
    let mut splash = splash::Splash::new(graphical, app.deck.state.low_power);
    let mut early_input = None;
    #[cfg(target_os = "linux")]
    let mut desk = display::desk::Desk::new(terminal, app);

    #[cfg(target_os = "linux")]
    let mut events = display::start_input(terminal)?;
    #[cfg(target_os = "linux")]
    let power_watch = app.deck.lock_available.then(console_lock::watch_power);
    #[cfg(target_os = "linux")]
    let mut handled_sleep = false;
    #[cfg(target_os = "linux")]
    let gauge_watch = installed_session().then(gauges::watch);
    // The laptop's play/pause, next and previous keys, as wros-media-key logs them.
    #[cfg(target_os = "linux")]
    let media_keys =
        installed_session().then(|| media_keys::Watcher::start("/run/wros-keys/music".into()));
    #[cfg(feature = "test-driver")]
    let mut driver = test_driver::Driver::from_env();
    #[cfg(feature = "test-driver")]
    if let Some(driver) = driver.as_mut() {
        #[cfg(target_os = "linux")]
        let source = match &events {
            Some(_) => "terminal",
            None => "window",
        };
        #[cfg(not(target_os = "linux"))]
        let source = "terminal";
        driver.input_backend(source);
    }

    // Retained upstream fallback outside WrOS. Linux's parser instead belongs
    // to a separate, unprivileged re-exec process and dies with the editor.
    // Keys and the mouse are read on a thread of their own. When the terminal
    // window closes, crossterm 0.29's reader spins forever on the dead tty
    // instead of returning; on this thread that can't stop the loop below from
    // seeing the hang-up, saving, and leaving (which ends the spinning thread).
    #[cfg(not(target_os = "linux"))]
    let (events_tx, events) = std::sync::mpsc::channel::<std::io::Result<Event>>();
    #[cfg(not(target_os = "linux"))]
    std::thread::spawn(move || {
        loop {
            let ev = event::read();
            let failed = ev.is_err();
            if events_tx.send(ev).is_err() || failed {
                break;
            }
        }
    });

    loop {
        // An app-only update was installed: save, then hand over to the new app.
        if std::mem::take(&mut app.deck.app_restart_requested) {
            save_or_rescue(app);
            RESTART_APP.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(());
        }
        // Closing the window or being told to stop: save, then go.
        if shutdown::requested() {
            *sync_after_close = save_on_the_way_out(app);
            shutdown::done();
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if let Some(watch) = &power_watch {
            use std::sync::atomic::Ordering::Relaxed;
            let battery = watch.battery.lock().map(|r| *r).unwrap_or_default();
            let pending = app.deck.power_pending;
            match app.power_event(
                watch.lid_closed.load(Relaxed),
                battery,
                std::time::Instant::now(),
            ) {
                None => handled_sleep = false,
                Some(sleep) if (!handled_sleep || app.deck.battery_due) && !pending => {
                    handled_sleep = app.request_power_lock(sleep);
                }
                Some(_) => {}
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(gauges) = gauge_watch.as_ref().and_then(|rx| rx.try_iter().last()) {
            app.set_gauges(gauges, std::time::Instant::now());
        }
        #[cfg(target_os = "linux")]
        for key in media_keys.iter().flat_map(|keys| keys.try_iter()) {
            // The same as F5, F6 and F4.
            app.on_function_key(match key {
                media_keys::MediaKey::PlayPause => 5,
                media_keys::MediaKey::Next => 6,
                media_keys::MediaKey::Previous => 4,
            });
        }
        #[cfg(target_os = "linux")]
        if std::mem::take(&mut app.deck.lock_requested) {
            let suspend = std::mem::take(&mut app.deck.suspend_requested);
            let animate = !app.deck.state.low_power && display::graphical(terminal);
            #[cfg(feature = "test-driver")]
            if let Some(driver) = driver.as_mut() {
                driver.publish_lock_handoff();
            }
            let theme = animate.then(|| app.theme.clone());
            app.about_to_lock(suspend, console_lock::slept_so_far());
            let mut locked = || {
                let Some(watch) = &power_watch else {
                    return;
                };
                let lid = watch.lid_closed.load(std::sync::atomic::Ordering::Relaxed);
                let battery = watch.battery.lock().map(|r| *r).unwrap_or_default();
                let slept = console_lock::slept_so_far();
                let now = Instant::now();
                if app.sleep_while_locked(lid, battery, now, slept, &mut handled_sleep) {
                    console_lock::sleep_behind_lock();
                }
            };
            if let Err(error) =
                console_lock::handoff(terminal, &mut events, suspend, theme.as_ref(), &mut locked)
            {
                save_or_rescue(app);
                return Err(error);
            }
            // Unlocked with the lid closed: it stands at another screen, and stays awake.
            handled_sleep |= power_watch
                .as_ref()
                .is_some_and(|w| w.lid_closed.load(std::sync::atomic::Ordering::Relaxed));
            #[cfg(feature = "test-driver")]
            {
                driver = driver.and_then(test_driver::Driver::reopen_after_lock);
            }
            // Music keys pressed while locked waited in the log; they don't all fire now.
            for _ in media_keys.iter().flat_map(|keys| keys.try_iter()) {}
            app.on_unlocked(console_lock::slept_so_far());
        }
        #[cfg(target_os = "linux")]
        if std::mem::take(&mut app.deck.installer_requested) {
            match live_installer::handoff(terminal, &mut events) {
                Ok(live_installer::Outcome::Completed) => {
                    app.deck.note = "Encrypted installation completed and target storage retired. Restart from Battery and power when ready.".into();
                    app.deck.shell.notices.push(&app.deck.note);
                }
                Ok(live_installer::Outcome::Cancelled) => {
                    app.deck.note = "Installer closed without completing installation; live writing session resumed.".into();
                    app.deck.shell.notices.push(&app.deck.note);
                }
                Ok(live_installer::Outcome::Stopped) => {
                    app.deck.note = "Installation did not complete. Target cleanup was verified; live writing session resumed.".into();
                    app.deck.shell.notices.push(&app.deck.note);
                }
                Err(error) => {
                    save_or_rescue(app);
                    return Err(error);
                }
            }
        }
        app.autosave_tick();
        app.sync_tick();
        app.tick_today();
        app.tick_pins();
        app.source_tick();
        app.tick_speller();
        app.tick_checks();
        app.tick_lexicon();
        app.tick_prose_dashboard();
        app.tick_pdf();
        app.tick_wros_bundle_export();
        app.tick_import();
        app.tick_deck();
        app.tick_project_names();
        app.tick_openers();
        app.music.drain();
        // The player shows its own notes; anywhere else, the status bar does.
        if let Some(n) = app.music.take_fresh_note()
            && !matches!(app.overlay, Overlay::Player { .. })
        {
            app.msg = format!("♪ {n}");
        }
        app.tick_player();
        app.tick_music_view();
        if app.pomo.tick() {
            chime::on_phase_end(app.pomo.phase, app.pomodoro_chime, crate::chime::ring);
            app.msg = match app.pomo.phase {
                scene::Phase::Break => "break · go and look at something far away".into(),
                _ => "back to it".into(),
            };
        }
        app.tick_sprint();
        app.tick_reading();

        // The spectrum listens only while it's on screen.
        let spectrum = !app.deck.state.low_power
            && app.pane_mode == scene::Mode::Visualizer
            && app.scene_visible;
        app.viz.set_active(spectrum);
        if spectrum {
            app.viz.update();
        }

        // If the terminal itself goes away, drawing to it or reading from it
        // fails: save what there is before reporting that.
        let mut animating = false;
        let mut splash_wait = None;
        #[cfg(target_os = "linux")]
        if splash.is_none() {
            desk.tick(terminal, app);
        }
        #[cfg(target_os = "linux")]
        let pictures = display::frame_pictures(terminal);
        #[cfg(target_os = "linux")]
        let pair_draw = desk.draw(terminal, app);
        #[cfg(not(target_os = "linux"))]
        let pair_draw = None;
        if let Err(e) = pair_draw.unwrap_or_else(|| {
            draw_frame(terminal, |f| {
                splash_wait = splash
                    .as_mut()
                    .and_then(|splash| splash.draw(f, Instant::now()));
                if splash_wait.is_none() {
                    #[cfg(target_os = "linux")]
                    let mut layer = pictures.as_ref().map(|layer| layer.borrow_mut());
                    #[cfg(target_os = "linux")]
                    let layer = layer.as_deref_mut();
                    #[cfg(not(target_os = "linux"))]
                    let layer = None;
                    animating =
                        ui::draw_with_pictures(f, app, Some((&mut motion, graphical)), layer);
                }
            })
        }) {
            save_or_rescue(app);
            return Err(e.into());
        }
        if splash_wait.is_none() {
            splash = None;
            if std::mem::take(&mut first_screen) {
                session::mark_ready();
            }
            if let Some(event) = early_input.take() {
                if dispatch_event(app, event, &mut confirm_quit) {
                    return Ok(());
                }
                continue;
            }
            #[cfg(feature = "test-driver")]
            if let Some(driver) = &mut driver {
                driver.publish(app);
                let mut leave = false;
                driver.drain(app, |app, k| leave |= on_key(app, k, &mut confirm_quit));
                if leave {
                    return Ok(());
                }
                if app.deck.lock_requested {
                    continue;
                }
            }
        }

        #[cfg(target_os = "linux")]
        let checking_screens = desk.checking_screens();
        #[cfg(not(target_os = "linux"))]
        let checking_screens = false;
        let tick = if let Some(wait) = splash_wait {
            wait
        } else if app::read::epub_picture_pending(app)
            || app.page_busy()
            || app.pair.pending
            || checking_screens
        {
            FAST_TICK
        } else if app.deck.state.low_power && !spectrum && app.reading.is_none() {
            Duration::from_secs(1)
        } else if animating || spectrum || app.reading.is_some() {
            FAST_TICK
        } else if app.theme.is_rainbow() {
            RAINBOW_TICK
        } else {
            TICK
        };
        let tick = app.marquee.as_ref().map_or(tick, |marquee| {
            tick.min(
                marquee
                    .next_frame()
                    .saturating_duration_since(Instant::now()),
            )
        });
        #[cfg(target_os = "linux")]
        let received = display::receive(terminal, &events, tick);
        #[cfg(not(target_os = "linux"))]
        let received = events.recv_timeout(tick);
        let ev = match received {
            Ok(Ok(ev)) => ev,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // The scenes animate on TICK whatever the repaint rate.
                if last_frame.elapsed() >= TICK {
                    app.frame = app.frame.wrapping_add(1);
                    last_frame = Instant::now();
                }
                continue;
            }
            Ok(Err(e)) => {
                save_or_rescue(app);
                return Err(e.into());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                *sync_after_close = save_on_the_way_out(app);
                return Ok(());
            }
        };
        #[cfg(target_os = "linux")]
        if let display::InputEvent::Wayland(wros_wayland::WindowEvent::PointerMove {
            pixel: (x, y),
            ..
        }) = &ev
        {
            // A letter on the page is narrower than a cell.
            app.page_view.in_cell = Some((x.rem_euclid(8) as u16, y.rem_euclid(16) as u16));
        }
        #[cfg(target_os = "linux")]
        let ev = if splash_wait.is_none()
            && matches!(
                ev,
                display::InputEvent::Wayland(wros_wayland::WindowEvent::PointerMove { .. })
            ) {
            let settled = settle_moves(
                &mut (&mut *terminal, &mut desk),
                app,
                ev,
                |(terminal, _)| terminal.backend().pointer_move_next(),
                |(terminal, _)| {
                    display::receive(terminal, &events, Duration::ZERO)
                        .ok()?
                        .ok()
                },
                |(terminal, desk), app, ev| {
                    if let Some(ev) = desk.input(terminal, app, ev) {
                        dispatch_event(app, ev, &mut confirm_quit);
                    }
                },
            );
            match settled {
                Some(ev) => ev,
                None => continue,
            }
        } else {
            ev
        };
        #[cfg(target_os = "linux")]
        let Some(ev) = desk.input(terminal, app, ev) else {
            continue;
        };
        if splash_wait.is_some() {
            if splash::dismisses(&ev) {
                splash = None;
                // A click on the picture must never activate a hidden control.
                if !matches!(ev, Event::Mouse(_)) {
                    early_input = Some(ev);
                }
            }
            continue;
        }
        if dispatch_event(app, ev, &mut confirm_quit) {
            return Ok(());
        }
    }
}

/// Handle the pointer moves waiting in a row without redrawing between them. Moves can arrive
/// faster than a slow laptop redraws, and a menu's highlight then trails behind the pointer (#297).
/// Every move is still handled, in order: crossing a title switches menus, and a selection keeps
/// the last word it reached.
///
/// Returns the last move, to be handled in the usual way. Returns `None` once a different menu
/// has opened: its rows must be drawn before the next move can find them.
#[cfg(any(target_os = "linux", test))]
fn settle_moves<C, E>(
    cx: &mut C,
    app: &mut App,
    mut ev: E,
    waiting: impl Fn(&C) -> bool,
    mut next: impl FnMut(&mut C) -> Option<E>,
    mut handle: impl FnMut(&mut C, &mut App, E),
) -> Option<E> {
    while waiting(cx) {
        let menu = app.menu_shown();
        handle(cx, app, ev);
        if app.menu_shown() != menu {
            return None;
        }
        ev = next(cx)?;
    }
    Some(ev)
}

/// Every renderer sends events through the same editing and modal rules.
fn dispatch_event(app: &mut App, ev: Event, confirm_quit: &mut bool) -> bool {
    if app.deck.power_pending {
        return false;
    }

    if let Event::Paste(text) = &ev {
        app.note_input();
        if app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && app.deck.shell.nav.current() == app::shell::Route::BackupForm
        {
            app.paste_backup_form(text);
            return false;
        }
        if app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && app.deck.shell.nav.current() == app::shell::Route::WifiConnect
        {
            app.paste_wifi_form(text);
            return false;
        }
        if app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && app.deck.shell.nav.current() == app::shell::Route::ChangePassword
        {
            app.paste_password_form(text);
            return false;
        }
        if app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && app.deck.shell.nav.current() == app::shell::Route::MusicServerForm
        {
            app.paste_music_server_form(text);
            return false;
        }
        if app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && app.deck.shell.nav.current() == app::shell::Route::UpdateBundleForm
        {
            app.paste_update_form(text);
            return false;
        }
        if app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && app.deck.shell.nav.current() == app::shell::Route::ManualClock
        {
            app.paste_clock_form(text);
            return false;
        }
        if app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && app.deck.shell.nav.current() == app::shell::Route::KeyboardWizard
        {
            app.paste_keyboard_wizard(text);
            return false;
        }
        if app.overlay == Overlay::Deck(app::wros::Page::Settings) {
            return false;
        }
        if app.overlay == Overlay::Continuity {
            app.paste_continuity(text);
            return false;
        }
        if app.overlay == Overlay::Milestones {
            app.paste_milestones(text);
            return false;
        }
        if app.overlay == Overlay::ReviewNotes {
            app.paste_review_notes(text);
            return false;
        }
        if app.overlay == Overlay::ProseDashboard {
            app.paste_prose_dashboard(text);
            return false;
        }
        if app.overlay == Overlay::Lexicon {
            app.paste_lexicon(text);
            return false;
        }
        if matches!(
            app.overlay,
            Overlay::ProjectSources(_) | Overlay::PaperDetails { .. } | Overlay::Source
        ) {
            app.paste(text);
            return false;
        }
        if matches!(
            app.overlay,
            Overlay::Pins
                | Overlay::Journal
                | Overlay::Scratchpad
                | Overlay::Handoff
                | Overlay::Spark { .. }
                | Overlay::Checks { .. }
                | Overlay::Lexicon
                | Overlay::ProseDashboard
                | Overlay::Continuity
                | Overlay::Milestones
                | Overlay::ReviewNotes
                | Overlay::Footnotes { .. }
                | Overlay::FootnoteReader(_)
                | Overlay::Import(_)
                | Overlay::Productivity { .. }
                | Overlay::Deck(_)
        ) && !matches!(
            app.overlay,
            Overlay::Deck(app::wros::Page::KeyboardTest { .. })
        ) {
            app.msg = "Read-only preview. Enter explicitly edits the original source; pasted commands ignored.".into();
            return false;
        }
        if matches!(app.overlay, Overlay::None) {
            if app.desk_accepts_input() {
                app.paste_desk(text);
            } else {
                app.paste(text);
            }
        } else if app.overlay_takes_text() {
            app.paste_overlay(text);
        }
        return false;
    }

    if let Event::Mouse(m) = ev {
        match m.kind {
            MouseEventKind::Up(MouseButton::Left) => app.drop_tree_drag(),
            MouseEventKind::Down(MouseButton::Left) => app.on_click(m.column, m.row),
            MouseEventKind::Down(MouseButton::Right) => app.on_right_click(m.column, m.row),
            MouseEventKind::Drag(MouseButton::Left) => app.on_drag(m.column, m.row),
            MouseEventKind::ScrollDown => app.on_scroll(m.column, m.row, true),
            MouseEventKind::ScrollUp => app.on_scroll(m.column, m.row, false),
            // Moving across the bar's titles switches menus; over a row, lights it.
            MouseEventKind::Moved => {
                if !app.bars_apart {
                    app.bar_hover(m.column, m.row);
                }
                app.settings_hover(m.column, m.row);
            }
            _ => {}
        }
        if matches!(m.kind, MouseEventKind::Down(_)) {
            app.follow_editor_focus();
        }
        // A click on a box's hint or button is the key it stands for.
        if let Some(key) = app.clicked.take() {
            return dispatch_event(app, Event::Key(key), confirm_quit);
        }
        return false;
    }

    if matches!(ev, Event::FocusLost) {
        app.bar_pointer = None;
        app.pause_productivity_activity();
        return false;
    }
    let Event::Key(k) = ev else {
        return false;
    };
    if k.kind == KeyEventKind::Release {
        return false;
    }

    on_key(app, k, confirm_quit)
}

/// One key press, routed the way the running app routes it: the find bar's
/// switches, Ctrl shortcuts, the overlay on top, Esc, function keys, Tab, and
/// then the focused pane. True when it means leave (everything is saved by
/// then, or the second Ctrl-Q said to go anyway).
fn on_key(app: &mut App, k: KeyEvent, confirm_quit: &mut bool) -> bool {
    app.note_input();
    let leave = route_key(app, k, confirm_quit);
    app.follow_editor_focus();
    app.capture_productivity();
    leave
}
fn desk_layout_shortcut(app: &App, key: KeyEvent) -> Option<app::pair::Command> {
    let views = app.pair.mode != app::pair::Mode::Solo
        && app
            .pair
            .saved
            .as_ref()
            .is_some_and(app::pair::Layout::is_multi);
    if app.pair_modal() || !(views || app.pair.alone_with_tabs(app.desk_view)) {
        return None;
    }
    let command = app::pair::Command::from_key(key)?;
    app.deck
        .shortcuts
        .find(command.text().1)
        .is_none()
        .then_some(command)
}

fn route_key(app: &mut App, k: KeyEvent, confirm_quit: &mut bool) -> bool {
    use app::wros::Page;
    use grimoire_core::tutorial::Event as LessonEvent;
    #[cfg(target_os = "linux")]
    if app.pair.mode != app::pair::Mode::Solo
        && app.pair_modal()
        && ui::narrow_desk_tile(app.screen.0, app.screen.1)
        && k.modifiers == KeyModifiers::CONTROL
        && k.code == KeyCode::Char('d')
    {
        if app.pair.mode == app::pair::Mode::Pair {
            app.toggle_focus_mode();
        }
        return false;
    }
    app.welcome_steps_aside(&k);
    // A tap of Super on its own (the native session reports it): Find anything,
    // under the lit menu bar. A second tap closes it.
    // Only where Ctrl-K would open it, so a brushed Super never throws away a
    // box with typing in it; an unsaved comment draft keeps it shut too.
    if let KeyCode::Modifier(ModifierKeyCode::LeftSuper | ModifierKeyCode::RightSuper) = k.code {
        if app.review_notes.has_draft() {
            app.review_notes.notice =
                "Save the comment with Enter or cancel with Esc before leaving.".into();
            app.msg = app.review_notes.notice.clone();
        } else if app.find_anything_opens_here()
            || matches!(
                app.overlay,
                Overlay::Bar { .. }
                    | Overlay::Palette {
                        under_bar: true,
                        ..
                    }
            )
        {
            app.open_find_under_bar();
        }
        return false;
    }
    if k.modifiers == KeyModifiers::SUPER
        && let KeyCode::Char(digit) = k.code
        && let Some(view) = app::outline::DeskView::from_shortcut(digit)
    {
        if k.kind == KeyEventKind::Press && app.overlay == Overlay::None {
            app.switch_desk_view(view);
        }
        return false;
    }
    if k.modifiers
        .contains(KeyModifiers::SUPER | KeyModifiers::CONTROL)
        && let Some(command) = app::pair::Command::from_key(k)
    {
        if k.kind == KeyEventKind::Press && app.overlay == Overlay::None && app.pair.available {
            app.pair_command(command);
        }
        return false;
    }
    // Other Super combinations send no writing commands on WrOS. A Mac keeps Cmd.
    if !cfg!(target_os = "macos") && k.modifiers.contains(KeyModifiers::SUPER) {
        return false;
    }
    // Alt and a menu's letter opens that menu, in the graphical sessions. On
    // the console (and a Mac, where Alt-b and Alt-f move by words) the letter
    // after Esc does it.
    if k.modifiers == KeyModifiers::ALT
        && app.alt_menus
        && !cfg!(target_os = "macos")
        && matches!(app.overlay, Overlay::None | Overlay::Bar { .. })
        && let KeyCode::Char(c) = k.code
        && let Some(title) = palette::Title::for_letter(c)
    {
        app.open_bar(Some(title), true);
        return false;
    }
    if app.review_notes.has_draft() && k.modifiers.contains(KeyModifiers::CONTROL) {
        if matches!(k.code, KeyCode::Char('q' | 'k' | 'd')) {
            app.review_notes.notice =
                "Save the comment with Enter or cancel with Esc before leaving.".into();
            app.msg = app.review_notes.notice.clone();
            return false;
        }
        if k.code == KeyCode::Char('s') && app.overlay == Overlay::ReviewNotes {
            if app.review_notes.typing() {
                app.on_review_notes_key(Key::Enter);
            }
            return false;
        }
    }
    if matches!(
        app.overlay,
        Overlay::Deck(Page::Shortcuts { capture: true, .. })
    ) {
        if k.code == KeyCode::Esc {
            app.on_deck_key(Key::Esc);
            return false;
        }
        let chord = match k.code {
            KeyCode::F(n @ 10..=12) if k.modifiers.is_empty() => Some(format!("F{n}")),
            KeyCode::Char(c)
                if k.modifiers
                    .contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && c.is_ascii_alphabetic() =>
            {
                Some(format!("Ctrl+Alt+{c}"))
            }
            _ => None,
        };
        if let Some(chord) = chord {
            app.add_deck_shortcut(&chord);
        } else {
            app.deck.note =
                "Choose Ctrl+Alt+A-Z or F10-F12; existing bindings are protected.".into();
        }
        return false;
    }
    if matches!(app.overlay, Overlay::None) {
        if app.pair.mode != app::pair::Mode::Solo
            && !app.pair_modal()
            && k.modifiers == KeyModifiers::CONTROL
            && k.code == KeyCode::Char('d')
        {
            app.toggle_focus_mode();
            return false;
        }
        let chord = match k.code {
            KeyCode::F(n @ 10..=12) if k.modifiers.is_empty() => Some(format!("F{n}")),
            KeyCode::Char(c)
                if k.modifiers
                    .contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && c.is_ascii_alphabetic() =>
            {
                Some(format!("Ctrl+Alt+{c}"))
            }
            _ => None,
        };
        if let Some(action) = chord.and_then(|c| app.deck.shortcuts.find(&c)) {
            app.deck_shortcut(action);
            return false;
        }
        if let Some(command) = desk_layout_shortcut(app, k) {
            app.pair_command(command);
            return false;
        }
    }
    let active = app.deck.progress.active.is_some();
    let before_open = app.open;
    let before_pane = app.views.active;
    let before_goals = (app.project.meta.target_words, app.project.meta.daily_target);
    let before_sprint = app.sprint.is_some();
    let before_text = if app.deck.progress.active == Some(4) {
        Some(app.editor.text())
    } else {
        None
    };
    let result = on_key_inner(app, k, confirm_quit);
    if active {
        if before_open != app.open {
            app.observe_deck(LessonEvent::SceneOpened);
        }
        if before_goals != (app.project.meta.target_words, app.project.meta.daily_target) {
            app.observe_deck(LessonEvent::GoalsChanged);
        }
        if !before_sprint && app.sprint.is_some() {
            app.observe_deck(LessonEvent::SprintStarted);
        }
        if before_open == app.open
            && before_pane == app.views.active
            && before_text.is_some_and(|before| before != app.editor.text())
        {
            app.observe_deck(LessonEvent::TextEdited);
        }
        if matches!(app.overlay, Overlay::Cork { .. }) {
            app.observe_deck(LessonEvent::CorkboardOpened);
        }
        if matches!(app.overlay, Overlay::Spelling { .. }) {
            app.observe_deck(LessonEvent::SpellingOpened);
        }
        if matches!(app.overlay, Overlay::History { .. }) {
            app.observe_deck(LessonEvent::HistoryOpened);
        }
    }
    result
}

/// A key without its modifiers, as the boxes and panes take it.
fn plain_key(code: KeyCode) -> Key {
    match code {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Esc => Key::Esc,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::F(n) => Key::F(n),
        _ => Key::Other,
    }
}

fn on_key_inner(app: &mut App, k: KeyEvent, confirm_quit: &mut bool) -> bool {
    // AltGr arrives as Ctrl+Alt on Windows; what it makes (@, €, ł…) is
    // typing, not a shortcut.
    let k = match k.code {
        KeyCode::Char(c)
            if k.modifiers
                .contains(KeyModifiers::CONTROL | KeyModifiers::ALT)
                && !c.is_ascii_alphanumeric() =>
        {
            KeyEvent::new(k.code, KeyModifiers::NONE)
        }
        _ => k,
    };
    if app.overlay == Overlay::Source
        && !matches!(k.code, KeyCode::F(_))
        && !(k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('q'))
    {
        *confirm_quit = false;
        app.on_source_key(k);
        return false;
    }
    let desk_open = app.desk_accepts_input();
    if app.overlay == Overlay::None && desk_open {
        let command = k.modifiers == KeyModifiers::CONTROL
            || cfg!(target_os = "macos") && k.modifiers == KeyModifiers::SUPER;
        if command && k.code == KeyCode::Char('q') {
            if app.deck.quit_offered {
                return quit_or_arm(app, confirm_quit);
            }
            app.msg = NO_QUIT.into();
            return false;
        }
        *confirm_quit = false;
        match k.code {
            KeyCode::Char('k') if command => app.open_palette(),
            KeyCode::F(1) => app.open_help(None),
            KeyCode::F(9) => app.open_theme_picker(),
            KeyCode::F(n) => app.on_function_key(n),
            _ if app.desk_view.is_box() => app.on_box_view_key(k, plain_key(k.code)),
            _ => app.on_desk_key(if command {
                KeyEvent::new_with_kind(k.code, KeyModifiers::CONTROL, k.kind)
            } else {
                k
            }),
        }
        return false;
    }
    // The page's own moves with Shift, Ctrl and Alt: selecting from the
    // keyboard, and going (or deleting) a word at a time.
    if matches!(app.overlay, Overlay::None) && app.focus.is_editor() && app.open.is_some() {
        let m = k.modifiers;
        let shift = m.contains(KeyModifiers::SHIFT);
        let alt = m.contains(KeyModifiers::ALT);
        let ctrl = m.contains(KeyModifiers::CONTROL)
            || cfg!(target_os = "macos") && m.contains(KeyModifiers::SUPER);
        let by_word = ctrl || alt;
        let arrow = |code: KeyCode| match code {
            KeyCode::Left => Some(Key::Left),
            KeyCode::Right => Some(Key::Right),
            KeyCode::Up => Some(Key::Up),
            KeyCode::Down => Some(Key::Down),
            KeyCode::Home => Some(Key::Home),
            KeyCode::End => Some(Key::End),
            KeyCode::PageUp => Some(Key::PageUp),
            KeyCode::PageDown => Some(Key::PageDown),
            _ => None,
        };
        // Alt-↑ / Alt-↓ alone still move the scene (below).
        let moves_scene = alt && !shift && !ctrl && matches!(k.code, KeyCode::Up | KeyCode::Down);
        if !moves_scene
            && (shift || by_word)
            && let Some(key) = arrow(k.code)
        {
            app.editor_move(key, shift, by_word);
            return false;
        }
        match k.code {
            KeyCode::Backspace if by_word => {
                app.delete_word(true);
                return false;
            }
            KeyCode::Delete if by_word => {
                app.delete_word(false);
                return false;
            }
            // A Mac's Option-← and Option-→ arrive as Alt-b and Alt-f.
            KeyCode::Char('b') if alt && !ctrl => {
                app.editor_move(Key::Left, shift, true);
                return false;
            }
            KeyCode::Char('f') if alt && !ctrl => {
                app.editor_move(Key::Right, shift, true);
                return false;
            }
            KeyCode::Char('d') if alt && !ctrl => {
                app.delete_word(false);
                return false;
            }
            KeyCode::Char('p') if alt && ctrl => {
                app.run_action(palette::Action::PageBeside);
                return false;
            }
            KeyCode::Char(c @ '0'..='3') if alt && ctrl => {
                app.format(match c {
                    '0' => app::page::Format::Plain,
                    n => app::page::Format::Heading(n as u8 - b'0'),
                });
                return false;
            }
            // Where the terminal can tell it from Enter.
            KeyCode::Enter if shift => {
                app.format(app::page::Format::NewLine);
                return false;
            }
            // Any other Alt-letter is a shortcut the page doesn't have: it
            // mustn't type the bare letter into the prose.
            KeyCode::Char(_) if alt && !ctrl => return false,
            _ => {}
        }
    }
    // Either modifier drives the shortcuts: Ctrl everywhere, Cmd where the
    // terminal can actually report it.
    let sup = cfg!(target_os = "macos") && k.modifiers.contains(KeyModifiers::SUPER);
    if sup {
        // Hard proof this terminal can send Cmd; trust it over the guess.
        app.super_keys = true;
    }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL) || sup;

    // The find bar's two switches: ^W / Alt-W whole words, ^E / Alt-C case.
    if matches!(app.overlay, Overlay::Find { .. } | Overlay::FindBook { .. })
        && k.modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
        && let KeyCode::Char(c) = k.code
    {
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        match c.to_ascii_lowercase() {
            'w' => {
                app.toggle_find_opt(true);
                return false;
            }
            'e' if !alt => {
                app.toggle_find_opt(false);
                return false;
            }
            'c' if alt => {
                app.toggle_find_opt(false);
                return false;
            }
            _ => {}
        }
    }

    // Modal/read-only cards must not route cut/undo to a hidden editor.
    // Category paste is text input; Pinboard paste is never card commands.
    if ctrl
        && (matches!(
            app.overlay,
            Overlay::Widget { .. }
                | Overlay::Pins
                | Overlay::PinCategory { .. }
                | Overlay::Journal
                | Overlay::Scratchpad
                | Overlay::Handoff
                | Overlay::Spark { .. }
                | Overlay::Checks { .. }
                | Overlay::Lexicon
                | Overlay::ProseDashboard
                | Overlay::Continuity
                | Overlay::Milestones
                | Overlay::ReviewNotes
                | Overlay::Footnotes { .. }
                | Overlay::FootnoteReader(_)
                | Overlay::Help { .. }
                | Overlay::Productivity { .. }
                | Overlay::ProductivityInput { .. }
                | Overlay::Import(_)
                | Overlay::Deck(_)
        ) || (app.overlay == Overlay::None && app.focus == Focus::Pins))
        && !matches!(k.code, KeyCode::Char('s' | 'q' | 'k' | 'd'))
        && !(matches!(app.overlay, Overlay::PinCategory { .. }) && k.code == KeyCode::Char('v'))
        && !(app.overlay == Overlay::Continuity
            && app.continuity.typing()
            && k.code == KeyCode::Char('v'))
        && !(app.overlay == Overlay::Milestones
            && app.milestones.typing()
            && k.code == KeyCode::Char('v'))
        && !(app.overlay == Overlay::ReviewNotes
            && app.review_notes.typing()
            && k.code == KeyCode::Char('v'))
        && !(app.overlay == Overlay::ProseDashboard
            && app.prose_dashboard.page == app::prose_dashboard::Page::VoiceName
            && k.code == KeyCode::Char('v'))
        && !(app.overlay == Overlay::Lexicon
            && app.lexicon.page == app::lexicon::Page::Query
            && k.code == KeyCode::Char('v'))
        && !(app.overlay == Overlay::Deck(app::wros::Page::Settings)
            && matches!(
                app.deck.shell.nav.current(),
                app::shell::Route::BackupForm
                    | app::shell::Route::WifiConnect
                    | app::shell::Route::MusicServerForm
                    | app::shell::Route::UpdateBundleForm
                    | app::shell::Route::ManualClock
                    | app::shell::Route::KeyboardWizard
            )
            && k.code == KeyCode::Char('v'))
        && !(matches!(
            app.overlay,
            Overlay::Deck(app::wros::Page::KeyboardTest { .. })
        ) && k.code == KeyCode::Char('v'))
    {
        return false;
    }
    if ctrl {
        if desk_open && matches!(k.code, KeyCode::Char('s' | 'c' | 'x' | 'z' | 'Z' | 'y')) {
            return false;
        }
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        match k.code {
            KeyCode::Char('s') => {
                app.save();
                *confirm_quit = false;
            }
            KeyCode::Char('c') => app.copy_selection(),
            // Cutting and undoing belong to the desk: with a box up they'd
            // change the page behind it, unseen. (Find keeps undo, for a
            // replace you want back.)
            KeyCode::Char('x') if matches!(app.overlay, Overlay::None) => app.cut(),
            // Paste: into the page, or into whatever box is being typed in.
            KeyCode::Char('v') => app.paste_clipboard(),
            KeyCode::Char('a') if matches!(app.overlay, Overlay::None) => app.select_all(),
            // Bold and italics. Ctrl-I reaches Grimoire only where the
            // terminal tells it apart from Tab (Ghostty, Kitty, WezTerm,
            // foot); everywhere, the menu's Writing tools have both.
            KeyCode::Char('b') if matches!(app.overlay, Overlay::None) => app.emphasis("**"),
            KeyCode::Char('i') if matches!(app.overlay, Overlay::None) => app.emphasis("*"),
            KeyCode::Char('k') if app.find_anything_opens_here() => app.open_palette(),
            KeyCode::Char('f') => match &app.overlay {
                Overlay::None => app.open_find(),
                // Ctrl-F again widens the search to the whole book.
                Overlay::Find { query, .. } => {
                    let q = query.clone();
                    app.open_find_book(q);
                }
                _ => {}
            },
            KeyCode::Char('r') => app.replace_all_key(),
            KeyCode::Char('o') if matches!(app.overlay, Overlay::None) => app.open_codex(),
            KeyCode::Char('t') if matches!(app.overlay, Overlay::None) => app.open_marks(),
            KeyCode::Char('d') if matches!(app.overlay, Overlay::None) => app.toggle_focus_mode(),
            KeyCode::Char('p')
                if !k.modifiers.contains(KeyModifiers::ALT)
                    && matches!(app.overlay, Overlay::None) =>
            {
                app.run_action(palette::Action::Page);
            }
            // On the corkboard, what was done to the cards.
            KeyCode::Char(c @ ('z' | 'Z' | 'y')) if matches!(app.overlay, Overlay::Cork { .. }) => {
                app.undo_on_board(c == 'z' && !shift);
            }
            KeyCode::Char('z' | 'Z' | 'y')
                if !matches!(app.overlay, Overlay::None | Overlay::Find { .. }) => {}
            KeyCode::Char('z') if shift => app.redo(),
            KeyCode::Char('Z') => app.redo(),
            KeyCode::Char('z') => app.undo(),
            KeyCode::Char('y') => app.redo(),
            KeyCode::Char('q') if !app.deck.quit_offered => app.msg = NO_QUIT.into(),
            KeyCode::Char('q') if quit_or_arm(app, confirm_quit) => return true,
            _ => {}
        }
        return false;
    }

    if *confirm_quit {
        *confirm_quit = false;
        app.msg.clear();
    }

    // Alt-↑ / Alt-↓ move the selected scene or folder (or the one being
    // written). Terminals that keep Alt-arrows for themselves: K / J in the tree.
    if k.modifiers.contains(KeyModifiers::ALT)
        && matches!(k.code, KeyCode::Up | KeyCode::Down)
        && matches!(app.overlay, Overlay::None)
        && matches!(app.focus, Focus::Tree | Focus::Editor | Focus::Secondary)
    {
        app.move_selected(k.code == KeyCode::Up);
        return false;
    }

    let mut key = plain_key(k.code);

    // F1 is the help from anywhere; `?` too, wherever it wouldn't be typed.
    let in_help = matches!(app.overlay, Overlay::Help { .. });
    if (key == Key::F(1) && !in_help) || (key == Key::Char('?') && app.question_opens_help()) {
        app.open_help(None);
        return false;
    }

    if !matches!(app.overlay, Overlay::None) {
        app.on_overlay_key(key);
        if std::mem::take(&mut app.quit) && quit_or_arm(app, confirm_quit) {
            return true;
        }
        return false;
    }

    // Esc is the menu, from any pane.
    if key == Key::Esc {
        app.escape();
        return false;
    }

    if key == Key::F(9) {
        app.open_theme_picker();
        return false;
    }

    // Timer and music work from either pane, so they can't eat keystrokes.
    if let Key::F(n) = key {
        app.on_function_key(n);
        return false;
    }

    if key == Key::Tab || key == Key::BackTab {
        app.cycle_focus(key == Key::Tab);
        return false;
    }

    match app.focus {
        Focus::Tree => {
            key = match key {
                Key::Char('j') => Key::Down,
                Key::Char('k') => Key::Up,
                Key::Char('h') => Key::Left,
                Key::Char('l') => Key::Right,
                Key::Char('q') => {
                    if quit_or_arm(app, confirm_quit) {
                        return true;
                    }
                    return false;
                }
                other => other,
            };
            app.on_tree_key(key);
        }
        Focus::Editor | Focus::Secondary => app.on_editor_key(key),
        Focus::Pins => app.on_pin_key(key),
        Focus::Codex => app.on_codex_key(key),
        Focus::Beside => app.on_beside_key(key),
        Focus::Clearing => app.on_clearing_key(key),
    }

    std::mem::take(&mut app.quit) && quit_or_arm(app, confirm_quit)
}

/// Quit, saving everything first; true to leave. A save that fails keeps
/// Grimoire open and arms `armed`, so the next Ctrl-Q leaves anyway — the
/// words that couldn't be written are in recovery by then.
/// What Ctrl-Q says in a WrOS session, where there is no quitting to do.
const NO_QUIT: &str = "Saved as you go. To stop, lock or shut down in Battery and power.";

fn quit_or_arm(app: &mut App, armed: &mut bool) -> bool {
    if !app.project_settings_are_safe() {
        *armed = false;
        return false;
    }
    if *armed {
        // Whatever is still unsaved has to be safe somewhere first.
        app.commit_saves();
    } else if app.try_quit() && app.put_away_notes(false) {
        return true;
    }
    let kept = if *armed {
        app.rescue_all()
    } else {
        app.rescue()
    };
    if !kept {
        *armed = false;
        app.msg =
            "couldn't save, or keep a copy to recover · copy your words somewhere safe before closing"
                .into();
        return false;
    }
    if *armed {
        return true;
    }
    if app.deck.shell.backup.sync.has_work()
        || app.deck.shell.backup.shelved_sync_running().is_some()
    {
        return false;
    }
    *armed = true;
    let m = app.mod_label();
    // Keep the force-exit warning visible even at 80 columns.
    app.msg = format!("{m}Q again to quit anyway · {}", app.msg);
    false
}

/// The window is gone. True if a last Drive sync is queued: not when there's no time for one.
fn save_on_the_way_out(app: &mut App) -> bool {
    if app.deck.power_pending || shutdown::told_to_stop() {
        save_or_rescue(app);
        return false;
    }
    app.prepare_sync_after_close()
}

/// Leaving for any reason but a key (the window closed, the terminal broke):
/// save what can be saved and keep the rest in recovery.
fn save_or_rescue(app: &mut App) {
    app.put_away_notes(false);
    if !app.finish_quit() {
        app.rescue_all();
    }
}
