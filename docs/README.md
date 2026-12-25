# WrOS documents

The current documents, by subject. Start with the project README or open the
writer's help pages. [WrOS README](../README.md) · [Help pages](../assets/help/)

Earlier handovers, contribution reviews, installer experiments and release
plans are preserved in the archive. Test results live in the evidence folder.
[Archive](archive/) · [Evidence](evidence/)

## Start here

- [WROS](WROS.md): what WrOS is.
- [NIXOS_BASE](NIXOS_BASE.md): the current release and base, partitions, start-up
  and firmware.
- [ROADMAP](ROADMAP.md): what each release takes, and what comes next.
- [ARCHITECTURE](ARCHITECTURE.md): how the parts fit.
- [FEATURE_MATRIX](FEATURE_MATRIX.md): what exists and how it is tested.
- [RISKS](RISKS.md): technical, security and licensing risks.
- [UPSTREAM](UPSTREAM.md): how WrOS follows Grimoire, and which files are whose.
- [NAMING_MIGRATION](NAMING_MIGRATION.md): the WritingDeck to WrOS rename.

## Releases, testing and recovery

- [RELEASE_CHECKLIST](RELEASE_CHECKLIST.md): steps for each release candidate.
- [HARDWARE_CHECKLIST](HARDWARE_CHECKLIST.md): checks on the test laptop.
- [RC_RESCUE](RC_RESCUE.md): the rescue guide.
- [TESTING](TESTING.md) and [CI](CI.md): how WrOS is tested.

## The system

- [INSTALLATION](INSTALLATION.md), [NIXOS_UPDATES](NIXOS_UPDATES.md) and
  [NIXOS_QUALIFICATION](NIXOS_QUALIFICATION.md): the current NixOS system.
  [LINUX_SYSTEM_INTEGRATION](LINUX_SYSTEM_INTEGRATION.md): system services,
  helpers and polkit rules. [LINUX_BASE_COMPARISON](LINUX_BASE_COMPARISON.md):
  why WrOS runs on NixOS.
- [GRAPHICAL_SESSION](GRAPHICAL_SESSION.md): the graphical desk under sway, which is
  the default, with sign-in, the lock and what happens when it can't start.
- [GRAPHICAL_TRIAL](GRAPHICAL_TRIAL.md): measuring the graphical
  session, and remaining hardware checks.
- [RATATUI_PROJECTS](RATATUI_PROJECTS.md): libraries chosen for rc10 and the
  graphical trial.
- [NATIVE_GREETER](NATIVE_GREETER.md) and
  [GREETER_KEYBOARD](GREETER_KEYBOARD.md): the login screen.
- [CONSOLE_LOCK](CONSOLE_LOCK.md) and [POWER_SAFETY](POWER_SAFETY.md): locking,
  sleep and power.
- [WARM_SCREEN](WARM_SCREEN.md): night light and automatic brightness on the graphical
  desk, and Warm screen on the text console.
- [RATATUI_BOOT](RATATUI_BOOT.md): the start screens WrOS draws itself when Plymouth
  is off. Plymouth draws them by default.
- [SETTINGS_MENU_PLAN](SETTINGS_MENU_PLAN.md): the Settings layout and how to
  move a page.
- [UNIFIED_SHELL](UNIFIED_SHELL.md): one app for writing and system settings.
- [LIVE_SESSION](LIVE_SESSION.md): the live session on the install media.
- [NATIVE_TIMEZONE](NATIVE_TIMEZONE.md): choosing a time zone.
- [API_AND_NETWORK_USE](API_AND_NETWORK_USE.md): built-in network services and optional integrations.

## Keyboard and input

- [KEYBOARD_SHORTCUTS](KEYBOARD_SHORTCUTS.md), [COLEMAK](COLEMAK.md)
- [Input ownership and terminal reads](INPUT_OWNERSHIP.md)

## Installing

- Use the live installer, update an installed system, or build a disposable VM.
  [Installation guide](INSTALLATION.md)
- Review the installer backend, input handoff, and encrypted target boundary.
  [Installer design](NATIVE_INSTALLER.md)

## Backups and sync

- [SYNC_AND_BACKUP](SYNC_AND_BACKUP.md): saving, history, backup and sync.
- [NATIVE_BACKUP](NATIVE_BACKUP.md): encrypted backup and restore.
- [GOOGLE_SIGN_IN_SETUP](GOOGLE_SIGN_IN_SETUP.md): setting up Google sign-in for a
  release build.

## Writing features

- [Your projects](../assets/help/26-your-projects.md) covers creating, opening and importing projects.
- [WORKSPACES](WORKSPACES.md), [WORKFLOW](WORKFLOW.md), [PINS](PINS.md),
  [JOURNAL](JOURNAL.md)
- [WRITING_TOOLS](WRITING_TOOLS.md), [WRITING_CHECKS](WRITING_CHECKS.md),
  [M7B](M7B.md): spelling, checks and revision tools.
- [PASSAGE_RESTORE](PASSAGE_RESTORE.md),
  [STORY_IDENTITIES](STORY_IDENTITIES.md)
- [MANUSCRIPT_FOOTNOTES](MANUSCRIPT_FOOTNOTES.md),
  [EPUB_FOOTNOTES](EPUB_FOOTNOTES.md)
- [DAILY_CHALLENGES](DAILY_CHALLENGES.md),
  [CHALLENGE_LIBRARY](CHALLENGE_LIBRARY.md), [STORY_SPARK](STORY_SPARK.md)
- [TUTORIAL](TUTORIAL.md): the interactive tutorial.

## Licences and reuse

- [CONTENT_LICENSES](CONTENT_LICENSES.md) and [FOSS_REUSE](FOSS_REUSE.md)

## Ideas for later

None of these is built. The roadmap decides what happens and when.

- [RC-FORWARD-DESIGN-NOTES](RC-FORWARD-DESIGN-NOTES.md): older working notes and
  research prompts.
- [DESKTOP_APP_VISION](DESKTOP_APP_VISION.md): WrOS as an application on other systems.
- [PLUGIN_VISION](PLUGIN_VISION.md): optional plugins.
