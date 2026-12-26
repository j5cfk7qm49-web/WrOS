#!/usr/bin/env bash
# NixOS-WSL. Run a laptop's own update engine against release NEW, as that laptop will: the
# engine is the one in tag v0.1.0-rcLAPTOP, and the store holds the closures of rcLAPTOP and of
# the releases in HOLDS (its previous generation). check online, then fetch and verify every file
# it would download (Pages files AND, for a thin bundle, cache.nixos.org's). Nothing is installed.
# usage: NEW=31 LAPTOP=29 HOLDS="28" channel-check.sh [SIGNED_DIR]
#   SIGNED_DIR given: serve it on 127.0.0.1 (preflight, before publishing);
#   otherwise: the live channel on GitHub Pages.
{  # Bash reads all of this before it starts, so changing the file can't change a run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/settings.sh" WROS_TAGS_REPO WROS_GIT WROS_BASELINES
: "${NEW:?}" "${LAPTOP:?}"
serve="${1:-}"
[ -z "$serve" ] || one_at_a_time  # sign-thin.sh replaces this folder
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/store" "$work/cache" "$work/src"
repo_git "$WROS_TAGS_REPO" archive --format=tar "v0.1.0-rc$LAPTOP" | tar -x -C "$work/src"
roots=$(readlink -f "$WROS_BASELINES/rc$LAPTOP")
for v in ${HOLDS:-}; do roots+=" $(readlink -f "$WROS_BASELINES/rc$v")"; done
# shellcheck disable=SC2086
nix-store -qR $roots | while read -r p; do mkdir -p "$work/store/$(basename "$p")"; done
echo "fake store: $(ls "$work/store" | wc -l) paths (rc$LAPTOP and HOLDS=${HOLDS:-none})"
gpgv=$(nix-shell -p gnupg --run 'command -v gpgv')
# Where the signature check is; in older releases, it is in the second file.
checks=("$work/src/nixos/scripts/wros_update_common.py" "$work/src/os/scripts/wros-update-engine.py")
for file in "${checks[@]}"; do
  [ ! -f "$file" ] || sed -i "s#'/usr/bin/gpgv'#'$gpgv'#" "$file"
done
grep -qs "'$gpgv'" "${checks[@]}"
# The paths go through the environment: in the command itself, a quote in one would end it.
# shellcheck disable=SC2016
work=$work serve=$serve LAPTOP=$LAPTOP NEW=$NEW nix-shell -p python3 gnupg \
  --run 'python3 -I - "$work/src" "$work" "$serve" "$LAPTOP" "$NEW"' <<'PY'
import functools, hashlib, http.server, importlib.machinery, importlib.util, json, os, sys, threading, urllib.request
from pathlib import Path
src, work, serve = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
laptop, new = f'0.1.0~rc{sys.argv[4]}', f'0.1.0~rc{sys.argv[5]}'
loader = importlib.machinery.SourceFileLoader('laptop_engine', str(src / 'nixos/scripts/wros-update-engine.py'))
engine = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(engine)
engine.TRUSTED_UID = os.geteuid()
engine._base.TRUSTED_UID = os.geteuid()
trust = work / 'trust'
trust.mkdir()
for name in ('wros-archive-keyring.gpg', 'update-signers'):
    (trust / name).write_bytes((src / 'os/config/update-trust' / name).read_bytes())
    (trust / name).chmod(0o644)
version = work / 'version'
version.write_text(laptop + '\n')
kw = dict(keyring=trust / 'wros-archive-keyring.gpg', signers=trust / 'update-signers',
          version_file=version, current_system=Path('/nonexistent'), store_dir=work / 'store')
if serve:
    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *_):
            pass
    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Quiet, directory=serve))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    kw['base_url'] = f'http://127.0.0.1:{server.server_port}/'
    print('preflight: serving', serve)
else:
    print('live:', engine.ONLINE_URL)
print('check_online:', json.dumps(engine.check_online(**kw)))
fetched = engine.fetch_online(cache=work / 'cache', upstream_file=work / 'no-upstream-override', **kw)
print('fetch_online:', json.dumps(fetched))
assert fetched['status'] == 'fetched' and fetched['version'] == new, fetched
total = sum(f.stat().st_size for f in Path(fetched['path']).rglob('*') if f.is_file())
print(f'downloaded and verified: {total / 1048576:.1f} MiB')
cache = Path(fetched['path']) / 'cache'
missing = []
for narinfo in cache.glob('*.narinfo'):
    url = next(l[5:].strip() for l in narinfo.read_text().splitlines() if l.startswith('URL: '))
    if not (cache / url).is_file():
        missing.append(narinfo.name)
print('packages without their archive:', missing or 'none')
# Which firmware a laptop downloads depends on its devices, and this one has none: look at all of it.
manifest = json.loads((Path(fetched['path']) / 'closure-manifest.json').read_text())
base = kw.get('base_url', engine.ONLINE_URL) + ('firmware/' if manifest.get('firmware_subdir') else '')
files = [item for package in manifest.get('firmware', {}).values() for item in package['files']]
wrong = []
for item in files:
    try:
        with urllib.request.urlopen(base + item['path'], timeout=60) as reply:
            same = hashlib.file_digest(reply, 'sha256').hexdigest() == item['sha256']
    except OSError:
        same = False
    if not same:
        wrong.append(item['path'])
print(f'firmware files: {len(files)}, missing or different:', wrong or 'none')
sys.exit(1 if missing or wrong else 0)
PY
exit; }
