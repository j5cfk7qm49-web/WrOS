#!/usr/bin/python3 -I
"""Test fixture helper for boot-unlock-login.nix: append a palette.v1 cpio archive
to every /boot/kernels/*-secrets file."""

import stat
import sys
from pathlib import Path


def cpio_entry(name: str, mode: int, payload: bytes, ino: int) -> bytes:
    nb = name.encode("ascii") + b"\x00"
    nlink = 2 if stat.S_ISDIR(mode) else 1
    fields = (ino, mode, 0, 0, nlink, 0, len(payload), 0, 0, 0, 0, len(nb), 0)
    hdr = b"070701" + "".join(f"{f:08x}" for f in fields).encode("ascii") + nb
    hdr += b"\x00" * (-len(hdr) % 4)
    body = payload + b"\x00" * (-len(payload) % 4)
    return hdr + body


def check_no_secrets() -> int:
    import os, subprocess
    secrets = [b"plymouth-disk-passphrase", b"wrong-disk-passphrase"]
    journal = subprocess.check_output(["journalctl", "-b"])
    if any(s in journal for s in secrets):
        print("fixture secret appeared in journal", file=sys.stderr)
        return 1
    for root, _, files in os.walk("/run", followlinks=False):
        for name in files:
            p = Path(root) / name
            try:
                st = p.lstat()
                if stat.S_ISREG(st.st_mode) and st.st_size <= 1048576:
                    data = p.read_bytes()
                    if any(s in data for s in secrets):
                        print(f"fixture secret appeared in {p}", file=sys.stderr)
                        return 1
            except OSError:
                pass
    return 0


def main() -> int:
    if len(sys.argv) != 2 or sys.argv[1] not in ("control", "malformed", "check-no-secrets"):
        print("usage: append-test-palette.py control|malformed|check-no-secrets", file=sys.stderr)
        return 2
    if sys.argv[1] == "check-no-secrets":
        return check_no_secrets()
    if sys.argv[1] == "control":
        payload = (
            b"format=1\n"
            b"accent=#112233\n"
            b"text=#f4efe6\n"
            b"dim=#8a8680\n"
            b"border=#55524d\n"
            b"warning=#e06c75\n"
        )
    else:
        payload = b"format=1\naccent=oops\n"

    archive = (
        cpio_entry("wros-plymouth", 0o040755, b"", 1)
        + cpio_entry("wros-plymouth/palette.v1", 0o100644, payload, 2)
        + cpio_entry("TRAILER!!!", 0, b"", 3)
    )
    secrets = sorted(Path("/boot/kernels").glob("*-secrets"))
    if not secrets:
        print("no /boot/kernels/*-secrets archive found", file=sys.stderr)
        return 1
    for path in secrets:
        with path.open("ab") as out:
            out.write(archive)
    return 0


if __name__ == "__main__":
    sys.exit(main())
