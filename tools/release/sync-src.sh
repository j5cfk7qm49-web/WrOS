# shellcheck shell=bash disable=SC2154
# Sourced after settings.sh by build.sh, release-build.sh and qualify.sh: fill $work from $src.
# check.sh, release-build.sh and iso-checks.sh also use the folder functions.
# With WROS_REV (a commit, tag or HEAD), the tree is `git archive` of that revision: exactly git's
# files and modes. A plain rsync from /mnt/c marks every file executable (drvfs), and the executable bit is part of a Nix source's hash, so rc29 rebuilt
# wros-prose-runtime (53 MB) and wros-boot, and so the initrd (36 MB), with no real change (rc30).
# Without WROS_REV, the working tree is rsynced as before (for checks of uncommitted work).

# Filling a folder deletes what was there, so it must be new, empty, or one these scripts filled. A
# file beside it (FOLDER.wros-copy) says which folder that was, by inode and time made: a file inside
# would change what Nix builds. A copy with git history in it is someone's work by now (qualify.sh's
# `git init` leaves none). KIND says what is in it, because nothing else may take a release's place:
# "results" for a release, "boot pictures" for those, and nothing for a copy of the source.
# To the nanosecond (%w, not %W): Linux can give a new folder the inode of one just deleted. -L: the
# folder itself, not a link to it, which could lead to another one later.
folder_id() {
  local id
  id=$(TZ=UTC stat -L -c '%i %w' "$1") || return 1
  # No time made ("-"): then the number alone must do, as on Windows's disks (v9fs in WSL), which
  # never use one again.
  if [ "${id#* }" = - ] && [ "$(stat -L -f -c %T "$1")" != v9fs ]; then
    echo "$1 is on a disk that doesn't say when a folder was made: use another disk" >&2
    return 1
  fi
  echo "$id"
}
# A folder has one note, however it's written: with a slash after it, or through a link to it.
note_of() {
  local folder
  folder=$(realpath -m -- "$1") && echo "$folder.wros-copy"
}
note_folder() {  # FOLDER [KIND]
  local id note
  id=$(folder_id "$1") && note=$(note_of "$1") || return 1
  { echo "$id${2:+ $2}" > "$note"; } 2>/dev/null ||
    { echo "nothing can be written beside ${note%.wros-copy}: name a folder in another place" >&2; return 1; }
}
has_history() {
  local git=$1/.git
  [ -e "$git" ] || return 1
  [ -f "$git" ] || [ -e "$git/logs/HEAD" ] || [ -e "$git/packed-refs" ] || [ -e "$git/reftable" ] ||
    ! grep -q '^ref: ' "$git/HEAD" || [ -n "$(find "$git/refs" -type f 2>/dev/null)" ]
}
# Is one folder the other, or in it? The slash: "copy" isn't in "copy of mine".
is_in() { [[ $(realpath -m -- "$1")/ == "$(realpath -m -- "$2")"/* ]]; }
folder_ok() {  # FOLDER [KIND]
  local id
  if [ -e "$1" ] && [ -n "$(ls -A "$1" 2>&1)" ]; then
    id=$(folder_id "$1") || return 1
    if [ "$(cat "$(note_of "$1")" 2>/dev/null)" != "$id${2:+ $2}" ] || has_history "$1"; then
      echo "$1 is not a folder these scripts filled with ${2:-a copy of the source}: name a new or empty one, or delete it yourself" >&2
      return 1
    fi
    # Emptying it would take the source away too.
    if [ -n "${src:-}" ] && is_in "$src" "$1"; then
      echo "$1 holds the source it would be filled from, $src: move one of them" >&2
      return 1
    fi
  fi
}
# Before the source's files are copied one by one: a copy in there would copy itself too.
outside_source() {
  if is_in "$1" "$src"; then echo "$1 is inside the source, $src: name another folder" >&2; return 1; fi
}
# Emptying the build tree must never take a release with it, nor the other way round.
apart() {  # RELEASE TREE
  if is_in "$1" "$2" || is_in "$2" "$1"; then
    echo "the release's folder $1 and the build tree $2 are in one another: name another folder" >&2; return 1
  fi
}
# It empties the folder rather than making it again, so a link to one on another disk stays a link.
empty_folder() {  # FOLDER [KIND]
  folder_ok "$@" && mkdir -p "$1" && find -H "$1" -mindepth 1 -maxdepth 1 -exec rm -rf {} + && note_folder "$@"
}

sync_src() {
  folder_ok "$work" || return 1
  if [ -n "${WROS_REV:-}" ]; then
    empty_folder "$work" || return 1
    repo_git "$src" archive --format=tar "$WROS_REV" | tar -x -C "$work" || return 1
    echo "source: git archive $WROS_REV of $src ($(repo_git "$src" rev-parse --short "$WROS_REV"))"
  else
    outside_source "$work" && mkdir -p "$work" && note_folder "$work" || return 1
    # check.sh's gates leave one, and with it Nix would only see the files it knew then.
    rm -rf "$work/.git" || return 1
    # --checksum and --no-times: an edit can keep a file's size and time. One that changed gets a new
    # time, so that Cargo sees it too.
    # The paths go through the environment: in the command itself, a quote in one would end it.
    # shellcheck disable=SC2016
    from="$src/" to="$work/" nix-shell -p rsync --run 'rsync -a --checksum --no-times --delete --exclude=target --exclude=build --exclude=.git --exclude=result --exclude=flake.lock "$from" "$to"' 2>/dev/null \
      || { echo "could not copy $src to $work" >&2; return 1; }
    echo "source: rsync of the working tree $src"
  fi
}
