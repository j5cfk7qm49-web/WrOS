# Power-action safety guards

> History. [LOCK_AND_POWER](../LOCK_AND_POWER.md) describes locking, sleep and power today.

WrOS offers **Lock and suspend** on an installed system. Locking always comes first,
and the suspend service asks for proof that the lock is up.

- On the graphical desk, `wros-session-lock --suspend` waits until sway confirms
  that the lock screen covers every display.
- On the text console, the editor gives up its input reader before the locker takes
  tty8. See [Console lock](CONSOLE_LOCK.md).

Other power requests can't suspend the laptop.

Shutdown and Restart still start with Cancel selected. A confirmed action first
attempts to save both document buffers, then requires **no dirty scene, no stale
tree and no unresolved source conflict**. Otherwise the confirmation remains
open with a visible refusal, and no worker request is sent. Return to writing to
review conflicts or unavailable storage. If a backup or sync is active, wait
for it to finish and confirm again. Installed backup and sync jobs also hold a
logind shutdown inhibitor while their helper runs.

## Why the caller needs a stricter gate

The existing general `commit_saves()` intentionally treats a temporary missing
source as waiting after recovery-copy attempts, and preserves external changes
by parking original edits. It can return true while buffers are still dirty or
new conflict files await a tree reload. A normal save can therefore preserve
words successfully without satisfying a power request's requirement that every
buffer is durably saved and its conflicts reviewed. Its broader semantics are
unchanged. The Power caller now checks those extra conditions; `tree_stale`
also catches a freshly parked copy before it has a row in `conflicts()`.

The source-conflict regression initially reproduced a Restart request through
the recorded simulator despite unresolved source changes. Checking the current
conflict list alone also failed because the newly parked file was not indexed
yet. Both original and external contents were preserved in those fixtures; no
real power operation occurred. Issue #34 tracks the stricter caller contract.

## Verification and remaining work

No test suspends or powers off the computer it runs on. [Testing](../TESTING.md) lists
the checks. Results from Debian builds are in the
[archive](DEBIAN_QUALIFICATION.md#power-guards).

The image tells logind to ignore automatic key, lid and idle actions so the
editor can handle the lid before sleep. Hibernation targets stay masked. NixOS declares the logind policy, suspend proof check,
`CtrlAltDelBurstAction=none` and `kernel.sysrq=0` in
[nixos/modules/guards.nix](../../nixos/modules/guards.nix). That module does not
declare a `ctrl-alt-del.target` mask.
Direct privileged operations, hardware forced power-off and loss of power
remain outside this guard.
