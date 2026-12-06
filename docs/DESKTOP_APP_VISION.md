# WrOS desktop application: vision and design questions

Status: early design for discussion. The owner requested a separate graphical application, Windows first, architected for later macOS and Linux, with a Mac OS 9–inspired appearance, a self-contained OS-like feel, full WrOS feature parity as the destination, and sync with WrOS. Specific options below are proposals until chosen. This is later work, not a numbered RC or an implementation commitment.

## Experience

The application should open into a coherent writing environment in which the writer can move among writing, Brain, Library, reading, Review and settings without juggling unrelated programs. Visual inspiration could include a menu bar, desktop-like background, expressive windows, compact controls and a consistent pixel-era identity. Start with visual mock-ups rather than assuming which historical elements the owner wants; ensure readable typography, scalable UI, keyboard access, screen-reader compatibility and modern display support. Do not assume particular Apple artwork or exact copies of system assets are available for use.

### Workspace and windows — options

- **One contained desktop:** Views appear as movable/resizable windows inside one application window. It most directly supports an OS-within-an-app feel and one consistent workspace, but internal windows may not integrate with the host taskbar or span displays naturally.
- **Host windows:** Each view is a normal Windows window with a shared WrOS identity. Host snapping, taskbar and multi-monitor behavior come naturally, but the experience can feel less self-contained and the historical look may be constrained by the operating system.
- **Both:** A contained desktop by default with the option to detach a view into a host window. It is flexible but needs careful focus, window restoration and accessibility design and is more work to build.

Other questions: whether the application opens full-screen, maximized or in a normal window; whether the desktop is a quiet backdrop or contains shortcuts/widgets; whether different named workspace layouts should be restorable. Any full-screen mode needs an obvious way to return to the host OS.

## What is inside

Aim for the same writer-facing capabilities as WrOS: manuscript and project management; source, distraction-free and visual Typst editing; Brain notes, types, links and relationships; Library and book import; PDF/EPUB reading, highlights and notes; Study/Review; search; settings; and optional plugins. Preserve native menus and an integrated find-anything command, rather than requiring users to learn a separate product for each area. The optional Hanzi Mastery and modular synth plugins belong to the wider vision; investigate platform availability and compatibility individually.

Parity is the destination, not a claim that everything can be delivered in the first build. Define a feature-by-feature parity matrix once implementation is planned. Host-level features need an honest equivalent: for example, updating the desktop application is distinct from updating WrOS itself; the application cannot assume ownership of Windows sign-in, system lock, wireless connections or hardware settings. Identify what stays in the host operating system and what WrOS can use through supported APIs. The owner decides any meaningful compromises.

## One library across devices

A writer should be able to create notes, highlights, books and manuscripts on WrOS, open them in the desktop app, and continue work in the other direction. Design for local work without an internet connection, visible sync status, safe reconnection and recoverable conflicts when both devices change something. Use the agreed recovery-phrase and Drive direction subject to its eventual design, and verify backup and fresh-device restore. Keep original book files and user-created content under the writer's control.

Plan shared, versioned data formats and check compatibility between versions; don't let a new desktop version silently make a laptop's data unreadable. Test real two-way interoperability with both devices, offline edits, partial transfers, missing attachments and recovery. A separate phone companion shares the broader sync design but is not assumed to have the full desktop manuscript editor.

## Shared foundation, distinct interfaces

Research reuse of WrOS's writing, Brain, reading, sync, data and plugin logic behind interfaces suitable for multiple platforms. The Windows application must not depend on Sway; WrOS may still use Sway for its graphical layout and retain its own terminal layout. A shared function should behave consistently across products while respecting host-specific capabilities and accessibility. Investigate cross-platform GUI frameworks and existing components at implementation time; compare maintenance, licensing, real platform support, packaging, performance and testability before choosing.

## Candidate stages — not an approved schedule

1. Compare visual and window-management concepts; validate the preferred design with the owner.
2. Prove a shared core and a small Windows shell can open a disposable project and preserve data; verify an offline round trip with WrOS.
3. Grow the application through usable writing and connected knowledge/reading workflows, checking parity and sync as features land.
4. Add optional plugins and remaining capabilities; qualify macOS and Linux releases once ready.

Actual order, milestones and what counts as an initial release remain for the owner to choose. No stage authorizes postponing the goal of full parity.

## Acceptance goals for a future release

- The writer can work offline, save, reopen and recover without losing a document; an interrupted update doesn't destroy work.
- Shared content round-trips between WrOS and Windows, including representative notes, relationships, highlights, attachments and manuscript edits. Conflicts are visible and recoverable.
- The UI supports keyboard navigation, readable scaling and accessible controls, with Windows integration tested on a real supported system. Later platforms are qualified independently.
- The desktop app and WrOS terminal remain usable if optional plugins or online services are unavailable. Report each feature's actual parity and limitations, rather than claiming an all-or-nothing outcome.
