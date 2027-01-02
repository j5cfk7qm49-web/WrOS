# WrOS release checklist

## Build and qualify the candidate

1. Record the candidate commit and set `os/VERSION`.
2. On the Linux Nix builder, run the software and VM checks in
   [NIXOS_QUALIFICATION](NIXOS_QUALIFICATION.md). Keep the qualification artifacts
   and name each failure that remains.
3. Build the ISO and unsigned closure bundle:

   ```sh
   nix build --out-link result-iso .#wros-iso
   nix build --out-link result-update-bundle .#wros-update-bundle
   ```

   Release builds offering phone linking must set `WROS_GOOGLE_CLIENTS` to the
   approved Google client configuration file and add `--impure` to both builds.
4. Sign `result-update-bundle` with `tools/build-nixos-update-bundle.py` using the
   external release key, as in [qualification step 6](NIXOS_QUALIFICATION.md#step-6-build-the-offline-live-iso-and-binary-cache-update-bundle).
   Archive the signed directory's contents as `wros-nixos-updates.tar`. Verify
   that tarball with an empty verification directory:

   ```sh
   python3 -I tools/publish-nixos-updates.py check-bundle "$tarball" "$verified_bundle" "$version"
   ```

   Keep the tarball SHA-256 and release notes with the qualification artifacts.
5. Review the candidate's hardware results before approving the tag. The release
   workflow serves the verified `wros-nixos-updates-thin.tar` when present
   and falls back to `wros-nixos-updates.tar`.

rc13 was the last Debian release. Git history preserves its release procedure.

## Check Brain Go back before format activation

Do this for each newly activated format in Brain. Activation waits for a
recorded pass. The normal test run skips the Go back test because it needs the
shipped binary.

RC37 is an exception the owner decided on 2026-12-23: RC36 need not read what RC37
writes. For such a format, check instead that the shipped binary starts, says it
can't read the new data and leaves every byte of it as it was, and that the candidate
opens it again afterwards. `CHANGELOG.md` must say plainly what the earlier version
can't read. The steps below are for formats the earlier version is meant to read.

1. Get the exact shipped `grimoire` binary of the release people go back to
   from its artifacts. Record its SHA-256.
2. On the candidate commit, run a rollback test for each operation that writes
   the new format. Write with the candidate, open and edit with the shipped
   binary, then reopen with the candidate and verify that the notes, edits and
   results of the new operations survived.
   The RC36 fixture below covers its placement operations in both storage
   modes. Giving it a newer shipped binary still checks only those operations.
   Add cases for any new operation before activating its format.

   ```sh
   WROS_BRAIN_GO_BACK_BINARY=/path/to/shipped/grimoire \
     cargo test -p grimoire-brain --locked --test brain \
     graph_publication::shipped_rc35_round_trips_journal_only_and_checkpoint_stores -- --ignored --exact
   ```

   The RC36 test covers the journal-only and the checkpoint store. It must
   report `1 passed`, not `0 passed` or `ignored`.
3. Keep the test output, the binary's SHA-256 and the candidate commit with the
   qualification artifacts. Record each pass in the release notes.
4. If any test fails, do not activate the format. Take the output to the
   coordinator, as the Brain outliner design says.

## Check firmware and Pages size

- Check that the signed `closure-manifest.json` lists every supported driver
  package in `firmware`. Verify that its cache files are present in the selected
  Pages bundle, including the seed files indexed in `cache_files`. Every hosted
  cache file, including each firmware `.narinfo` and compressed NAR, must be
  smaller than 95 MB (95,000,000 bytes).
- Check that the whole assembled Pages site is under 1 GB (1,000,000,000 bytes),
  counting the static pages as well as `nixos-updates/`.

## Check installation without Internet

The NixOS ISO contains the complete installed-system closure and supported
firmware. Run `nix build -L .#checks.x86_64-linux.install-encrypted` and perform
the actual ISO checks in [NIXOS_QUALIFICATION](NIXOS_QUALIFICATION.md). Verify
installation from the medium without relying on network package downloads.
Network time and update metadata checks are separate services. Keep any IPv4
capture as an additional network audit, labeled with the exact ISO and harness
used. Verify Wi-Fi provisioning separately on the laptop.

## HP Stream hardware checks

Run [HARDWARE_CHECKLIST](HARDWARE_CHECKLIST.md) on the laptop: typing speed,
lid, lock and sleep, Wi-Fi after sleep and over a day, the school network, low
battery, shutdown during a backup, the recovery boot, and what an update must
carry over. Record the results in its table.

Keep the generation of the previous release and its closure on the laptop
until qualification is complete. On the same disk, use **Go back**, reboot into
that release and check manual lock, a wrong password followed by the right one,
idle lock and guarded sleep.

## Verify a live update after publication

1. Check that Pages serves `nixos-updates/InRelease`,
   `nixos-updates/closure-manifest.json` and every required cache file from the
   verified bundle selected by the workflow. Verify the signed manifest and compare
   downloaded cache-file sizes and SHA-256 hashes with the bundle, including the
   files listed under `firmware`.
2. Use a disposable older WrOS installation whose app accepts the NixOS updater
   replies. rc14 and rc15 cannot install updates from Settings; follow
   [Update an installed system](INSTALLATION.md#update-an-installed-system) for
   their routes to a supported baseline. Open **Settings › Updates and recovery › Updates**
   and choose **Check for WrOS updates**. Review the version, signer and validity
   dates. Confirm staging, restart, unlock and check that Settings reports the
   completed update and that the original project is intact. Test the Settings path explicitly;
   a shell-driven `update-goback` VM result does not establish this UI path.
3. On the HP Stream, confirm the recovery menu is reachable with Esc at boot.
   Try **Show what happened** and **Continue to the normal login**.

## Finish the release

1. Mark the release as out in [ROADMAP](ROADMAP.md).
2. End the release notes with the checks the owner makes on the laptop.
3. Close the issues the release settles, once they are checked in it.
4. Clean up what the release no longer needs: old builds, ISOs and VM disks. Keep
   the logs, the receipts and the versions the update tests start from.

## Renew the NixOS channel signature

The NixOS channel's `InRelease` is signed offline with a `Valid-Until` set by
`tools/build-nixos-update-bundle.py --valid-days`. Publish a new release or an
offline re-sign before that deadline, at most 30 days after the last signing.
The weekly run checks the live channel and fails when fewer than 10 days remain,
opening an issue for that expiry date if needed.


## NixOS release candidate qualification (rc14 and later)

Before tagging a NixOS release candidate, evaluate and build the flake outputs
and execute the ordered steps in [NIXOS_QUALIFICATION](NIXOS_QUALIFICATION.md).
