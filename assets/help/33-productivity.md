# Recorded edits, goals and daily challenges

Open **Tools › Progress** and choose **Goals…**, **Calendar…**, **Sprints…**, **Edits…**, **Collection…** or **Challenges…**. In Ctrl-K, look for **Advanced goals**, **Calendar and rest days**, **Advanced sprints**, **Productivity ledger**, **Milestone collection** or **Daily challenges**. The original daily/project/scene goals and basic sprint controls remain available separately.

## Recorded, not inferred

The local ledger observes actual text replacements in both source editors. Keyboard input, deliberate paste, find/spelling replacements, formatting, undo/redo and explicit history restoration have separate origins. Programmatic loads and external-file adoption are not authored input. Ordinary Markdown stays authoritative; no manuscript prose is copied into these JSON records.

Word policy v1 counts whitespace-delimited source units containing alphanumeric characters, excluding private notes/TKs and Markdown footnote labels. Code and link destinations can count. A surviving character preserves a unit's identity while you grow a word. Full selection replacement removes and adds units, even when the final word count stays the same. Formatting markers do not re-author the inner prose. The ledger tracks footnote additions, deletions and reclassification separately.

Footnotes start on. Press `f` in Edits to switch them off or on for ledger goals, the project total and today's words in the lower bar, the Progress page and daily net in the writing journal. The daily record uses the native whitespace count and skips footnote references and definitions when you switch footnotes off. Earlier days and journal facts with only one count keep that number. See *Sprints & targets*.

Gross input additions/deletions exclude undo, redo and historical restoration. Recorded editor net includes their signed changes and footnote transfers, but not file creation/import/promotion/reordering or external changes. Paste is included in input-addition goals and excluded from keyboard-only goals. A change of source or mode never invents an interval of writing.

Activity credits only a pair of observed edits in the same document/mode within the idle cutoff. No startup, idle tail, offline or reboot time is added. Keyboard-pair time is labelled as such, **not proven exclusive typing time**. Monotonic duration cannot be converted into a particular civil day after an ambiguous wall-clock/timezone change; those milliseconds are unassigned. DST uses IANA civil dates when available; the actual fixed UTC offset is always recorded.

The v1 whole-source measurement bound is 262,144 bytes per mutation. Above it, words are explicitly unmeasured, not zero; known character/operation counts remain. Do not interpret this bounded implementation as incremental parsing, low-power qualification or a unified publishing source map.

## Controls

| Where | Controls |
| --- | --- |
| Every dialog | Arrows choose, PgUp/PgDn scroll, r reloads/retries metadata, Esc goes back, and F1 opens this help |
| Edits | t tracking; m Drafting/Revision/ReadThrough; f footnotes; i idle seconds; a optional milestones; n quiet notices; d challenges |
| Goals | n metric/period preset, then edit its numeric target; Space enabled/disabled; Delete removes only selected goal metadata |
| Calendar | n offline November 50k preset; Space toggles selected rest date; b/e start/end ISO dates; g target |
| Sprints | n variant/target; p pause/resume; x stop; b optional timed break; k skip a break while retaining its record |
| Collection | a optional milestone enable/disable; n quiet notices; earlier awards are retained |
| Challenges | a accept; c check a measured criterion; x explicitly self-report a subjective exercise; R explicitly reroll; f future filters; left/right dates |

Pasted commands in these read-only pages are ignored; they cannot accept/reroll tasks, toggle preferences or change hidden prose. Target/date fields accept only their bounded numeric/ISO input. Escape cancels field input. All source undo, selection, save, conflict and recovery safeguards remain in place.

## Goals and calendar

Advanced goals cover daily, Monday–Sunday weekly, monthly, native current project and scene words, observed active minutes, Revision-mode operations, footnote additions and configured deadline windows. The native project and scene word goals always include footnotes, as do the scene and outline counts.

The offline November preset targets 50,000 **recorded editor net words** over November 1–30. It is not affiliation, endorsement or certification of new exclusive typing. Start/end, target and rest days are explicit choices. Pace includes today if it is a working date; ahead/behind compares the end-of-day plan. Forecast requires at least three recorded work dates and assumes the mean of the last at most seven recorded dates repeats, including cuts. Missing days are not silently zero, forecasts are estimates, and no workdays left yields an unavailable pace rather than division by zero. Earlier calendar configurations are retained when a new preset replaces one.

## Sprints and milestones

Time, net-word, revision, no-editing and measured-challenge-linked sprints use monotonic running time. Pause excludes later edits until explicit resume. Optional breaks pause the work sprint and have their own retained elapsed record; finishing a break does not force work to resume. Restart shows the last checkpoint paused: wall-clock absence is never added. If the ledger is only incomplete for a while, say while a fold can't finish, a word sprint keeps going and counts those words once history is back. Pausing, stopping or starting a break in a running word, revision or challenge sprint waits until then too, so the words you wrote first still count. Timed sprints, ordinary breaks and paused sprints without pending words pause and stop right away. If a reopened sprint still has words waiting to be counted, stopping it or starting a break waits too. If WrOS closes while history is catching up, the sprint opens paused and counts those words once history is back. If you write before then, the sprint keeps the confirmed words and marks the new interval incomplete. Changes to Productivity settings in another window may have to wait until recovery finishes. Only edits WrOS couldn't record end its count. A recovered sprint counts only the edits saved by its own window. Other windows can keep recording edits, but they wait for the first window to finish counting its sprint or close. If the sprint or break changes as you press a timer key or enter a break duration, check the current timer and try again. This includes another window resuming the same sprint. If recovery finishes the sprint, Stop keeps it completed. Reopen the break prompt to confirm a standalone timer. If a save is interrupted, reopening keeps the last confirmed count and can mark the new interval incomplete. A no-editing experiment **never discards a deletion**; the deletion is retained and the restriction is reported as broken/uncertain.

Challenge actions require readable settings so WrOS can confirm challenges are enabled. Challenge completion saves separately from optional milestones. Accepting or completing measured work needs a saved edit ledger and a fresh reading. A timer save failure alone does not block it. Rerolls and retries of saved milestones can proceed without one while challenges remain enabled. If a milestone cannot be confirmed, press `r` to reload once settings are available. On the completed exercise, retry with `c` for measured work or `x` for a self-report. This keeps the original completion time and never awards it twice.

Milestones are optional, deduplicated and non-punitive. Keyboard additions and revisions are measured quantities, not quality judgments. Finished-source statuses are author assertions; learning and subjective exercises are explicit actions/self-reports. Disabling retains the collection and awards nothing new. Notifications default to quiet and never interrupt focus writing.

## Daily challenges and persistence

The bundled bank contains 30 original MIT exercises across all ten categories. It is a small usable exercise bank, separate from M6 Story Spark’s 1,047 agent-accepted original plots and 84 exercises; see Story Spark help for its original-content review limits.

Assignments persist by local civil date with creation timezone, stable record references, source stamps, seed, bank version, filters and lifecycle history. A reboot does not reroll; a repeated date retrieves its existing assignment, including after timezone travel or DST. The initial set prefers recent-unseen exercises; explicit rerolls refuse a hidden repeat when their eligible pool is exhausted. Filters do not silently replace today's tasks. No assignment is fabricated for a past missing date.

Accept a measured task before working, use its stated Drafting/Revision mode, then checkpoint real edits with Ctrl-S and press c. Work before acceptance is excluded. Subjective creative/reading tasks use x and stay **SelfReported**, never automatic prose/reading verification. Disabling challenges generates no new assignments and sends no challenge notice.

Your settings in `productivity.json` can grow to 64 MiB. Sprint history and past calendars have no count limit.

A WrOS from before rc36 can't read settings with a sprint count still waiting for edit history, settings over 1 MiB, or settings that keep more than 128 sprints or 120 past calendars. A checkpoint can save while the count is still pending. The file stays safe, and a newer WrOS opens it again. Before you go back that far:

1. Close other windows and open the project here once more.
2. In Sprints, pause a running timer with `p`, or stop it with `x`. If the save fails, stay on this version, restore write access if that's the reason, and press `r` to read the settings again. A refused command isn't repeated, so look at the timer: if it's still running, press `p` or `x` again. `p` on a paused timer starts it.
3. See that the timer is paused or finished and that it was saved, then close WrOS.
4. Look in the project's `.grimoire/writingdeck/productivity.json`. If it still contains `held_unsettled` or `held_gain`, the count is pending even if the save succeeded. Stay on this version until the edit history catches up. Open the project and press `r` in Sprints to retry, then check the saved file again.

Once the ledger passes 1,024 files or 8 MiB, WrOS folds days before today into fewer files. Folding can combine older recorded groups, so the group count in *Tools › Progress › Edits…* can go down. Your recorded words and active time stay the same, and the original files are kept in `.grimoire/writingdeck/ledger-archive/`. One exception: if you go back to rc35 while a fold was cut short after it moved files, rc35 can show smaller totals. Come back to rc36 and it finishes the fold, so your totals return. Only one copy of WrOS folds at a time. Close rc35 before you open the same project in rc36, because running both at once can count an rc35 save twice or leave it out. Folding needs Linux, where WrOS ships. On other systems WrOS never folds, so nothing moves while another copy reads the ledger. If a fold was cut short, WrOS finishes it before it saves new edits for that day, and holds those edits until it can. If a fold can't finish, Edits says the ledger is incomplete at the next checkpoint and keeps every file. Press `r` to try again. `grimoire wros check-config PROJECT` only reads the ledger and never folds it.

Metadata uses bounded, checked, guarded files under `.grimoire/writingdeck/`. Future/unknown/corrupt/conflicting files are preserved, not overwritten as defaults. If a save stops partway through, WrOS tries to checkpoint the running sprint with just the edits already recorded. The remaining edits stay in memory for retry. Press `r` in the same window to finish saving. If you force quit first, a partial count can reopen marked incomplete even when it reached the target. If sprint settings can't be saved, WrOS still records paused edits in a writable ledger. They never add to the recovered sprint. WrOS still tries to record edits for a running sprint unless an earlier count is waiting for recovery. In that case WrOS first tries to flag the interrupted count with an empty `interrupted-sprint-v1-…` file beside settings. It applies only to that saved interval. If neither file can be saved, new edits wait in memory until retry. Check the warning before quitting because the sprint total may be missing those edits. Normal quit/project switch requests a checkpoint; explicit force quit can lose uncheckpointed metrics or timer intervals, never an excuse to claim they were recorded. This is controlled failure handling, not power-loss, locking/CAS or hostile-filesystem certification.


Capital S on Daily challenges opens the separate optional Story Spark assignment. Its completion is explicitly self-reported, not a measured M5 criterion. Timed sprint targets are minutes; Spark timer completion does not prove creative completion.
