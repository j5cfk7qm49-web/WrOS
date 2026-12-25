# Writing checks

Spelling, grammar, style, the dictionary and voice profiles all run on the laptop. None
of them sends text anywhere or downloads anything. How to use them is in help 06 and 35
to 37.

| Tool | What it does | Comes from |
|---|---|---|
| Spelling | Four kinds of English, with the writer's own words | Spellbook, with Hunspell word lists |
| Grammar | Mistakes, usage and punctuation, in three strengths | Harper 3.2.0 |
| Readability, rhythm and repetition | Counts and patterns, with presets for fiction | WrOS (`prose_metrics.rs`) |
| Usage and clichés | A short list of known traps | proselint 0.16.0 |
| Style for fiction | A closer look at one text, on request | Nabokov 26.7.10, with spaCy |
| Dictionary | Meanings, synonyms and opposites | Princeton WordNet 3.0 |
| Voice profiles | How a text differs from texts the writer chose | WrOS (`voice_profile.rs`) |
| Read aloud | Hearing the text | eSpeak NG. Piper needs its program and a voice |

A finding is something to look at, never a verdict. WrOS gives no score for quality,
because a fragment, a passive or a long sentence can be right. Speech in quotation marks is
checked for grammar and left alone for style.

## Permission

Harper has a small language model inside, and Nabokov a larger one. So both wait for the
writer:

- **Once** (`r`, then `y`) checks this text now. Nothing is saved.
- **Live** (`l`, then `y`) keeps grammar checks on for this project, on this laptop, in
  this folder. A copy of the project elsewhere asks again. So does a new version of Harper:
  the step from 2.13 to 3.2 did.
- Nabokov asks each time.

`checks.json` in the project and `~/.grimoire/writingdeck/checks-global.json` hold the
choices and the rules that are turned off. Neither holds any of the text.

## Finding the right words

A finding points at the text as it was when the check began. Before WrOS marks or changes
anything, it compares the text again and drops findings that no longer fit.

- Places are counted in bytes, letters and UTF-16 units, and tested with accents, Chinese
  characters and curly quotes, so a mark never lands beside its word.
- Code, links, private notes (`%% … %%`) and TKs are left out. Footnotes, notes and
  research are checked only when the writer asks.
- A suggestion changes the text only when the writer chooses it. It is one step for Undo,
  and doesn't count as words written.
- When two tools say the same, WrOS shows it once and names both.

## Limits

| | |
|---|---|
| Text for one grammar or style check | 64 KiB. Longer text is refused, never cut short |
| Findings | 256 |
| proselint and Nabokov | 30 seconds of processor time and 60 seconds in all, then they are stopped |
| Voice profile | At least 5,000 words, 40 passages and 150 different words. A comparison needs 300 words |

Checks run beside the editor, so typing never waits. A grammar check that has begun can't
be stopped, but its result is thrown away. Live checks wait 0.9 seconds after the last key,
or 2 seconds in low-power mode.

## How they are packaged

- Harper, with its Brill and POS parts, is part of the app. All three stay at one version.
- [prose-runtime.nix](../nixos/pkgs/prose-runtime.nix) builds the Python tools offline from
  [the list of exact files](python-tools-lock.json), for CPython 3.13.
  `nixos/modules/base.nix` tells the app where they are.
- `nix build .#wros-prose-runtime` builds them. `rust-suite` and `app-suite` test them.
- `tools/audit-writing-checks-assets.py`, one of the repository gates, compares the models
  and word lists with [the record](model-licenses.json).

The licences are in [model-licenses.json](model-licenses.json),
[prose-model-licenses.json](prose-model-licenses.json),
[python-tool-notices.json](python-tool-notices.json) and
[lexicon-licenses.json](lexicon-licenses.json). Where the training texts of the models come
from hasn't been reviewed independently.

## Earlier pages

The archive has the pages this one was made from: [grammar](archive/WRITING_CHECKS_M7A.md),
[style, dictionary and voice](archive/M7B.md) and
[the comparison of tools](archive/WRITING_TOOLS.md).
