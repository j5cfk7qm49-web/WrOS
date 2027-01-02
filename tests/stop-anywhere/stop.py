#!/usr/bin/env python3
"""Stop WrOS at every step of one piece of work, and look what a writer finds.

    cargo test --release --locked -p grimoire-tui --bin grimoire --no-run
    tests/stop-anywhere/stop.py --bin target/release/deps/grimoire-... --work save

Linux on x86-64, with a C compiler. `disk` and `cut` need root, for small disks
of their own (tmpfs, and ext4 in a file). When starting as root, supply the
ordinary user's SUDO_UID and SUDO_GID. The user must be able to run --bin
and traverse --dir. For root runs, use root-owned --dir and --out trees
without links or write access for other users. No part of WrOS is changed: the work is an ignored test,
`src/ui_tests/stop_anywhere.rs`, that drives the real app with keys, and
`watch.c` counts its calls from outside.

For each call that changes a file, a flush or a name:

  kill    WrOS ends right before it, which gives every state between two calls
  torn    WrOS ends in the middle of it: half of what it writes is there
  power   like kill, and each file is as it was flushed last: Linux still
          writes the rest after a kill, a power cut doesn't
  cut     a real power cut, as near as Linux comes to one: the laptop is on an
          ext4 disk in a file, and WrOS starts again on what had reached that
          file when it was stopped, not on what Linux had yet to write
  full    from here on there is no room on the disk
  enospc  this call alone says that there is no room
  eio     this call alone fails
  disk    a disk that really is full, from one free page to the next

Then WrOS starts again, unwatched. Every word has to be there, where it was or
where it goes, and once. What WrOS had called saved has to be saved. Then the
same work is done again.
"""

import argparse
import collections
import concurrent.futures
import json
import os
import re
import select
import shutil
import signal
import stat
import subprocess
import sys
import threading
import time
import zipfile
from pathlib import Path

TEST = "ui_tests::stop_anywhere::part"
ROOMY = {"full", "enospc"}
WORD = re.compile(r"[^\W\d_]+\d{3}(?!\d)")

# The words a piece of work brings, by how many times WrOS has spoken before
# they count as saved.
NEW = {
    "save": [["first921"], ["second922", "third923"], ["fourth924"]],
    "export": [["later921"]],
}
# Doing it again types these again.
TYPED = {"first921", "second922", "third923", "fourth924", "later921"}


class Slot:
    """A place for one laptop. Its path is always the same: projects note it."""

    def __init__(self, args, n):
        self.args = args
        self.top = Path(args.dir) / args.work / f"slot{n}"
        self.base = self.top / "laptop"
        self.kept = self.top / "kept"
        self.log = self.top / "calls.log"
        self.gate = self.top / "gate"
        self.flushed = self.top / "flushed"

    def env(self, part, **more):
        env = {k: v for k, v in os.environ.items() if k in ("PATH", "LANG", "LD_LIBRARY_PATH", "TZ")}
        home = self.base / "home"
        env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"),
                   XDG_DATA_HOME=str(home / ".local/share"), XDG_CACHE_HOME=str(home / ".cache"),
                   TMPDIR=str(self.base / "tmp"), GRIMOIRE_SHELF_TEST="1",
                   GRIMOIRE_TIMELINE_TEST_DIR=str(home), WROS_STOP_DIR=str(self.base),
                   WROS_STOP_WORK=self.args.work, WROS_STOP_PART=part, RUST_BACKTRACE="0", **more)
        return env

    def run(self, part, how=None, at=None, **more):
        (self.base / "tmp").mkdir(parents=True, exist_ok=True)
        shutil.rmtree(self.gate, ignore_errors=True)
        self.gate.mkdir()
        identity = {}
        if os.geteuid() == 0:
            uid, gid = (int(os.environ.get(key) or 0) for key in ("SUDO_UID", "SUDO_GID"))
            if uid <= 0 or gid <= 0:
                raise ValueError("Set SUDO_UID and SUDO_GID to the ordinary user's IDs.")
            # cp -a carries the setup ownership onto each mounted disk.
            for path in (self.base, self.base / "tmp", self.gate):
                os.chown(path, uid, gid, follow_symlinks=False)
            identity = dict(user=uid, group=gid, extra_groups=[])
        cmd = [str(self.args.bin), "--exact", TEST, "--ignored", "--nocapture", "--test-threads=1"]
        p = subprocess.Popen(cmd, env=self.env(part, WROS_STOP_GATE=str(self.gate), **more),
                             stdin=subprocess.DEVNULL, cwd="/", stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, start_new_session=True, **identity)
        end = time.monotonic() + self.args.timeout
        watch, trouble = self.watch(p, how, at, end) if part == "work" else (None, None)
        try:
            out, _ = p.communicate(timeout=0.1 if trouble else max(0.1, end - time.monotonic()))
            code = p.returncode
        except subprocess.TimeoutExpired:
            code = "timeout"
        # A helper that outlived WrOS ends too, as in a power cut.
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        if code == "timeout":
            out, _ = p.communicate()
        if watch:
            if watch.wait() != 0:
                trouble = trouble or f"it ended with {watch.returncode}"
            watch.stdout.close()
        if trouble:
            # Nobody stopped or counted anything, so this says nothing.
            raise RuntimeError(f"the watcher failed: {trouble}")
        return code, out.decode("utf-8", "replace")

    def watch(self, p, how, at, end):
        """The watching begins once WrOS has started, so it counts from the
        first step of the work."""
        while not (self.gate / "ready").exists() and p.poll() is None:
            if time.monotonic() > end:
                return None, None
            time.sleep(0.002)
        watch = None
        if how and p.poll() is None:
            what = [] if at is None else [{"enospc": "28", "eio": "5", "power": "kill"}.get(how, how), str(at)]
            env = {**os.environ, "DISK_LIKE": self.args.like}
            if how == "power":
                shutil.rmtree(self.flushed, ignore_errors=True)
                self.flushed.mkdir()
                # The watcher retires this copy when the last name goes,
                # even if a later file gets the very same inode number.
                for path in self.base.rglob("*"):
                    info = path.lstat()
                    if stat.S_ISREG(info.st_mode):
                        shutil.copyfile(path, self.flushed / str(info.st_ino))
                env["KEEP_FLUSHED"] = str(self.flushed)
            watch = subprocess.Popen([str(self.args.watch), str(p.pid), str(self.log), str(self.base), *what],
                                     env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
            there, _, _ = select.select([watch.stdout], [], [], max(0.1, end - time.monotonic()))
            if not there or watch.stdout.readline() != b"ready\n":
                watch.kill()
                return watch, "it never said that it's ready"
        (self.gate / "go").touch(exist_ok=False)
        return watch, None

    def clear(self):
        shutil.rmtree(self.base, ignore_errors=True)

    def fresh(self):
        self.clear()
        subprocess.run(["cp", "-a", str(self.kept), str(self.base)], check=True)

    def prepare(self):
        shutil.rmtree(self.top, ignore_errors=True)
        self.top.mkdir(parents=True)
        code, out = self.run("setup")
        if code != 0:
            sys.exit(f"setup failed:\n{out}")
        shutil.rmtree(self.base / "tmp", ignore_errors=True)
        subprocess.run(["cp", "-a", str(self.base), str(self.kept)], check=True)

    def look(self, **more):
        code, out = self.run("look", **more)
        for line in out.splitlines():
            if "LOOK {" in line and code == 0:
                return {**json.loads(line[line.index("LOOK {") + 5:]), "exports": exports(self.base)}
        return {"failed": f"exit {code}: {out[-1500:]}"}

    def work(self, how="count", at=None):
        self.log.unlink(missing_ok=True)
        return self.run("work", how, at)

    # --- a small disk ---

    def mount(self, pages):
        self.clear()
        self.base.mkdir()
        subprocess.run(["mount", "-t", "tmpfs", "-o", f"size={pages * 4}k", "tmpfs", str(self.base)], check=True)

    def grow(self):
        subprocess.run(["mount", "-o", "remount,size=1g", str(self.base)], check=True)

    def unmount(self):
        subprocess.run(["umount", "-l", str(self.base)], check=False)

    # --- a disk in a file ---

    def lend(self, image):
        self.clear()
        self.base.mkdir()
        subprocess.run(["mount", "-o", "loop", str(self.top / image), str(self.base)], check=True)

    def image(self):
        """The laptop as it was, on a disk that has all of it."""
        with (self.top / "kept.img").open("wb") as f:
            # WrOS wants half a gigabyte free before it fetches a copy.
            f.truncate(1200 << 20)
        subprocess.run(["mkfs.ext4", "-q", str(self.top / "kept.img")], check=True)
        self.lend("kept.img")
        subprocess.run(["cp", "-a", f"{self.kept}/.", str(self.base)], check=True)
        (self.base / "tmp").mkdir(exist_ok=True)
        subprocess.run(["umount", str(self.base)], check=True)

    def copy_image(self, a, b):
        """The disk at one moment. Linux can still write to it meanwhile, so the
        copy counts only when nothing has changed by the end of it."""
        for _ in range(20):
            subprocess.run(["cp", "--sparse=always", str(self.top / a), str(self.top / b)], check=True)
            if subprocess.run(["cmp", "-s", str(self.top / a), str(self.top / b)]).returncode == 0:
                return
        raise RuntimeError(f"{a} doesn't stand still")


def lines(log):
    """What the watcher wrote down. A call that Linux refused by itself was denied too."""
    out, last = [], {}
    for line in log.read_text("utf-8", "replace").splitlines() if log.exists() else []:
        tid, call, room, did, *paths = line.split("\t")
        if call == "no":
            if tid in last:
                out[last[tid]][2] = "denied"
            continue
        if call not in ("mark", "flushed", "wrote"):
            last[tid] = len(out)
        out.append([call, room, did, paths, tid])
    return out


def calls(log, base):
    """Each call of the work, and what WrOS said and when."""
    out, said = [], []
    for call, room, did, paths, _ in lines(log):
        if call == "mark":
            said.append((len(out), paths[0]))
            continue
        if call in ("flushed", "wrote"):
            continue
        out.append({"n": len(out) + 1, "call": call, "room": room == "1", "did": did,
                    "key": f"{call} {' -> '.join(plain(p, base) for p in paths if p)}"})
    return out, said


WRITES = {"write", "writev", "pwrite64", "pwritev", "copy_file_range", "sendfile", "fallocate",
          "ftruncate", "truncate", "openat_trunc"}
NAMES = {"openat", "openat_trunc", "mkdir", "mkdirat", "link", "linkat", "rename", "renameat", "renameat2", "swap",
         "unlink", "unlinkat", "rmdir"}


def unflushed(log):
    """For each call of the work: the files whose words weren't flushed right
    before it. And for each time WrOS spoke: those files, and the names whose
    folder wasn't flushed since. And the places a file was taken from."""
    dirty, names, before, spoken, left = set(), {}, [], [], set()

    def moved(p, a, b):
        return b + p[len(a):] if p == a or p.startswith(a + "/") else p

    writing, flushing, overlap = {}, {}, set()
    for call, _, did, (a, b), tid in lines(log):
        if call == "wrote":
            writing.pop(tid, None)
            continue
        if call == "mark":
            spoken.append((len(before), a, sorted(dirty), sorted(p for some in names.values() for p in some)))
            continue
        if call == "flushed":
            flushing.pop(tid, None)
            if tid not in overlap:
                dirty.discard(a)
            overlap.discard(tid)
            names.pop(a, None)
            continue
        before.append(sorted(dirty))
        if did == "denied":
            continue
        if did:
            break
        if call == "swap" or call.startswith("rename"):
            for active in (writing, flushing):
                for thread, path in active.items():
                    dest = moved(path, a, b)
                    active[thread] = moved(path, b, a) if call == "swap" and dest == path else dest
        if call in WRITES:
            writing[tid] = a
            overlap.update(other for other, path in flushing.items() if path == a)
            dirty.add(a)
        elif call in ("fsync", "fdatasync"):
            flushing[tid] = a
            if a in writing.values():
                overlap.add(tid)
        elif call == "swap":
            dirty = {moved(p, a, b) if moved(p, a, b) != p else moved(p, b, a) for p in dirty}
        elif call.startswith("rename"):
            left.add(a)
            dirty = {moved(p, a, b) for p in dirty if p != b}
            names = {moved(d, a, b): {moved(p, a, b) for p in some} for d, some in names.items()}
        elif call.startswith("link") and a in dirty:
            dirty.add(b)
        elif call.startswith("unlink"):
            dirty.discard(a)
            left.add(a)
        if call in NAMES:
            for p in filter(None, (a, b)):
                names.setdefault(os.path.dirname(p.rstrip("/")), set()).add(p)
    return before, spoken, left


def plain(p, base):
    """The same file has the same name in every run, whatever IDs are in it."""
    p = p.replace(f"{base}/", "", 1).replace("home/", "~/", 1)
    p = re.sub(r"\.~lock\.(.*?)\.\d+\.\d+(~[sf][0-9a-f]{16})?\.tmp", r".~lock.\1.tmp", p)
    p = re.sub(r"[0-9a-f]{12,}(-[0-9a-f]+)?", "ID", p)
    p = re.sub(r"\d{4}-\d\d-\d\d[_ ]\d[\d-]*(\.\d+)?", "DATE", p)
    p = re.sub(r"\.tmp\w{6}", ".tmpX", p)
    return re.sub(r"(bring-back-|tmp/\.?)\w{6,}", r"\1X", p)


def words(text):
    return WORD.findall(text or "")


def on_drive(look):
    """The newest copy of each thing on Drive, by its title."""
    newest = {}
    for one in (look.get("drive") or {}).get("found") or []:
        about = one["copy"]
        if about["number"] >= newest.get(about["title"], {"copy": about})["copy"]["number"]:
            newest[about["title"]] = one
    return newest


def copied(look):
    """What each of them says: {title: Counter(words)}."""
    out = {f"Drive: {title}": collections.Counter() for title in on_drive(look)}
    for w, there in places(look).items():
        for (name, *_), n in there.items():
            if name in out:
                out[name][w] += n
    return out


def places(look):
    """Where each word is: {word: Counter({(project, area, folder, title): n})}."""
    out = collections.defaultdict(collections.Counter)

    def scenes(name, all):
        for s in all:
            area = "Trash" if s["trash"] else s["area"]
            for w in words(s["text"]):
                out[w][name, area, s["folder"], s["title"]] += 1

    for name, what in (look.get("folders") or {}).items():
        # What stands only in a hidden folder is lost to a writer.
        if not isinstance(what, dict) or Path(name).name.startswith("."):
            continue
        scenes(name, what.get("scenes") or [])
        for note in what.get("notes") or []:
            for w in words(note):
                out[w][name, "notes", None, None] += 1
    for title, one in on_drive(look).items():
        name = f"Drive: {title}"
        scenes(name, one["what"].get("scenes") or [])
        got = one["what"].get("notes") or {}
        for note in got.get("notes") or [] if isinstance(got, dict) else []:
            for w in words(note):
                out[w][name, "notes", None, None] += 1
    return out


def troubles(look):
    """What a writer would call broken, whatever the words say."""
    out = []
    if "failed" in look:
        return ["WrOS doesn't start: " + " ".join(look["failed"].split())[-300:]]
    for name, what in look["folders"].items():
        if what == "something else":
            continue
        if "error" in what:
            # A hidden folder is work that wasn't done. It was never shown to anyone.
            if not Path(name).name.startswith("."):
                out.append(f"{name} can't be opened: {what['error']}")
        for s in what.get("scenes") or []:
            if s["unreadable"]:
                out.append(f"{name}: {s['title']} can't be read: {s['unreadable']}")
        book = what.get("book")
        if book:
            if "error" in book:
                out.append(f"{name}: the book file can't be opened: {book['error']}")
                continue
            inside = collections.Counter(words(book["words"]))
            # The working text excludes unresolved conflict copies. They
            # still count in places(), including for loss and duplication.
            shown = collections.Counter(w for s in what["scenes"]
                                        if not s["trash"] and not s["conflict"]
                                        for w in words(s["text"]))
            if name == look["open"]["root"].removeprefix("home/") and inside != shown:
                out.append(f"{name}: the book file and the folder differ: "
                           f"{sorted((inside - shown) + (shown - inside))}")
    drive = look.get("drive") or {}
    if "error" in drive:
        out.append(f"Drive can't be read: {drive['error']}")
    for one in drive.get("found") or []:
        name, what = f"Drive: {one['copy']['title']} {one['copy']['number']}", one["what"]
        got = what.get("notes")
        for bad in (what, got if isinstance(got, dict) else {}):
            if "error" in bad:
                out.append(f"{name} doesn't come back: {bad['error']}")
        for s in what.get("scenes") or []:
            if s["unreadable"]:
                out.append(f"{name}: {s['title']} can't be read: {s['unreadable']}")
    return out


def exports(base):
    """What the exported files say: {name: words}, or why one can't be read."""
    out = {}
    for f in sorted(base.glob("home/Documents/*/exports/**/*")):
        if not f.is_file() or f.name.startswith("."):
            continue
        name = plain(str(f), base)
        try:
            if f.suffix in (".docx", ".epub"):
                with zipfile.ZipFile(f) as z:
                    broken = z.testzip()
                    if broken:
                        raise ValueError(f"{broken} in it is damaged")
                    inside = [z.read(n).decode("utf-8") for n in sorted(z.namelist())
                              if n == "word/document.xml" or n.endswith((".xhtml", ".html"))]
                text = re.sub(r"<[^>]*>", "", " ".join(re.sub(r"</(w:p|p|h\d|title)>", " ", t) for t in inside))
            else:
                text = f.read_text("utf-8")
            out[name] = " ".join(words(text))
        except (OSError, ValueError, zipfile.BadZipFile) as e:
            out[name] = f"can't be read: {e}"
    return out


def judge(look, before, after, said, work, again=None):
    """`again`: what was there when the same work was done once more."""
    out = troubles(look)
    if "failed" in look:
        return out
    now, was, will = places(look), places(before), places(after)
    offered = {w for o in look["open"]["offered"] for w in words(o["text"])}
    new = {w for w in will if w not in was}
    due = set()
    spoken = [s for _, s in said if s.startswith("said/")]
    for i, some in enumerate(NEW.get(work, [])):
        # A save takes along what an earlier one couldn't.
        if any(re.search(r"said/(saved|all saved)", s) for s in spoken[i:]):
            due.update(some)
    if again:
        due = new

    def gone(now, was, will):
        """The words that should be there and aren't."""
        return [w for w in sorted(set(was) | set(will) | due) if w not in now
                and (w in was or w in due) and (w in will or w not in was)]

    def here(state):
        return {w for w, there in state.items() if any(not p[0].startswith("Drive: ") for p in there)}

    lost = gone(now, was, will)
    for w in lost:
        where = "only offered as recovered words" if w in offered else "LOST"
        out.append(f"{where}: {w}{' (WrOS had said it was saved)' if w in new | due else ''}")
    for w in gone(here(now), here(was), here(will)):
        if w not in lost:
            out.append(f"only on Drive: {w}")
    for w, there in now.items():
        # Doing it again types some words again, and a note that is brought back
        # twice is there twice.
        again_too = bool(again) and (w in TYPED or work == "brain-recover")

        # In one project: a second copy of all of it is named below.
        def most(state):
            each = collections.Counter()
            for (p, *_), k in state.get(w, {}).items():
                each[p] += k
            return max(each.values(), default=0)

        if most(now) > max(most(was), most(will), 1) + again_too:
            out.append(f"doubled: {w} in {sorted(map(str, there))}")
        # These retries ask for a specific destination. A relative move
        # can instead move the same item one more step.
        if again and work in ("rename", "trash", "trash-back", "home", "part-rename", "part-trash",
                              "part-back"):
            if there != will.get(w):
                out.append(f"elsewhere: {w} in {list(there)}")
            continue
        fine = set(was.get(w, ())) | set(will.get(w, ()))
        # Halfway between the two, a scene can have its new name in a chapter
        # that still has its old one.
        parts = [{p[i] for p in fine} for i in range(4)]
        odd = [p for p in there if fine and any(q not in parts[i] for i, q in enumerate(first(p)))]
        if odd:
            out.append(f"elsewhere: {w} in {odd}")
    known = set(before["folders"]) | set(after["folders"])
    # What came the first time comes again beside it, whole.
    second = {f"{name} 2": name for name in set(after["folders"]) - set(before["folders"])
              if again and name in again["folders"]}
    known |= set(second)

    def check_project(name, expected, like):
        if not isinstance(look["folders"].get(name), dict):
            out.append(f"missing project: {name}")
            return
        says = [collections.Counter(w for w, there in state.items()
                                    for (p, *_), n in there.items() if p == at for _ in range(n))
                for state, at in ((now, name), (expected, like))]
        if says[0] != says[1]:
            out.append(f"{name} isn't what {like} is: {sorted((says[0] - says[1]) + (says[1] - says[0]))}")

    if again and work in ("import", "import-project"):
        previous = places(again)
        for name, project in again["folders"].items():
            if isinstance(project, dict) and not Path(name).name.startswith("."):
                check_project(name, previous, name)
        for name in set(after["folders"]) - set(before["folders"]):
            check_project(f"{name} 2" if name in again["folders"] else name, will, name)
    else:
        for name, like in second.items():
            if name in look["folders"]:
                check_project(name, will, like)
    for name in look["folders"]:
        # A hidden folder is work that isn't done, and the next try clears it.
        if name not in known and not Path(name).name.startswith("."):
            out.append(f"new here: {name}")
    for name in before["folders"]:
        if name in after["folders"] and name not in look["folders"]:
            out.append(f"gone from its place: {name}")
    for name, text in look["exports"].items():
        whole = [e["exports"].get(name) for e in (before, after)]
        fine = text in whole or ".tmp" in name
        if again and ".tmp" not in name:
            # The work types some words once more, and they're the same words.
            # One that was kept under another name says what one of them says.
            some = whole[1:] if whole[1] is not None else [
                t for e in (before, after) for t in e["exports"].values()]
            actual = collections.Counter(text.split())
            repeated = collections.Counter(w for group in NEW.get(work, []) for w in group)
            fine = any(expected <= actual <= expected + (expected & repeated)
                       for expected in map(collections.Counter, (t.split() for t in some)))
        if text.startswith("can't be read") or not fine:
            out.append(f"the export {name} isn't the old one and not the new one: {text[:200]!r}")
    for name in before["exports"]:
        if name not in look["exports"]:
            out.append(f"the export {name} is gone")
    # Whether the words are on the laptop says nothing about the copy.
    old, whole, there = copied(before), copied(after), copied(look)
    done = again or any(s.strip() == "said/copied" for _, s in said)
    for name in sorted(set(old) | set(whole) | set(there)):
        fine = [whole.get(name)] + ([] if done else [old.get(name)])
        if there.get(name) not in fine:
            lacks = (whole.get(name) or collections.Counter()) - (there.get(name) or collections.Counter())
            out.append(f"{name} isn't the old copy and not the new one, and lacks {sorted(lacks)}")
    roots = {before["open"]["root"], after["open"]["root"]} | {f"home/{name}" for name in second}
    if look["open"]["root"] not in roots:
        out.append(f"another project opens: {look['open']['root']}")
    return out


def first(place):
    """`The Lamp 2` is a second copy of `The Lamp`."""
    return (re.sub(r" \d+$", "", place[0]), *place[1:])


def short(verdicts):
    """Verdicts that tell the same story get one name."""
    return tuple(sorted({re.sub(r"\w*\d{3}\b", "W", v)[:160] for v in verdicts}))


class Tool:
    def __init__(self, args):
        self.args = args
        self.out = Path(args.out) / args.work
        self.out.mkdir(parents=True, exist_ok=True)
        self.lock = threading.Lock()
        self.slots = [Slot(args, n) for n in range(args.jobs)]
        self.local = threading.local()
        self.free = list(self.slots)

    def slot(self):
        if not hasattr(self.local, "slot"):
            with self.lock:
                self.local.slot = self.free.pop()
        return self.local.slot

    def baselines(self):
        slot = self.slots[0]
        slot.fresh()
        self.before = slot.look()
        slot.fresh()
        code, out = slot.work()
        if code != 0:
            sys.exit(f"the work itself failed ({code}):\n{out[-3000:]}")
        self.calls, self.said = calls(slot.log, slot.base)
        shutil.copy(slot.log, self.out / "whole.log")
        self.after = slot.look()
        for name in ("before", "after"):
            (self.out / f"{name}.json").write_text(json.dumps(getattr(self, name), indent=1, ensure_ascii=False))
        print("WrOS said:", *[f"  [{i}] {s}" for i, s in self.said], sep="\n")
        for name in ("before", "after"):
            state = getattr(self, name)
            said = self.said if name == "after" else []
            for t in judge(state, self.before, self.after, said, self.args.work):
                print(f"NOTE, {name} without any stop: {t}")

    def record(self, how, n, slot, code, out):
        did, said = calls(slot.log, slot.base)
        hit = [c["key"] for c in did if c["did"] not in ("", "denied")]
        look = slot.look()
        verdicts = judge(look, self.before, self.after, said, self.args.work)
        if code == "timeout":
            verdicts.append("the work hangs")
        elif code != 0 and not (hit and how in ("kill", "torn", "power", "cut") and code == -signal.SIGKILL):
            verdicts.append("the work ends in a panic: " + " ".join(out.split())[-300:])
        again = []
        if self.args.again and "failed" not in look:
            # The watcher also supplies the drive's capabilities. Without
            # it a refused operation can succeed on a different filesystem.
            code2, out2 = slot.work() if self.args.like else slot.run("work")
            if code2 != 0:
                again.append("the same work fails: " + " ".join(out2.split())[-300:])
            again += judge(slot.look(), self.before, self.after, [], self.args.work, again=look)
        row = {"how": how, "n": n, "at": hit[0] if hit else None, "said": [s for _, s in said],
               "exit": str(code), "verdicts": verdicts, "again": again}
        if verdicts or again:
            row["look"] = look
        return row

    def one(self, job):
        how, target = job
        slot = self.slot()
        slot.fresh()
        code, out = slot.work(how, target["n"])
        if how == "power" and code == -signal.SIGKILL:
            history = unflushed(slot.log)[0]
            for f in map(Path, history[-1] if history else []):
                if f.is_file():
                    inode = f.stat().st_ino
                    try:
                        data = (slot.flushed / str(inode)).read_bytes()
                    except FileNotFoundError:
                        data = b""
                    f.write_bytes(data)
        return self.record(how, target["n"], slot, code, out)

    def disk(self, pages):
        slot = self.slot()
        slot.clear()
        used = int(subprocess.run(["du", "-s", "--block-size=4096", str(slot.kept)],
                                  check=True, capture_output=True, text=True).stdout.split()[0])
        slot.mount(200000)
        try:
            subprocess.run(["cp", "-a", f"{slot.kept}/.", str(slot.base)], check=True)
            (slot.base / "tmp").mkdir(exist_ok=True)
            stat = os.statvfs(slot.base)
            used = stat.f_blocks - stat.f_bfree
            size = (used + pages) * stat.f_frsize // 1024
            subprocess.run(["mount", "-o", f"remount,size={size}k", str(slot.base)], check=True)
            code, out = slot.work()
            slot.grow()
            return self.record("disk", pages, slot, code, out)
        finally:
            slot.unmount()

    def cut(self, target):
        slot = self.slot()
        if not (slot.top / "kept.img").exists():
            slot.image()
        slot.copy_image("kept.img", "now.img")
        slot.lend("now.img")
        try:
            code, out = slot.work("kill", target["n"])
            slot.copy_image("now.img", "cut.img")
            subprocess.run(["umount", str(slot.base)], check=True)
            slot.lend("cut.img")
            return self.record("cut", target["n"], slot, code, out)
        finally:
            slot.unmount()

    def go(self):
        with concurrent.futures.ThreadPoolExecutor(self.args.jobs) as pool:
            list(pool.map(Slot.prepare, self.slots))
        self.baselines()
        print(f"{len(self.calls)} calls in {self.args.work}: "
              + ", ".join(f"{k} {n}" for k, n in collections.Counter(c["call"] for c in self.calls).most_common()))
        loose, spoken, _ = unflushed(self.out / "whole.log")
        for n, what, files, names in spoken:
            for kind, some in (("words", files), ("a name", names)):
                for p in dict.fromkeys(plain(p, "/".join(p.split("/")[:self.args.deep])) for p in some):
                    print(f"  at {what}, {kind} without a flush: {p}")
        if self.args.count:
            return
        done = set()
        results = self.out / "results.jsonl"
        if results.exists() and self.args.resume:
            done = {(row["how"], row["n"]) for row in map(json.loads, results.read_text().splitlines())}
        elif results.exists():
            results.unlink()
        jobs = []
        for how in self.args.how.split(","):
            if how == "disk":
                some = [(self.disk, n, n) for n in range(0, self.args.pages, self.args.step)]
            elif how == "cut":
                some = [(self.cut, c, c["n"]) for c in self.calls]
            else:
                some = [(self.one, (how, c), c["n"]) for c in self.calls
                        if (how != "power" or loose[c["n"] - 1])
                        and (c["room"] or how not in ROOMY) and (c["call"] == "write" or how != "torn")]
            jobs += [(do, job) for do, job, n in some if (how, n) not in done]
        start, tally, n = time.time(), collections.Counter(), 0
        with concurrent.futures.ThreadPoolExecutor(self.args.jobs) as pool, results.open("a") as f:
            todo = [pool.submit(do, job) for do, job in jobs]
            for got in concurrent.futures.as_completed(todo):
                row = got.result()
                n += 1
                f.write(json.dumps(row, ensure_ascii=False) + "\n")
                f.flush()
                for which in ("verdicts", "again"):
                    if row[which]:
                        tally[row["how"], which, short(row[which])] += 1
        print(f"{n} stops in {time.time() - start:.0f} s")
        report(results)


def report(results):
    groups = collections.defaultdict(list)
    rows = [json.loads(line) for line in results.read_text().splitlines()]
    for row in rows:
        for which in ("verdicts", "again"):
            if row[which]:
                groups[row["how"], which, short(row[which])].append(row)
    for how in dict.fromkeys(r["how"] for r in rows):
        some = [r for r in rows if r["how"] == how]
        at = {r["at"] for r in some if r["at"]}
        print(f"{how}: {len(some)} runs, stopped at {len(at)} different calls, "
              f"{sum(not r['at'] for r in some)} ended before that call came, "
              f"{sum(bool(r['verdicts'] or r['again']) for r in some)} with something to look at")
    for (how, which, story), some in sorted(groups.items(), key=lambda g: -len(g[1])):
        print(f"\n{how}, {'after' if which == 'verdicts' else 'after doing it again'}: {len(some)} times")
        for line in story:
            print("   ", line)
        for row in some[:4]:
            print(f"      {row['n']}: {row['at']}")


def workspace(base, work):
    if os.geteuid() != 0:
        return str(Path(base).resolve())
    root = Path(base).absolute()
    if ".." in root.parts or not work or work in (".", "..") or Path(work).name != work:
        raise PermissionError("Use a direct workspace path and a single work name.")
    # Check from the top down. A sticky shared parent such as /dev/shm
    # protects the root-owned child, but cannot be the workspace itself.
    for path in (*reversed(root.parents), root, root / work):
        try:
            info = path.lstat()
        except FileNotFoundError:
            path.mkdir(mode=0o755)
            path.chmod(0o755)
            continue
        shared = info.st_mode & 0o022
        if (not stat.S_ISDIR(info.st_mode) or info.st_uid != 0
                or (shared and (path in (root, root / work) or not info.st_mode & stat.S_ISVTX))):
            raise PermissionError(f"Unsafe root workspace: {path}")
    return str(root)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--bin", type=Path)
    p.add_argument("--work", required=True)
    p.add_argument("--how", default="kill")
    p.add_argument("--jobs", type=int, default=os.cpu_count())
    p.add_argument("--dir", default="/dev/shm/stop-anywhere", help="where the laptops are")
    p.add_argument("--out", default="stop-results")
    p.add_argument("--timeout", type=int, default=90)
    p.add_argument("--pages", type=int, default=120, help="for disk: up to so many free pages of 4 KB")
    p.add_argument("--step", type=int, default=1)
    p.add_argument("--like", choices=["exfat", "nfs", "plain"], default="",
                   help="a disk that can't swap two files (exfat), or can't rename with care either (nfs), "
                   "or has no second names for a file either (plain)")
    p.add_argument("--no-again", dest="again", action="store_false")
    p.add_argument("--resume", action="store_true")
    p.add_argument("--count", action="store_true", help="only count the calls")
    p.add_argument("--report", action="store_true", help="only show the results that are there")
    args = p.parse_args()
    if args.report:
        return report(Path(args.out) / args.work / "results.jsonl")
    if shutil.which("cc") is None:
        print("Skipping the interrupted-write tests because there is no C compiler.")
        return
    # WrOS starts in another folder.
    args.dir = workspace(args.dir, args.work)
    args.out = workspace(args.out, args.work)
    args.bin = args.bin and args.bin.resolve()
    args.watch = Path(args.dir) / args.work / "watch"
    # /dev/shm/stop-anywhere/save/slot0/laptop
    args.deep = len((Path(args.dir) / args.work / "slot0" / "laptop").parts)
    args.watch.parent.mkdir(parents=True, exist_ok=True)
    args.watch.unlink(missing_ok=True)
    subprocess.run(["cc", "-O2", "-Wall", "-o", str(args.watch), str(Path(__file__).with_name("watch.c"))], check=True)
    Tool(args).go()


if __name__ == "__main__":
    main()
