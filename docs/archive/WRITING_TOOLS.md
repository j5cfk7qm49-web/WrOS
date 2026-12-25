# Offline writing and revision tools

> History. [WRITING_CHECKS](../WRITING_CHECKS.md) describes the checks today.

## Current functionality versus planned integrations

Current: spellbook/Hunspell locale spelling, personal/notebook vocabulary, suggestions, notes/TK handling, find/replace, echo/revision aids, scene history and sentence-level local TTS are preserved. Opt-in **Harper 3.2 grammar/common source diagnostics are integrated and tested**, alongside independent spelling; read [permission, source, model and evidence boundaries](../WRITING_CHECKS.md). M7b adds qualified Nabokov/proselint, the offline WordNet reader, author voice profiles and a unified revision dashboard. Historical Debian M7b software/VM evidence and the trained-worker CPU-denial boundary are in [M7B](M7B.md) and [archived STATUS](STATUS.md). See [NixOS qualification](../NIXOS_QUALIFICATION.md) for the current platform procedure.

M4a now also supplies tested source-linked pins with original-source editing, independent card scroll and semantic anchors. See [PINS](PINS.md). The separate initial [M4b journal](JOURNAL.md) is now tested: sampled saved-Project facts plus original Markdown reflections, not a gross/time ledger. [M4c scratchpad/handoff](WORKFLOW.md) now preserve original notes, promote one independent saved scene snapshot, and show a user-authored next-open intention. Explicit starters and per-workspace pin sets are described in [WORKSPACES](WORKSPACES.md).

## Evaluated dependencies

| Engine/resource | Evaluated version/license | Runtime and integration decision |
|---|---|---|
| `harper-core` | 3.2.0, Apache-2.0 | Rust 2024, embeddable/offline. Curated/FST dictionary, mutable/merged personal vocabulary, `Document`, `LintGroup`, overlap helpers. Integrated optional grammar alongside independent spelling. Includes bundled POS/neural inference, not non-AI; explicit permission; exact Brill/POS pins and [model/notice review](../model-licenses.json) |
| `viewflow/nabokov` | exact source 26.7.10, MIT | Pinned CPython 3.13 / spaCy 3.8.16 / en_core_web_sm 3.8.0; separate single-run consent, no detector rules or runtime downloads. Complete source/model/notice identities and CPU limits in M7B.md |
| `amperser/proselint` | exact source 0.16.0, BSD-3-Clause | Standalone non-model adapter, no Vale. Only the pinned source/output contract is accepted; an older system proselint is not substituted silently |
| Princeton WordNet / Open English WordNet | WordNet permissive notice / OEWN CC BY 4.0 + inherited attribution | Exact Princeton WordNet 3.0 data is bundled and verified for senses/antonyms; OEWN remains unbundled. Neither package replaces independent native spelling |
| Piper/eSpeak | Engines evaluated in existing TTS code; voices have separate licenses | NixOS WrOS includes eSpeak NG. Piper is optional and requires an installed executable and voice model; no cloud voice dependency |

Source links: <https://crates.io/crates/harper-core/3.2.0>, <https://github.com/Automattic/harper>, <https://github.com/viewflow/nabokov/blob/main/pyproject.toml>, <https://github.com/amperser/proselint/blob/main/pyproject.toml>, <https://wordnet.princeton.edu/>, <https://github.com/globalwordnet/english-wordnet>. License metadata and bundling status are recorded separately in `software-licenses.json`.

## Common diagnostics: M7a and M7b implemented

A diagnostic carries engine/rule/category/severity, document identity and revision hash, original-source UTF-8 byte start/end, message/suggestions, narration/dialogue/notes/research context and suppression key. Engines that report characters or line/column offsets must map through tested Unicode source tables. Markdown stripping, curly quotes and footnotes must not shift highlights onto unrelated prose.

Run revision-tagged jobs off the input thread; discard stale results and deduplicate overlapping equivalent findings. Give Harper correctness checks precedence, Nabokov grammatical passive analysis precedence and proselint specialized usage/cliché checks precedence. Keep all provenance and rule-specific toggles. Apply a suggestion only after explicit writer action, never silently.

Drafting: spelling/major grammar, low interruption. Revision: selected readability/style patterns. Deep Analysis: explicit broader rhythm/repetition/voice analysis. Quoted fictional dialogue remains prose, not an external quotation to suppress wholesale. Notes and research have their own policies and do not affect project statistics by default.

## Respecting literary style

Do not call every passive, adverb, fragment, repetition or long sentence an error. Show patterns of possible accidental complexity, overuse and reader difficulty. Readability grade is not quality. Voice profiles use enough author-selected material and present deviations as information, not corrections. No overall literary-quality score.

## Revision and long-form extensions

The current revision dashboard combines implemented grammar/prose findings and review states with original-source navigation. The initial anchored Revision notes workflow now adds local comments, review states and explicit re-anchoring through the retained editor. Durable document IDs follow owned moves; exact quotes, source revisions and guarded sidecars preserve manuscript and metadata originals. See the offline Revision notes help and FEATURE_REVIEW.md for bounds and qualification. Continuity tracker uses explicit facts, scene chronology and character knowledge. Unified export preflight checks continuity and revision notes. Anchored comments, variants and named milestones use separate guarded stores.

On WrOS, every project keeps a local Git timeline of small saves, writing sessions and changes from Drive. `H` in the outline shows a scene's versions newest first, with session dividers and older saved copies below. For a project that syncs, the timeline also goes to `WrOS-History/<project>/timeline/` as Git bundles. These contain the journal, productivity figures and review notes in plaintext, like the project. Outside WrOS, Writing sessions remains opt-in and local. See [Saving, history, backup, synchronization and mobile](../SYNC_AND_BACKUP.md#project-timeline).

## Footnotes, publishing and read-through

Baseline exports native DOCX, EPUB and Markdown, and PDF through the Typst that WrOS brings. Public Markdown footnotes have bounded validation and native Word, EPUB and paperback rendering. Package and rendered-placement tests exist; their existence does not establish a current passing run or universal pagination. Never silently substitute endnotes. Keep annotations/scratchpad/private material out of publication.

Read the current scene, chapter or remaining manuscript aloud. Space pauses, n/p move between queued scenes, and m marks the current sentence for revision. Reading voice selects an available local engine. Queue progress remains in memory.

## Acceptance and performance gates

Before M7/M8/M9 release: deterministic Unicode/Markdown/dialogue offset fixtures; stale-result/cancellation/dedup tests; once/project/global ignores and dictionary migration; WordNet sense/antonym fixtures; adequate-material voice profiles; explicit continuity truth examples; annotation relocation; reversible diff/restore; DOCX package XML plus multi-page PDF checks. Benchmark RSS/latency/idle CPU on representative low-power hardware and record Python/spaCy/model costs separately. No model download or manuscript network request may occur during normal offline checking.

## M3b routing boundary

Both editable views now have independent Editor state; spelling, find/replace, clipboard and history commands target the focused document. Bulk project replacement/undo and name fixes update any matching inactive editor before autosave. The document registry is available as a prerequisite, but those diagnostics were not implemented by M3b itself. The later [M7a slice](../WRITING_CHECKS.md) now adds the bounded revision-tagged worker, real optional Harper and scoped ignores, without competing source ownership. The shared existing dictionary and clipboard are not duplicated per pane.

## Recorded M5 productivity

Advanced goals/calendar/rest days, five sprint variants/retained breaks, optional collection and frozen daily exercises now use actual source-range operations and conservative injected-clock spans, not old net baselines. This is 30 original exercises, not the 1,000-plot M6 corpus. Native words and bounded source word units are distinguished; keyboard-pair time is not exclusive-human-typing proof. Full implemented behavior, controls, tests and limits: [DAILY_CHALLENGES](DAILY_CHALLENGES.md).

## M6 original Story Spark

The separate [Story Spark](STORY_SPARK.md) now supplies 1,047 agent-accepted original plots and 84 usable exercises, real offline selection/rerolls/daily/history/favorites and original-source actions. See [corpus provenance/review limits](../CHALLENGE_LIBRARY.md). Spark itself does not implement linguistic services. Later [M7a](../WRITING_CHECKS.md) now adds optional Harper; M7b Python analyzers, WordNet and voice are implemented under qualification; structured facts and publishing footnotes are implemented in separate modules. Task/outline captures remain honest Markdown source notes; qualitative completion is self-reported.
