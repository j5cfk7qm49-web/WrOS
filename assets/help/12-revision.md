# Revision

Tools for going back over a draft.

## Next scene still in draft

*Next scene still in draft*, in *Tools › Revision* or `Ctrl-K`, opens the next scene in project order whose status isn't *revised* or *done*. Empty scenes are skipped, and it goes round to the start when it reaches the end. Work through a revision pass by setting each scene's status as you finish it (`s` on the corkboard steps it, or edit `status:` in the frontmatter).

## Echo words

*Echo words* lights up a word you've used again within about forty words of the last time, like the "the lamp… the lamp" that's easy to miss. Common little words and your characters' names are left out. Turn it on and off from *Tools › Revision* or `Ctrl-K`. It's off to begin with, and it only marks the page: nothing in the scene changes until you do.

## Read aloud

Hearing your prose catches what the eye skips: the missing word, the sentence that runs out of breath, the rhythm that's off. *Tools › Read aloud* (or `Ctrl-K` › *Read aloud from here*) reads the scene out loud from the sentence you're on, and highlights each sentence as it goes.

Start in a scene with something to read. When reading a chapter or manuscript, WrOS skips later scenes with nothing to say.

- `Space` pauses, and `Space` again goes on.
- `←` and `→` go back or forward a sentence; `↑` and `↓` do too.
- `Esc` stops. The cursor stays where it stopped, so you can fix what you heard.
- `m` marks the sentence in Revision notes.
- `-` and `+` slow down or speed up by a tenth, from 0.5× to 2.0×. The bottom line shows the current speed, and WrOS remembers it for next time.
- With Read chapter aloud or Read manuscript aloud, `n` and `p` move between queued scenes.

Notes (`%% … %%`) are never read out, and neither are the `*` and `_` around italics. A `[[link]]` is read as its words.

Read aloud keeps a picture mark like ![[map.png]] in one highlight, even right after a full stop.

Read aloud keeps pairs of initials together. If you leave a link unfinished, you can still step through the sentences before the next link. A sentence can end with a single letter, as in “She chose plan B.” You can jump straight to the next sentence.

Read aloud keeps decimals and numbers like “No. 7” together. This also works with digits in other scripts and when the number is a link.

### The voice

WrOS reads with whatever voice your computer has, and nothing leaves your computer:

- **On a Mac** and **on Windows**, the computer's own voice, already there.
- **On WrOS**, eSpeak NG, which WrOS includes.
- **On other Linux desktops**, Speech Dispatcher or eSpeak if either is installed (`sudo apt install espeak-ng`, `sudo dnf install espeak-ng`).
- **Piper** is optional and is not included in the WrOS image. A custom build needs a `piper` executable and a voice model with its matching `.onnx.json` file. WrOS searches `~/.local/share/piper-voices` for models. The supplied WrOS voice is eSpeak NG.

When there's more than one, WrOS picks the most natural. *Settings › Writing › Reading voice…* chooses a different one.

If a voice stops unexpectedly, WrOS stops reading and shows `the voice stopped` instead of skipping ahead. Put the cursor on the last sentence you heard and start the same reading again (*Read aloud*, *Read chapter aloud* or *Read manuscript aloud*), so you don't miss the one it was partway through. A chapter or manuscript reading picks up the scenes after this one again.

## Other passes

- *Check names for near-miss spellings* finds names that have drifted (see *The notebook and names*).
- `Ctrl-T` lists every note and TK you left for yourself.
- `H` in the outline shows how a scene has changed. On WrOS the versions come from the project's timeline, with older saved copies below them.
- *Writing sessions* show what changed in each sitting. On WrOS the sittings are marked in the timeline.
