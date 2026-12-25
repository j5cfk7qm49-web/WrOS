# WrOS documents

The current documents, by subject. Start with the project README or open the
writer's help pages. [WrOS README](../README.md) · [Help pages](../assets/help/)

The product is **WrOS (Writer's OS)**. Its first name was WritingDeck OS. The writing app
is Grimoire, based on GrimoireTUI, whose name, notices and formats stay.

Earlier handovers, contribution reviews, installer experiments and release
plans are preserved in the archive. Test results live in the evidence folder.
[Archive](archive/) · [Evidence](evidence/)

## Start here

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
  helpers and polkit rules.
- [GRAPHICAL_SESSION](GRAPHICAL_SESSION.md): the start screens, the graphical desk under
  sway, which is the default, what happens when it can't start, and how to measure it.
- [NATIVE_GREETER](NATIVE_GREETER.md): the sign-in screen and its keyboard picker.
- [LOCK_AND_POWER](LOCK_AND_POWER.md): the lock, sleep, the lid, the battery, restart and
  shut-down.
- [WARM_SCREEN](WARM_SCREEN.md): night light and automatic brightness on the graphical
  desk, and Warm screen on the text console.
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
- [PROJECT_NOTES](PROJECT_NOTES.md): how pins, the journal, goals and the other tools
  store what they keep.
- [WRITING_CHECKS](WRITING_CHECKS.md): spelling, grammar, style and the dictionary.
- [PASSAGE_RESTORE](PASSAGE_RESTORE.md),
  [STORY_IDENTITIES](STORY_IDENTITIES.md)
- [FOOTNOTES](FOOTNOTES.md): footnotes in each kind of export.
- [CHALLENGE_LIBRARY](CHALLENGE_LIBRARY.md): where the plots and exercises come from.
- [TUTORIAL](TUTORIAL.md): the interactive tutorial.

## Licences and reuse

- [CONTENT_LICENSES](CONTENT_LICENSES.md) and [FOSS_REUSE](FOSS_REUSE.md)

## Ideas for later

None of these is built. The roadmap decides what happens and when.

- [RC-FORWARD-DESIGN-NOTES](RC-FORWARD-DESIGN-NOTES.md): older working notes and
  research prompts.
- [DESKTOP_APP_VISION](DESKTOP_APP_VISION.md): WrOS as an application on other systems.
- [PLUGIN_VISION](PLUGIN_VISION.md): optional plugins.
