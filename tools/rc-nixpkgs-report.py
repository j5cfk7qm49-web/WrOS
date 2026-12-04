#!/usr/bin/env python3
"""Compare WrOS's nixpkgs pin with its release branch. Run in NixOS-WSL."""
import argparse
from collections.abc import Callable
from http.client import HTTPException
import json
import os
from pathlib import Path
import re
import subprocess
from urllib.error import HTTPError
from urllib.parse import quote
from urllib.request import Request, urlopen


WATCH: list[str] = [
    # Boot, disks, firmware and recovery.
    'linuxPackages.kernel', 'linux-firmware', 'sof-firmware', 'wireless-regdb',
    'grub2', 'grub2_efi', 'efibootmgr', 'plymouth', 'systemd', 'cryptsetup', 'lvm2',
    'kbd', 'e2fsprogs', 'dosfstools', 'gptfdisk', 'parted', 'kmod', 'shadow', 'sudo',
    'less', 'nano', 'pciutils', 'usbutils',
    # Sign-in, session, input, display and power.
    'greetd', 'sway', 'wlroots_0_20', 'swaylock', 'swayidle', 'foot', 'vlock', 'linux-pam', 'polkit',
    'dbus', 'dbus-broker', 'xdg-desktop-portal', 'xdg-desktop-portal-gtk', 'xdg-desktop-portal-wlr',
    'libinput', 'libevdev', 'libdrm', 'libxkbcommon', 'xkeyboard_config', 'libx11',
    'wayland', 'mesa', 'libGL', 'seatd', 'vulkan-loader', 'sunsetr', 'wluma',
    'tzdata', 'brightnessctl', 'triggerhappy', 'upower', 'power-profiles-daemon',
    # Sound, playback and networking.
    'pipewire', 'wireplumber', 'alsa-lib', 'playerctl', 'mpv', 'yt-dlp', 'espeak-ng',
    'python3Packages.ytmusicapi', 'networkmanager', 'wpa_supplicant', 'iw',
    'iproute2', 'iptables', 'openresolv',
    # Updates, sync, backups and the writing app.
    'nix', 'gnupg', 'coreutils', 'util-linux', 'bash', 'glibc', 'openssl', 'cacert', 'curl',
    'gawk', 'gnugrep', 'gnused', 'gnutar', 'xz',
    'mtools', 'libarchive', 'squashfsTools', 'zstd', 'restic', 'rclone', 'git',
    'python3', 'wordnet', 'typst', 'fontconfig', 'dejavu_fonts', 'liberation_ttf', 'zlib',
    # Build inputs with local settings or a role in hardware qualification.
    'rustc', 'console-setup', 'tesseract5', 'pdfium-binaries', 'poppler-utils',
]

MARKS = {
    'greetd': 'patched',
    'triggerhappy': 'patched',
    'grub2_efi': 'NixOS installer script patched',
    'espeak-ng': 'overridden, MBROLA disabled',
    'tesseract5': 'overridden for OCR benchmarks',
    'linux-firmware': 'overridden, split into firmware sets',
    'sof-firmware': 'overridden, recompressed',
    'rustc': 'Grimoire pins Rust separately via rust-overlay',
}

DEPENDENCY_RULE = (
    "Keep crates Grimoire locks at Grimoire's versions. Use the newest compatible versions "
    "for the rest on this NixOS branch. The owner decides a branch move."
)
CHECK_ERRORS = (OSError, ValueError, KeyError, HTTPException, subprocess.SubprocessError)
ROOT = Path(__file__).resolve().parents[1]


def read_lock(root: Path) -> dict:
    return json.loads((root / 'flake.lock').read_bytes())


def pinned(lock: dict, root: Path = ROOT) -> tuple[str, str, str, str]:
    node = lock['nodes']['nixpkgs']
    locked = node['locked']
    ref = node['original'].get('ref')
    if not ref:
        # A revision-only input has no branch in flake.lock. Use WrOS's recorded release branch.
        doc = (root / 'docs/NIXOS_BASE.md').read_text(encoding='utf-8')
        match = re.search(r'nixpkgs` branch `(nixos-\d+\.\d+)`', doc)
        if not match:
            raise ValueError('could not find the nixpkgs release branch in docs/NIXOS_BASE.md')
        ref = match[1]
    return locked['owner'], locked['repo'], locked['rev'], ref


def reason(error: Exception) -> str:
    if isinstance(error, HTTPError) and error.code in (403, 429):
        return f'GitHub API refused the request (HTTP {error.code}, possible rate limit)'
    if isinstance(error, subprocess.CalledProcessError) and error.stderr:
        # Nix normally ends with the cause, after the evaluation trace.
        return error.stderr.strip().splitlines()[-1].strip()
    return ' '.join(str(error).split())


def fetch_url(url: str) -> bytes:
    request = Request(url, headers={'User-Agent': 'wros-rc-report', 'Accept': 'application/vnd.github+json'})
    with urlopen(request, timeout=20) as response:
        return response.read()


def package_version(run: Callable[[list[str]], str], source: str, attr: str) -> str:
    installable = f'{source}#legacyPackages.x86_64-linux.{attr}.version'
    version = run(['nix', '--extra-experimental-features', 'nix-command flakes',
                   'eval', '--raw', '--no-write-lock-file', '--impure', installable]).strip()
    if not version:
        raise ValueError('nix returned an empty version')
    return version


def report(root: Path, fetch: Callable[[str], bytes], run: Callable[[list[str]], str]) -> str:
    lines = ['Nixpkgs for this RC']
    try:
        owner, repo, rev, ref = pinned(read_lock(root), root)
        lines.append(f'Pinned nixpkgs: {rev} ({owner}/{repo}, {ref})')
        api = f'https://api.github.com/repos/{owner}/{repo}'
        head = json.loads(fetch(f'{api}/commits/{quote(ref, safe="")}'))
        latest = head['sha']
        date = head.get('commit', {}).get('committer', {}).get('date')
        lines.append(f'Branch head: {latest}' + (f' ({date})' if date else ''))
    except CHECK_ERRORS as error:
        lines.append(f'could not check: {reason(error)}')
    else:
        if latest == rev:
            lines.append('Up to date.')
        else:
            try:
                comparison = json.loads(fetch(f'{api}/compare/{rev}...{latest}'))
                lines.append(f'Branch head is {comparison["ahead_by"]} commits ahead of the pin.')
                if comparison.get('behind_by'):
                    lines.append(f'Branch head is also {comparison["behind_by"]} commits behind the pin.')
            except CHECK_ERRORS as error:
                lines.append(f'Commit count: could not check: {reason(error)}')

            before_source = f'github:{owner}/{repo}/{rev}'
            after_source = f'github:{owner}/{repo}/{latest}'
            results = []
            for attr in sorted(WATCH, key=lambda name: (name not in MARKS, name)):
                label = f'{attr} ({MARKS[attr]})' if attr in MARKS else attr
                at = 'the pin'
                try:
                    before = package_version(run, before_source, attr)
                    at = 'the branch head'
                    after = package_version(run, after_source, attr)
                except CHECK_ERRORS as error:
                    results.append(f'{label}: could not check: could not evaluate at {at}: {reason(error)}')
                else:
                    if before != after:
                        results.append(f'{label}: {before} -> {after}')
            lines.extend(results or ['No watched package versions changed.'])
    return '\n'.join([*lines, '', DEPENDENCY_RULE])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--offline', action='store_true',
                        help='look up the branch on GitHub, but evaluate only cached Nix inputs')
    args = parser.parse_args()

    def run(command):
        if args.offline:
            command = [*command[:-1], '--offline', command[-1]]
        return subprocess.run(command, check=True, capture_output=True,
                              encoding='utf-8', errors='replace', timeout=60,
                              env=dict(os.environ, NIXPKGS_ALLOW_UNFREE='1')).stdout

    print(report(Path.cwd(), fetch_url, run))


if __name__ == '__main__':
    main()
