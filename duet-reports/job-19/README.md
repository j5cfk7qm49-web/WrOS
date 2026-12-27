DUET REPORT 19

# What to try on the laptop with RC37

One list, in the order that matters. First comes what could lose words or lock you out. Then what is new. Then the old issues.

It takes a little under an hour and a half, without the waiting for the update and for Google Drive. If you have only an hour, do parts 1 to 4.

- Words in **bold** are on the screen just like that.
- After *Write down* comes what helps most if something goes wrong. A photo of the screen is always good.
- Use the project called *Practice* wherever the list says so. It is made in step 1.
- After anything odd, press `Ctrl-Alt-F2`, sign in, and run `sudo journalctl -b --no-pager | tail -200`. The result holds no text from your projects. `Ctrl-Alt-F1` goes back.

## Stop and ask first if

- a word is missing, in any project
- your password is refused twice while you're sure of it
- the laptop doesn't reach sign-in

Don't write on in that project. Take a photo and tell the WrOS session. The backup from step 3 has everything.

## 1. Before the update, still on RC36 (15 minutes)

### 1. Make a practice project

**File > New project…**, call it `Practice`, and pick **Short story**. Write three short paragraphs in the first scene, with a word in *italics*. Delete one other scene, so that something is in the Trash.
- Should happen: it opens, and a ✓ stands at the top right once everything is saved.
- Why now: only a project made on RC36 can show the move to the new format.

### 2. Note where you are

Open your real project. Write down the number of words in the lower bar, and the last sentence you wrote.

### 3. Back up

Plug in the backup drive. Go to **Settings > Backups and accounts > Backups**. Choose **Create encrypted backup of this saved project**, and then **Create encrypted backup of Commonplace**.
- Should happen: the page says *Backed up* with the time, and *verified*.
- Write down: how long each one took, for #10. If it fails, the whole line that says why. Then don't update yet.

### 4. Check the recovery key

Without it nobody can open the backup, and you can't either. Look at the USB stick or the paper where it is. If you don't have it, open **Recovery key** on the same page and choose **Export recovery key**.

### 5. Save a copy

**Project > This project > Save a copy (one file)**.
- Should happen: a ZIP with the project's name and the date in `~/Documents/Copies`.

## 2. The update and the first sign-in (10 minutes, and the download)

### 6. Update

**Settings > Updates and recovery > Updates > Check for WrOS updates**. Then **Update WrOS to** the new version, **Continue to confirmation**, and **Back up, stage and restart**.
- Should happen: the page shows how much has arrived. The laptop restarts by itself, and the start screen names the step it's on.
- Write down: if the download stands still for more than two minutes, the last number and the time (#198). If the start screen stands still for more than ten minutes, the words on it.

### 7. The disk password

Type it wrong once, then right.
- Should happen: the four bars stay still after the wrong one, and move after the right one.

### 8. Sign in

Watch the screen from the first moment. Type a wrong password once, then the right one.
- Should happen: no blue at any time (#196, #201). The time shows once. Colemak works without `F2` (#195). You land on your project.
- Write down: which screen was blue, and whether Night light was on.

### 9. Look at your words

Compare the number and the last sentence with what you noted in step 2.
- Should happen: the sentence is there. The number is the same or very close. RC37 no longer hides text between percent signs in a block of source, so it can be a little higher.
- Write down: both numbers.

## 3. Lock, sleep and power (10 minutes, in Practice)

Open it with **File > Open another project…**.

### 10. Lock

**Power > Lock**. Type a wrong password, then the right one. Try it once with Caps Lock on.
- Should happen: the lock screen says that Caps Lock is on. The wrong password is refused. Afterwards you're in the same place, and nothing you typed at the lock is in the text (#200).

### 11. Close the lid in the middle of writing

Type a sentence and close the lid at once. Wait a minute. Open it and type your password straight away, without waiting for the picture.
- Should happen: the password is taken the first time (#315). Your writing shows only after it (#243). The sentence is there.
- Write down: how long after opening the lid you began to type, and whether the first letter was missing. This is the step that failed in a test on 26 December, before it was put right.

### 12. Close the lid while it's locked

**Power > Lock**, then close the lid. Wait a minute, open it, don't unlock, and close it again.
- Should happen: it sleeps both times (#289). After you unlock, there is no line about a laptop that didn't sleep (#298).
- Write down: that line, if it's there, and whether the laptop was warm.

### 13. Unplug a keyboard

Only if you use one. Type a word and pull the plug at once.
- Should happen: every letter of the word is there, and the laptop's own keys go on working.

## 4. The new format, Google Drive and the way back (20 minutes)

### 14. Move Practice to the new format

**Project > This project > Where this project is kept…**, then `n`. Read the box and press `Enter`.
- Should happen: it counts files, says *Comparing every word with the old project*, and opens *Practice (new)*. The words, the italics and the scene in the Trash are there. `H` in the outline still shows the scene's older versions.
- If the box says *A few things need you first*, it names what to settle. That's right, and not a fault.
- Write down: how long it took, and the whole message if it stopped.

### 15. Look at the old Practice once more

**File > Open another project…** and open the one without *(new)*.
- Should happen: every word is still there, and a message says that it moved.

### 16. Pull the power away

In *Practice (new)*, type a sentence, wait for the ✓ at the top right, and hold the power button until the laptop is off. Start it again.
- Should happen: the sentence is there. If WrOS offers recovered words, read them before you choose.
- Write down: any message that names the book file.

### 17. Move your real project

Only if steps 14, 15 and 16 were right. The same steps. Then compare the words with the number from step 9, and read the first and the last scene.
- If the old one was on Google Drive: go to **Settings > Backups and accounts > Backups** and choose **Sync this project with Google Drive**. The old one no longer syncs.
- Move it only here, on this laptop, and only once.
- Write down: both numbers and how long it took.

### 18. Keep a complete copy on Google Drive

On the same Backups page: **Keep a complete copy of everything on Google Drive**. It isn't encrypted, and the page tells you how much room it takes. Go on with the list while it works.
- Should happen: the page says when the last copy was made, or what is still to come. Small projects are there after a few minutes. Books and PDFs can take hours.
- Write down: any file it names, and why.

### 19. Bring Practice back

After step 18 has copied it: **Bring back from Google Drive > See which copies are on Google Drive**. Pick *Practice (new)*.
- Should happen: *The project is back, in* and a new folder. Nothing you had is written over. Open it and compare the words.
- Take the copy with the newest date and time. If the laptop's clock was ever wrong, an older copy can stand first in the list.

### 20. Forget the past of the copy

In the project from step 19: **Project > This project > Forget history…**. Read what goes and what stays, and type the folder's name.
- Should happen: every word is still there. `H` shows no older version. Your real project's history isn't touched.
- Never try this in your real project first. It can't be undone.

### 21. Is RC36 still there?

Restart. As soon as the HP logo goes, tap `Esc` until the boot menu appears. Look for RC36 under the older versions and start it. Open your project, look at the last sentence, and don't write. Then restart without pressing anything.
- Should happen: RC36 opens your project and shows every scene. The next start is RC37 again.
- Write down: the name of the row in the boot menu, because I couldn't see it.

### 22. Go back for real (leave this out unless the WrOS session is ready)

**Settings > Updates and recovery > Updates > Go back to** RC36.
- WrOS says it there: *The version you leave is not offered again; a newer update will be.* So you'd stay on RC36 until there is a new update, or RC37 is signed again.
- On RC36, open the moved project, write one sentence, and lock and unlock. Back on RC37 the sentence must be there.

## 5. What is new (20 minutes, in Practice (new))

### 23. Formatting while you type

Type `*lamp*`. Press `Ctrl-B` on another word. Press `Shift-Enter` in the middle of a line. Then **Edit > Format > Large heading**.
- Should happen: *lamp* turns italic at the second star, and no signs show. `Ctrl-Z` takes each step back.
- Write down: a stray star, or a letter that lands in the wrong place.

### 24. The page

`Ctrl-P`. Type a few sentences on it, click into the middle of a word, select, and undo. `Ctrl-P` goes back. Then `Ctrl-Alt-P` for the page beside the text. Do it again in your longest chapter.
- Should happen: each letter shows at once. The page behind it follows within about half a second.
- Write down: how many words the chapter has and how long you waited. Nobody has measured this on your laptop yet.

### 25. A picture

**Edit > Format > Insert picture…** with any JPEG or PNG. Write some words for under it.
- Should happen: you see it under its words. `Ctrl-Z` takes it out.

### 26. Export

Write a footnote with two or three long sentences in it. **File > Export…**, tick the Word file, the PDF, the paperback and the EPUB, and press `x`. Read the PDF on a computer or a phone.
- Should happen: all four are made, with the italics, the heading and the picture. The footnote starts on the page of its number (#313).
- Write down: the page where a note or a line is missing. Keep the file.

### 27. Corkboard

**Tools > Revision > Corkboard…**. Press `e` and write what happens. Press `p`, then `]`. Move a card with `>`, then press `Ctrl-Z` twice.
- Should happen: the board has the whole screen. The card goes back, and so do the words on it.

### 28. A scene from an earlier session

**File > Writing sessions…**. Open a session, then a scene, and press `b`.
- Should happen: the scene is as it was before that session. One `Ctrl-Z` brings today's words back.

### 29. New project

**File > New project…**. Go to **Shape** and press `→` through all of them. Start a **Poetry** project, write a poem with `>` before each line, and export it as PDF (#163 and #314).
- Should happen: the outline beside the rows changes with the shape. The poem keeps its lines.
- Write down: which shape or number of chapters you'd change. That part is your taste.

### 30. A day to be done by

**Project > This project > Goals…**. Type `12 weeks` at **Done by**.
- Should happen: the line below says which day that is, and how many words a day it takes.

### 31. The desk

Do these one after the other:
- **View > Open a view > Open Help beside**. Then `F11` for the second editor.
- `Ctrl-Alt-T` three times: tabs, a stack, and side by side again.
- `Super-Ctrl-Shift-2` takes the view to desk 2. `Super-Ctrl-1` goes back.
- Open a menu while a narrow view is in front.

And then:
- Should happen: one set of bars across the screen. The menu isn't cut off. Typing always goes to the view whose tile is filled.
- Write down: which keys you pressed last if a view stays empty or typing goes nowhere.

### 32. A second screen

Only if you have one. `Super-Ctrl-Tab` takes the view to it. Type there. Pull the cable and type on at once.
- Should happen: the arrangement from before comes back, and typing works without a click.
- Write down: if you had to click first. This failed in a test on 26 December.

### 33. Outline details

`Super-3`, pick a note, and press `i`.
- Should happen: the details open at the right, and the list doesn't move.

## 6. The old issues (10 minutes)

If a line is right, its issue can close once RC37 is released.

| What to do | What should happen | Issue |
| --- | --- | --- |
| Open a menu and move the pointer up and down it quickly | The highlight keeps up | #297 |
| Look at sign-in and at the lock screen | The logo looks right to you | #193 |
| Look at the bar | The clock icon and the W r O S tiles are there | #197 |
| Look at the keys for Wi-Fi, sound, battery and clock | They look as if you can click them | #184 |
| Look at the lower bar | The progress bar in pieces looks right to you | #183 |
| Switch the laptop off, and start it cold | The start looks right to you. There is no start sound: say if you still want one | #178 |
| Write for ten minutes, lock, unlock, write on | Typing stays quick, and the fan or the heat doesn't go up | #199 |
| **Settings > System > Display > Night light and automatic brightness**. Turn on automatic brightness, leave **Webcam for room light** off, and open a bright page and then a dark one | The brightness changes | #177 |
| The same page. Turn the webcam on. Change the brightness by hand once with the camera covered and once in bright light | It learns both. This isn't fixed in RC37, so write down what `journalctl -b -t wros-night-light` says | #202 |
| Click the battery in the bar | Say whether you still want a Night light switch in there | #173 |
| Edit a synced project, then switch projects at once. Look at that scene on Google Drive | The last words are there | #204 |
| **Settings > Backups and accounts > Google Drive > Your Drive files**. Open a folder and copy a project here | It arrives and opens | #29 |
| Restart, tap `Esc` as the HP logo goes, choose **WrOS recovery**, then **Show what happened**, then **Continue to the normal login** | Both work, and you can sign in | #5 |
| Change one sentence of an exported Word file in Google Docs on the phone, and bring it back as a new project | The sentence, the footnotes and the order are right | #10 |

Not on the laptop: #296 is about WrOS in a terminal window. #169 has nothing left to try. #170 is about Spotify. #291, #172 and #12 have nothing to see yet.

## 7. Over the next days

- Wi-Fi comes back by itself after every wake.
- The Backups page still says that the complete copy is recent.
- The battery's warnings come at 20% and 10%. At 8% WrOS saves, locks and sleeps.
- Your real project's word count goes up by what you write, and never down by itself.

## For the WrOS session

- I read this from the code at `46bca128`, the changelog, the RC37 designs, `docs/HARDWARE_CHECKLIST.md` and report 15. I tried nothing on a laptop.
- Every name in bold was searched for in the code. Two things I couldn't check: what RC36's row in the boot menu is called, and whether RC36 still offers RC37 after **Go back to**. The page says it doesn't. `verify_open_nixos_bundle` refuses an update that isn't newer than the last one applied, but `check_online` compares only the versions, so the page could offer it and then refuse it.
- Step 19: `look` in `crates/grimoire-copy/src/back.rs` sorts the copies by the clock of the laptop that made them. Report 16 has a test for it.
- Not in the list, because the app can't do it yet or it needs another computer: two laptops with one project, and a plain copy in `typst/` that another program changed.
- Question for the owner: should **Go back to** (step 22) be part of this hour? My pick: no. Step 21 shows that RC36 still opens your words, and it can't leave you on RC36. Do step 22 when a newly signed RC37 is ready.
