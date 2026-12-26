//! The command palette: one box that finds any action, scene, note or theme
//! by typing a few letters of its name, and shows the key that does the same
//! thing — so using it teaches the shortcuts.

use grimoire_core::project::Kind;

/// Everything the palette can do. Scenes and notes are opened by path.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    OutlineBeside,
    /// One of the Outline's placement rows, while the Outline has the keys.
    Outline(crate::app::outline::OutlineAction),
    /// One of the Outline's connection, schema and query rows.
    OutlineConnection(crate::app::outline::ConnectionAction),
    DeskPair(crate::app::pair::Command),
    SwitchDeskView(crate::app::outline::DeskView),
    OpenWidget(crate::gauges::Widget),
    Settings,
    SystemSettings,
    Workspaces,
    Tutorial,
    ToggleOutline,
    NewScene,
    NewChapter,
    NewPart,
    NewFolder,
    Rename,
    Delete,
    MoveUp,
    MoveDown,
    History,
    Save,
    Undo,
    Redo,
    FindInScene,
    FindInBook,
    CheckNames,
    Corkboard,
    OpenCodex,
    Spellcheck,
    CatalogueSearch,
    Icons,
    SpellingSuggestions,
    Export,
    ExportCommonplace,
    ExportWrosLibrary,
    ExportBrainMarkdown,
    /// The submission manuscript's look (format, paper, headings…).
    ManuscriptLook,
    /// The paperback's pages (size, font, what stands between scenes).
    PaperbackLook,
    /// What a shop asks about the ebook (cover, description, ISBN…).
    EbookDetails,
    /// The byline and the title page's contact block.
    AuthorDetails,
    Sessions,
    SaveSession,
    ProjectMap,
    Compile,
    Themes,
    Theme(String),
    MusicPlayer,
    MusicSource,
    PlayPause,
    NextTrack,
    PrevTrack,
    Timer,
    TimerReset,
    NotesList,
    Footnotes,
    FootnoteAtCaret,
    InsertFootnote,
    InsertPicture,
    ProjectSources,
    ProjectSourcesTimeline,
    ProjectSourcesConflict,
    MlaPaperDetails,
    AddProjectSource,
    ImportProjectSources,
    #[cfg(target_os = "linux")]
    AddEpub,
    #[cfg(target_os = "linux")]
    ReviewDrops,
    #[cfg(target_os = "linux")]
    QuoteIntoDraft,
    #[cfg(target_os = "linux")]
    SaveHighlightToBrain,
    #[cfg(target_os = "linux")]
    AddNoteToBrain,
    /// Every conflict copy in the book, to settle.
    Conflicts,
    NextTk,
    NextDraft,
    EchoWords,
    StartSprint,
    EndSprint,
    Menu,
    Quit,
    /// The menu's own rows: open the palette, and go into one of its groups
    /// and back out.
    /// One of Tools' side groups, from its row.
    Side(Side),
    /// A Settings group, from the Settings menu: opens the Settings box there.
    SettingsGroup(crate::app::shell::Category),
    FocusMode,
    /// Pick a scene to show beside the one being written.
    BesidePicker,
    Pinboard,
    Journal,
    ApplyPreset(usize, grimoire_core::workspaces::Preset),
    Productivity,
    MeasuredGoals,
    Calendar,
    AdvancedSprints,
    Achievements,
    DailyChallenges,
    StorySpark,
    WritingChecks,
    Lexicon,
    ProseDashboard,
    Continuity,
    Milestones,
    ReadChapterAloud,
    ReadManuscriptAloud,
    ReviewNotes,
    Scratchpad,
    Handoff,
    LinkScratchpad(u64, std::path::PathBuf),
    PinCurrent,
    TogglePins,
    PinDocument(std::path::PathBuf),
    RelinkPin(u64, std::path::PathBuf),
    ToggleSecondary,
    SecondaryPicker,
    EditSecondary(std::path::PathBuf),
    Beside(std::path::PathBuf),
    LineWidth,
    Typewriter,
    /// The scene as Typst.
    Source,
    /// The chapter as it will print, to type on.
    Page,
    PageBeside,
    /// Formatting shows while typing, or its signs do.
    Formatting,
    /// How headings look while typing.
    Headings,
    /// The outline beside the page, or the chapter alone.
    TreeBeside,
    PomodoroChime,
    /// An older book keeps its writing history in `.git` inside it: move it
    /// to this machine's data folder, where no sync client can damage it.
    MoveHistoryOut,
    /// The help, on the topic for wherever you are — or on this one.
    Help,
    HelpTopic(&'static str),
    About,
    /// The page a new writer meets first.
    Welcome,
    Donate,
    License,
    Open(std::path::PathBuf),
    /// A whole new book, beside the one that's open, and switch to it.
    NewBook,
    /// Switch to another book on the shelf, or import one.
    OpenBook,
    /// Words each week, the pace lately, and when the goal comes.
    Progress,
    /// Read the scene aloud from the cursor, a sentence at a time.
    ReadAloud,
    /// The book's word goal and a day's, with presets.
    Goals,
    /// The scene's or note's details.
    Details,
    /// Which English spellcheck knows: the next one.
    SpellingLanguage,
    /// Italics or bold on the selection, or off again.
    Italic,
    Bold,
    /// What the paragraph at the cursor is.
    Format(crate::app::page::Format),
    Paste,
    SelectAll,
    Cut,
    Copy,
    /// The rows of the Power menu: the same rows, and confirmations, as
    /// Settings › System › Battery and power.
    Lock,
    Sleep,
    Restart,
    ShutDown,
    /// Live media only: the installer, as Settings › System › Storage offers it.
    InstallToDisk,
    /// Back the book up now, as Settings › Backups and accounts › Backups does.
    BackUpNow,
    /// Take what's selected in the Trash back where it was.
    Restore,
    /// Which voice reads aloud.
    Voices,
    TaughtWords,
    /// Where the book's folder is, and what can be done with it.
    WhereKept,
    /// The whole book as one file.
    SaveCopy,
    ForgetHistory,
    OpenBookAt(std::path::PathBuf),
}

/// The menu bar's titles, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Title {
    #[default]
    File,
    Edit,
    View,
    Book,
    Tools,
    Settings,
    Help,
    Power,
}

impl Title {
    pub const ALL: [Title; 8] = [
        Title::File,
        Title::Edit,
        Title::View,
        Title::Book,
        Title::Tools,
        Title::Settings,
        Title::Help,
        Title::Power,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Title::File => "File",
            Title::Edit => "Edit",
            Title::View => "View",
            Title::Book => "Project",
            Title::Tools => "Tools",
            Title::Settings => "Settings",
            Title::Help => "Help",
            Title::Power => "Power",
        }
    }

    /// The letter that opens the menu, underlined in its title.
    #[expect(
        clippy::unwrap_used,
        reason = "all title labels are fixed nonempty strings"
    )]
    pub fn letter(self) -> char {
        if self == Self::Power {
            'w'
        } else {
            self.label().chars().next().unwrap().to_ascii_lowercase()
        }
    }

    #[expect(clippy::unwrap_used, reason = "Title::ALL lists every title variant")]
    pub fn index(self) -> usize {
        Title::ALL.iter().position(|t| *t == self).unwrap()
    }

    /// The title whose letter is `c`, any case.
    pub fn for_letter(c: char) -> Option<Title> {
        let c = c.to_ascii_lowercase();
        Title::ALL.into_iter().find(|t| t.letter() == c)
    }

    /// The next title along, going round.
    pub fn step(self, by: isize) -> Title {
        let n = Title::ALL.len() as isize;
        Title::ALL[(self.index() as isize + by).rem_euclid(n) as usize]
    }
}

/// Groups that open beside a dropdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    OpenView,
    ArrangeViews,
    Desks,
    ThisProject,
    Format,
    WritingView,
    Revision,
    Notes,
    /// Labelled "Progress" (rc23): the progress tools, Story Spark and the challenges.
    Practice,
}

impl Side {
    #[cfg(test)]
    pub const ALL: [Side; 9] = [
        Side::OpenView,
        Side::ArrangeViews,
        Side::Desks,
        Side::ThisProject,
        Side::Format,
        Side::WritingView,
        Side::Revision,
        Side::Notes,
        Side::Practice,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Side::OpenView => "Open a view",
            Side::ArrangeViews => "Arrange views",
            Side::Desks => "Desks",
            Side::ThisProject => "This project",
            Side::Format => "Format",
            Side::WritingView => "Writing view",
            Side::Revision => "Revision",
            Side::Notes => "Notes",
            Side::Practice => "Progress",
        }
    }
}

impl Action {
    /// Switches a setting on or off (or steps it) rather than going anywhere:
    /// chosen from Settings, the menu stays open to show the new state.
    pub fn is_setting_toggle(&self) -> bool {
        matches!(
            self,
            Action::SpellingLanguage
                | Action::Spellcheck
                | Action::CatalogueSearch
                | Action::Icons
                | Action::LineWidth
                | Action::Typewriter
                | Action::Formatting
                | Action::Headings
                | Action::TreeBeside
                | Action::PomodoroChime
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// What it's called: "New chapter", "Gravel".
    pub label: String,
    /// Where or what it is, shown dim: "Act One › Chapter Two", "scene".
    pub detail: String,
    /// The shortcut that does the same thing, if there is one.
    pub key: String,
    pub action: Action,
}

impl Entry {
    fn new(label: impl Into<String>, key: &str, action: Action) -> Entry {
        Entry {
            label: label.into(),
            detail: String::new(),
            key: key.into(),
            action,
        }
    }
}

/// Everything available right now, actions first in the order they're most
/// often wanted, then scenes and notes in book order, then themes.
pub fn entries(app: &crate::app::App) -> Vec<Entry> {
    use crate::app::outline::DeskView;
    use crate::gauges::Widget;
    let m = app.mod_label();
    let part = app.project.meta.part_noun();
    let mut v = vec![
        Entry::new("read", "Super+2", Action::SwitchDeskView(DeskView::Read)),
        Entry::new(
            "Outline",
            "Super+3",
            Action::SwitchDeskView(DeskView::Outline),
        ),
        Entry::new("Study", "Super+4", Action::SwitchDeskView(DeskView::Study)),
        Entry::new("Outline beside Write", "", Action::OutlineBeside),
        Entry::new("WrOS settings", "", Action::Settings),
        Entry::new("System settings", "", Action::SystemSettings),
        Entry::new("Workspaces", "", Action::Workspaces),
        Entry::new("Interactive tutorial", "", Action::Tutorial),
        // The outline's key when the writer has one, as the View menu shows it (#127).
        Entry::new(
            "Toggle outline",
            &app.deck
                .shortcuts
                .chord_for(wros_sys::shortcuts::Action::Outline)
                .unwrap_or_default(),
            Action::ToggleOutline,
        ),
        Entry::new(
            "Toggle editable secondary pane",
            "F11",
            Action::ToggleSecondary,
        ),
        Entry::new("Choose secondary document", "", Action::SecondaryPicker),
        Entry::new("Writing journal", "", Action::Journal),
        Entry::new("Scratchpad", "", Action::Scratchpad),
        Entry::new("Session handoff", "", Action::Handoff),
        Entry::new("Pinboard — sticky references", "", Action::Pinboard),
        Entry::new("Pin current document", "", Action::PinCurrent),
        Entry::new("Toggle pins sidebar", "", Action::TogglePins),
        Entry::new("Find in this scene", &format!("{m}F"), Action::FindInScene),
        Entry::new("Find in the whole project", "/", Action::FindInBook),
        Entry::new(
            if app.essay_section_selected() {
                "New section…"
            } else {
                "New scene"
            },
            "n",
            Action::NewScene,
        ),
        Entry::new("New chapter", "c", Action::NewChapter),
        Entry::new(format!("New {part}"), "p", Action::NewPart),
        Entry::new("New folder", "N", Action::NewFolder),
        Entry::new("New project…", "", Action::NewBook),
        Entry::new("Open another project…", "", Action::OpenBook),
        Entry::new("Rename", "r", Action::Rename),
        Entry::new("Delete (to the trash)", "d", Action::Delete),
        Entry::new("Move up", "Alt ↑", Action::MoveUp),
        Entry::new("Move down", "Alt ↓", Action::MoveDown),
        Entry::new("Scene history", "H", Action::History),
        Entry::new(
            if app.pair.mode != crate::app::pair::Mode::Solo {
                "Toggle focus mode"
            } else if app.focus_mode {
                "Leave focus mode"
            } else {
                "Focus mode"
            },
            &format!("{m}D"),
            Action::FocusMode,
        ),
        Entry::new("Open a scene beside this one…", "v", Action::BesidePicker),
        Entry::new(
            match app.line_width {
                0 => "Line width: the whole pane (change)".to_string(),
                w => format!("Line width: {w} columns (change)"),
            },
            "",
            Action::LineWidth,
        ),
        Entry::new(
            if app.typewriter {
                "Turn typewriter scrolling off"
            } else {
                "Turn typewriter scrolling on"
            },
            "",
            Action::Typewriter,
        ),
        Entry::new(
            if app.formatting {
                "Show the signs for formatting"
            } else {
                "Show formatting while typing"
            },
            "",
            Action::Formatting,
        ),
        Entry::new(
            "Change how headings look while typing",
            "",
            Action::Headings,
        ),
        Entry::new(
            if app.outline_beside {
                "Give the chapter the whole screen"
            } else {
                "Keep the outline beside the page"
            },
            "",
            Action::TreeBeside,
        ),
        Entry::new("Undo", &format!("{m}Z"), Action::Undo),
        Entry::new("Redo", &format!("{m}Y"), Action::Redo),
        Entry::new("Save now", &format!("{m}S"), Action::Save),
        Entry::new("Cut", &format!("{m}X"), Action::Cut),
        Entry::new("Copy", &format!("{m}C"), Action::Copy),
        Entry::new("Paste", &format!("{m}V"), Action::Paste),
        Entry::new(
            "Select the whole scene",
            &format!("{m}A"),
            Action::SelectAll,
        ),
        Entry::new("Italic (on or off)", &format!("{m}I"), Action::Italic),
        Entry::new("Bold (on or off)", &format!("{m}B"), Action::Bold),
        Entry::new("Corkboard", "b", Action::Corkboard),
        Entry::new("Notes & TKs", &format!("{m}T"), Action::NotesList),
        Entry::new("Project sources…", "", Action::ProjectSources),
        Entry::new(
            "Project sources timeline…",
            "",
            Action::ProjectSourcesTimeline,
        ),
        Entry::new(
            "Resolve source conflict…",
            "",
            Action::ProjectSourcesConflict,
        ),
        Entry::new("MLA 9 paper details…", "", Action::MlaPaperDetails),
        Entry::new("Add a source…", "", Action::AddProjectSource),
        Entry::new("Import sources…", "", Action::ImportProjectSources),
        #[cfg(target_os = "linux")]
        Entry::new("Add an EPUB…", "", Action::AddEpub),
        #[cfg(target_os = "linux")]
        Entry::new("Review drops…", "", Action::ReviewDrops),
        Entry::new("Footnotes · browse and jump", "", Action::Footnotes),
        Entry::new("Read footnote at caret", "", Action::FootnoteAtCaret),
        Entry::new(
            "Insert a Markdown footnote at the cursor",
            "",
            Action::InsertFootnote,
        ),
        Entry::new("Insert picture…", "", Action::InsertPicture),
        Entry::new("Next TK (or note)", "", Action::NextTk),
        Entry::new("Next scene still in draft", "", Action::NextDraft),
        Entry::new("Read aloud from here", "", Action::ReadAloud),
        Entry::new(
            "Scene details (status, POV, synopsis, target, in exports)",
            "i",
            Action::Details,
        ),
        Entry::new(
            "Goals: the project's word goal and each day's",
            "",
            Action::Goals,
        ),
        Entry::new("Reading voice", "", Action::Voices),
        Entry::new(
            "Progress: words each week, and when you'll reach your goal",
            "",
            Action::Progress,
        ),
        Entry::new(
            if app.echo_on {
                "Turn echo words off"
            } else {
                "Turn echo words on: spot a word used twice, close together"
            },
            "",
            Action::EchoWords,
        ),
        if app.sprint.is_some() {
            Entry::new("Stop the sprint", "", Action::EndSprint)
        } else {
            Entry::new("Start a sprint…", "", Action::StartSprint)
        },
        Entry::new(
            "Open the note for the name under the cursor",
            &format!("{m}O"),
            Action::OpenCodex,
        ),
        Entry::new(
            "Check names for near-miss spellings",
            "",
            Action::CheckNames,
        ),
        Entry::new(
            if app.spell_on {
                "Turn spellcheck off"
            } else {
                "Turn spellcheck on"
            },
            "",
            Action::Spellcheck,
        ),
        Entry::new(
            if app.icons_on {
                "Turn tree icons off"
            } else {
                "Turn tree icons on"
            },
            "",
            Action::Icons,
        ),
        Entry::new(
            format!("Spelling: {} (change)", app.spell_lang.name()),
            "",
            Action::SpellingLanguage,
        ),
        Entry::new(
            "Where this project is kept (its folder, copies, moving it)",
            "",
            Action::WhereKept,
        ),
        Entry::new(
            "Save a copy of this project (one file to keep or send)",
            "",
            Action::SaveCopy,
        ),
        Entry::new(
            "Forget history (clear what this project said before)",
            "",
            Action::ForgetHistory,
        ),
        Entry::new(
            "Words spellcheck was taught (take one back)",
            "",
            Action::TaughtWords,
        ),
        Entry::new(
            "Spelling suggestions for this word",
            "F8",
            Action::SpellingSuggestions,
        ),
        Entry::new("Export for readers (Word, PDF, EPUB)", "", Action::Export),
        Entry::new("Export Commonplace…", "", Action::ExportCommonplace),
        Entry::new("Export Markdown…", "", Action::ExportBrainMarkdown),
        Entry::new("Export WrOS library…", "", Action::ExportWrosLibrary),
        Entry::new(
            "Manuscript look (format, paper, headings)",
            "",
            Action::ManuscriptLook,
        ),
        Entry::new(
            "Paperback look (page size, font, text size)",
            "",
            Action::PaperbackLook,
        ),
        Entry::new(
            "Ebook details (cover, description, ISBN)",
            "",
            Action::EbookDetails,
        ),
        Entry::new(
            "Author details (title page contact block)",
            "",
            Action::AuthorDetails,
        ),
        Entry::new("Page: type on it as it will print", "Ctrl-P", Action::Page),
        Entry::new("Page beside the text", "Ctrl-Alt-P", Action::PageBeside),
        Entry::new("Source of this scene", "", Action::Source),
        Entry::new("Writing sessions", "", Action::Sessions),
        Entry::new("Save this session now", "", Action::SaveSession),
        Entry::new("Update project map", "", Action::ProjectMap),
        Entry::new("Compile manuscript (Markdown)", "", Action::Compile),
        Entry::new("Themes", "F9", Action::Themes),
    ];
    v.extend(
        crate::app::page::Format::ALL
            .into_iter()
            .map(|to| Entry::new(to.label(), to.key(), Action::Format(to))),
    );
    if app.desk_view != DeskView::Write {
        v.insert(
            0,
            Entry::new("Write", "Super+1", Action::SwitchDeskView(DeskView::Write)),
        );
    }
    if app.outline_actions_available() {
        let placing = app.outline_is_placing();
        v.extend(
            crate::app::outline::OutlineAction::ALL
                .into_iter()
                .filter(|action| {
                    !placing
                        || !matches!(
                            action,
                            crate::app::outline::OutlineAction::Locations
                                | crate::app::outline::OutlineAction::RemovePlacement
                                | crate::app::outline::OutlineAction::DeleteEverywhere
                        )
                })
                .map(|action| Entry::new(action.label(), action.key(), Action::Outline(action))),
        );
        v.extend(
            crate::app::outline::ConnectionAction::ALL
                .into_iter()
                .map(|action| {
                    Entry::new(
                        action.label(),
                        action.key(),
                        Action::OutlineConnection(action),
                    )
                }),
        );
    }
    v.extend(
        app.pair
            .choices(app.desk_view)
            .into_iter()
            .filter_map(|command| {
                let (name, keys) = command.text();
                (command != crate::app::pair::Command::Focus)
                    .then(|| Entry::new(name, keys, Action::DeskPair(command)))
            }),
    );
    if app.selection_in_trash() {
        v.insert(
            0,
            Entry::new("Restore from the Trash", "u", Action::Restore),
        );
    }
    if app.history_in_book {
        v.push(Entry::new(
            "Move writing history out of the synced folder",
            "",
            Action::MoveHistoryOut,
        ));
    }
    // Only while there's something to settle.
    let conflicts = app.conflicts().len();
    if conflicts > 0 {
        v.insert(
            0,
            Entry::new(
                format!(
                    "Settle conflicts ({conflicts} cop{})",
                    if conflicts == 1 { "y" } else { "ies" }
                ),
                "",
                Action::Conflicts,
            ),
        );
    }
    // The other books, by name, so switching is a few letters away.
    for root in app.other_books() {
        let mut e = Entry::new(
            format!("Open the project {}", crate::books::title(&root)),
            "",
            Action::OpenBookAt(root.clone()),
        );
        e.detail = crate::books::pretty(&root);
        v.push(e);
    }
    v.extend([
        Entry::new("Music player", "F7", Action::MusicPlayer),
        Entry::new("Music source", "", Action::MusicSource),
        Entry::new("Play / pause", "F5", Action::PlayPause),
        Entry::new("Next track", "F6", Action::NextTrack),
        Entry::new("Previous track", "F4", Action::PrevTrack),
    ]);
    v.extend([
        Entry::new("Start or pause the timer", "F2", Action::Timer),
        Entry::new("Reset the timer", "F3", Action::TimerReset),
        Entry::new("Menu", "Esc", Action::Menu),
        Entry::new("Help", "F1", Action::Help),
        Entry::new("About WrOS", "", Action::About),
        Entry::new("Welcome page", "", Action::Welcome),
        Entry::new("Lock", "", Action::Lock),
        Entry::new("Sleep", "", Action::Sleep),
        Entry::new("Restart the computer", "", Action::Restart),
        Entry::new("Shut down", "", Action::ShutDown),
        Entry::new("Back up now", "", Action::BackUpNow),
        Entry::new("Donate (Ko-fi)", "", Action::Donate),
        Entry::new("License", "", Action::License),
        Entry::new("Quit", &format!("{m}Q"), Action::Quit),
    ]);
    #[cfg(target_os = "linux")]
    if app.desk_view == DeskView::Read && app.epub_book_open() {
        let mut entry = Entry::new("Quote into draft…", "q", Action::QuoteIntoDraft);
        if !app.epub_has_selection() {
            entry.detail = "Select words in the book first (v, then Shift+arrows).".into();
        }
        v.push(entry);
        let mut entry = Entry::new("Save highlight to Brain", "", Action::SaveHighlightToBrain);
        if !app.epub_has_selection() {
            entry.detail = "Select words in the book first (v, then Shift+arrows).".into();
        }
        v.push(entry);
        v.push(Entry::new("Add note to Brain…", "", Action::AddNoteToBrain));
    }
    if app.deck.live_session {
        v.push(Entry::new(
            "Install WrOS to disk",
            "",
            Action::InstallToDisk,
        ));
    }
    v.extend([
        Entry::new("Advanced goals", "", Action::MeasuredGoals),
        Entry::new("Calendar and rest days", "", Action::Calendar),
        Entry::new("Advanced sprints", "", Action::AdvancedSprints),
        Entry::new("Productivity ledger", "", Action::Productivity),
        Entry::new("Milestone collection", "", Action::Achievements),
        Entry::new("Daily challenges", "", Action::DailyChallenges),
        Entry::new("Story Spark", "", Action::StorySpark),
        Entry::new("Writing checks · local grammar", "", Action::WritingChecks),
        Entry::new("Dictionary and thesaurus", "", Action::Lexicon),
        Entry::new("Prose and revision dashboard", "", Action::ProseDashboard),
        Entry::new("Continuity tracker", "", Action::Continuity),
        Entry::new("Draft milestones", "", Action::Milestones),
        Entry::new("Read chapter aloud", "", Action::ReadChapterAloud),
        Entry::new("Read manuscript aloud", "", Action::ReadManuscriptAloud),
        Entry::new("Revision notes", "", Action::ReviewNotes),
        Entry::new("Wi-Fi", "", Action::OpenWidget(Widget::Wifi)),
        Entry::new("Sound", "", Action::OpenWidget(Widget::Sound)),
        Entry::new(
            "Battery and brightness",
            "",
            Action::OpenWidget(Widget::Battery),
        ),
        Entry::new("Date and calendar", "", Action::OpenWidget(Widget::Clock)),
    ]);
    // Every help topic, so "help sync" goes straight to it.
    for t in crate::help::TOPICS {
        v.push(Entry {
            label: format!("Help: {}", t.name),
            detail: "help".into(),
            key: String::new(),
            action: Action::HelpTopic(t.id),
        });
    }

    // Scenes and notes, by name, with where they live.
    let p = &app.project;
    for (i, n) in p.nodes.iter().enumerate() {
        if n.kind != Kind::Scene || p.in_trash(i) {
            continue;
        }
        let mut trail = Vec::new();
        let mut up = app.parents[i];
        while let Some(pi) = up {
            if p.nodes[pi].kind == Kind::Container {
                trail.push(p.nodes[pi].title.clone());
            }
            up = app.parents[pi];
        }
        trail.reverse();
        let what = match n.area {
            grimoire_core::project::Area::Manuscript => "scene",
            grimoire_core::project::Area::FrontMatter
            | grimoire_core::project::Area::BackMatter
            | grimoire_core::project::Area::Format => "document",
            grimoire_core::project::Area::Templates => "sheet",
            _ => "note",
        };
        let detail = if trail.is_empty() {
            what.to_string()
        } else {
            format!("{what} · {}", trail.join(" › "))
        };
        v.push(Entry {
            label: n.title.clone(),
            detail,
            key: String::new(),
            action: Action::Open(n.path.clone()),
        });
    }

    for t in crate::theme::presets() {
        v.push(Entry {
            label: t.name.clone(),
            detail: "theme".into(),
            key: String::new(),
            action: Action::Theme(t.name),
        });
    }
    // In WrOS, leaving the writing app only ends the login: there is nothing to quit to.
    v.retain(|e| {
        (app.deck.quit_offered || e.action != Action::Quit)
            && app.unavailable_action(&e.action).is_none()
    });
    if app.desk_accepts_input() {
        for entry in &mut v {
            if matches!(
                entry.action,
                Action::NewScene
                    | Action::NewChapter
                    | Action::NewPart
                    | Action::NewFolder
                    | Action::FindInBook
                    | Action::Corkboard
            ) {
                entry.key.clear();
            }
        }
    }
    v
}

/// How well `query` matches `text`, or None if it doesn't. Each word of the
/// query must appear in order as a run of letters; matching at the start of a
/// word, matching consecutive letters and matching early all score higher.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let mut pos = 0usize;
    let mut total = 0i32;
    for word in query.to_lowercase().split_whitespace() {
        let word: Vec<char> = word.chars().collect();
        let mut best: Option<(i32, usize)> = None;
        // Try every place this word could start, keep the best.
        for start in pos..text.len() {
            if text[start] != word[0] {
                continue;
            }
            let mut ti = start;
            let mut s = 0i32;
            let mut last = None;
            let mut ok = true;
            for &wc in &word {
                while ti < text.len() && text[ti] != wc {
                    ti += 1;
                }
                if ti >= text.len() {
                    ok = false;
                    break;
                }
                let at_word_start = ti == 0 || !text[ti - 1].is_alphanumeric();
                s += if at_word_start { 12 } else { 1 };
                if last.is_some_and(|l: usize| l + 1 == ti) {
                    s += 8;
                }
                last = Some(ti);
                ti += 1;
            }
            if !ok {
                break;
            }
            s -= (start as i32) / 4;
            if best.is_none_or(|(b, _)| s > b) {
                best = Some((s, ti));
            }
        }
        let (s, end) = best?;
        total += s;
        pos = end;
    }
    Some(total)
}

/// The entries matching `query`, best first. An empty query keeps the
/// natural order.
pub fn filter(all: &[Entry], query: &str) -> Vec<Entry> {
    if query.trim().is_empty() {
        return all
            .iter()
            .filter(|e| {
                !matches!(
                    e.action,
                    Action::Open(_) | Action::Theme(_) | Action::HelpTopic(_)
                )
            })
            .cloned()
            .collect();
    }
    let mut scored: Vec<(i32, usize, &Entry)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            // The name matters most; where it lives can still find it, read
            // either way round ("gravel chapter two", "chapter two gravel").
            let name = score(query, &e.label);
            let after = score(query, &format!("{} {}", e.label, e.detail)).map(|s| s - 20);
            let before = score(query, &format!("{} {}", e.detail, e.label)).map(|s| s - 20);
            // A help topic gives way to what it explains: "sprint" starts
            // one, "help sprint" reads about it.
            let help = if matches!(e.action, Action::HelpTopic(_)) {
                30
            } else {
                0
            };
            name.max(after).max(before).map(|s| (s - help, i, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, e)| e.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(label: &str, action: Action) -> Entry {
        Entry::new(label, "", action)
    }

    #[test]
    fn a_few_letters_of_each_word_find_it() {
        assert!(score("new ch", "New chapter").is_some());
        assert!(score("nch", "New chapter").is_some());
        assert!(
            score("chapter new", "New chapter").is_none(),
            "words keep their order"
        );
        assert!(score("xyz", "New chapter").is_none());
    }

    #[test]
    fn word_starts_beat_letters_buried_in_the_middle() {
        let all = vec![
            e("Music source", Action::MusicSource),
            e("New chapter", Action::NewChapter),
            e("Scene history", Action::History),
        ];
        let got = filter(&all, "new ch");
        assert_eq!(got[0].action, Action::NewChapter);
        let got = filter(&all, "hist");
        assert_eq!(got[0].action, Action::History);
    }

    #[test]
    fn a_scene_is_found_by_where_it_lives_too() {
        let mut gravel = e("Gravel", Action::Open("a.md".into()));
        gravel.detail = "scene · Act One › Chapter Two".into();
        let all = vec![e("Move up", Action::MoveUp), gravel];
        let got = filter(&all, "chapter two gravel");
        assert!(matches!(got[0].action, Action::Open(_)));
        assert_eq!(filter(&all, "gravel").len(), 1);
    }

    #[test]
    fn an_empty_query_lists_actions_not_every_scene() {
        let all = vec![
            e("Save now", Action::Save),
            e("Gravel", Action::Open("a.md".into())),
            e("Nord", Action::Theme("Nord".into())),
        ];
        let got = filter(&all, "  ");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].action, Action::Save);
    }

    #[test]
    fn rc36_cr250_082_placing_gates_incompatible_outline_actions_in_palette_and_dispatcher() {
        use crate::app::outline::{DeskView, OutlineAction};
        use grimoire_brain::model::{NodeId, Place};

        let dir = tempfile::TempDir::new().unwrap();
        grimoire_core::project::scaffold(dir.path()).unwrap();
        let project = grimoire_core::project::Project::load(dir.path()).unwrap();
        let mut app = crate::app::App::new(project).unwrap();
        app.commonplace
            .set_paths(dir.path().join("Commonplace"), dir.path().join("cache"));
        app.switch_desk_view(DeskView::Outline);
        let date = chrono::Local::now().date_naive();
        let today = NodeId::Today(date);
        {
            let store = app.outline_store_for_test().unwrap();
            store
                .create_note_with_text(
                    Place {
                        parent: Some(today),
                        after: None,
                    },
                    "Alpha",
                )
                .unwrap();
        }
        app.open_outline_for_date_for_test(date).unwrap();
        app.run_outline_action(OutlineAction::PlaceExisting);
        app.on_desk_key(ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Enter,
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
        assert!(
            app.msg.contains("Choose where"),
            "expected placing prompt, got: {}",
            app.msg
        );

        let during = entries(&app);
        for blocked in [
            OutlineAction::Locations,
            OutlineAction::RemovePlacement,
            OutlineAction::DeleteEverywhere,
        ] {
            assert!(
                !during.iter().any(|e| e.action == Action::Outline(blocked)),
                "palette must not offer {blocked:?} while placing"
            );
            app.run_outline_action(blocked);
            assert!(
                app.msg.contains("Finish or cancel placing"),
                "dispatcher must reject {blocked:?} while placing, got: {}",
                app.msg
            );
        }

        // Cancel placing with Esc and verify the three actions return.
        app.on_desk_key(ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Esc,
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
        let after = entries(&app);
        for allowed in [
            OutlineAction::Locations,
            OutlineAction::RemovePlacement,
            OutlineAction::DeleteEverywhere,
        ] {
            assert!(
                after.iter().any(|e| e.action == Action::Outline(allowed)),
                "palette must restore {allowed:?} after cancelling placement"
            );
        }
    }
}
