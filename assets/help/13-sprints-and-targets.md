# Sprints & targets

## Word targets

*Project › This project › Goals…* holds what you're aiming for, in four rows. Go from one to the next with `↑↓`, `Tab` or a click, and type:

- **The whole project**: how many words the finished draft should have. 80,000 to begin with.
- **Done by**: a day you'd like to be finished, if there is one. Write it the way you'd say it: `March 1`, `1 March 2027`, `2027-03-01`, `12 weeks`, `in 3 months`. The line below says which day that is and how many words a day it takes from here. WrOS uses the word count at the start of today, even if you have cut words since then. If you started at or above the goal and cut back below it, WrOS counts from what you have now. Empty is fine, and most projects are happier without one.
- **Each day**: how many words make a good day. With a date it's worked out for you, and you can still write your own.
- **Start from**: numbers to begin with, one `←→` or click away. *A novel* is 80,000 words, 1,000 a day. *A short story* is 5,000 words, 500 a day. *A month of drafting* is 50,000 words in thirty days, today the first of them, so 1,667 a day.

Clearing **Done by** clears the month preset and restores your last saved daily target. The project target stays as it is.

`Enter` keeps them, `Esc` leaves them as they were.

The bottom bar shows where you are: the project's words against its goal, and *today*, which is what the project has grown by since midnight. It goes below zero after a day of cutting, and turns to the accent colour once you reach the day's number.

A single scene can have a target of its own, in *Scene details…* (`i` in the outline). The page's title then shows how far along the scene is, like `Scene One · 812 / 1,500`, and so does its card on the corkboard.

The goals are kept in the project's `project.toml` (`target_words`, `finish_by`, `daily_target`), and a scene's in its own file (`target`). Moving the cursor leaves your daily target alone.

Notes and TKs never count. The outline and scene counts always include footnotes. In the project's count and today's, press `f` in *Tools › Progress › Edits…* to include or leave them out.

## Progress

*Tools › Progress › Progress…* (or a click on the word count at the bottom left, or `Ctrl-K` › *Progress*) shows how the project is coming along:

- **The project** against its goal, as a bar.
- **Today**: what you've written, against what you aim for in a day.
- **This week**: how much you've written this week, shown when the count differs from today's.
- **Lately**: about how many words a week you write, once there are enough to say.
- **The goal**: roughly when you'll reach it at that pace. With a date of your own, how many words a day get you there by then.
- **Each week**: the last eight weeks, as bars.
- **Each chapter**: how long every chapter is, side by side, with the one you're writing in the accent colour. A quick way to see which one runs long. In a small window it makes room for the rest. If there are too many chapters to fit, the chart follows the one you open.

`g` changes the goals.

Except for the chapters, these counts follow the footnote switch. Switch it any time to see today's
words, the recent weeks and your pace with or without footnotes. Days recorded
before WrOS started keeping both counts show their original numbers. If you
upgrade during a writing day, the project total and today's words keep the
original count until the next day, both in the bottom bar and on this page.

It's there to encourage, never to nag. There are no streaks and no days in a row, and a quiet week is just a short bar. WrOS starts keeping the record the first time you write with this version, one line a day in the project's hidden `.grimoire` folder, so the weeks fill in as you go.

## Sprints

*Start a sprint…* (menu or `Ctrl-K`) asks for a number of words and minutes: 500 words and the Pomodoro's length to begin with. `Tab` moves between the two, digits change them, `Enter` starts and `Esc` cancels.

The Pomodoro starts, and the status bar counts the sprint: `sprint 212/500 · 14:32`. Reaching the goal says so once, quietly. `F3` (or *Stop the sprint*) ends it early.

There are no streaks and nothing to keep up with. A sprint is just a sprint.
