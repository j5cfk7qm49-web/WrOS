# Sprints & targets

## Word targets

*Project › This project › Goals…* sets how many words the project is aiming for and how many a day. Type the numbers, or start from a preset:

- **A month of drafting**: 50,000 words, about 1,667 a day for thirty days.
- **A short story**: 5,000 words, 500 a day.
- **A novel**: 80,000 words, 1,000 a day.

They're kept in the project's `project.toml`, so you can change them there too:

- **The project**: `target_words` in `project.toml` (80,000 to begin with). The status bar shows the same project count against this target as the Progress page. Both follow the footnote switch in *Tools › Progress › Edits…*.
- **Each day**: `daily_target` in `project.toml`. *today* in the status bar is what the project has grown by since midnight. Press `f` in *Tools › Progress › Edits…* to include or leave out footnotes. The count goes below zero after a day of cutting, and turns to the accent colour once you reach the day's target.
- **A scene**: `target:` in its frontmatter. The page's title then shows the scene's progress, like `Scene One · 812 / 1,500`, and the corkboard shows it on the card.

Notes and TKs never count.
The outline and scene counts always include footnotes.

## Progress

*Tools › Progress › Progress…* (or a click on the word count at the bottom left, or `Ctrl-K` › *Progress*) shows how the project is coming along:

- The project's words against its goal, as a bar.
- **Each week**: what you wrote in each of the last eight weeks, as bars.
- **Your pace**: about how many words a week you've written lately, and roughly when you'll reach your goal at that pace.
- **Today**: what you've written so far, against what you aim for in a day.

These counts follow the footnote switch. Switch it any time to see today's
words, the recent weeks and your pace with or without footnotes. Days recorded
before WrOS started keeping both counts show their original numbers. If you
upgrade during a writing day, the project total and today's words keep the
original count until the next day, both in the status bar and on this page.

It's there to encourage, never to nag. There are no streaks and no days in a row, and a quiet week is just a short bar. WrOS starts keeping the record the first time you write with this version, one line a day in the project's hidden `.grimoire` folder, so the weeks fill in as you go.

## Sprints

*Start a sprint…* (menu or `Ctrl-K`) asks for a number of words and minutes: 500 words and the Pomodoro's length to begin with. `Tab` moves between the two, digits change them, `Enter` starts and `Esc` cancels.

The Pomodoro starts, and the status bar counts the sprint: `sprint 212/500 · 14:32`. Reaching the goal says so once, quietly. `F3` (or *Stop the sprint*) ends it early.

There are no streaks and nothing to keep up with. A sprint is just a sprint.
