# shellcheck shell=bash disable=SC2154
# Sourced after settings.sh by build.sh, release-build.sh and qualify.sh: fill $work from $src.
# check.sh uses only build_folder_ok and note_copy.
# With WROS_REV (a commit, tag or HEAD), the tree is `git archive` of that revision: exactly git's
# files and modes. A plain rsync from /mnt/c marks every file executable (drvfs), and the executable bit is part of a Nix source's hash, so rc29 rebuilt
# wros-prose-runtime (53 MB) and wros-boot, and so the initrd (36 MB), with no real change (rc30).
# Without WROS_REV, the working tree is rsynced as before (for checks of uncommitted work).

# Filling $work deletes what was there, so it must be new, empty, or a copy these scripts made. A file
# beside it ($work.wros-copy) says which folder that was, by inode and time made: a file inside would
# change what Nix builds. A copy with git history in it is someone's work by now (qualify.sh's
# `git init` leaves none).
copy_id() { stat -c '%i %W' "$work"; }
note_copy() { copy_id > "${work%/}.wros-copy"; }
has_history() {
  local git=$work/.git
  [ -e "$git" ] || return 1
  [ -f "$git" ] || [ -e "$git/logs/HEAD" ] || [ -e "$git/packed-refs" ] || [ -e "$git/reftable" ] ||
    ! grep -q '^ref: ' "$git/HEAD" || [ -n "$(find "$git/refs" -type f 2>/dev/null)" ]
}
build_folder_ok() {
  if [ -e "$work" ] && [ -n "$(ls -A "$work" 2>&1)" ]; then
    if [ "$(cat "${work%/}.wros-copy" 2>/dev/null)" != "$(copy_id)" ] || has_history; then
      echo "$work is not a copy WrOS made: name a new or empty folder, or delete it yourself" >&2
      return 1
    fi
  fi
}

sync_src() {
  build_folder_ok || return 1
  if [ -n "${WROS_REV:-}" ]; then
    rm -rf "$work" && mkdir -p "$work" && note_copy || return 1
    repo_git "$src" archive --format=tar "$WROS_REV" | tar -x -C "$work" || return 1
    echo "source: git archive $WROS_REV of $src ($(repo_git "$src" rev-parse --short "$WROS_REV"))"
  else
    mkdir -p "$work" && note_copy || return 1
    # The paths go through the environment: in the command itself, a quote in one would end it.
    # shellcheck disable=SC2016
    from="$src/" to="$work/" nix-shell -p rsync --run 'rsync -a --delete --exclude=target --exclude=build --exclude=.git --exclude=result --exclude=flake.lock "$from" "$to"' 2>/dev/null \
      || { echo "could not copy $src to $work" >&2; return 1; }
    echo "source: rsync of the working tree $src"
  fi
}
