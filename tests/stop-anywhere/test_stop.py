"""Small checks for the interruption harness, without mounting disks."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import stop


def state(title="Lamp", folder="Harbour", export=None):
    scene = dict(title=title, folder=folder, area="draft", trash=False,
                 unreadable=False, text="lamp201 out202")
    return dict(folders={"Draft": dict(scenes=[scene])}, open=dict(root="home/Draft", offered=[]),
                exports={} if export is None else {"draft.md": export})


class Verdicts(unittest.TestCase):
    def test_rename_must_finish_on_retry(self):
        old, new = state(), state("Lantern", "Quay")
        for look in (old, state("Lantern"), state(folder="Quay")):
            self.assertFalse(stop.judge(look, old, new, [], "rename"))
            self.assertTrue(stop.judge(look, old, new, [], "rename", again=old))
        self.assertFalse(stop.judge(new, old, new, [], "rename", again=old))

    def test_retry_must_reach_the_requested_folder(self):
        old, trash = state(), state()
        trash["folders"]["Draft"]["scenes"][0]["trash"] = True
        home = state()
        home["folders"]["Documents/Draft"] = home["folders"].pop("Draft")
        home["open"]["root"] = "home/Documents/Draft"
        for work, before, after in (("trash", old, trash), ("trash-back", trash, old), ("home", old, home)):
            with self.subTest(work=work):
                self.assertTrue(stop.judge(before, before, after, [], work, again=before))
                self.assertFalse(stop.judge(after, before, after, [], work, again=before))

    def test_repeated_export_counts_words(self):
        old = state(export="lamp201 lamp201 out202")
        full = "later921 lamp201 lamp201 out202"
        new = state(export=full)
        for text in (full, "later921 " + full):
            self.assertFalse(stop.judge(state(export=text), old, new, [], "export", again=new))
        for text in (full + " out202", "later921 lamp201 out202", "later921 later921 " + full):
            self.assertTrue(stop.judge(state(export=text), old, new, [], "export", again=new))


class Harness(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.args = SimpleNamespace(dir=tmp.name, out=tmp.name, jobs=1, work="save", like="",
                                    bin="unused", timeout=90, again=False)
        self.slot = stop.Slot(self.args, 0)

    def test_privileged_driver_runs_parts_as_writer(self):
        slot = self.slot
        with patch.dict(os.environ, SUDO_UID="1234", SUDO_GID="1235"), \
             patch.object(os, "geteuid", return_value=0), patch.object(os, "chown") as owner, \
             patch.object(subprocess, "Popen") as launch, patch.object(os, "killpg"):
            launch.return_value.communicate.return_value = (b"", None)
            launch.return_value.poll.return_value = 0
            for part in ("setup", "look", "work"):
                slot.run(part)
                opts = launch.call_args.kwargs
                self.assertEqual((opts.get("user"), opts.get("group"), opts.get("extra_groups")),
                                 (1234, 1235, []))
                for path in (slot.base, slot.base / "tmp", slot.gate):
                    owner.assert_any_call(path, 1234, 1235, follow_symlinks=False)
            for uid in ("", "0"):
                with patch.dict(os.environ, SUDO_UID=uid), self.assertRaises(ValueError):
                    slot.run("setup")

    def test_power_without_calls_records_failure(self):
        tool = stop.Tool(self.args)
        tool.before = tool.after = state()
        slot = tool.slot()
        for code, why in (("timeout", "hangs"), (1, "panic")):
            with patch.object(slot, "fresh"), patch.object(slot, "look", return_value=state()), \
                 patch.object(slot, "work", return_value=(code, "")):
                row = tool.one(("power", {"n": 1}))
            self.assertIn(why, str(row["verdicts"]))

    def test_inflight_flush_still_needs_restoration(self):
        log = self.root / "calls"
        for sync in ("fsync", "fdatasync"):
            start = f"1\twrite\t1\t\tfile\t\n1\t{sync}\t0\t\tfile\t\n"
            for end in ("", "1\tno\t0\t\t\t\n"):
                log.write_text(start + end + "2\twrite\t1\tkilled\tother\t\n")
                self.assertEqual(stop.unflushed(log)[0][-1], ["file"])

    def test_a_new_file_isnt_the_old_one_that_had_its_number(self):
        log = self.root / "calls"
        log.write_text("1\topenat\t1\t\tpour\t\n"
                       "1\topenat\t0\t\told\t\n"
                       "1\topenat\t1\tdenied\tnever\t\n"
                       "1\trename\t0\t\tpour\tscene\n"
                       "1\tlinkat\t1\t\tscene\ttwin\n"
                       "1\tunlink\t0\t\ttwin\t\n"
                       "1\trename\t0\t\told\tolder\n")
        self.assertEqual(stop.born(log), {"scene"})

    def test_truncation_and_successful_flush_boundaries(self):
        watcher = self.root / "watch"
        subprocess.run(["cc", "-Wall", "-O2", "-o", watcher, Path(stop.__file__).with_name("watch.c")],
                       check=True)
        log = self.root / "calls"
        path = self.root / "file"
        for sync in ("fsync", "fdatasync"):
            path.write_text("old")
            env = os.environ.copy()
            if sync == "fdatasync":
                env["KEEP_FLUSHED"] = str(self.root)
            code = """
import ctypes, os, sys
lib = ctypes.CDLL(None)
lib.prctl(0x59616d61, ctypes.c_ulong(-1), 0, 0, 0)
print("ready", flush=True)
input()
lib.access(b"/stop-anywhere/begin", 0)
os.close(os.open(sys.argv[1], os.O_CREAT | os.O_WRONLY))
fd = os.open(sys.argv[1], os.O_WRONLY | os.O_TRUNC)
os.write(fd, b"new")
getattr(os, sys.argv[2])(fd)
os.write(fd, b"more")
"""
            with subprocess.Popen([sys.executable, "-I", "-c", code, path, sync],
                                  env={**os.environ, "LD_PRELOAD": ""},
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
                self.assertEqual(child.stdout.readline(), b"ready\n")
                with subprocess.Popen([watcher, str(child.pid), log, self.root], env=env,
                                      stdout=subprocess.PIPE) as watch:
                    ready = watch.stdout.readline()
                    child.communicate(b"\n")
                    self.assertEqual(ready, b"ready\n")
                    self.assertEqual(watch.wait(), 0)
                self.assertEqual(child.returncode, 0)
            if sync == "fdatasync":
                self.assertEqual((self.root / str(path.stat().st_ino)).read_bytes(), b"new")
            self.assertEqual(len(stop.calls(log, self.root)[0]), 5)
            self.assertEqual(stop.unflushed(log)[0], [[], [], [str(path)], [str(path)], []])


if __name__ == "__main__":
    unittest.main()
