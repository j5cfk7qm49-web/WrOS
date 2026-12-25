# Live WrOS session

The current live image is built with `nix build .#wros-iso` from
[nixos/modules/live.nix](../nixos/modules/live.nix). Grimoire is the actual live writing desk,
with the same theme, panels, keyboard navigation and settings as the installed
session. Its settings identify the live session and explain that work
must be saved somewhere persistent before restarting.

The live NixOS configuration declares `wros-live` with UID 1000. Before greetd
starts, `wros-live-session` checks `wros.live=1` and creates `session.json`,
`greetd.toml` and `greetd.env` under `/run/wros-live`. The temporary initial
session opens the writing desk; the default session remains authenticated.
The `noautologin` and `nottyautologin` aliases suppress automatic entry. The
application and locker also recognise the live medium independently.

The live configuration includes the public live account; its greetd override is
generated at runtime. The ISO also carries a separate installed-system closure
without the live account. The installer copies that closure, rather than the
live system's account configuration.

This is a public live account, not a personal authenticated session. Manual entry
uses username `wros-live` and password `wros-live-session-only`. The account is
not in `wheel`; installation uses the fixed privileged installer helper. Personal
screen locking and suspend are unavailable in the live session.

Install with **Power › Install WrOS to disk…** or from **Settings › System ›
Storage**. Both open a confirmation that defaults to staying in the live session.
NixOS generates the medium's boot menu
with WrOS branding and the entry `Start WrOS <version> (try it, or install it from
the dashboard)`. That wording is out of date: there is no dashboard.

Current NixOS checks are [live-session](../nixos/tests/live-session.nix) for
automatic entry and installer cancellation/handoff,
[wayland-live](../nixos/tests/wayland-live.nix) for the default graphical
session remaining alive, and [install-encrypted](../nixos/tests/install-encrypted.nix)
for installation and reboot.

The Rust test `live_session_uses_shared_surfaces_and_never_requests_personal_lock`
exercises the Grimoire controller and renderer at four terminal sizes.

Results from Debian builds are in the [archive](archive/DEBIAN_QUALIFICATION.md#live-session).
