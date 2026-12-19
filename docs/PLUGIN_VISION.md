# WrOS plugin system: design direction

Status: early design, not assigned to an RC. The owner wants both optional extensions made for WrOS and separately installable plugins, including plugins made by other developers. Hanzi Mastery and a modular synthesizer are desired optional examples. The base system must remain usable without them.

Decisions still needed include discovery and installation, permissions and trust, update compatibility, how plugins appear within views, available development interfaces, data and sync behavior, and support across terminal, WrOS graphical sessions, the future desktop application and phone. Research maintained systems before choosing an implementation. Present unresolved product decisions to the owner and distinguish proposals from chosen behavior.

## Finding and installing plugins

Start with installation from a plugin file selected by the writer, including a keyboard-accessible path and clear information about the plugin and its requested access. Built-in optional extensions and third-party packages remain part of the longer-term direction. An online catalog is not required initially. Later, consider publishing a small catalog on GitHub Pages with descriptions, compatibility and links to plugin packages hosted in GitHub Releases or by their authors; hosting, curation and update policies remain undecided. Verify package authenticity and compatibility independently of where a catalog is hosted; a checksum alone is not proof of a trustworthy author. Check current GitHub limits and policies when designing the catalog.

## Plugin permissions

Use a permissions system so plugins request the access they need, with a plain-language explanation before installation. Examples to investigate include Brain and review data, specific files, network access, audio output and microphone access. Let the writer review granted access and disable or remove a plugin. Research which permissions can be genuinely enforced by candidate plugin technologies and across each supported platform; do not promise isolation or fine-grained controls until verified. Design denied permissions, permission changes during updates and failure behavior so core WrOS remains usable and user data is preserved.

## Where plugins appear and run

Support plugins embedded within existing WrOS experiences as well as plugins with their own views. Hanzi Mastery should integrate its exercises into Review; investigate how it uses Brain data and review scheduling through the same supported plugin interfaces. The modular synth should have its own view and be able to continue playing in the background while the writer uses other views.

Design discoverable playback controls and clear background status so the writer can stop the synth without returning to its full view. Research audio and resource management, save/recovery of patches, what happens when the plugin is disabled or crashes, and behavior on lock, sleep and exit; do not assume a particular audio engine or lifecycle policy. Test graphical and terminal access and platform support honestly. Plugins remain optional and must not prevent core WrOS from working.
