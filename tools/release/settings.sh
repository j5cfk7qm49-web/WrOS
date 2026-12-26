# shellcheck shell=bash
# Sourced by the release scripts: . "$here/settings.sh" NAME...
# Every NAME must be set, by the caller or by a NAME=value line in ~/.config/wros-release.env.
# The caller's value wins. The file is read as plain text and never run. README.md lists the names.
_file="${XDG_CONFIG_HOME:-$HOME/.config}/wros-release.env"
if [ -r "$_file" ]; then
  while IFS= read -r _line || [ -n "$_line" ]; do
    _line=${_line%$'\r'}  # saved on Windows
    [[ $_line =~ ^[[:space:]]*(export[[:space:]]+)?WROS_ ]] || continue
    _name=${_line%%=*} _value=${_line#*=}
    [[ $_line == *=* && $_name =~ ^WROS_[A-Z_]+$ && ! $_value =~ ^[[:space:]\"\'] ]] || {
      echo "$_file: write this line as NAME=value, with no quotes, no export and no spaces around the =: $_name" >&2
      exit 1
    }
    [ -n "${!_name:-}" ] || export "$_name=$_value"
  done < "$_file"
fi
for _name in "$@"; do
  # Sourced with no NAME, bash gives this file the caller's own arguments.
  [[ $_name =~ ^WROS_[A-Z_]+$ ]] || continue
  [ -n "${!_name:-}" ] || { echo "$_name is not set: see tools/release/README.md" >&2; exit 1; }
  # The scripts change folder, so a path that starts from this one is made whole. WROS_GIT can be a command.
  [[ $_name == WROS_GIT || ${!_name} =~ ^([A-Za-z]:)?/ ]] || export "$_name=$PWD/${!_name}"
done
unset _file _line _name _value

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
