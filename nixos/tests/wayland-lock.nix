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
    import shlex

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

    with subtest("Boot into kiosk sway writing session and verify lock plumbing"):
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
                "test -f /etc/wros/boot-theme.toml && ! pgrep -f wros-boot-settings",
                timeout=60,
            ),
        )
        time.sleep(2)

        pam = wayland.succeed("cat /etc/pam.d/swaylock")
        assert "pam_succeed_if.so" in pam and "common-auth" in pam, pam
        writing_conf = wayland.succeed("cat /etc/wros/sway-writing.conf")
        assert "swayidle -w before-sleep" in writing_conf, writing_conf
        wayland.fail("systemd-run --wait --pipe --quiet --collect /run/current-system/sw/libexec/wros-lock assert-suspend")

    with subtest("Grimoire locks with themed swaylock, blocks input, rejects wrong password, unlocks on right password"):
        grimoire_pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
        wayland.send_key("ctrl-k")
        time.sleep(1)
        wayland.send_chars("lock")
        time.sleep(1)
        wayland.send_key("ret")

        wait_or_dump(wayland, "swaylock-first", lambda: wayland.wait_until_succeeds("pgrep -u writer -x swaylock", timeout=30))
        wayland.succeed("test -f /home/writer/.local/state/wros/swaylock/config")
        wayland.succeed("test -s /home/writer/.local/state/wros/swaylock/bg.png")
        wayland.succeed("systemd-run --wait --pipe --quiet --collect /run/current-system/sw/libexec/wros-lock assert-suspend")

        locker_pid = wayland.succeed("pgrep -u writer -x swaylock | head -1").strip()
        time.sleep(1)
        wayland.screenshot("wayland-lock-active")

        # Wrong password must keep swaylock active and never leak into Grimoire.
        wayland.send_chars("LEAKED_WHILE_LOCKED_wrongpass\n")
        time.sleep(3)
        assert wayland.succeed("pgrep -u writer -x swaylock | head -1").strip() == locker_pid
        wayland.fail("grep -rn 'LEAKED_WHILE_LOCKED' /home/writer")

        # Right password unlocks and returns to the same Grimoire process.
        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swaylock-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -x swaylock", timeout=30))
        assert wayland.succeed("pgrep -u writer -x grimoire | head -1").strip() == grimoire_pid
        wayland.fail("systemd-run --wait --pipe --quiet --collect /run/current-system/sw/libexec/wros-lock assert-suspend")

    with subtest("Killing swaylock restarts it under supervision without unlocking"):
        time.sleep(2)
        wayland.send_key("ctrl-k")
        time.sleep(1)
        wayland.send_chars("lock")
        time.sleep(1)
        wayland.send_key("ret")

        wait_or_dump(wayland, "swaylock-kill-start", lambda: wayland.wait_until_succeeds("pgrep -u writer -x swaylock", timeout=30))
        first_pid = wayland.succeed("pgrep -u writer -x swaylock | head -1").strip()
        wayland.succeed("pkill -KILL -u writer -x swaylock")

        # wros-session-lock restarts swaylock while sway holds the session locked.
        wait_or_dump(
            wayland,
            "swaylock-restart",
            lambda: wayland.wait_until_succeeds(
                f"pid=$(pgrep -u writer -x swaylock | head -1); test -n \"$pid\" && test \"$pid\" != {first_pid}",
                timeout=30,
            ),
        )
        wayland.succeed("systemd-run --wait --pipe --quiet --collect /run/current-system/sw/libexec/wros-lock assert-suspend")

        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swaylock-restart-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -x swaylock", timeout=30))

    with subtest("wros-session-lock --suspend confirms swaylock -f lock before returning"):
        sway_pid = wayland.succeed("pgrep -u writer -x sway | head -1").strip()
        env_raw = wayland.succeed(f"tr '\\0' '\\n' < /proc/{sway_pid}/environ")
        wayland_display = ""
        swaysock = ""
        for line in env_raw.splitlines():
            if line.startswith("WAYLAND_DISPLAY="):
                wayland_display = line.split("=", 1)[1]
            elif line.startswith("SWAYSOCK="):
                swaysock = line.split("=", 1)[1]
        assert wayland_display, "WAYLAND_DISPLAY missing from sway environment"
        cmd = (
            f"su -s /bin/sh writer -c "
            f"{shlex.quote(f'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY={wayland_display} SWAYSOCK={swaysock} /run/current-system/sw/libexec/wros-session-lock --suspend')}"
        )
        wayland.succeed(cmd)
        wait_or_dump(wayland, "swaylock-suspend", lambda: wayland.wait_until_succeeds("pgrep -u writer -x swaylock", timeout=15))
        wayland.succeed("systemd-run --wait --pipe --quiet --collect /run/current-system/sw/libexec/wros-lock assert-suspend")

        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swaylock-suspend-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -x swaylock", timeout=30))
  '';
}
