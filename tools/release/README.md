# Checking and releasing WrOS (NixOS-WSL)

These scripts check a change, build a release, sign it and test the update as a laptop will
receive it. They run in NixOS-WSL. Builds take the committed tree (`git archive`), so commit
first.

## Settings

The scripts have no built-in folders. Put yours in `~/.config/wros-release.env` in NixOS-WSL,
one `NAME=value` on a line, or set them when you run a script. The file is read as plain text: use no
quotes, no `export` and no spaces around the `=`. (If `XDG_CONFIG_HOME` is set, the file is in there.)
A script that is missing a setting says which one and stops before it does anything. Keep the settings
file, the keys and the Google clients out of the repository.

| Setting | What it is |
|---|---|
| `WROS_WORK` | The folder with each release's source (`rc37`) and results (`rc37-release`) |
| `WROS_SRC` | The source tree to build, for `build.sh` and `release-build.sh` (`qualify.sh` sets it) |
| `WROS_BUILD_TREE` | The folder the source is copied to and built in. Its contents are replaced each time |
| `WROS_LOCK` | The `flake.lock` the release must match |
| `WROS_BASELINES` | Links to each released system, named `rc36`, and to the one built last, named `next`. They keep those systems from garbage collection |
| `WROS_KEYS` | The folder with the release signing key (`gnupg/`) and `update-signers` |
| `WROS_CLIENTS` | The file with WrOS's Google clients |
| `WROS_TAGS_REPO` | A checkout that has the release tags |
| `WROS_GIT` | The git to use: `git`, or the full path of Windows's `git.exe` for checkouts it made under `/mnt` |

From Windows, run a script from Git Bash with
`MSYS_NO_PATHCONV=1 wsl -d NixOS -- bash /mnt/c/.../tools/release/SCRIPT`. Set variables inside a
script file, because `wsl.exe` changes `$names` on its command line.

## Checking a change

The commands below are run from this folder, `tools/release`. `check.sh` checks a worktree as it is,
uncommitted changes included, without the network:

```sh
SRC=/path/to/worktree bash check.sh gates
SRC=/path/to/worktree CHECK=python-suite bash check.sh py
SRC=/path/to/worktree TARGET=/path/to/cargo-target bash check.sh all
```

`all` is formatting, clippy and the Rust tests. It doesn't include the other two, so run all three
before you push.

## Releasing

1. **Qualify and build:** `RC=37 LAPTOP=36 ALSO=35 WITH_ISO=1 bash qualify.sh`
   - Runs the gates; a failure stops it.
   - Fetches what the builds need, so the checks' times compare.
   - Runs every check in `flake.nix`, one at a time (`ONLY=` or `SKIP=` to choose).
   - Builds the release system and the unsigned bundle, with the changes since `LAPTOP`, the
     version laptops run. With `WITH_ISO=1` it also builds the ISO and checks that it boots
     (`iso-checks.sh`: a stick as Rufus writes it and a SATA CD, both under UEFI).
   - Step times go to `~/build-rc37q/steps.txt`.
2. **Sign:** `bash sign-thin.sh OUT SRC COMMIT` signs the bundle. `OUT` is
   `rc37-release/build`, `SRC` is the worktree and `COMMIT` is the one you mean to release. It
   signs only the files that passed step 1 for that commit, and shows which checks ran.
   The last signed files stay until the new ones have passed. It needs the network, because a
   thin update asks cache.nixos.org which packages it has. The key is only used locally.
3. **Check the update:** `NEW=37 LAPTOP=36 HOLDS="35" bash channel-check.sh OUT/signed`
   - The laptop's own version of the updater fetches and verifies the update.
   - It also checks the firmware for every kind of laptop, about 130 MB more.
   - Run it once for every version a laptop may run.
   - Without the folder it checks the live update site instead, for after publishing.
4. **Publish:**
   - Push the branch to `main`, `development`, `rc37` and `rc37-build`.
   - `gh release create vX --draft --target rc37-build` with the thin tar, the ISO and their
     `.sha256` files.
   - Push the annotated tag, then set `draft=false`. `release-updates.yml` deploys the update site.
5. **Finish:** run `channel-check.sh` on the live site, then keep the system that was published:
   ```sh
   (. ./settings.sh WROS_BASELINES
    toplevel=$(nix-shell -p jq --run 'jq -re .toplevel OUT/signed/closure-manifest.json') &&
    nix-store --realise "$toplevel" --add-root "$WROS_BASELINES/rc37")
   ```

   Do it before the next release build, which replaces the link that has kept the system until now.
   A plain link wouldn't protect it from garbage collection.

The [release checklist](../../docs/RELEASE_CHECKLIST.md) has the rest of the procedure.

`build.sh`, `release-build.sh`, `sync-src.sh`, `iso-checks.sh`, `iso-boot-check.sh` and
`rufus-stick.sh` are what these call. `steps.sh`, `space.sh` and `nix-cleanup.sh` show step times,
show what the store uses, and free space.

Only one release script runs at a time, `check.sh` included, because they share the build tree, the
stick image and the copies. They replace a folder only if it is new, empty or one they filled, and
never a release with a copy of the source.

A script finishes as it started even if its file changes meanwhile. It reads each script it calls only
when it gets there, so leave the folder it runs from on the same commit until it is done.
