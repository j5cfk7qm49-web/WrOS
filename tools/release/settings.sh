# shellcheck shell=bash
# Sourced by the release scripts: . "$here/settings.sh" NAME...
# Every NAME must be set, by the caller or by a NAME=value line in ~/.config/wros-release.env.
# The caller's value wins. The file is read as plain text and never run. README.md lists the names.
_file="${XDG_CONFIG_HOME:-$HOME/.config}/wros-release.env"
if [ -r "$_file" ]; then
  while IFS='=' read -r _name _value || [ -n "$_name" ]; do
    [[ $_name =~ ^WROS_[A-Z_]+$ ]] || continue
    [ -n "${!_name:-}" ] || export "$_name=$_value"
  done < "$_file"
fi
for _name in "$@"; do
  [ -n "${!_name:-}" ] || { echo "$_name is not set: see tools/release/README.md" >&2; exit 1; }
done
unset _file _name _value

# repo_git FOLDER ARGS...: git in FOLDER. A worktree made by Windows git, under /mnt, needs git.exe,
# which takes Windows paths.
repo_git() {
  local folder=$1; shift
  case $WROS_GIT in *.exe) folder=$(wslpath -w "$folder") ;; esac
  "$WROS_GIT" -C "$folder" "$@"
}

# The release scripts share the build tree, the USB stick image and the release's folder, so a second
# one stops here. A script that another one started works under that one's lock.
one_at_a_time() {
  [ -z "${WROS_RELEASE_LOCKED:-}" ] || return 0
  exec 8> "$HOME/.wros-release.lock"
  flock -n 8 || { echo "another release script is running" >&2; exit 1; }
  export WROS_RELEASE_LOCKED=1
}
