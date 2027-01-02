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

    def test_words_it_called_saved_are_missed_even_when_the_whole_run_lost_them(self):
        old = state()
        self.assertEqual(stop.judge(old, old, old, [(0, "said/save")], "save"), [])
        self.assertEqual(stop.judge(old, old, old, [(0, "said/saved")], "save"),
                         ["LOST: first921 (WrOS had said it was saved)"])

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


    def test_one_copy_across_trash(self):
        old, trash, both = state(), state(), state()
        scene = trash["folders"]["Draft"]["scenes"][0]
        scene["trash"] = True
        both["folders"]["Draft"]["scenes"].append(scene)
        for work, before, after in (("trash", old, trash), ("trash-back", trash, old),
                                    ("move", old, old)):
            with self.subTest(work=work):
                self.assertFalse(stop.judge(before, before, after, [], work))
                self.assertFalse(stop.judge(after, before, after, [], work))
                self.assertTrue(any(t.startswith("doubled:") for t in
                                    stop.judge(both, before, after, [], work)))

    def test_additive_retry_needs_both_projects(self):
        for work in ("import-project", "import"):
            old, first, both, second = state(), state(), state(), state()
            name = "Documents/Lamp"
            for look in (first, both):
                look["folders"][name] = state()["folders"]["Draft"]
            for look in (second, both):
                look["folders"][name + " 2"] = state()["folders"]["Draft"]
                look["open"]["root"] = "home/" + name + " 2"
            self.assertFalse(stop.judge(both, old, first, [], work, again=first))
            self.assertFalse(stop.judge(first, old, first, [], work, again=old))
            for look in (first, second):
                with self.subTest(work=work, root=look["open"]["root"]):
                    self.assertTrue(stop.judge(look, old, first, [], work, again=first))
            both["folders"][name]["scenes"].clear()
            with self.subTest(work=work, empty=True):
                self.assertTrue(stop.judge(both, old, first, [], work, again=first))


class Harness(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.args = SimpleNamespace(dir=tmp.name, out=tmp.name, jobs=1, work="save", like="",
                                    bin="unused", timeout=90, again=False)
        self.slot = stop.Slot(self.args, 0)

    def test_root_refuses_unsafe_workspaces_before_compiling(self):
        real = Path.lstat
        for bad in ("dir", "work", "link", "owner", "parent", "out", "safe"):
            with self.subTest(bad=bad):
                base = self.root / bad
                folder, out = base / "run", base / "results"
                work = folder / "save"
                work.mkdir(parents=True)
                out.mkdir()
                if bad == "link":
                    work.rmdir()
                    work.symlink_to(out)
                if bad in ("dir", "work", "parent", "out"):
                    dict(dir=folder, work=work, parent=base, out=out)[bad].chmod(0o777)

                def metadata(path):
                    info = real(path)
                    return SimpleNamespace(st_mode=info.st_mode,
                                           st_uid=int(bad == "owner" and path == folder))

                with patch.object(os, "geteuid", return_value=0), patch.object(Path, "lstat", metadata), \
                     patch.object(sys, "argv", ["stop", "--work", "save", "--dir", str(folder),
                                               "--out", str(out)]), patch.object(stop.Tool, "go"), \
                     patch.object(subprocess, "run") as compile_watch:
                    if bad == "safe":
                        stop.main()
                        compile_watch.assert_called_once()
                    else:
                        with self.assertRaises(PermissionError):
                            stop.main()
                        compile_watch.assert_not_called()

    def test_power_forgets_original_when_inode_is_reused(self):
        tool = stop.Tool(self.args)
        slot = tool.slot()
        slot.kept.mkdir(parents=True)
        (slot.kept / "file").write_bytes(b"old")
        self.args.watch = "watch"
        path = slot.base / "file"

        def work(how, n):
            slot.gate.mkdir()
            (slot.gate / "ready").touch()
            with patch.object(subprocess, "Popen") as watch, patch.object(stop.select, "select",
                                                                         return_value=([1], [], [])):
                watch.return_value.stdout.readline.return_value = b"ready\n"
                slot.watch(SimpleNamespace(pid=1, poll=lambda: None), how, n, 0)
            # Model watch.c retiring the last name and the disk assigning
            # the very same number again, without relying on the allocator.
            (slot.flushed / str(path.stat().st_ino)).unlink(missing_ok=True)
            path.write_bytes(b"new")
            slot.log.write_text(f"1\twrite\t1\t\t{path}\t\n1\twrite\t1\tkilled\tother\t\n")
            return -stop.signal.SIGKILL, ""

        with patch.object(slot, "work", work), patch.object(tool, "record"):
            tool.one(("power", {"n": 2}))
        self.assertEqual(path.read_bytes(), b"")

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

    def trace(self, watcher, log, env, code, path, sync):
        with subprocess.Popen([sys.executable, "-I", "-c", code, path, sync],
                              env={**os.environ, "LD_PRELOAD": ""},
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            self.assertEqual(child.stdout.readline(), b"ready\n")
            with subprocess.Popen([watcher, str(child.pid), log, self.root], env=env,
                                  stdout=subprocess.PIPE) as watch:
                try:
                    self.assertEqual(watch.stdout.readline(), b"ready\n")
                    child.communicate(b"\n", timeout=60)
                    self.assertEqual(watch.wait(timeout=60), 0)
                finally:
                    child.kill()
                    watch.kill()
            self.assertEqual(child.returncode, 0)

    def test_a_watcher_that_cannot_start_is_told_at_once(self):
        code = "import signal; print('ready', flush=True); input(); signal.pause()"
        with self.assertRaises(AssertionError):
            self.trace("true", self.root / "calls", dict(os.environ), code, self.root / "file", "fsync")

    def test_write_during_flush_is_not_in_the_snapshot(self):
        # Deliver the flush exit stop only after the second thread writes.
        # The syscall has finished but the watcher hasn't seen its answer.
        wrapper = self.root / "delay.c"
        wrapper.write_text("""
#define _GNU_SOURCE
#include <sys/ptrace.h>
#include <sys/user.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>
pid_t __real_waitpid(pid_t, int *, int);
pid_t __wrap_waitpid(pid_t who, int *s, int options) {
    static int pending, saved, release;
    if (release) {
        release = 0;
        *s = saved;
        int tid = pending;
        pending = 0;
        return tid;
    }
    for (;;) {
        int tid = __real_waitpid(who, s, options);
        if (who != -1 || tid <= 0 || !WIFSTOPPED(*s) || WSTOPSIG(*s) != (SIGTRAP | 128))
            return tid;
        struct user_regs_struct r;
        ptrace(PTRACE_GETREGS, tid, 0, &r);
        if ((r.orig_rax == SYS_fsync || r.orig_rax == SYS_fdatasync) && r.rax == 0) {
            pending = tid;
            saved = *s;
            kill(tid, SIGUSR1);
            continue;
        }
        if (pending && r.orig_rax == SYS_write && r.rax == 4) release = 1;
        return tid;
    }
}
""")
        watcher, log, path = (self.root / n for n in ("watch", "calls", "file"))
        subprocess.run(["cc", "-Wall", "-O2", "-o", watcher, Path(stop.__file__).with_name("watch.c"),
                        wrapper, "-Wl,--wrap=waitpid"], check=True)
        code = """
import ctypes, os, signal, sys, threading
lib = ctypes.CDLL(None)
lib.prctl(0x59616d61, ctypes.c_ulong(-1), 0, 0, 0)
signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGUSR1})
fd = os.open(sys.argv[1], os.O_WRONLY | os.O_APPEND)
def write():
    signal.sigwait({signal.SIGUSR1})
    os.write(fd, b'more')
writer = threading.Thread(target=write)
writer.start()
print("ready", flush=True)
input()
lib.access(b"/stop-anywhere/begin", 0)
os.write(fd, b'new')
getattr(os, sys.argv[2])(fd)
writer.join()
os.write(fd, b'end')
"""
        for sync in ("fsync", "fdatasync"):
            path.write_bytes(b"")
            self.trace(watcher, log, dict(os.environ, KEEP_FLUSHED=str(self.root)), code, path, sync)
            with self.subTest(sync=sync):
                self.assertEqual((self.root / str(path.stat().st_ino)).read_bytes(), b"new")
                self.assertEqual(stop.unflushed(log)[0][-1], [str(path)])

    def test_write_already_in_progress_at_flush_stays_dirty(self):
        log = self.root / "calls"
        log.write_text("2\twrite\t1\t\tfile\t\n1\tfsync\t0\t\tfile\t\n"
                       "2\twrote\t0\t\tfile\t\n1\tflushed\t0\t\tfile\t\n"
                       "1\twrite\t1\tkilled\tother\t\n")
        self.assertEqual(stop.unflushed(log)[0], [[], ["file"], ["file"]])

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
            self.trace(watcher, log, env, code, path, sync)
            if sync == "fdatasync":
                self.assertEqual((self.root / str(path.stat().st_ino)).read_bytes(), b"new")
            self.assertEqual(len(stop.calls(log, self.root)[0]), 5)
            self.assertEqual(stop.unflushed(log)[0], [[], [], [str(path)], [str(path)], []])


if __name__ == "__main__":
    unittest.main()
