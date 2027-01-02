# Changelog

## Next release

- When two scenes use the same footnote label, each reference now points to the right note in a Markdown export.

- When you bring in a PDF, WrOS leaves out old details if it can’t read the ones that replaced them.

- Spellcheck remembers words you teach it or take back while the dictionary loads.
- Draft milestones can take up to 64 MB instead of 1 MB, so a long novel can have more than two. If you go back to RC36, it can't open milestones over 1 MB, or ones you keep of text with a `•` list or a centred line. Your files stay as they are.
- If WrOS can't move a project's own Git history out of its folder, the project keeps the timeline it had.
- Revision notes open in a project with more than 1 MB of scene variants. Before, WrOS couldn't read them.
- Take recovered words out of the Trash and WrOS asks what to do with them. Before, you saw them only the next time you opened the project.
- When WrOS sees a scene disappear, a new scene with the same name no longer inherits its undo. WrOS also tries to keep a copy before saving your first changes.
- Chapter and part titles keep punctuation and emoji, just like scene titles.
- With formatting shown, paste `# A heading`, `- an item` or `> a quotation` on an empty line to give it that form. It works for one line as well as several.
- Replacing a name keeps a raised apostrophe like ʼ.
- At sign-in, a key or accent still waiting from one question no longer slips into the next answer.
- Signing in again right after you sign out no longer gets stuck while the sound shuts down.
- A note taken out of the Trash goes back to its notebook section, even if the whole section was deleted. If a name there differs only in capitals or accents, the note gets a number.
- A new chapter beside scenes that are in no chapter goes into your project. Before, it could land outside it, where the outline doesn't show it.
- A chapter in a part can have a name that begins with *Part*, like *Part of the Family*, and still take its first scene. Before, WrOS took it for a part and said it had no chapters yet.
- If the power went while a file in the library was moving, the library could refuse to open after the restart. It opens now and finishes the move.
- On the graphical desk, a keyboard layout you try in *Settings* works at once. Before, the keys changed only at your next sign-in.
- Delete the scene you have open, and *Edit › Undo* brings it back, just like `Ctrl-Z`. Before, it asked you to open a scene first.
- Replace a word in the whole project, delete a scene or chapter and undo both: the old word comes back everywhere. Before, a scene that had been in the Trash could keep the new one.
- After you add, move or delete something in the outline, `Ctrl-Z` in the open scene takes back your last words at once. Before, the first press could do nothing.
- If *Project Format* changes in another program while you write in it, your version stands right under it in the outline, and *Settle conflicts…* lists it. Before, WrOS kept your words in a file but never showed it.
- You can add a footnote to a line that starts with a private note. The check before an export looks at such a line too, for links that lead nowhere, missing footnotes and TKs. Before, WrOS took the line for code.
- You can delete a project you have written in from the list of projects. Before, WrOS took its history for another project inside it and left it alone.
- You can't delete a project any more while its last Google Drive sync is still running. WrOS asks you to wait.
- In Outline, *Edit › Undo* takes back your last change to the list, just like `Ctrl-Z`. Before, it asked you to open a note first.
- If another program changes a scene right before you press `Ctrl-Z`, WrOS tells you that the change is still there. Before, it said "undid".
- Empty headings no longer add scene breaks to an export.
- In a scene with a footnote, Word and the EPUB print stars that are words, as in `f*ck` or `3*4 feet`. Before, they could vanish and put the words between them in italics. The Markdown copy keeps them as words too.
- A heading that ends in a number sign, like *Apartment #*, keeps it when you export.
- Undoing a replaced word works in a scene that begins with an empty line. Before, WrOS said that the scene had changed since.
- Cut the end of a long scene and you see the text above it, not an empty page.
- A file you name like *Letter (from Dad)* now goes to Google Drive and into your project's history too. *Letter (from Ada, June 1944)* isn't taken for a second version of *Letter* any more.
- A new scene or a moved outline section never writes over what another program saved at the same moment.
- If another program changed a scene and your words went beside it, `Ctrl-S` and opening the scene say so.
  Before, `Ctrl-S` said "saved".
- A project whose folder ends in a quote mark opens again the next time. A title with quote marks shows them
  in the list of projects.
- If the power goes while a scratchpad note becomes a scene, or while a Story Spark is saved, you can do it again.

- Moving a scene still counts when revision notes need reconnecting. WrOS tells you.
- Read aloud keeps a name like J. Smith at the start of a sentence in one piece, also when part of it is a link or bold.
- WrOS asks about a note you're still writing on a PDF or an EPUB before it quits, shuts down or opens
  another project. Before, the note was gone. If the window closes, WrOS offers its words the next time.
- When the laptop locks or sleeps with an unsaved note open, WrOS keeps a copy of it. If the battery runs flat, WrOS
  offers the words the next time you open the project. Before, they were gone.
- Changing Jellyfin or Plex tracks keeps music paused.
- Percent signs in inline code stay as written. They can't hide a private note's warning.
- Fixing a name keeps its possessive ending.
- If a file gets in the way while an outline move is being undone, WrOS keeps both files and says
  where to find them.
- A scene or note that moves keeps its history and its pins, however it moves and even if the power
  goes halfway. Renaming a note leaves the history of a folder with the same name alone.
- Two windows rearranging the same project each wait their turn. Each move keeps the right scene.
- WrOS leaves a linked scene in place if a move would point it at different words.
- Notebook links can use titles and aliases that end in `.md`. Alias lists keep their remarks and
  save names like `24` as text.
- Project settings can start with a Unicode byte order mark. You can still save your byline,
  paper details and outline tag.
- Importing a Word draft keeps its symbols and list numbers, including in headings.
- Importing a Markdown draft keeps the lines in a block of code together. Its footnotes go with the
  scenes that have their marks. A synopsis at the top of the draft goes to Notes.
- If a reload finds a scene file WrOS can't read, it keeps your unsaved words for recovery.
- If your project folder goes away, try the rename, move or delete again once it returns.
- The installed license page tells you where to find the notices and which
  files are only in the source tree.

- **Formatting shows while you type.** Italics are italic, bold is bold and a heading looks like one.
  The stars and signs are out of sight, and a citation reads *(Rao 42)*. To see the signs as before,
  set *Settings › Writing › Editor › Formatting while typing* to *signs*. Nothing changes in your
  files.
- **Headings, lists, quotations and alignment** are in *Edit › Format ›* and `Ctrl-K`. `Shift-Enter`
  goes on in a new line of the same paragraph. RC36 opens these, but prints the signs for alignment
  and for a new line as they are in the file. Word, EPUB, paperback, Markdown and MLA exports all
  have them. In an MLA paper each line is a paragraph now, as on the page.
- **Numbered lists start at 1** and count on past paragraphs, pictures and quotations. A heading
  or scene break starts the count afresh. Dates like *24. December* stay as written unless they
  continue the list. Removing an item counts the rest again.
- **PDFs need nothing installed.** The manuscript's PDF and the paperback's are made by Typst, which
  is part of WrOS, instead of LibreOffice. They can look slightly different from before: lines and
  pages may break elsewhere. If the paperback's font is missing, WrOS tells you which font
  it used instead.
- **Write on the page.** *View › Writing view › Page* (`Ctrl-P`) shows the chapter as it will print,
  and you type, click, select and undo right on it. *Page beside* (`Ctrl-Alt-P`) puts it next to the
  text, where it follows you. A table or a formula can't be changed there: `Enter` opens it in the
  source. The page needs the desk. The text console has text only.
- **Pictures in a scene.** *Edit › Format › Insert picture…* puts a JPEG or a PNG after the
  paragraph you're in, with words under it. You see it while you write on the desk, and every export prints it: Word,
  PDF, MLA paper, paperback and EPUB. Markdown keeps the line that names the file. A line that names
  a picture used to print as it was typed, and does so in RC36.
- **Two new choices for writing**, in *Settings › Writing › Editor*. *Headings while typing* can be
  bold as now, in big letters or in the book's font. *Outline while writing* can put the outline away
  while you write, so the chapter has the screen, with a line above it that says where you are.
- **The source of a scene**, as Typst, is in *View › Writing view ›*. It's the same text with the
  same Undo, in colour, and it says which line can't be read. *Open a scene beside…* and *Choose
  second document…* moved into that group too.
- **A note's details stand beside the outline.** In Outline, `i` opens them at the right: fields and
  tags, links, backlinks and the other places the note sits. The list doesn't move, and the details
  follow you from note to note. Press the number before a link to open it, or click it. On a small
  window they take the list's place, as before.
- **The corkboard is new.** It has the whole screen, room for three lines about what happens on each
  card, and a bar for the scene's word target. The names of who tells each scene are along the top:
  click one, or press `p`, to light that person's scenes. `[` and `]` also turn to the whole project
  on one board. `i` opens a scene's details. Cards take clicks, and `Ctrl-Z` takes back what you
  wrote on one or did to it.
- **Scene details** says what each row is for, and works with the mouse. A title page or a dedication
  has its own: whether it goes into the finished book.
- **Writing sessions bring a scene back.** Open a session, then a scene in it: `Enter` brings it back
  as it was then, `b` as it was before. WrOS finds the scene if you've renamed or moved it since,
  and puts it back if it's gone. The words you have now go into its history first.
- **Exporting has new boxes.** *Export for readers* shows what to make, what goes in and how it looks
  on one page, and `t` goes to the TKs that are left. The paperback's look and the ebook's cover,
  description and ISBN have boxes of their own, so you no longer need to edit `project.toml` for
  them. They are in the export box, in *Settings › Writing › Manuscript* and in `Ctrl-K`. RC36 reads
  what they save.
- **A welcome page** greets you the first time WrOS starts, with a few ways to begin. A project is
  ready behind it as before, and any key but `↑`, `↓`, `Enter` and `F1` goes straight through. `F1` opens the help. *Welcome
  page* in `Ctrl-K` brings it back. On a USB stick it comes after the question about installing.
- **New project** is one box: a name, the shape it starts in and what its big pieces are called,
  with the outline you'll get drawn beside them. There are four new shapes: **Poetry**, **Memoir**,
  **Non-fiction** and **Article**. `←` `→` change the shape now, where `Tab` did before. An empty
  name starts *Untitled*. RC36 opens projects of the new shapes, but calls a new poem a chapter.
- **Goals can have a date.** *Goals…* takes a day you'd like to be done by, written the way you'd
  say it (`March 1`, `12 weeks`), and works out the words a day from it. RC36 ignores the date and
  keeps it in the file. *Progress…* shows this week, roughly when you'll be done, and how long each
  chapter is beside the others.
- `Ctrl-Z` takes back a change made in *Scene details*, too.
- **WrOS now builds on Grimoire 0.10.1.** Its look, menu and keys stay as they were. These are the
  fixes you may notice.

  Your words:
  - If a project's drive is pulled out or its folder is moved while it's open, the project stays on
    the screen and you can keep writing. What you write is kept on the laptop, saved once the folder
    is back, or offered when you open the project again.
  - If another program saves your project settings or an export at the same moment,
    WrOS keeps that change and tells you to try again.
  - An export you or an editor has written in is no longer replaced. The next export puts it aside
    under a new name, and says where it is.
  - Export checks all your chapters before it numbers them, even when you choose just one part.
  - If only Word can read part of a draft, WrOS tells you instead of leaving those words out.
  - When you bring in a Word file, chapter numbers can carry on across parts. An ornament
    alone in a heading still separates scenes.
  - Read aloud keeps pairs of initials together and leaves closing quotes with their sentence.
  - WrOS checks that your writing activity is saved before it installs an update.
  - A sample export no longer replaces the whole book's EPUB and Markdown files.
  - If WrOS can't keep a safe copy of unsaved words, it says so and stays open. Before, it could say
    they were safe.
  - Settling a conflict asks again if either version changed while you were choosing. That goes
    for a missing scene that turns up again, too.
  - Replacing across the project says how many scenes were saved and how many weren't. So does
    fixing links after a rename.
  - WrOS notices when another program replaces a scene and keeps its size and date.
  - If another program empties a scene you have open, your words stay on the page.
  - Scene history works on USB sticks, and says when it can't keep an earlier version.
  - Private files stay private when they're saved.

  In exports and the outline:
  - A scene that starts with a `---` line shows and exports all its words.
  - `compile: false # not yet` leaves a scene out, as it should.
  - `[[Links]]` print as their words, without brackets or paths, and are read aloud that way too.
  - Gaps between the verses of a quoted poem stay.
  - Files without numbers sort 1, 2, 10. If your project has some, look at the order before you
    export.
  - *Letter 2* beside *Letter* is a scene of its own, not a sync copy.
  - Titles keep `:`, `?` and a leading number, like *24 Hours Later* or *0.5 Miles*.
  - A scene in an old text encoding is named instead of being exported with damaged letters.

  Bringing in a draft:
  - Word endnotes come in as footnotes, and comments as notes to yourself. Text boxes and moved text
    come in once. A missing footnote no longer refuses the whole draft.
  - A Word title styled as Heading 9 no longer hides chapters named in plain text.
  - A footnote on a typed chapter heading stands under it, and not in the chapter's name.
  - A draft that stops halfway leaves nothing that looks like a finished project.

  Smaller things:
  - Author details keep every line of an address and of an agent.
  - Lines pasted into a box stay apart.
  - Search finds straight and curly quotes alike, and *Don* no longer counts as a word in *Don't*.
  - Replacing a word everywhere is quicker when it comes up often in one long paragraph.
  - Pause and Next answer at once while a track from Jellyfin or Plex is still downloading.
  - Reading aloud no longer runs a whole page of Chinese or Japanese together as one sentence, or
    stops at the initials in *J. R. Finch*.
  - When WrOS can't read the latest details in a PDF, it leaves them blank instead of showing old ones.
  - If a save fails while you merge a conflict, you can try the last choice again.
  - `grimoire export --pdf` fails when no PDF was made.

  If you go back to rc36, it doesn't know about words kept while a project was away. They wait on
  the laptop until you're on this version again.
- **Projects have a new format.** Your scenes and notes are still ordinary files in an ordinary
  folder. Behind them, WrOS now keeps one book file that knows each chapter and paragraph. It also
  keeps a plain Typst copy of every chapter, so your words can be read without WrOS. Change one of
  those copies in another program and WrOS asks before it takes the change in. Your dictionary,
  pins and settings stay as they are when it does. Google Drive sync and the
  project's history leave out the book file and the copies, because they have your scenes and
  notes already. When you import a project from Drive, WrOS makes them again. The complete copy on
  Google Drive, if you turn it on, has the book file too.

  New projects start this way. An older one moves when you say so, from *Project › This project ›
  Where this project is kept…*. WrOS makes a new project beside the old one, compares every word,
  and leaves the old one as it was. Move each project once, on one laptop. The old one stops
  syncing with Google Drive.

  If you go back to RC36, it opens a new project and shows your scenes and notes, but it doesn't
  know the book file or the plain copies. What you write there is taken in when you're back on RC37.

  If a newer WrOS saved the book file, an older one from RC37 on leaves it alone and asks you to
  update. What you write meanwhile is saved in the project's folder.
- **You can make a project forget its past.** *Project › This project › Forget history…* clears old
  versions here and keeps every word the project says now. Keep project sync on until Drive
  confirms the cleanup. If sync is off, WrOS waits until you turn it back on. WrOS lists what goes
  and what stays, and you type the folder's name to say yes. Encrypted backups keep the old words.
- **WrOS can keep a copy of your projects and Commonplace on Google Drive.** It includes each
  project in the new format with its dated scene copies, and all of Commonplace with its
  books, PDFs and recordings. Bringing back a complete copy does not restore the timeline.
  Only project sync sends the timeline to Drive. Projects in the old format stay out until you move them to the new one.
  A project outside your Documents folder joins when you open it.
  Turn it on in Settings › Backups and accounts › Backups. WrOS checks for changes every ten
  minutes. When you quit or shut down, it tries for up to three minutes to send your last changes.
  Anything left waits for the next run. On another laptop, *Bring back from Google Drive* gets a
  project or Commonplace back, and never writes over anything that is there.

  This copy is **not encrypted**: whoever can open your Google account can read it. The encrypted
  backups work as before. RC36 leaves the copy on Drive alone, and doesn't bring it up to date.
- If you undo a change while Google Drive sync is waiting to start, WrOS gives your save
  time to go into history before it replaces the file.
- **The graphical desk has one set of bars.** The menu bar and the status bars run across the whole
  screen, however many views are open, and the tiles show which views you can see. A menu, a small
  panel or the search for a source opens over everything, so a narrow view no longer cuts it off.
- **Views can share a place, as tabs or as a stack.** Press Ctrl-Alt-T to change the views of a split
  to tabs, to a stack and back. If you go back to RC36, it shows only the view that was in front.
- **Help, the tutorial, Music and your pins can stay open beside the page.** Open them from
  *View › Open a view*. Each works as its box does and keeps its place while you write. With Help
  open there, F1 goes to it.
- **The second editor (F11) has a view of its own on the graphical desk,** and so do the project
  notes (*Outline beside Write*). They were squeezed into Write before. RC36 can't read a saved
  arrangement if the part it reads has a view it doesn't know. It opens Write alone and leaves
  the file.
- **Two screens.** Super+Ctrl+Tab takes the view you're in to your other screen. WrOS remembers an
  arrangement for each set of screens.
- **Four desks.** Super+Ctrl+Shift+2 takes the view you're in to a second desk. Super+Ctrl+1
  brings you back if desk 1 still has a view. If it's empty, Super+Ctrl+Shift+1 takes your view there.
  Each project remembers its desks. If RC36 can read an arrangement and saves it again, it forgets
  the tabs, extra desks and which view was on which screen.
- **The paperback sets quotes and dashes right in every scene.** A scene with a footnote kept them as
  you typed them.
- **The help covers every page of Settings:** when the lid closes, a nearly empty battery, your
  password, Wi-Fi at school, setting up backups and Drive sync, and installing an update. Press `F1`
  there.
- **The guide to backups is where the help says it is.** The help named a page that you couldn't open on
  the laptop. The documents for people who build WrOS no longer come with it.
- **Menus and pop-up boxes have no shadow any more.** The page around them stays as it is.
- **WrOS draws its writing screen one way now** (#270). The two test screens nobody was meant to
  write in are gone: the one that drew straight to the display, and the OpenGL window. The graphical
  desk and the plain console stay as they were. If your settings still name one of the old screens,
  WrOS opens the desk, or the console if the desk can't start.

- **A footnote in an essay's PDF starts on the page of its number** (#313). It could start at the
  foot of the page before, when the line with the number had just moved to the next one. A quotation
  with a long footnote could also lose the line where the page turns. Export the essay again to put
  it right: your project and the Word file were never touched by this.
- **The screen no longer turns blue at sign-in and after an unlock** (#196, #201). Clearing the
  window filled it with navy blue, and any part with nothing drawn on it stayed blue until
  something redrew it. It clears to black now. The colour changes in rc35 and rc36 weren't the
  cause.
- **WrOS tries to sync even with a box open when you close the terminal.** A box such as
  Settings could make WrOS skip that last try.
- **Letters typed just before a keyboard is unplugged stay.** On a slow moment, the last few could go
  missing when no other keyboard was connected.
- **Menus keep up with the pointer** (#297). WrOS redrew the screen after every small movement,
  so the highlight trailed behind on slower laptops. It now catches up with all the movements
  that are waiting, then redraws once.

- **WrOS says when the laptop didn't sleep** (#298). It stays on and locked, with your writing
  behind the lock, and you see a line about it after you unlock. While the lid is shut or the
  battery is nearly empty, it asks for sleep again every half minute. Before, a refused sleep
  closed the writing session, and one that failed later wasn't tried again.

- **Closing a terminal gives Drive sync time to finish** (#296). WrOS saves your words here
  and tries to sync in the background for up to ten minutes. If you're offline or time runs out,
  WrOS tries again when you next open the project.

- **The sign-in logo is the size it was meant to be** (#193). The lock screen has the same one now.
  Small screens keep the small row beside the clock.

- **You can type your password before the screen is back on.** Letters typed while the screen
  comes back on after a sleep no longer go missing (#315).

- **The time shows once at sign-in and on the lock screen.** The small grey time above the large one
  is gone.

- **Pins:** a pin you had set to show only on the old Dashboard now shows beside your writing. The
  Dashboard is gone, so those pins were only in the Pinboard.
- **Percent signs in a block of source hide nothing.** Between two lines of three backticks, `%%` is
  part of the source. Before, it could pair up with a note further down, and an export left out
  everything between the two.
- **Renaming is more careful.** If another program puts a file under the new name at the same moment,
  that file stays and WrOS says the name is taken. If a scene's conflict copy can't get the new
  name, WrOS tells you which one kept its old name.
- **A remark after a setting** in `settings.toml`, like `icons = true # for the desk`, no longer
  switches that setting back to its default.
- **Closing a project no longer waits for its turn at Google Drive** when Drive is still busy with
  the project's history. What wasn't sent goes the next time you open the project.
- **Reading EPUBs and PDFs:** a second paragraph in a list item or a quote lines up with the first
  even in a narrow pane (#234). An edited PDF shows its newest title and author (#246). If WrOS
  can't read the new details, it leaves the old ones out.
- **When you add a PDF**, WrOS skips titles and authors hidden in comments in the file. It no longer misses
  them in the few PDFs that write their lengths with a plus sign.
- **Your notes on a PDF stay safe.** If you edit a PDF just as LibreOffice finishes it,
  the next export keeps your changes in a separate file.
- **A finished PDF shows up with the right export.** If you tried to export again while it was
  still being made, it could turn up in the second list of results.
- **The prose dashboard** now counts a sentence that ends in a single letter followed by `?` or `!`.
  Voice comparisons still count sentences the way they did when you saved your profile.
- **Outline help** now gives the right key for note details. Press a small `i`.
- **The corkboard** no longer saves what you type on the wrong card if the scenes change order.
- **After an export**, you can scroll to see every file and message on a short screen.
- **Turning on writing sessions** waits until WrOS can save your changes.
- **Writing sessions** no longer show a file moved out of the draft as a new scene.
  If a version cannot be read, you stay in the list and see why.

## 0.1.0~rc36 · Books and PDFs beside your draft, and notes that connect

- EPUB point notes now record whether WrOS supplied the source line. Older versions show the source but treat a note typed exactly like that line as empty. Existing notes keep their previous interpretation.

- Restore earlier scenes into this project's history and Trash without replacing current text. A new-folder restore starts disconnected. Reconnect it in this version to protect newer Drive scenes. If the backup was made before Drive sync was on, WrOS takes the project's name on Drive, or that name with a number, like Project (2): the first that no WrOS project has used. If there's already an ordinary folder there, WrOS uses it, compares what's in it and keeps scenes that differ side by side. The copy isn't compared with the project's old folder. If you go back to rc35, it leaves a reconnected copy alone and says its sync link isn't valid. Drive sync for that copy works again on rc36. Don't switch sync off and on again for that copy in rc35. That makes a new link rc35 accepts, without the protection for newer Drive scenes.

- After Sleep, WrOS waits for your password before it says the session is unlocked or shows your writing again behind the lock screen.

- Scene history opens with a long scene's newest saved copies and reads older ones as you reach them, so opening it no longer loads years of copies at once. Nothing is removed.

- Choosing Decide later for recovered words now keeps them safe while you write. Before, the next save of that scene removed them. If you go back to rc35, it offers the same words as belonging to a scene that's gone, and can put them in the Trash.
- If another window closed badly and left recovered words for a scene, saving that scene no longer removes them. WrOS offers them the next time you open the project.

- If WrOS is cut off in the middle of a save, say by a power cut, it looks for what was left behind when you next open the project. That goes into the scene's history, or the Trash if the scene is gone, and WrOS tells you. If it can't be moved there yet, it stays where it is and WrOS tries again the next time.

- Lock now locks even if WrOS is busy with a system request, like downloading an update. Before, it said it was waiting and never locked. Closing the lid does the same if you've set it to lock.

- On the graphical desk, if you choose Sleep or close the lid while a backup or a system request is running, WrOS locks after about three seconds and sleeps when it's done. Before, the laptop stayed unlocked until then. The plain-text console still waits unlocked.

- Closing the lid of a laptop you've locked now puts it to sleep, if that's what the lid is set to. So does closing it again after it wakes, and a nearly empty battery. Before, it stayed awake until you unlocked it.

- If something in the Trash changes while WrOS is asking whether to delete it for good, WrOS keeps it and says so.

- If Drive sync and the editor save the same scene in the same instant, WrOS notices and keeps both versions. This needs a drive that can swap two files in one step, which WrOS's own can.

- Bringing in a draft refuses a Word or text file with more than 64 MB of text or 10,000 chapters or scenes, so a file built to be enormous can't use up the laptop's memory.

- Opening a project copy stops if a file inside is larger than the copy says, or if it holds over 100,000 files. Linking a phone gives each connection over Wi-Fi five seconds, so a slow or stuck one can't hold it up for long. Linking through Drive works either way.

- Drive sync stops before downloading if a project on Drive is over 5 GiB or wouldn't leave room on the laptop. Checking a Commonplace bundle refuses files that are the wrong size before reading them, and notes and history that look too big for the memory that's free. Attachments are read a piece at a time, so a large one is fine.

- A book with an editor and no author now shows its title when you tick **Author named in my sentence**. Before, the citation lost it.

- Pasting page numbers from two lines into a page box no longer joins them into one number. WrOS asks for one page or range. The quote box also shows a long page label in full before you press Enter.

- If a study card can't be saved, pressing Enter again works once the problem is gone.

- Markdown export leaves your last good export alone if its new folder is moved while it finishes, and keeps a file of yours that an interrupted export left in its folder.

- If something else is using the updater when a new version proves itself, WrOS now tries for up to half a minute to remove old versions. Before, it didn't wait, and they stayed until the next update.

- Study asks if today's date is right before it saves the first grade after a long gap. A card graded with the clock set years ahead stayed hidden until then.

- WrOS deletes an update's download once the new version has started properly, and clears older ones once the next has finished downloading. If there isn't room for both, the older one goes first. Going back doesn't use them.

- Commonplace gathers its saved edits into a checkpoint by itself once enough have built up and you've stopped writing for a while. This keeps the number of saved files down over the years. An encrypted backup still holds up to 5 GiB, notes and media together.

- WrOS refuses to start a project inside another one or delete a project containing another. Older nested projects can appear on the projects list.

- Drive sync checks the folder owner and checks again for phone edits before replacing or deleting files. An unreadable folder or oversized sync record stops sync, and interrupted conflicts stay protected.

- Commonplace checks that a bundle's Outline can be read before restoring it. If the restored copy is already in place when a final check fails, WrOS tells you which folder to inspect.

- Sticky-note pins (`pins.json`) now allow up to 64 MiB and drop the 256 card count cap. WrOS rc35 cannot open `pins.json` once it grows past rc35's 1 MiB or 256-card limits.

- WrOS warns you when it saves a keyboard layout for sign-in but cannot verify that disk unlock will use it.

- Backup retries protect the last verified copy, and large verified Commonplace backups restore at the record limit. Library Drop checks Drive copies before filing them, restarts changed listings and reports when to reconnect.

- Scratchpad (`workflow.json`) now allows up to 64 MiB and drops the 256 note count cap. WrOS rc35 cannot open `workflow.json` once it grows past rc35's 1 MiB or 256-note limits.

- Captured quotes stay out of Study after Outline edits. Saving an EPUB capture again restores a missing Library link. WrOS asks you to choose again if a card's position or saved version has changed.

- Story Spark (`spark/state.json`) now allows up to 64 MiB, drops the 256 export receipt count cap, and checks both the Save and Scene targets before starting a scene export. WrOS rc35 cannot open `spark/state.json` once it grows past rc35's 1 MiB or 256-receipt limits.

- USB rescue refuses ambiguous disks, checks the boot partition before going back, and warns if it cannot lock the disk again.

- Productivity settings (`productivity.json`) now allow up to 64 MiB and no longer cap sprint history at 128 or prior calendars at 120. WrOS rc35 cannot open `productivity.json` once it grows past rc35's 1 MiB, 128-sprint, or 120-calendar limits.

- WrOS stops opening or exporting Commonplace when it cannot verify the saves needed to recover a checkpoint. This keeps missing notes from passing unnoticed into a new backup.

- Commonplace Markdown exports show the source of PDF and EPUB quotes without repeating the quote or printing the internal record. WrOS checks the destination again before writing.

- Scene variants (`variants.json`) now allow up to 64 MiB instead of 1 MiB so restores stay available as versions accumulate. WrOS rc35 cannot open `variants.json` once it grows past rc35's 1 MiB limit.

- Installation uses the selected keyboard layout for password entry and asks again if you choose the reserved login name `wros-keys`.

- Commonplace bundle exports leave a newly occupied destination alone and say when a published copy still needs checking.

- Old productivity ledger parts from before today fold together automatically past 1,024 files or 8 MiB while archiving the originals beside the ledger in `.grimoire/writingdeck/ledger-archive/`. WrOS rc35 still reads a folded ledger, except while a fold is half done (a rollback at that exact moment can show smaller totals until rc36 finishes the fold). Only one copy of WrOS folds at a time, a fold that can't finish keeps every file and says the ledger is incomplete, and `grimoire wros check-config PROJECT` only reads the ledger. Close rc35 before you open the same project in rc36: running both at once isn't supported, because an rc35 save that lands during a fold can be counted twice or left out of the totals.

- After sign-in, WrOS retries a busy startup check so a working update can be confirmed offline.

- A word sprint keeps the words you wrote while history was catching up, even if WrOS closes before it can count them. It counts the edits saved by the sprint window the next time history is complete. Edits saved by another window do not add to that recovered count. If settings cannot be saved, rc36 can leave an empty marker in `.grimoire/writingdeck/` named `interrupted-sprint-v1-…` to flag the affected interval. If only part of the edit ledger saves, retry in the same window. Closing before the retry succeeds can leave the sprint incomplete even if the saved words reached the target. Before going back to rc35, close other windows and reopen the project in rc36 with complete history. In Sprints, pause a running timer with `p` or stop it with `x`. If the save fails, stay on rc36. Restore write access if needed and press `r` to reload. Reloading does not repeat a refused command. Check the current timer. If it is still running, press `p` to pause or `x` to stop again. Pressing `p` on a paused timer resumes it. Confirm the timer is paused or finished and the save succeeded before closing rc36 normally. Just before going back to rc35, check the project's saved `.grimoire/writingdeck/productivity.json`. Stay on rc36 if you can't check it or if it still contains `held_unsettled` or `held_gain`. rc35 can't open `productivity.json` while a sprint checkpoint is pending.

- Going back to rc35 after this release saved bigger files: rc35 can't read productivity settings over 1 MiB, more than 256 pins, or more than 256 Scratchpad notes. Those files stay as they are, and rc36 opens them again.

- Read PDFs offline, zoom in on the original page or fit the words beside
  your draft. Find a passage, bookmark it, save a highlight or note to Brain,
  or quote and cite it in Write. Review PDFs, audio and EPUBs from Library
  Drop on this laptop or Drive. Check details before filing a local copy.
  Going back to rc35 keeps attachment bytes and ordinary note text. It
  cannot open PDF pages or interpret the source record at the end of a
  PDF note. Leave that record in place to reopen the source in rc36.

- Give an Outline note more than one place. Place an existing note somewhere
  else, see every place it sits with `I`, take it out of one place with
  `Delete`, or delete it everywhere with `Shift-Delete`. Notes with no place
  wait in **Unfiled**, and `Ctrl-Z` puts the last change back. Tab, Shift-Tab
  and Shift-Up or Shift-Down still indent and reorder. Going back to rc35
  keeps your notes and their words in the same order. A note you placed a
  second time shows only in its first place there.

- Connect Outline notes and give them structure. `C` lists a note's links and
  relationships both ways, and **Add relationship…** records how two notes
  relate, like *supports*, with a reason. **Add type…** and **Types and
  fields** give a note types and fields; **Incomplete items** finds notes
  still missing an essential value, and **Conflicts** picks between values two
  devices changed at once. Limiting a field to permitted values shows every
  note it touches first and keeps values that don't fit. **Edit query…** runs
  a query that joins fields and relationships, and `Esc` stops it with its
  words kept. Going back to rc35 keeps your notes, their words and their old
  links. It doesn't show relationships, types or fields made here, and it
  leaves them in place for rc36.

- Save an EPUB highlight or a note about your place to Brain from Ctrl-K.
  In Outline, Shift-O opens the saved passage again at any pane size. If
  the words fit more than one place or the EPUB is a different file, WrOS
  shows the saved quote and lets you choose a new target. It never moves
  the note on its own. Older releases show these notes as ordinary text
  with a source record at the end. Leave that record in place.

- See your EPUB highlights and notes in the book. Saved words are
  underlined with a bar in the margin, on the text console too. Press `m`
  for **Brain marks**, and `o` to open a mark's note in Outline. Deleting
  the note hides its mark, and restoring it brings the mark back. A mark
  whose words no longer fit exactly one place is left unmarked, and the
  list shows its saved quote. In Outline, Shift-E edits an EPUB note's
  labels without moving it, and Shift-R opens the passage to choose a new
  target, kept only when you press Enter. A selection that can't be saved
  is refused. Nothing changes in the saved record, so rc35 reads it as
  before.

- A quote saved from a PDF never makes study cards, even when it looks like
  card syntax, as for EPUB.

- Add the **Daylight Slate** day theme in *Settings › Look and keyboard › Look › Themes…* (`F9`) while keeping start-up, sign-in and the lock screen dark, and brighten Lost Forest's dim colour to `#7c9980` for WCAG AA contrast.

- The Foot writing session is dropped; writers whose saved session was `foot`
  start on the graphical desk at the next sign-in, while the text console
  stays available as a fallback.

- Open and read long EPUB sections on the HP Stream. End goes to the last
  screen of the current section even if the pane resizes during the jump.
  Scroll and selection keys apply in order as text loads, and closing during a
  load keeps the last visible reading place.

- Add DRM-free EPUBs to Commonplace from the laptop, USB, or the `WrOS` folder
  in Google Drive. The edition keeps the original filename, and Commonplace
  files a checked copy under `Books` by author and title. Corrections update the
  filename and duplicate imports can share a copy. Go back to rc35 can still
  list and back up the attachments.
- Recover interrupted EPUB filing without disturbing files that took a proposed
  name. Repair uses the saved filename when it is free. Adding the same EPUB
  to its own edition opens it. Blank reflowable files are refused, and blank
  fixed-layout pages still open.
  If an EPUB, PDF or audio rename is cut short, or opening an EPUB is
  interrupted while WrOS restores its readable name, make
  sure the Library opens successfully in rc36 before going back. An unfinished
  move can prevent older versions from opening the Library. rc36 finishes or
  undoes the move when it opens.
- Read EPUBs offline in read. Jump from Contents, search the book, follow
  footnotes, and save named bookmarks. Last place and bookmarks stay on the
  laptop. The text console shows captions and image descriptions. Older EPUB 2
  books with HTML character names open.
- Keep Contents open during resize and keep the EPUB open if closing fails to
  save a bookmark. Find handles full Unicode case folding, including Greek
  final sigma.
- See EPUB pictures on the graphical desk as you scroll. A fixed page made
  of one picture fits the pane. Other fixed pages show their text in reading
  order with a notice about the layout.
- Select a passage in an open EPUB and press `q` (or choose **Quote into
  draft…** from **View**) to preview the exact words, edition source, inline or
  block quote style, and suggested printed page or chapter locator, then insert
  the quote and citation into Write as one Undo step. Selections stay in place
  when the reader is resized, including in long sections. The preview waits for
  selection moves and preserves spaces between words in preformatted passages,
  but leaves out indentation. If the draft changes on
  disk while the source is saved, WrOS keeps the selection so you can retry.
  Move the Write cursor outside private notes before quoting. Close any
  unmatched `%%` if a chapter locator is refused.
  The highlight includes both ends of the quote. Confirming from expanded read
  takes you to expanded Write.
- MLA 9 Word and PDF exports can use a chapter or a literal printed page
  label from a citation's private note. Rc35 still reads the ordinary
  citation and Works Cited. Export checks the public text for citations after
  removing private notes in one pass.
- Arrange up to four views (Write, read, Outline and Study) on the graphical
  desk, side by side or stacked up to one nesting level deep. Move focus with
  Ctrl-Alt-Arrows or Ctrl-Alt-Tab. Move dividers with Ctrl-Alt-Shift-Arrows
  or drag the divider when exactly two views are open. Swap in layout order
  with Ctrl-Alt-S, equalise with Ctrl-Alt-E, and expand
  or restore the layout with Ctrl-D. Your own shortcuts take precedence
  over Ctrl-Alt-E and Ctrl-Alt-S. Both commands stay in the View menu. Moving a divider
  keeps the other dividers in place and stops when the tiles run out of room.
  Clicking a divider grip leaves it in place, including on an older split.
  A narrow view pauses editing and offers Ctrl-D for room. Esc closes a box
  that needs more room.
- Each project remembers its graphical desk layout per screen setup under
  `desk-layouts/`. It loads the layout for the connected screens and
  migrates earlier two-view pairs when the new record is missing, after
  their first successful restore.
  Closing down to one view remembers the view that stayed open. If the close
  fails, WrOS tries to restore the previous arrangement. When the
  layout file fills up, WrOS makes room by dropping layouts it saved least
  recently.
  Going back to rc35 ignores the new layout file cleanly.
- Group the graphical desk's View menu rows into two submenus — **Open a view**
  and **Arrange views** — so View stays within its twelve-row cap with up to
  four views open, while directional focus and divider moves stay on their keys
  and in Find anything (`Ctrl-K`).
- Follow the visible tiles when moving focus with Ctrl-Alt-Arrows. View offers
  split directions that fit. A view switch, click or key that moves focus
  cancels a split that is still checking the screens. Close requests
  for several opening views are handled together once the tiles appear.
  Two quick Ctrl-Alt-Tab presses advance two views, and closing a blank
  window while a view opens closes the opening view. If Study can't open
  from a saved layout, the current view stays open.
- Remember the open EPUB per screen setup, including when read is the only
  saved view. Opening or closing a book keeps that view in place. Closing
  the book with Esc keeps it closed even if WrOS has to bring back the pair.
  Closing the book or the read view keeps your reading place.
  WrOS rechecks the connected screens and retries a failed EPUB layout save
  without rearranging the desk.
- Keep a newly connected screen's layout if a queued close came from another
  setup or a queued split's source view is missing. Try the edit again from
  the connected desk. Existing tiles keep their views while new ones open.
- Ask you to retry a layout edit such as Equalise if the connected screens
  change while WrOS applies it.
- Keep reader boxes, EPUB file choices, repair prompts, import reviews and
  corrections open through screen changes. Retry the screen check if it
  fails after the box closes. If the
  original screens are back, remember any divider changes already applied.
- Find *The graphical desk* in help by searching for *side-by-side views*.
- Widen a narrow tile with Ctrl-D before pressing F1 for help. Widening a
  tile with a box open keeps the insertion point. Writing time pauses when
  a narrow Write tile loses focus.
- Keep the keyboard with an open box when you click another view. The text
  console shows one view and leaves out the graphical desk commands.
- Open a split beside the view on screen and keep its keyboard focus.
  When a split cannot open, WrOS
  tries the last arrangement it applied. If that also fails, one view stays
  open. Closing a catalogue search gives
  the other views their controls back.
  Typewriter scrolling works when Write fills the screen from a multi-view desk.

- WrOS downloads update files in parallel and shows when it is checking files,
  unpacking the update, preparing firmware, or setting up the boot entry (#198).
- Update downloads retry when the update server's address temporarily fails to resolve.
- Switching projects, closing the window or quitting now gives Google Drive a
  second pass if one was already in progress, so it picks up the words you just
  saved (#204).
- WrOS moves to NixOS 26.11, which is supported until mid-2027.
- The WrOS logo still appears before the disk password screen on the new base.
- The native start screen stays visible as WrOS starts from the unlocked disk.
- WrOS brings newer Linux and device firmware. The update also includes a
  YouTube playback fix for a change on YouTube's side.
- The graphical desk corrects the shapes of nine Chinese characters.
- Sign-in shows the W r O S tiles as a light row of outlines in your theme's colours (#193).
- Works Cited sorts entries by locale and uses three hyphens (`---.`) for a
  repeated author, as MLA 9 does. Citations keep the title of a source with no
  author when you select **Author named in my sentence**.
- Grammar checks catch more, with fewer false alarms. Rules you switched off
  stay off. Live grammar checks ask for permission again after this update.
- Study uses FSRS-7. Due dates may change when you update. If you go back to
  rc35, it recalculates them from your review history using its scheduler.
- The graphical start screen shows four bars beneath W r O S. A short block
  moves in the step under way. All four bars are full when WrOS opens sign-in.
  Its words are in Unifont, like the rest of WrOS (#194).
- **Power › Lock** restores the WrOS logo, clock and password box in your
  theme. The status line shows the active keyboard layout and Caps Lock.
  WrOS covers newly connected displays while locked. If the form fails three
  times, WrOS returns to sign-in to reopen your saved work (#200).
- You can lock again in the same writing session and keep typing your password
  in your chosen layout. Hold Backspace or Delete to erase, or press Esc or
  Ctrl+U to clear the box. If a large external display stays blank while
  locked, you can still unlock from the laptop screen.
- WrOS keeps your writing session open if you ask to lock just as an idle lock
  finishes. When you choose Sleep, WrOS can recover from a slow-starting lock
  before requesting sleep. After Sleep you wake straight back on your writing,
  and both views of a pair answer their keys again.
- Unlocking returns the keyboard to the writing desk, even after a display
  change. Grimoire drops stray keys typed while the lock screen opens and
  keeps typing across paired views once the desk is back.
- You can unlock and return to the same page after WrOS restores a failed
  lock form.
- If the service watching the lock stops, WrOS keeps the desk covered and
  returns to sign-in. After waking, the lock accepts the first password keys
  typed after input is ready. When a display becomes too large for the form,
  WrOS can make room for a password box on another display.
- WrOS fixes a display problem that could leave a monitor dark when it was
  turned back on.
- Camera brightness starts working at once. WrOS gives wluma a starting
  brightness for a dark, dim, normal and bright room, and your own
  adjustments replace them. A fall to a dim level no longer jumps the screen
  to full brightness.
- The sign-in screen no longer turns blue at first. The console's Warm screen
  colour table was still applied at every start-up and after each writing
  session, before sign-in. It now applies only when you write on the text
  console. The sign-in screen also notes in the journal when it resets the
  colours (`wros-reset-gamma`).

**Please check on your laptop**

- In each project where you used live grammar checks, open **Tools › Writing
  checks…**, press `l`, and press `y` to turn them back on.
- Cold-start with Colemak. Try a wrong disk passphrase first and check that
  the bars are empty again at the prompt. Enter the right passphrase and look
  for the moving block and four full bars at **Opening sign-in**.
- On another start, press Esc at the disk prompt and unlock in plain text.
  Also try **WrOS (text start)** from the boot menu.
- On both of those starts, check that the words under W r O S are in the same
  blocky letters as the rest of WrOS, and easy to read.
- Lock in Colemak with Caps Lock on. Try a wrong password, then the right
  one. Check that the page stays covered until unlock and the desk takes the
  next key.
- With Night light on, plug in HDMI while locked, then close and open the lid.
  Check both displays and wake from guarded sleep.
- Add an EPUB from the laptop or a USB stick, and one from the WrOS folder
  in Google Drive. Check that Commonplace files each under `Books` by author
  and title. Open one in read, jump from Contents, search it, and save a
  bookmark.
- If you have an older EPUB that wouldn't open before, try it again.
- Select a passage and press `q`. Check the preview, insert the quote, and
  check that the quote and citation land in Write and Undo removes them.
- Open a PDF from the Library. Look at the original page, then the fitted
  words. Find a passage, save a highlight, and quote one into Write.
- Put a PDF or audio file in Library Drop, on the laptop or on Drive. Check the
  details WrOS suggests before you file it.
- In Outline, give a note a second place and press `I` to see both. Take one
  place away and check that the note stays in the other. Connect two notes with
  `C`, and add a type with a field.
- Export Commonplace as Markdown twice to the same folder. Check that
  `LATEST.txt` names the second one.
- Lock with **Power › Lock**, then close the lid. The laptop should sleep. Open
  it, don't unlock, and close it again. It should sleep again.
- Choose Sleep, wake it, and unlock. Your writing should show only after the
  password.
- Restart, sign in, and move the pointer straight away. If it is slow for the
  first few seconds, tell me how long (#192).
- rc35's own downloader fetches this update, so it can still stall. If it does,
  start it again and it carries on from what it has. The faster one (#198) does
  its first real run when you update from rc36.
- On the graphical desk, pair Write with read. Switch with Super+1 and
  Super+2, drag the divider, and press Ctrl-D to expand a view and bring the
  pair back.
- Record lock and unlock timings and memory against the HP Stream budgets.
  Try **Go back** to rc35 and check manual lock, idle lock and guarded sleep,
  and that your EPUB attachments still list.
- Turn on automatic brightness with the webcam. Cover the camera, then
  uncover it in a bright room. Check that the brightness follows within a
  few seconds, then dim it by hand once and check that WrOS keeps your level
  for that light. `~/.local/share/wluma/eDP-1-proxy.yaml` lists dark, dim,
  normal and bright, with the levels it has learned.
- Restart the laptop and watch the sign-in screen: it should show its normal
  colours from the first moment, and again after you sign out. If it is still
  blue at first, send `journalctl -b -u wros-display` and
  `journalctl -b -t wros-reset-gamma`. The first is empty on a normal start.


## 0.1.0~rc35 · Fixes from the rc34 trial

- The writing desk stays quick under sway and keeps taking keys after you
  lock and unlock (#199).
- The clock and the W r O S tiles are back on the bar (#197).
- Sign-in and the text console on tty2 use your saved keyboard layout, such
  as Colemak (#195).
- Night light puts the display's standard colours back when it stops, so
  sign-in and the next session no longer look blue (#201, #196).
- Automatic brightness follows what's on the screen without the camera. A
  brightness you set by hand becomes its new starting point. The camera is
  used only if you choose it (#202).
- Closing the graphical desk returns you to sign-in even if Night light
  takes too long to restore the display's standard colours.

**Please check on your laptop**

- Update from rc34, or from rc33 if that's what you booted. After the
  restart, sign in with Colemak and check tty2 (Ctrl-Alt-F2) types Colemak
  too.
- Write for a while, then lock and unlock. Check that typing stays quick and
  keys still work afterwards, and that the clock and tiles show on the bar.
- With Night light on, sign out and back in. Check that black stays black at
  sign-in and in the desk.
- Turn on automatic brightness without the camera. Open a bright page and a
  dark one and check that the brightness follows. Set it by hand with the
  keys and check that it stays near your choice.
- Try **Go back** to rc34.

## 0.1.0~rc34 · From startup to the writing desk

- WrOS has a new Plymouth start screen. Unlock the encrypted disk there, then
  sign in and write in the full-screen Wayland desk under sway. The live USB
  and its installer also use Wayland.
- **Power › Lock** hides the page behind a lock screen in your theme. Your
  chosen keyboard layout works at disk unlock, sign-in, the lock and the desk.
- **Night light** follows sunrise and sunset. Give **Day temperature** a
  warmer setting for warmth all day, including while locked. Optional
  automatic brightness starts off, and camera access has its own switch.
- The Wi-Fi, sound, battery and clock controls look like keycaps you can
  click. The clock opens the date and calendar. The W r O S tiles pick up
  your theme's colours (#184).
- While WrOS starts, the start screen shows the W r O S tiles in your
  theme's colours. A tile fills as each step finishes, and a short bar under
  it fills while its step runs. Sign-in shows your logo in the same colours
  (#178).
- **Firmware for a new device** reads the packages it needs from your WrOS
  USB stick without mounting the stick (#185).
- The footnote switch in *Tools › Progress › Edits…* now follows through to
  today's words and the daily writing record.
- Choose **Console session** at sign-in for the text desk, or **WrOS (text
  start)** at boot. The text desk also opens if the graphical desk fails
  to start.
- If applying an update fails, WrOS carries on into the current version.
  **Go back** keeps each version with its own firmware.

**Please check on your laptop**

- On installed rc34, try a cold start and a restart. Try QWERTY and Colemak,
  a wrong disk password followed by the right one, Esc to the text prompt,
  and **WrOS (text start)**. Note timings and any flashes.
- At sign-in, preview a layout and let it revert. Try **Console session** and
  the Power menu. Shut down and check the screen as it closes.
- Open a practice project. Try typing, scrolling, clicks, the Super shortcuts,
  Esc and F10, and the media and brightness keys. Note typing delay and
  memory at rest and during use.
- Lock from Power. Check the colours, layout indicator and hidden page.
  Close and open the lid, then check the lock before unlocking. Leave it
  idle and check that the display goes off and wakes to the lock screen.
- Try a warmer **Day temperature**. Check preview and revert, then check the
  warmth while locked, after a lid wake and after reconnecting HDMI. Check
  that automatic brightness starts off and the brightness keys still work.
- In a practice account, check that one failed graphical start opens the
  text desk and two keep it there. Check your draft, then turn the graphical
  session back on. Try offline and online updates and **Go back** to rc33.

## 0.1.0~rc33 · Firmware for your laptop

- WrOS picks the firmware your laptop needs when you install from a WrOS USB
  stick and checks again when you update. The stick carries the supported
  firmware for offline installs. The rc33 update includes the HP Stream 11's
  Wi-Fi, graphics and sound firmware for the move from rc32.
- **Go back** brings back the firmware saved with the previous version of WrOS.
- Plug in a new device and choose *Settings › Updates and recovery › Updates ›
  Firmware for a new device*. WrOS looks for matching firmware on the update
  site or on a WrOS USB stick when you're offline.

**Also in rc33**

- On WrOS's own screen the pointer moves a pixel at a time with your hand
  instead of jumping from cell to cell (#176).
- If an update's download stops partway, choose *Check for WrOS updates* again
  and it carries on where it stopped. Short drops are retried on their own
  (#179).
- *Power › Lock* locks straight away, and unlocking brings you back where you
  were (#181).
- The W r O S tiles and the ⏻ Power tile keep their pictures after you open
  another project (#182).
- The *Taught words* list explains how a word gets there when it's empty, and
  citations accept pages written with commas, like `12, 15`.

## 0.1.0~rc32 · Where your project is kept, a copy in one file, Grimoire 0.9

WrOS's writing app now includes Grimoire 0.8 and 0.9.

**Where your project is, and a copy as one file**

- *Project › This project › Where this project is kept…* shows the folder,
  how many files it has and their size, whether it's synced to Google Drive,
  and your last backup (or, without one, your last saved copy). `o` opens
  the folder, `s` saves a copy, and `m` moves a project from elsewhere into
  `Documents`.
- *Project › This project › Save a copy (one file)* makes a ZIP of the
  project, named for it and the day, in `Documents/Copies`. It never
  replaces an earlier copy. If an edit is still waiting to be saved, it asks
  you to wait a moment first.
- *Open a copy…* on the projects list opens a ZIP as a project of its own.
  The ZIP stays as it was, and nothing already there is touched.

**New in the editor and outline**

- A caret in every one-line box (names, synopsis, find and replace…):
  `←` `→` `Home` `End` and `Delete` work in them.
- Empty the Trash with `d` on the Trash itself, after one question. It
  deletes only what the question named. `u` brings one scene back out of a
  deleted chapter.
- In the whole-project search, `Enter` in the replace box changes one match
  and moves to the next. `Ctrl-R` still changes them all, after asking.
- Read aloud goes slower or faster with `-` and `+`, and remembers it.
- Template sheets: `f` on a sheet in the outline makes a new note from it.
- On the corkboard, `c` adds a chapter and asks for its first scene.
- Taught words: *Settings › Writing › Editor › Taught words* lists every word
  spellcheck was told to ignore; `d` takes one back.
- Menus take mouse clicks, and right-click in the outline opens the Project
  menu for that row.

**Your words, safer**

- A paste goes only into a text field, never runs as keys over a list.
- Renaming a note or a chapter keeps every `[[link]]` to it.
- Chapter 100 comes after chapter 99. A scene with Windows line endings
  keeps its front matter. Quotes in a synopsis come back as typed.
- Exports keep every chapter of a part with a loose scene in it; Interludes
  and Codas no longer break the EPUB; the paperback PDF has even margins.
- Drafts in older Windows encodings or UTF-16 come in as written, and
  hard-wrapped paragraphs are joined back up.
- Words on a highlighted row stay readable in every theme.

**Under the hood**

- WrOS's system is built on the newest NixOS 26.05 and Rust 1.100, with
  the writing app's libraries brought up to date.
- Firmware comes in one package per driver. The installed system carries
  only what the HP Stream 11 needs (its Wi-Fi, graphics and sound), so the
  system is smaller; the ISO still carries Wi-Fi firmware for other laptops.

## 0.1.0~rc31 · Square view tiles

- The W, r, O and S tiles at the left of the top bar, and the ⏻ tile at the
  right, are now squares two characters wide, with the letter clear of the
  frame. The current view's tile is filled in, and the S tile still turns red
  when cards are due. On the text console the letters are spaced out the same
  way (W r O S).

## 0.1.0~rc30 · New top and bottom bars, the views renamed, fixes from the laptop

- The views are now **Write, read, Outline and Study**, after the letters of
  the WrOS logo. Four tiles at the left of the top bar switch between them
  (or Super+1 to 4); the S tile turns red when cards are due. Your notes,
  reading and cards live in `Documents/Commonplace` (a `Documents/Brain`
  folder is moved there once).
- The WrOS menu is now the ⏻ tile at the right of the top bar: Lock, Sleep,
  Restart, Shut down (Esc, then W, still opens it). About WrOS is in Help.
- Menus drop down in the bar's colour with a shadow.
- Two bars under the page. The upper one says only what the screen doesn't
  already show (the project, the scene's status, a selection's word count),
  and its Wi-Fi, sound, battery and clock open small panels: networks,
  volume and the playing track, brightness and night light, the date and a
  month calendar. The lower one shows the project's progress and today's
  words, with messages at the right; the playing track scrolls there when
  nothing else is.
- Focus mode shows only the page. A line appears only if a save fails, a
  conflict waits or the battery is about to suspend. A soft chime marks the
  end of each Pomodoro phase (Settings › Writing › Editor).
- A wrong password at the login screen asks again, with the name kept,
  instead of restarting the login screen (#175).
- The brightness and volume keys respond faster: a small native program
  handles each press instead of starting Python (#174).
- Updates are smaller: releases are built from the exact committed files,
  so packages that didn't change are no longer sent again.

## 0.1.0~rc29 · Catalogue search and waiting for the previous project's sync

- Type `@` in an essay to search Open Library and Crossref as well as your
  project and Library: title, author, ISBN or DOI. Press → on a book to see
  its editions, or paste a web address to cite the page. The pick fills in
  the source and its Works Cited entry. **Add a source** searches the same
  way. Online search is on by default and can be turned off in
  Settings › Writing › Manuscript; project and Library sources stay
  available offline.
- Exporting an MLA paper that cites a source picked from the Library works
  again (rc27 and rc28 stopped with "Check the details for source …").
- Restart, Shut down and Quit wait for the previous project's Drive sync
  after a project switch, as they already did for the open project's.
  Quit says which project is still syncing. If that sync ends with a
  problem, WrOS says so once, and the project syncs again when you open it.

## 0.1.0~rc28 · Navigation, save and sync fixes

- Switch between Write, Library, Brain and Review from View. Commands for
  selected project items require Write, and opening a project search result
  returns to its source. Find anything keeps the highlighted result visible
  on short screens.
- Library shows the active filter and page controls. Catalog replies stay
  out of the way while another Library prompt is open. Brain, Library and
  Review text fields support keyboard undo and redo.

- Open another project as soon as local saves finish. The previous project's
  Drive sync continues in the background.
- Pause essay export until the current manuscript can be saved.
- Save a Brain note and its new Library backlinks together. Review keeps
  the history of a cloze whose prompt stays the same when a duplicate is removed.
- Use less work to count and select due cards. Reuse an existing attachment
  without writing a temporary copy of it.

## 0.1.0~rc27 · Library

- Browse and filter Library works by title, author, identifier or tag. A
  work can have separate editions. Identical attachments share one file.
- Import BibLaTeX and CSL-JSON, or look up a DOI or ISBN before adding an edition.
- The `@` picker links to a Library edition in Brain and can cite one in
  Write. Papers keep their accepted bibliography. Review edition changes
  on project open or export and choose whether to use them.
- The optional PDF and OCR benchmark measures rendering and recognition
  using PDFs chosen by the writer.

## 0.1.0~rc26 · Review cards

- Make a card in a Brain note with `prompt :: answer`, a two-way card with
  `prompt ::: answer`, or a blank with `{{hidden text}}`. For a list answer,
  leave the answer empty and add child notes.
- Open **Review cards** to reveal answers and grade recall from 0 to 5. Filter
  a session by tag or saved search, and see how many cards are due in the view bar.
- Card identities and grades live in the Brain journal and survive rebuilding
  the search cache. The schedule uses the pinned FSRS-6 parameters.

## 0.1.0~rc25 · Brain

- Brain opens to Today and supports named pages, nested notes, links, backlinks,
  tags, editable fields and saved search lists.
- Write can open the project's notes beside the manuscript. Brain and Write
  keep their own drafts and focus.
- Brain writes readable Markdown copies and can be backed up independently.
  Restoring a Brain snapshot verifies its contents in a separate folder.

## 0.1.0~rc16 · The installer, fixed on real hardware

The installer fixes found installing rc14 on the HP Stream, with a new USB stick image, and the
fix that lets an installed laptop take updates from Settings at all.

- **Updates from Settings.** rc14 and rc15's app refused the NixOS updater's replies (extra
  fields in review, stage, go-back and apply), so an update fetched online could not be
  reviewed or installed (#143). The app accepts and checks them now, and a contract test
  compares every updater reply with the app's parser. rc14 and rc15 laptops cannot take this
  fix from Settings: they reach rc16 with one install from a root shell.

- **The stick.** A stick written by copying the ISO's files (Rufus's default "ISO image mode")
  starts: the live system mounts its medium whatever filesystem carries the label (#132).
- **Unlocking the new disk.** The install no longer hangs for ten minutes and fails when it
  opens the encrypted disk: the installer's sandbox no longer has its own IPC namespace, which
  kept udev from answering cryptsetup (#136).
- **Copying WrOS.** nixos-install no longer refuses the target because the installer's working
  folder was private (#137). The copy may take up to an hour, for slow sticks and storage.
- **Trying again.** A failed install no longer blocks every later attempt until a restart (#138).
- **Questions.** The hostname, username and passwords are checked as you answer, with what is
  allowed, instead of failing after you confirm the erase (#139).
- **Keyboard.** Choosing a layout switches the installer's keyboard at once, so the passwords
  you type next are the ones the unlock screen expects (#133).
- **Progress.** The bar moves through each step (partitioning, encrypting, copying, your
  account, the boot loader) and names it (#134).
- **Failures.** A failed install says why on the installer screen and in the system log, with
  passwords removed (#135).
- **Tests.** The install test goes through the installer session's own code, from the broken
  state rc14 left; new unit tests cover the session, the screens' backend and the install core.

## 0.1.0~rc15 · The first online update

rc15 is the first release delivered as an update: an rc14 laptop finds it under Settings →
Updates and installs it as a new generation, keeping rc14 to go back to. It carries only fixes
to the installed system; the installer fixes found while installing rc14 on the HP Stream
(#132–#139) follow in rc16, so install from the rc14 stick and update.

- **sudo.** The writer administers the laptop with `sudo` and their own password, as on Debian;
  root stays locked and nothing is passwordless (#142).
- **Wi-Fi.** Joining or forgetting a network no longer fails with a polkit-agent-helper error:
  the writer's session may change Wi-Fi without an admin prompt, as on Debian (#141).
- **Google Drive from a phone.** The release build carries WrOS's Google sign-in clients again,
  so Backups offers linking Drive by scanning a QR code with a phone (#140).
- **The update channel.** `nixos-updates/` is published on GitHub Pages beside the Debian
  `updates/` channel and the phone-link pages, in one deploy that carries all three or none.
  The update is a delta from rc14: only what changed is downloaded.

## 0.1.0~rc14 · WrOS on NixOS

WrOS now runs on NixOS 26.05 (`flake.nix`, `nixos/`) instead of Debian 13. Every rc13 feature
is kept. Install it fresh from the USB stick: an rc13 machine can't update to rc14 in place, so
back up, install, then restore your books from the backup.

- **The system.** The installed system is declared in `nixos/modules/`, and each update installs
  a whole new generation beside the current one. Going back is going to the previous
  generation. Updates are signed offline bundles, staged and applied at a restart, and refused
  if older, the same, or tampered with. Repair re-activates the current generation.
- **The installer.** It encrypts the disk (LUKS2) and installs offline from the stick. Before
  it erases a disk it re-checks that the disk is the one chosen and that nothing on it is in
  use. It makes the disk bootable only as its last step, after the writer account exists, so an
  install interrupted part-way leaves a disk that won't start rather than a broken WrOS (#3).
- **The look.** The boot menus (installed system, and the stick's UEFI and BIOS menus) show
  the WrOS logo in the theme's colours. The system names itself WrOS and its version
  throughout. The menu bar and status line sit on a band of the theme's border colour. The
  word-goal meter is a line, as the music player's is.
- **The start screen.** The bar follows the boot as it happens: it reads systemd's progress
  directly, without waiting for D-Bus. It is exactly the logo's width and shares its centre.
- **Settings.** A long grey notice wraps inside the box instead of stretching it across the
  screen.
- **The live session.** The graphical session no longer quits a few seconds after starting
  from the stick (#129).
- **Fixes.** The phone-link QR page's clicks (#124); no menu loses a row silently (#125);
  spelling "next" wraps to an earlier word in the same paragraph (#126); Find anything shows
  the outline's key (#127); the Wi-Fi mark without `/proc/net/wireless` (#128).
- **Qualification.** Eight NixOS VM tests (install, unlock and login, keyboard preview,
  console lock, recovery menu, live session, live graphical session, update and go back) and
  the Python and Rust suites under Nix. See `docs/NIXOS_QUALIFICATION.md`.

- Integrate the reviewed Argon contribution (2026-11-03): read the whole manuscript
  aloud across chapters with n/p scene navigation; one pre-export check for links,
  images, covers, never-closed %% notes, review notes and continuity; a Revision
  widget on the home screen; the Creating a novel lesson; Google Drive browsing and
  copying an item into a new local folder; sound and volume, a keyboard layout
  wizard, and setting the clock by hand with a way back to network time.
  Argon's folder sync, sync on save and mobile handoff were left out: the per-book
  readable Drive sync covers them. Remaining on-screen "WritingDeck" text is WrOS.

- Add native encrypted local/Google Drive project backups through Restic/rclone,
  private recovery-key export/import, masked Google authorization, real
  restore/hash verification for every completed snapshot, snapshot browsing,
  cancellation, stale-lock recovery and safe restore into new folders.
- Integrate installer password clearing, offline defaults, LF enforcement,
  audited media publication and keyboard/power-policy hardening for release.

- Add explicit character knowledge assertions to Continuity tracker (Issue #6),
  tracking Knows, Suspects, Unaware and Believes-otherwise states before or after
  scenes. Assertions bind to reviewed explicit facts, durable document identities,
  and exact source revisions with full retained version history, filtering,
  archiving, source-opening and export isolation, without guessing from prose
  or hallucinating contradictions.
- Keep writing-session history local even when a Git remote is configured;
  remove automatic startup/save pushes and false background-backup status.
  Preserve original editor saves, session snapshots, authorship and Undo.

## WrOS development — reviewed Argon writing contribution (2026-10-30)

- Integrated Argon's continuity, milestone/variant and chapter-reading work
  with durable document identity, guarded restore, dated history, Undo and
  shared modal input protection. Added local `wros` CLI alias and bounded
  file comparison. Grimoire attribution and existing manuscript formats remain.
- Preserved the original ZIP/patch for audit. Rich-footnote rendering and
  backup/update/Wi-Fi/suspend prototypes require further integration;
  [review findings](docs/archive/ARGON_REVIEW_2026-10-30.md) distinguish those limits.

- Added native EPUB footnotes using shared bounded source validation and the
  maintained Markdown HTML renderer, preserving original writing and Word/PDF
  behavior. Same-file note/return links, real paragraphs and literal code/URLs
  are checked with Debian EPUBCheck and four-size editor workflows.
- Reviewed Argon's third contribution against current development, retained its
  writing regressions and repaired the milestone test's invented APIs/fixture.
  Backup/update/Wi-Fi/suspend planning remains outside normal product workflows.

- Bound draft comparison and restore to the exact reviewed saved version,
  fixing second-or-later draft selection. Added guarded one-passage restore
  through the existing history engine, default Cancel, complete wording review,
  preserved unrelated writing, recovery variants, dated history and editor Undo.

- Refused missing/incomplete shared document registries before old story IDs
  can be assigned to another scene. Existing story data, unavailable metadata,
  original writing and ordinary save/Undo remain intact; restore uses the
  original registry rather than guessed scene matching.

## 0.7.5 · Colour, not color (if you like)

- **Spelling in American, British, Canadian or Australian English.**
  *Esc › Settings › Spelling* steps through them, and it's remembered.
- **Now truly nothing is only in `Ctrl-K`.** *Writing tools* adds *Next TK
  or note*, *Look up the name here* (`Ctrl-O`) and the Pomodoro timer; *This
  book* adds *Save this session now*, *Compile to Markdown* and *Update the
  project map*. A test now keeps it that way.
- *Goals…*: `Esc` leaves them as they were (it used to save, and wouldn't
  close with an empty box); `Enter` saves.

## 0.7.4 · The page behaves like a page

- **Select with the keyboard.** `Shift` with the arrows, `Home`, `End`,
  `PgUp` and `PgDn` selects as it goes.
- **A word at a time.** `Ctrl-←` `Ctrl-→` (or `Alt`, or a Mac's `Option`)
  move by word, `Ctrl-↑` `Ctrl-↓` by paragraph, and `Ctrl-Home` `Ctrl-End` go
  to the top and end of the scene. `Ctrl-Backspace` and `Ctrl-Delete` delete
  a word.
- **Double-click** picks a word; a third click, the paragraph.
- **Details.** `i` in the outline (or *Esc › Writing tools › Scene details…*)
  sets a scene's status, POV, synopsis and word target, and whether it goes
  in exports. On a notebook note it sets the other names it's known by.
- On a Mac, `Option-←` no longer types a "b" into the prose, and no `Alt`
  shortcut types its letter by accident.
- On Windows, characters made with `AltGr` (`@`, `€`, `ł` on many keyboards)
  are typed again instead of ignored.
- A click or the mouse wheel over a box (the menu, the corkboard, `Ctrl-K`)
  no longer reaches the panes underneath; the wheel moves through the list.
- `Delete` in the outline sends the highlighted item to the Trash, like `d`.

## 0.7.3 · Paste, select all, italics, and a way back out of the Trash

- **`Ctrl-V` pastes**, from the computer's clipboard, into the page or into
  any box you're typing in. `Ctrl-A` selects the whole scene.
- **Italics and bold.** `Ctrl-I` and `Ctrl-B` put them on the selected words
  or the word at the cursor, and take them off again. Both are in
  *Esc › Writing tools* too, for terminals that send `Ctrl-I` as `Tab`.
- **Restore from the Trash.** `u` on something in the Trash puts it back in
  its old folder under its old name (making the folder again if it's gone).
  Also *Esc › This book › Restore from the Trash* and `Ctrl-K`. The outline's
  hints say so whenever you're in the Trash.

## 0.7.2 · A corkboard you can change, and nothing hidden

- **The corkboard does more.** `n` adds a card (a new scene) to the
  highlighted card's chapter, `r` renames one, `d` sends one to the Trash
  (asking first), and `<` `>` move a card earlier or later. The board comes
  back after each, on the right card. Its help page now says what a
  corkboard is for.
- **Nothing is only in `Ctrl-K` any more.** *Esc › This book* now has the
  corkboard, moving up and down, scene history, searching the whole book and
  writing sessions. *Esc › Writing tools* has find & replace and the name
  check. The page's key hints add `Ctrl-F` find and `Ctrl-T` notes.
- The corkboard says "other parts" (or acts, or books) in the book's own word.

## 0.7.1 · Find the corkboard

- The outline's key hints now include `b corkboard`, and *Esc › This book*
  has a *Corkboard…* row. It was only in `Ctrl-K` before.

## 0.7.0 · Hear it, shape it, set your goals

- **Read aloud.** *Esc › Writing tools › Read aloud* reads the scene out loud
  from the sentence you're on and highlights each sentence as it goes.
  `Space` pauses, `←` `→` go back or forward a sentence, `Esc` stops with the
  cursor where you stopped. Notes are never read out. It uses a natural Piper
  voice if one is installed, or the computer's own (the Mac and Windows
  voices, Speech Dispatcher or eSpeak on Linux), and nothing leaves your
  computer. *Settings › Reading voice…* picks another.
- **Book shapes.** *Start a new book…* now starts a **novel**, a **short
  story** (three chapters: a beginning, a middle and an end) or a **blank**
  book; `Tab` picks. From a terminal: `grimoire new --short-story <dir>`. The
  classroom lessons now start with a short story, so there's nothing to
  delete on Day 2.
- **Goals.** *Esc › This book › Goals…* sets the book's word goal and a
  day's, by typing or from a preset: a month of drafting (50,000 words, 1,667
  a day), a short story, or a novel. `g` on the Progress page gets there too.
- WAV files now play in the music player (Jellyfin and Plex).
- A draft brought in that's already past 80,000 words aims for the next ten
  thousand.

## 0.6.0 · Bring your draft, see your progress

- **Bring in a draft you already have.** A Word file, Markdown or plain text
  comes in as a new book, split into chapters at its headings and scenes at
  its scene breaks, with italics and bold kept. A title page or anything else
  before the first chapter goes into Notes, and every word comes across.
  *Esc › Open another book… › Bring in a draft…*, a draft's path typed into
  *Start a new book…*, or `grimoire import draft.docx` from a terminal.
- **Progress.** Click the word count at the bottom left, or *Esc › Writing
  tools › Progress…*: your words each week for the last eight weeks, your pace
  lately, and roughly when you'll reach your goal at that pace. It cheers you
  on and never nags: no streaks, no days in a row. Grimoire keeps the record
  from now on, one line a day in the book's hidden `.grimoire` folder.
- **Packages for Debian, Ubuntu and Fedora.** Each release now comes with a
  `.deb` and an `.rpm` for x86-64 and ARM, handy for school labs. On Windows,
  `grimoire.exe` no longer needs the Visual C++ runtime.
- A twenty-second demo at the top of the README and the website, drawn by
  Grimoire itself.

## 0.5.9 · New books on macOS and Windows

- A new book started from the menu now says it's ready on macOS and Windows
  too, and the new-book box keeps a long folder path inside its edges.

## 0.5.8 · A calmer menu, and new books from inside

- **The menu is short now.** `Esc` opens nine rows instead of two dozen. The
  rest sits one step down in small groups (*This book*, *Writing tools*,
  *Settings*, *Help & about*), and `←` or `Esc` comes back out.
- **Every row says what it does.** Whichever row is highlighted gets a line
  of plain explanation underneath, and `?` opens the help page for it. So
  *Turn echo words on* now tells you it lights up a word you've used again
  too soon.
- **Start a new book from inside Grimoire.** *Esc › Start a new book…* asks
  for a name, shows where it'll live, saves and puts away the book you're
  in, and opens the new one. No terminal needed.
- **Switch books.** *Esc › Open another book…* lists the books you've had
  open, newest first, or opens one from its folder. Each is in `Ctrl-K` by
  name too. Music, the Pomodoro and your theme carry across.
- Two new help pages: *Your books*, and *The menu, row by row*, which goes
  through every row.

## 0.5.7 · Say hello to Catfinity

- *About Grimoire…* now mentions the studio's other work: Catfinity Studios
  makes **Catfinity**, an idle cat RPG for iPhone and Android. `c` (or a
  click on its line) opens its page. `grimoire --version` mentions it too.

## 0.5.6 — grimoiretui.com

- Grimoire has its own home now: **grimoiretui.com**. *About Grimoire…*
  and the installers point there, and the old address forwards to it.

## 0.5.5 — The license, in plain words

- **License** is a new help topic: Grimoire is MIT, so commercial use is
  welcome, credit is required (keep the copyright notice and license with
  it), your books are entirely yours, and a donation is appreciated but never
  required. `l` in *About Grimoire…* opens it, and so does `Ctrl-K` ›
  *License*.
- *About Grimoire…* says the same in two lines.

## 0.5.4 — Help, About and Donate

- **Help inside the app**: 24 topics explaining every feature, from getting
  started to compiling and sync. `F1` opens it anywhere, `?` wherever you
  aren't typing, or *Help…* in the menu and `Ctrl-K`. It opens on the topic
  for where you are, and typing searches every topic.
- `F1` now opens Help; `Esc` is the menu.
- **About Grimoire…** says which version you're running and that it's made by
  Catfinity Studios, with a link to catfinity.com. `grimoire --version` says
  the same.
- **Donate…**: Grimoire is free and a donation is never required, but it's
  appreciated and goes toward Grimoire's development — the box opens the
  Ko-fi page.
- Writing sessions: `l` opens a session's changes, like `→`; `h` no longer
  does.

## 0.5.3

- **The Rainbow theme's colours flow**: the spectrum across its borders, titles
  and progress bar glides round the wheel every twelve seconds (it used to
  drift so slowly it looked still).
- Fixed on a Mac: a scene with an accented name listed each saved version
  twice in its history.

## 0.5.2 — a paperback and a proper ebook

- **Paperback** (Export ▸ Paperback, or `grimoire export --paperback --trim
  6x9`): a print-ready interior — a DOCX for Word, and a PDF when LibreOffice
  is installed. Trim 5×8, 5.25×8, 5.5×8.5 or 6×9, mirrored margins with KDP's
  gutter for the page count, author and title running heads, every chapter on
  a right-hand page with a small-caps lead-in (or a drop cap), justified and
  hyphenated text, an ornament between scenes, a title and copyright page.
  `[paperback]` in `novel.toml` sets the font, size, ornament and drop caps.
- **EPUB**: a cover (`cover.jpg` in the book), a contents page, `[ebook]`
  metadata (language, ISBN, publisher, description, subjects, series) and back
  matter. EPUBCheck-clean.
- **Back Matter**: a new section for Acknowledgements, About the Author and
  Also By, per edition like Front Matter.
- The paperback and the ebook are compiled exactly like the manuscript: no
  empty chapters, curly quotes and real dashes, TKs kept and warned about, a
  Prologue's own heading, samples.

## 0.5.1 — compiled for submission

- **Export compiles a submission manuscript in standard manuscript format**
  — William Shunn's modern standard: a title page with your contact block,
  byline and rounded word count; "Surname / KEYWORD / page" on every page
  after it; parts and chapters a third of the way down, a part sharing its
  first chapter's page; `#` between scenes; END.
- **Manuscript look…**: Modern (Times) or Classic (Courier, underlined
  italics, straight quotes), Letter or A4, double or 1.5 spacing, five
  chapter-heading styles, flush or indented first paragraphs, END / THE END /
  none, and the header keyword.
- **Author details…**: legal name, byline, address, phone, email and agent,
  for the title page.
- **Samples for agents**: chapters X–Y, the first N chapters, or whole scenes
  up to N words — the title page still gives the whole book's count.
- **PDF**, through LibreOffice when it's installed.
- **Typography in every export**: curly quotes and apostrophes, real dashes and
  ellipses — your files are left as you typed them.
- **Nothing blank**: empty scenes, chapters and parts are left out, and `#`
  only ever sits between two written scenes.
- **TKs stay visible** — they were dropped mid-sentence — and export lists
  where they are first.
- **A Prologue or Epilogue keeps its own heading.**
- Fixed: reordering sections could reduce an unreadable `novel.toml` to one
  line.

## 0.5.0 — safe in every sync service

A complete pass over how a book behaves in pCloud, Google Drive, Dropbox and
Box (and OneDrive, iCloud Drive, Syncthing), checked against each service's
documented behaviour and tested on a real pCloud Drive.

- **Conflict copies from every sync service are recognised** — Dropbox's
  "conflicted copy", pCloud's "(conflicted)", Box's "(1)", OneDrive's device
  suffix, iCloud's "2", Syncthing's "sync-conflict", Google Drive's variants,
  and Grimoire's own — named in the tree ("Dropbox copy"), never counted or
  exported twice, and moved with their scene. `⚠ N conflicts` shows in the
  status bar until you settle them.
- **Settle conflicts…** puts both versions side by side: take the copy, keep
  the scene, or keep both. One `Ctrl-Z` undoes it; nothing is ever deleted.
- **A file your sync service hasn't downloaded, or can't deliver offline,
  never stops a book opening.** It's shown as *offline*, never saved over, and
  read once it arrives. An online-only placeholder (empty, or iCloud's stub) is
  never taken for a scene cut to nothing or deleted.
- **A file that blinks** while a service replaces it, or that is still
  arriving, is no longer sent to the trash or taken in half-written.
- **Saves never write a file in place**: a temp name every service ignores,
  retried while another program holds the file, and the words kept in
  recovery until it succeeds.
- **Every name Grimoire makes is safe on every service and system** — no
  characters Windows forbids, no reserved names, nothing too long, never two
  names that differ only by capitals or accents. Pairs like that already on
  disk are marked *name clash*.
- **Writing-session history lives on each machine, outside the book**, where
  no sync service can damage it; an older book's history can be moved out.
- **The phone never saves over words** that arrive just after its own save,
  and moving its shelf never loses a file that changes mid-move.
- Grimoire says which sync service a book is in.
- Fixed: an unreadable `novel.toml` could be replaced by a one-line file at
  launch; a scene that became unreadable could spawn a conflict copy every two
  seconds.

## 0.4.7

- **Custom themes mix and match**: under the swatches, choose any theme's
  Pomodoro world and any theme's Visualizer (`←` `→`), previewed live in the
  pane — Kanagawa's great wave with Synthwave '84's neon grid, say.
- **Rainbow's Pomodoro is redrawn**: five fine ribbons curving in braille,
  standing in two soft clouds, a light running slowly along the outer band by
  day — instead of chunky blocks.
- **Tokyo Night's Visualizer is a neon city**: night-blue towers with warm and
  cool windows set into them, a neon roofline on each, a mast with a slow red
  light on the tallest, neon smeared on the wet street.
- The spelling popup is wide enough for its own hint.
- **The README has screenshots**, drawn by Grimoire itself.

## 0.4.6

- **The garden is gone.** The pane under the tree has two views, the
  **Pomodoro** and the **Visualizer**; `←` `→` switches between them.
- **Every theme has its own Pomodoro world**: a wizard's tower for Grimoire, a
  castle and bats for Dracula, snowy peaks and the aurora for Nord, cats on a
  fence for Catppuccin, the great wave for Kanagawa, a neon horizon for
  Synthwave '84 (its striped sun is the clock), a rainbow over the hills for
  Rainbow — nineteen in all. Lost Forest and custom themes keep the glade.
- **The ground fills in behind the sun** as a session goes, and a paused sun
  waits, dimmed.
- **The Visualizer looks different in every theme** too — meters, beads,
  dotted frost, a lit skyline, a synthwave grid, a rolling wave, a mirrored
  prism — and custom themes keep the original.
- **It always names the song**, cut to fit, in its title or written along the
  bottom and lit as the song plays.
- **Calmer**: a gentler beat, fewer stray peak marks, and a quiet resting line
  with the reason when nothing's playing.

## 0.4.5

- **Volume steps evenly**: each `+` or `-` moves it about ten (100 → 90 → 80),
  where YouTube Music used to lurch 100 → 74 → 55 because the step was taken
  on the scale it accepts rather than the one it shows.
- **Below full volume, the music pane shows the level** (`70%`) beside the time.

## 0.4.4

- **Click a misspelt word** (or right-click it) for its fixes, right under the
  word, in the word's own capitals — or tell Grimoire to stop calling it one:
  for now, always in this book, or always in every book. Typing anything else
  just carries on writing.
- A spelling fix undoes with one `Ctrl-Z`.

## 0.4.3

- **The music pane takes every one of the player's keys** when it's
  highlighted: `[` `]` change track, `←` `→` seek ten seconds, `space`, `r`
  repeat, `s` shuffle, `+` `-` volume, `l` like. Its edge names them while it
  has focus.
- **Repeat, shuffle, volume and like are on screen**: under the player's
  progress bar, and as `↻` `↻1` `⇄` `♥` beside the pane's time. Before, `r` and
  friends worked but nothing showed it, so they looked broken.
- **Every key says what it did** — "repeat: one", "shuffle on", "volume 100 —
  as loud as it goes" — read back from the player once it has applied the
  change, and a command the player refuses now says why instead of vanishing.

## 0.4.2

- **A spellbook heads the tree**: an open grimoire, light rising from its
  spine, sparkles twinkling above it — in your theme's colours, and in every
  colour under Rainbow. It steps aside on short windows so the outline keeps
  its rows.
- **Focus mode says where it is**: `^D focus mode` sits right after `Esc menu`
  in the status bar, and the idle timer's title reads `F2 timer · ^D focus
  mode`. The running timer now says `writing · 18:04` rather than `focus`, so
  "focus" only ever means focus mode.

## 0.4.1

- **Ten new themes**: Rosé Pine, One Dark, Monokai, Kanagawa, Ayu Mirage,
  Night Owl, Material Palenight, Synthwave '84, GitHub Dark — and **Rainbow**,
  where everything drawn in the accent (focused borders, titles, the progress
  bar, the word count) is a slowly drifting spectrum, the spectrum view's bars
  climb from red to violet, and the clearing is every colour at once.
- **The theme picker shows each theme's colours** beside its name, and scrolls
  on a short terminal.

## 0.4.0

### Keeping every word

- **Changes made elsewhere are never overwritten.** If Obsidian, a sync app or
  the phone changes a scene while Grimoire is open, Grimoire shows the new
  version; if you had unsaved words in it too, they're kept beside it as
  "Scene (from bazzite, …)", marked *parked copy* in the tree. Scenes added,
  moved or deleted outside Grimoire show up by themselves; a deleted scene is
  never brought back, and any unsaved words from it go to the trash.
- **One file that isn't UTF-8 no longer stops a book opening.** It's shown
  read-only and never rewritten.
- **The recovered-words box never throws words away on a keystroke:** choose
  with ↑↓ and `Enter`. "Keep the saved versions" puts the recovered words in
  the trash rather than deleting them.
- **Moving a section right after typing** no longer loses the last few
  seconds of writing.
- **Two things with the same name deleted in the same second** both stay in
  the trash.
- **A move that can't finish** (a locked folder, a sync app holding a file)
  puts everything back, and anything a crash left mid-move reappears in the
  tree next time the book opens.
- **Undoing a move keeps its link fixes**, and a new scene no longer inherits
  a deleted scene's undo or history.
- **Find and replace match whole words in their exact case** by default —
  `Ctrl-W` for inside words, `Ctrl-E` for any case — and one `Ctrl-Z` undoes a
  replace across the whole book.

### Writing

- **Focus mode** (`Ctrl-D`): just your prose, centred, with a quiet status
  line. `Esc` still opens the menu; `Ctrl-D` again brings everything back.
- **A readable line length**: prose wraps at 72 columns, centred. *Line
  width* in Settings changes it (60 / 72 / 80 / 100 / full).
- **Typewriter scrolling**: in focus mode the line you're writing stays
  mid-screen; elsewhere you're never drafting on the bottom row.
- **Notes that never reach the book**: `%% like this %%` (Obsidian's comment
  syntax, may cross lines) and TK — dimmed in the editor, left out of every
  word count, compile and export, kept on disk exactly as typed. **`Ctrl-T`**
  lists every note and TK in the book; type to filter, `Enter` goes there.
- **Sprints**: *Start a sprint…* sets a word goal and minutes, starts the
  timer, and the status bar counts `sprint 212/500 · 14:32`. A scene's
  `target:` shows as progress in the editor's title.
- **Revision passes**: *Next scene still in draft*, and *Echo words* (the same
  word again within forty).
- **A scene beside**: `v` in the tree shows another scene, read-only, next to
  the one you're writing. `Esc` closes it; `Enter` switches to writing in it.
- **An empty scene says how to start.**

### Around the desk

- **The Esc menu has the new tools**: focus mode, a scene beside, notes &
  TKs, next scene in draft, echo words and sprints; Settings has line width
  and typewriter scrolling. Rows that can't do anything right now are hidden,
  and the menu scrolls on a short terminal. From the editor, the menu's
  New/Rename/Delete act on the scene you're writing, as `Ctrl-K`'s always did.
  Lists answer PgUp/PgDn and Home/End throughout.
- **Export… is in the menu** — Word, EPUB or Markdown from one dialog, which
  now fits an 80-column terminal. Compile and the project map are still in
  `Ctrl-K`.
- **A new book opens on its Novel Format guide**, written as plain prose.
- **New books count in parts again** (Part One, `p` new part). Older books
  keep their folders' names — a book an earlier version switched to pages
  keeps its pages, and one with its own label (Act, Book) is untouched.
- **The spectrum works on Linux**: it hears whatever the machine plays through
  PipeWire (`pw-record`) or PulseAudio (`parec`), only while the view is
  showing; with neither installed it says so instead of sitting blank.
  `GRIMOIRE_MONITOR=<sink>` listens to a different output.
- The menu leaves out *Music player* while music is off; history compares each
  version with now ("6 words shorter"); resuming an empty scene says it was
  left open; corkboard cards without a synopsis show the scene's first line; a
  character note's title names its section.

### Under the hood

- The book's logic lives in `grimoire-core`, shared with the phone app, which
  now builds from the same repository.
- Tests run on Linux, macOS and Windows for every change, with clippy and
  rustfmt enforced.

## 0.3.6

- **`Esc` closes an open character note** whichever pane you're in — 0.3.5
  promised this but only did it with the note itself focused; from the editor
  it opened the menu and left the note up. `Ctrl-O` on the same name (or on
  none) now puts the note away too.
- **The status bar leads with what `Esc` does**, so an 80-column terminal no
  longer cuts "Esc menu" off the end.

## 0.3.5

- **`Esc` opens the menu**, from any pane — no more reaching for `F1`, which
  many keyboards only send with `Fn` held (it still works). `Esc` again closes
  it and puts you back where you were, so it no longer drops you from the
  editor into the tree; `Shift-Tab` does that. A selection in the editor, or
  an open note beside it, is closed by the first `Esc`.
- **Quit Grimoire** is in the menu, at the bottom. It saves everything first,
  like `Ctrl-Q`.

## 0.3.4

- **"today" always moves when you write.** It's the day's net change in the
  manuscript, shown below zero (`today −29`) after cutting more than you've
  written, instead of sitting at 0 until you'd written the cut words back.
  Deleting a scene or bringing it back with `Ctrl-Z` doesn't change it, cut and
  paste within the book comes out even, and it starts over at midnight even if
  Grimoire stays open.

## 0.3.3

- **Closing the terminal window really closes Grimoire.** It used to be left
  running, stuck at full CPU on the closed terminal (a crossterm reader that
  never returns), without the save-on-close ever happening. Keys are now read on
  their own thread, so closing the window saves and exits in a moment.

## 0.3.2

- **Everything in the tree moves**: drag a section, or press `K`/`J` on it, to
  reorder the sections (saved in `novel.toml`; the trash stays last). Notes
  without a number in their filename can be moved too — the folder is numbered
  on the first move. All of it undoes with `Ctrl-Z`.
- **A shorter menu**: themes, music source, music, spellcheck and tree icons
  are in `F1` → **Settings…**, which opens a menu of its own.

## 0.3.1

- **Undo in the tree**: `Ctrl-Z` outside the editor takes back a delete,
  rename, move (a whole drag at once) or new item; `Ctrl-Y` does it again. A
  deleted item comes back out of the trash to where it was. Typing is still
  undone from the editor.
- **Tree icons are optional** and start off: F1 → *Turn tree icons on*.

## 0.3.0

- **A tree in sections**: Novel Format, Manuscript, Characters, Places, Front
  Matter, Notes, Research, Template Sheets and Trash, each with its own symbol,
  every section and folder foldable, headed by the book's title.
- **Pages** are the book's largest division (they were parts): `p page`.
- **Front matter by edition** — Manuscript Format, Paperback, Ebook — with
  starter title, copyright and dedication pages, left out of exports until
  you include them. The EPUB takes the Ebook pages; Word takes the Manuscript
  Format ones.
- **Template Sheets** for a character and a setting, and a Novel Format guide.
- **Older books are upgraded once, on opening**: notebook folders move into
  their sections, parts become pages, links follow.
- Popup keys stand out in the accent colour; the clearing pane has a view
  switcher (`◂ clearing spectrum garden ▸`); the garden is titled.

## 0.2.0

Nothing written is one keystroke from gone, and a hundred scenes are easy to
find and shape.

- **Autosave**, two seconds after you stop typing, through temporary files so
  a crash can't tear a scene; closing the window or quitting saves first.
- **Recovery**: words that couldn't be saved are offered back next launch.
- **Undo and redo**, a word at a time; typing replaces a selection; paste is
  one step; Ctrl-X cuts.
- **Scene history** (`H`): dated versions with a word diff; restore any.
- **Command palette** (`Ctrl-K`): every action, scene, note and theme by name.
- **Find and replace** in a scene (`Ctrl-F`) or across the book (`/`), with a
  confirm before replacing across scenes.
- **Name drift**: near-miss spellings of notebook names, fixed in one go.
- **Spellcheck** with a bundled en_US dictionary that knows your notebook's
  names; `F8` for suggestions; words you add go in `dictionary.txt`.
- **Move scenes and chapters** (`Alt-↑/↓`, `K`/`J`, or drag in the tree),
  across chapters and acts, with `[[links]]` kept pointing at the right files.
- **The corkboard** (`b`): index cards with POV colours, status, synopsis and
  words against target; filter by POV; edit on the card.
- **The codex** (`Ctrl-O`): a notebook note beside the scene, with every scene
  that mentions it.
- **Export for readers**: Word (standard manuscript format), EPUB and Markdown,
  whole book or chosen acts; also `grimoire export`.
- **Resume** where you left off, on any computer the book reaches.
- **Writing sessions**: optional Git history labelled like a diary, with
  background backup to a remote.
- **Music is off by default**; turn it on from the menu or palette.

## 0.1.0

The first release, and the first with ready-to-run downloads — no Rust
toolchain needed.

Built for Windows (x64), macOS (Apple Silicon and Intel) and Linux (x86_64 and
ARM64); the one-line installers are below.

**What's in it**

- A manuscript that is just folders and Markdown files — the directory tree is
  the outline. New books start as three acts of nine chapters with three scenes
  each, plus a notebook and a visible trash.
- Create, rename and delete parts, chapters and scenes from the tree; deleting
  moves things to the trash rather than destroying them.
- Word counts and daily progress, a project map, and `grimoire compile` to
  assemble the manuscript.
- Music while you write: YouTube Music, Spotify (macOS and Linux), Jellyfin and
  Plex. `grimoire music-setup youtube-music` installs and connects YouTube Music
  on all three systems.
- Themes, switched with `F9`.
