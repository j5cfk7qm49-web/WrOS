# WrOS desktop application: vision and design questions

Status: early design for discussion. The owner requested a separate graphical application, Windows first, architected for later macOS and Linux, with a Mac OS 9–inspired appearance, a self-contained OS-like feel, full WrOS feature parity as the destination, and sync with WrOS. The owner has chosen the contained desktop and tiling direction below; other specific options remain proposals until chosen. This is later work, not a numbered RC or an implementation commitment.

## Experience

The application should open into a coherent writing environment in which the writer can move among writing, Brain, Library, reading, Review and settings without juggling unrelated programs. The Mac OS 9 influence is primarily visual: explore its colors, borders, menus and pixel-era character without requiring a separate desktop screen. Controls, navigation and behavior should be consistent between the desktop app and WrOS rather than imitating classic Mac behavior for its own sake. Adapt only where a platform or input method requires it, while keeping actions discoverable and familiar. Start with visual mock-ups rather than assuming which historical elements the owner wants; ensure readable typography, scalable UI, keyboard access, screen-reader compatibility and modern display support. Do not assume particular Apple artwork or exact copies of system assets are available for use.

### Workspace and windows — chosen direction

The owner prefers **one contained desktop** inside the application, with tiling window-manager behavior rather than ordinary independent Windows windows. Views such as Write, Brain and a book should behave like parts of one enclosed writing OS, with layouts that can be arranged and resized inside the app. This supports the desired self-contained feel and gives the desktop app room to carry over WrOS workspace concepts. The desktop implementation must not depend on Sway: investigate which shared layout models and commands can be reused and implement the platform-specific presentation as needed.

Explore flexible splits, focus mode, swapping, resizing, tabs/stacking and saved layouts, while keeping the exact controls and presentation open for mock-ups and owner review. Native detached windows are not the preferred direction; do not make them a requirement. Investigate multiple monitors and host integration without assuming the contained desktop supports them automatically. Design consistent keyboard, mouse and accessibility behavior, including a clear way back to the host OS.

On first launch, open full-screen by default. Remember the window size and display mode the writer last chose and restore them on later launches, with an obvious way to exit full-screen and return to the host OS. The owner does not currently want a separate desktop or a collection of desktop shortcuts and widgets. Open to the last working context, whether a writing project, Brain/outliner, reader or another view, and restore its useful position, focus and layout where safely possible. Preserve recovery prompts and handle missing or unavailable content gracefully. Revisit a desktop only if a concrete need emerges across WrOS and the app. Remember the current layout separately on each device. Let the writer save named layouts and sync them between devices as an option, without automatically forcing a large-screen layout onto a smaller screen. When applying a shared layout, adapt safely to the available space and retain access to every view; define and test the exact adaptation and selection flow.
## Themes

Support the same themes as WrOS for a familiar, consistent experience, while allowing additional desktop-specific themes that take advantage of graphical flexibility. Theme selection should remain adjustable and readable, including controls, menus and focus states. Decide later whether a desktop-specific theme can be adapted to other WrOS renderers; do not assume every graphical effect is available in the terminal.
## What is inside

Aim for the same writer-facing capabilities as WrOS: manuscript and project management; source, distraction-free and visual Typst editing; Brain notes, types, links and relationships; Library and book import; PDF/EPUB reading, highlights and notes; Study/Review; search; settings; and optional plugins. Preserve native menus and an integrated find-anything command, rather than requiring users to learn a separate product for each area. The optional Hanzi Mastery and modular synth plugins belong to the wider vision; investigate platform availability and compatibility individually.

Full WrOS parity is required for the first proper desktop release. Earlier release candidates are welcome for testing while features are still being completed; clearly identify missing or incomplete capabilities. Define a feature-by-feature parity matrix once implementation is planned. Host-level features need an honest equivalent: for example, updating the desktop application is distinct from updating WrOS itself; the application cannot assume ownership of Windows sign-in, system lock, wireless connections or hardware settings. Identify what stays in the host operating system and what WrOS can use through supported APIs. The owner decides any meaningful compromises.

## Reading and note-taking sessions

The owner proposes an integrated, adjustable SQ3R-inspired cycle, with these initial stages:

1. **Survey and question — 5 minutes:** scout a chosen range, review its structure and establish questions.
2. **Read and outline — 15 minutes:** read the source and make an outline or notes, retaining source and page links where available.
3. **Reflect and review — 5 minutes:** remove the source text from the screen to encourage independent recall and summarization. Provide a blank space to write the reflection, and clarify with the owner how existing notes and other on-screen text should be handled. Source access for checking and correction must remain possible at an appropriate point without losing the reflection.
4. **Break — 5 minutes:** invite a genuine break before another cycle, continuing the earlier proposed break.

Explore a shared workflow for WrOS and the desktop application, including reader and Brain integration, safe saving and source identity, optional later review, terminal and graphical layouts, and the current sprint/timer implementation. Allow the writer to adjust durations, pause, extend, skip or stop without losing notes or penalizing progress. This is inspired by SQ3R and Pomodoro; do not claim the precise timing is a proven optimum or an established protocol. Exact prompts and controls remain for owner review; no RC is assigned.
## Focus and distractions

Offer an adjustable focus mode: the writer chooses which WrOS controls and panels to hide and whether WrOS should also quiet host notifications where the operating system supports it. Ask before changing a host setting, preserve its previous state and restore it when focus ends where supported. Investigate host permissions, API limits, unexpected exits and user changes made during a session; do not claim notification control on unsupported platforms. Keep controls accessible and make exiting focus mode obvious.
## Files and projects

Use a WrOS folder as the default home for projects and library content, while allowing the writer to open files from elsewhere or import copies. Clearly distinguish opening an existing file in place from importing a copy; do not silently move or overwrite originals. Define how externally located files participate in sync, backup, missing-file recovery and changes made outside WrOS, and make those choices clear before promising cross-device availability.
## One library across devices

A writer should be able to create notes, highlights, books and manuscripts on WrOS, open them in the desktop app, and continue work in the other direction. Design for local work without an internet connection, visible sync status, safe reconnection and recoverable conflicts when both devices change something. Use the agreed recovery-phrase and Drive direction subject to its eventual design, and verify backup and fresh-device restore. Keep original book files and user-created content under the writer's control.

Use the same Google Drive and recovery phrase as WrOS. Prefer automatically syncing projects, Brain notes, the outliner, cards, source metadata, highlights and their links while keeping books and other media available for selective download rather than automatically downloading every file to every device. Notes, cards, citations and recorded highlights must remain readable and usable without a local copy of their source media; indicate when opening the original requires a download. Research and test stable identities, missing files, interrupted downloads, offline behavior, media retention and safe deletion. If selective media sync cannot preserve these guarantees reliably, present the evidence and use full sync as the fallback the owner has accepted. Plan shared, versioned data formats and check compatibility between versions; don't let a new desktop version silently make a laptop's data unreadable. Test real two-way interoperability with both devices, offline edits, partial transfers, missing attachments and recovery. A separate phone companion shares the broader sync design but is not assumed to have the full desktop manuscript editor.

## Shared foundation, distinct interfaces

Research reuse of WrOS's writing, Brain, reading, sync, data and plugin logic behind interfaces suitable for multiple platforms. The Windows application must not depend on Sway; WrOS may still use Sway for its graphical layout and retain its own terminal layout. A shared function should behave consistently across products while respecting host-specific capabilities and accessibility. Investigate cross-platform GUI frameworks and existing components at implementation time; compare maintenance, licensing, real platform support, packaging, performance and testability before choosing.

## Candidate stages — not an approved schedule

1. Compare visual and window-management concepts; validate the preferred design with the owner.
2. Prove a shared core and a small Windows shell can open a disposable project and preserve data; verify an offline round trip with WrOS.
3. Grow the application through usable writing and connected knowledge/reading workflows, checking parity and sync as features land.
4. Add optional plugins and remaining capabilities; qualify macOS and Linux releases once ready.

Actual development order and milestones remain for the owner to choose. Release candidates may precede completion for testing; the first proper release requires full parity with WrOS, including honest, owner-reviewed equivalents or limitations for host-level functions.

## Acceptance goals for a future release

- The writer can work offline, save, reopen and recover without losing a document; an interrupted update doesn't destroy work.
- Shared content round-trips between WrOS and Windows, including representative notes, relationships, highlights, attachments and manuscript edits. Conflicts are visible and recoverable.
- The UI supports keyboard navigation, readable scaling and accessible controls, with Windows integration tested on a real supported system. Later platforms are qualified independently.
- The desktop app and WrOS terminal remain usable if optional plugins or online services are unavailable. Report each feature's actual parity and limitations, rather than claiming an all-or-nothing outcome.
