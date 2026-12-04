{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-wayland-lock";
  enableOCR = true;

  nodes = {
    installer = { nodes, ... }: {
      imports = [ (encryptedDisk.mkInstallerNode nodes.wayland.system.build.toplevel) ];
    };
    wayland = encryptedDisk.mkInstalledNode {
      wros.boot.plymouth.enable = true;
      wros.wayland.enable = true;
    };
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}
    ${import ./night-light-vm.nix { inherit pkgs; }}

    import subprocess
    import tempfile

    ASSERT_SUSPEND = "systemd-run --wait --pipe --quiet --collect /run/current-system/sw/libexec/wros-lock assert-suspend"

    def wait_or_dump(machine, label, action):
        try:
            return action()
        except Exception:
            try:
                machine.screenshot(f"wayland-lock-fail-{label}")
            except Exception as shot_err:
                print(f"screenshot failed for {label}: {shot_err}")
            try:
                print(f"=== journalctl -b -n 150 ({label}) ===")
                print(machine.succeed("journalctl -b --no-pager -n 150 || true"))
                print(f"=== pgrep -a -u writer ({label}) ===")
                print(machine.succeed("pgrep -a -u writer || true"))
            except Exception as diag_err:
                print(f"diagnostics failed for {label}: {diag_err}")
            raise

    def writer_sway_env(machine):
        # sway sets WAYLAND_DISPLAY and SWAYSOCK for its children after it starts, so its own
        # /proc environ never has them. Grimoire, which sway starts, does.
        child_pid = machine.succeed("pgrep -u writer -x grimoire | head -1").strip()
        env_raw = machine.succeed(f"tr '\\0' '\\n' < /proc/{child_pid}/environ")
        wayland_display = ""
        swaysock = ""
        for line in env_raw.splitlines():
            if line.startswith("WAYLAND_DISPLAY="):
                wayland_display = line.split("=", 1)[1]
            elif line.startswith("SWAYSOCK="):
                swaysock = line.split("=", 1)[1]
        assert wayland_display, "WAYLAND_DISPLAY missing from the session environment"
        assert swaysock, "SWAYSOCK missing from the session environment"
        return wayland_display, swaysock

    def run_in_sway(machine, command):
        wayland_display, swaysock = writer_sway_env(machine)
        inner = (
            f"XDG_RUNTIME_DIR=/run/user/1000 "
            f"WAYLAND_DISPLAY={shlex.quote(wayland_display)} "
            f"SWAYSOCK={shlex.quote(swaysock)} "
            f"{command}"
        )
        return machine.succeed(f"su -s /bin/sh writer -c {shlex.quote(inner)}")

    def click_file_menu(machine):
        # ViewTiles reserves a leading space, two cells for each of four tiles, and
        # a divider. TopBar starts File there, with a space before its label.
        cell_width, cell_height = 8, 16
        file_start = 1 + 4 * 2 + 1
        file_column = file_start + 1 + len("File") // 2
        x = file_column * cell_width + cell_width // 2
        y = cell_height // 2
        run_in_sway(machine, f"swaymsg 'seat seat0 cursor set {x} {y}; seat seat0 cursor press button1; seat seat0 cursor release button1'")

        # Full-screen OCR can drop the dropdown against the rest of the desk. Read
        # its first few unselected rows directly below the title.
        crop = f"{30 * cell_width}x{4 * cell_height}+{file_start * cell_width}+{2 * cell_height}"
        with tempfile.TemporaryDirectory() as tmp:
            frame = Path(tmp) / "file-menu.ppm"
            for _ in range(5):
                time.sleep(0.2)
                machine.send_monitor_command(f"screendump {frame}")
                menu = subprocess.check_output([
                    "magick", str(frame), "-crop", crop, "+repage", "-scale", "300%", "ppm:-",
                ])
                text = subprocess.check_output(
                    ["tesseract", "stdin", "stdout", "--psm", "6"], input=menu,
                ).decode()
                if "open another project" in " ".join(text.lower().split()):
                    return
        raise AssertionError(f"File menu did not open: {text!r}")

    with subtest("Boot into kiosk sway writing session and verify lock and idle plumbing"):
        disk_img = build_encrypted_disk(
            installer,
            keyboard_layout="qwerty",
            luks_passphrase="lock-disk-passphrase",
            username="writer",
            user_password="writer-secret-password",
            hostname="wros-lock-wl",
        )
        prepare_installed_disk(wayland, disk_img)
        drain_console(wayland)
        wayland.start(allow_reboot=True)
        wait_for_plymouth_prompt(wayland)
        wayland.send_chars("lock-disk-passphrase")
        wayland.send_key("ret")

        wayland.wait_for_unit("multi-user.target", timeout=180)
        wayland.wait_for_unit("greetd.service", timeout=180)
        wait_or_dump(wayland, "greeter", lambda: wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60))
        enable_night_light_trace(wayland, constant_warmth=3300)
        time.sleep(2)

        wayland.send_chars("writer")
        wayland.send_key("ret")
        time.sleep(1)
        wayland.send_chars("writer-secret-password")
        wayland.send_key("ret")

        wait_or_dump(wayland, "sway", lambda: wayland.wait_until_succeeds("pgrep -u writer -x sway", timeout=120))
        wait_or_dump(wayland, "grimoire", lambda: wayland.wait_until_succeeds("pgrep -u writer -x grimoire", timeout=120))
        wait_or_dump(wayland, "ready", lambda: wayland.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=60))
        wait_or_dump(wayland, "swayidle", lambda: wayland.wait_until_succeeds("pgrep -u writer -x swayidle", timeout=30))
        gamma_before_lock = gamma_owner(wayland)
        assert gamma_before_lock, "expected one live sunsetr before locking"

        # Verify every Wayland lock_available precondition visible in the VM.
        grimoire_pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
        grimoire_env = wayland.succeed(f"tr '\\0' '\\n' < /proc/{grimoire_pid}/environ")
        assert "WROS_OS=1" in grimoire_env.splitlines(), grimoire_env
        assert "WROS_SESSION=wayland" in grimoire_env.splitlines(), grimoire_env
        assert any(line.startswith("WAYLAND_DISPLAY=") and line.split("=", 1)[1] for line in grimoire_env.splitlines()), grimoire_env
        wayland.succeed("test -x /run/current-system/sw/libexec/wros-session-lock")
        wayland.fail("test -e /etc/wros/VM-DEMO-ONLY")
        wayland.fail("test -e /run/wros-live/session.json")

        # Wait for first-boot wros-boot-settings theme sync to finish so Grimoire's
        # deck.busy clears and the 1.5s startup splash has dismissed before sending Ctrl-K.
        wait_or_dump(
            wayland,
            "boot-theme-sync",
            lambda: wayland.wait_until_succeeds(
                "test -f /etc/wros/boot-theme.toml && ! pgrep -f '[w]ros-boot-settings'",
                timeout=60,
            ),
        )
        time.sleep(2)

        pam = wayland.succeed("cat /etc/pam.d/swaylock")
        assert "pam_succeed_if.so" in pam and "common-auth" in pam, pam
        writing_conf = wayland.succeed("cat /etc/wros/sway-writing.conf")
        assert "swayidle -w -C /etc/wros/swayidle-writing.conf" in writing_conf, writing_conf
        idle_conf = wayland.succeed("cat /etc/wros/swayidle-writing.conf")
        for expected in ("timeout 300", "output * power off", "wros-outputs-on", "timeout 600", "before-sleep", "after-resume", "wros-session-lock --suspend"):
            assert expected in idle_conf, (expected, idle_conf)
        timeout_600_lines = [line for line in idle_conf.splitlines() if line.strip().startswith("timeout 600")]
        assert timeout_600_lines and "--suspend" not in timeout_600_lines[0], idle_conf
        # swayidle -w blocks on every command: the idle lock must go through sway, or swayidle
        # cannot run resume while the screen is locked.
        assert "swaymsg exec" in timeout_600_lines[0], idle_conf
        wayland.succeed("grep -q 'IdleAction=ignore' /etc/systemd/logind.conf /etc/systemd/logind.conf.d/*.conf 2>/dev/null")

        # Missing swaylock must refuse both assert-suspend and systemd-suspend.service.
        wayland.fail(ASSERT_SUSPEND)
        wayland.fail("systemctl start systemd-suspend.service")

    with subtest("Grimoire locks with themed swaylock, blocks input, rejects wrong password, unlocks on right password"):
        grimoire_pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()

        # Use the same writable scene for the click before locking and after unlocking.
        wayland.send_key("ctrl-k")
        time.sleep(0.5)
        wayland.send_chars("Scene One")
        time.sleep(0.5)
        wayland.send_key("ret")
        wait_or_dump(wayland, "click-before-lock", lambda: click_file_menu(wayland))
        wayland.send_key("esc")

        wayland.send_key("ctrl-k")
        time.sleep(1)
        wayland.send_chars("lock")
        time.sleep(1)
        wayland.send_key("ret")

        wait_or_dump(wayland, "swaylock-first", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=15))
        gamma_locked = gamma_owner(wayland)
        assert gamma_locked == gamma_before_lock, f"sunsetr changed during lock: {gamma_before_lock} -> {gamma_locked}"
        wayland.succeed("test -f /home/writer/.local/state/wros/swaylock/config")
        wayland.succeed("test -s /home/writer/.local/state/wros/swaylock/bg.png")
        wayland.succeed(ASSERT_SUSPEND)

        locker_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip()
        time.sleep(1)
        wayland.screenshot("wayland-lock-active")

        # Wrong password must keep swaylock active and never leak into Grimoire.
        wayland.send_chars("LEAKED_WHILE_LOCKED_wrongpass\n")
        time.sleep(3)
        assert wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip() == locker_pid
        wayland.fail("grep -rn 'LEAKED_WHILE_LOCKED' /home/writer")

        # Right password unlocks and returns to the same Grimoire process.
        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swaylock-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=30))
        wait_or_dump(wayland, "locker-exit", lambda: wayland.wait_until_fails("pgrep -u writer -f '/libexec/wros-session-lock( |$)'", timeout=30))
        assert wayland.succeed("pgrep -u writer -x grimoire | head -1").strip() == grimoire_pid

        wayland.send_chars("AFTERUNLOCKMARKER")
        wait_or_dump(wayland, "typing-after-unlock", lambda: wayland.wait_until_succeeds(
            "grep -rF 'AFTERUNLOCKMARKER' /home/writer/Documents/Grimoire/manuscript", timeout=15,
        ))

        wait_or_dump(wayland, "click-after-unlock", lambda: click_file_menu(wayland))
        wayland.send_key("esc")
        gamma_unlocked = gamma_owner(wayland)
        assert gamma_unlocked == gamma_before_lock, f"sunsetr changed during unlock: {gamma_before_lock} -> {gamma_unlocked}"
        wayland.fail(ASSERT_SUSPEND)

    with subtest("Killing swaylock restarts it under supervision without unlocking"):
        time.sleep(2)
        wayland.send_key("ctrl-k")
        time.sleep(1)
        wayland.send_chars("lock")
        time.sleep(1)
        wayland.send_key("ret")

        wait_or_dump(wayland, "swaylock-kill-start", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=30))
        first_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip()
        wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/swaylock( |$)'")

        # wros-session-lock restarts swaylock while sway holds the session locked.
        wait_or_dump(
            wayland,
            "swaylock-restart",
            lambda: wayland.wait_until_succeeds(
                f"pid=$(pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o); test -n \"$pid\" && test \"$pid\" != {first_pid}",
                timeout=30,
            ),
        )
        wayland.succeed(ASSERT_SUSPEND)

        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swaylock-restart-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=30))

    with subtest("wros-session-lock --suspend is idempotent and session stays locked after wake"):
        def outputs_power(machine):
            outs = json.loads(run_in_sway(machine, "swaymsg -t get_outputs"))
            return [o.get("power", o.get("dpms")) for o in outs]

        def wait_outputs_power(machine, want, label, timeout=10):
            seen = None
            for _ in range(timeout * 2):
                seen = outputs_power(machine)
                if seen and all(p is want for p in seen):
                    return
                time.sleep(0.5)
            machine.screenshot(f"outputs-{label}")
            raise Exception(f"outputs never reached power={want} ({label}): {seen}")

        # wros-lock only trusts a swaylock in the same logind session as sway, so start the
        # locker from inside sway (as swayidle's before-sleep does), not from su.
        run_in_sway(wayland, "swaymsg exec '/run/current-system/sw/libexec/wros-session-lock --suspend'")
        wait_or_dump(wayland, "swaylock-suspend", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=15))
        lock_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip()
        pids_before = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)'").splitlines())
        wayland.succeed(ASSERT_SUSPEND)

        # Second --suspend call (as swayidle before-sleep fires) must be a harmless no-op.
        # Upstream swaylock forks a PAM helper child with the same comm, so compare the live PID set
        # and verify the oldest (parent) locker PID is unchanged.
        run_in_sway(wayland, "/run/current-system/sw/libexec/wros-session-lock --suspend </dev/null >/dev/null 2>&1")
        pids_after = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)'").splitlines())
        assert lock_pid in pids_after and pids_after == pids_before, (
            f"expected unchanged swaylock {lock_pid} ({pids_before}), got {pids_after}"
        )
        wayland.succeed(ASSERT_SUSPEND)

        # Power outputs off and back on (after-resume): session stays locked by the same swaylock.
        run_in_sway(wayland, "swaymsg 'output * power off'")
        wait_outputs_power(wayland, False, "locked-off")
        run_in_sway(wayland, "/run/current-system/sw/libexec/wros-outputs-on")
        wait_outputs_power(wayland, True, "locked-on")
        assert wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip() == lock_pid
        wayland.succeed(ASSERT_SUSPEND)

        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swaylock-suspend-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=30))
        wayland.fail(ASSERT_SUSPEND)

    with subtest("swayidle screen-off and idle lock fire cleanly inside writing sway"):
        wayland_display, swaysock = writer_sway_env(wayland)
        # Start the short-timeout swayidle from inside sway, so its locker lands in the writer's
        # session the way the real swayidle's does. A script avoids nesting quotes in swaymsg exec.
        test_idle_script = (
            "#!/bin/sh\n"
            "exec ${pkgs.swayidle}/bin/swayidle -d -w "
            "timeout 2 '${pkgs.sway}/bin/swaymsg \"output * power off\"' "
            "resume '/run/current-system/sw/libexec/wros-outputs-on' "
            "timeout 4 '${pkgs.sway}/bin/swaymsg exec /run/current-system/sw/libexec/wros-session-lock' "
            "</dev/null >/run/user/1000/test-swayidle.log 2>&1\n"
        )
        wayland.succeed(
            f"printf %s {shlex.quote(test_idle_script)} > /run/wros-test-swayidle.sh"
            " && chmod 755 /run/wros-test-swayidle.sh"
        )
        run_in_sway(wayland, "swaymsg exec /run/wros-test-swayidle.sh")
        test_idle_pid = wayland.wait_until_succeeds(
            "pgrep -u writer -f '^[^ ]*swayidle[^ ]* -d -w timeout 2 ' -o", timeout=15
        ).strip()
        try:
            def outputs_off():
                outs = json.loads(run_in_sway(wayland, "swaymsg -t get_outputs"))
                return bool(outs) and all(not o.get("dpms", True) for o in outs)

            wait_or_dump(
                wayland,
                "swayidle-dpms-off",
                lambda: wayland.wait_until_succeeds(
                    f"su -s /bin/sh writer -c {shlex.quote(f'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY={wayland_display} SWAYSOCK={swaysock} swaymsg -t get_outputs')} | grep -q '\"dpms\": false'",
                    timeout=15,
                ),
            )
            assert outputs_off()
            wait_or_dump(wayland, "swayidle-lock", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=15))
            wayland.succeed(ASSERT_SUSPEND)

            # Input wakes the output while swaylock keeps the session locked.
            # Keep pressing a key while polling: with a 2 s idle timeout, swayidle would power the
            # outputs off again between one input and the next check.
            def outputs_back_on_after_input():
                check = (
                    f"su -s /bin/sh writer -c {shlex.quote(f'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY={wayland_display} SWAYSOCK={swaysock} swaymsg -t get_outputs')}"
                    " | grep -q '\"dpms\": true'"
                )
                for _ in range(15):
                    # A plain key: in sway 1.12 a modifier pressed alone (Shift) is not idle
                    # activity, and Esc only clears what was typed into swaylock.
                    wayland.send_key("esc")
                    time.sleep(0.5)
                    if wayland.execute(check)[0] == 0:
                        return
                    time.sleep(0.5)
                print(wayland.execute("tail -n 80 /run/user/1000/test-swayidle.log")[1])
                raise Exception("outputs never came back on after input")

            wait_or_dump(wayland, "swayidle-dpms-on", outputs_back_on_after_input)
            idle_lock_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip()
            # Supervised idle lock must restart if swaylock is killed, without unlocking.
            wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/swaylock( |$)'")
            wait_or_dump(
                wayland,
                "swayidle-lock-restart",
                lambda: wayland.wait_until_succeeds(
                    f"pid=$(pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o); test -n \"$pid\" && test \"$pid\" != {idle_lock_pid}",
                    timeout=30,
                ),
            )
            restarted_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip()
            pids_before = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)'").splitlines())
            # A subsequent before-sleep --suspend while idle lock is active must stay a single locker.
            run_in_sway(wayland, "/run/current-system/sw/libexec/wros-session-lock --suspend </dev/null >/dev/null 2>&1")
            pids_after = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)'").splitlines())
            assert restarted_pid in pids_after and pids_after == pids_before, (
                f"expected single idle locker {restarted_pid} ({pids_before}), got {pids_after}"
            )
            wayland.succeed(ASSERT_SUSPEND)
        finally:
            wayland.execute(f"kill {test_idle_pid} 2>/dev/null || true")

        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swayidle-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=30))
        wayland.fail(ASSERT_SUSPEND)

    with subtest("Three consecutive swaylock crashes exit sway cleanly back to greetd without unlocking"):
        time.sleep(2)
        wayland.send_key("ctrl-k")
        time.sleep(1)
        wayland.send_chars("lock")
        time.sleep(1)
        wayland.send_key("ret")

        wait_or_dump(wayland, "swaylock-3crash-1", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=30))
        prev_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip()
        # Crash attempt 1 -> supervisor restarts swaylock (attempt 2).
        wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/swaylock( |$)'")
        wait_or_dump(
            wayland,
            "swaylock-3crash-2",
            lambda: wayland.wait_until_succeeds(
                f"pid=$(pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o); test -n \"$pid\" && test \"$pid\" != {prev_pid}",
                timeout=30,
            ),
        )
        prev_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o").strip()
        # Crash attempt 2 -> supervisor restarts swaylock (attempt 3).
        wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/swaylock( |$)'")
        wait_or_dump(
            wayland,
            "swaylock-3crash-3",
            lambda: wayland.wait_until_succeeds(
                f"pid=$(pgrep -u writer -f '^[^ ]*/swaylock( |$)' -o); test -n \"$pid\" && test \"$pid\" != {prev_pid}",
                timeout=30,
            ),
        )
        # Crash attempt 3 -> supervisor exits sway cleanly to greetd without unlocking.
        wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/swaylock( |$)'")
        wait_or_dump(wayland, "swaylock-3crash-sway-exit", lambda: wayland.wait_until_fails("pgrep -u writer -x sway", timeout=30))
        wait_or_dump(wayland, "swaylock-3crash-grimoire-exit", lambda: wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=30))
        wait_or_dump(wayland, "swaylock-3crash-greeter", lambda: wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60))
  '';
}
