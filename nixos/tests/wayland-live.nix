{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-wayland-live";
  enableOCR = true;

  nodes = {
    live = { nodes, ... }: {
      imports = [ (encryptedDisk.mkInstallerNode nodes.installed.system.build.toplevel) ];
      wros.wayland.enable = true;
    };
    installed = encryptedDisk.mkInstalledNode {
      wros.wayland.enable = true;
    };
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}

    def capture_screen(machine, shot_name):
        machine.screenshot(shot_name)
        try:
            ocr = machine.get_screen_text()
        except Exception as err:
            ocr = f"<ocr error: {err}>"
        print(f"{shot_name} OCR: {ocr!r}")

    def wait_installer_step(machine, step_name, shot_name, timeout=60):
        machine.wait_until_succeeds(
            f"journalctl -b --no-pager --grep 'wros-installer-backend: asking step {step_name}$'",
            timeout=timeout,
        )
        # Allow wros-installer to receive GO, drain typeahead, and present the frame.
        time.sleep(0.8)
        capture_screen(machine, shot_name)

    with subtest("Live ISO with wros.wayland.enable boots into sway writing session"):
        live.start()
        live.wait_for_unit("multi-user.target", timeout=180)
        live.wait_for_unit("greetd.service", timeout=180)
        live.wait_for_unit("seatd.service", timeout=60)
        live.fail("test -e /home/wros-live/.config/wros/session.json")

        # seatd socket must be restricted to _wros-installer group only.
        seat_group = live.succeed("stat -c %G /run/seatd.sock").strip()
        assert seat_group == "_wros-installer", seat_group

        greetd_toml = live.succeed("cat /run/wros-live/greetd.toml")
        assert "wros-greeter-session" in greetd_toml, greetd_toml

        live.wait_until_succeeds("pgrep -u wros-live -x sway", timeout=120)
        live.wait_until_succeeds("pgrep -u wros-live -x grimoire", timeout=120)
        live.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=60)
        live.wait_until_succeeds("test -f /run/user/1000/wros-live-install-prompt", timeout=120)

        pid = live.succeed("pgrep -u wros-live -x grimoire -o").strip()
        environ = live.succeed(f"tr '\\0' '\\n' < /proc/{pid}/environ")
        assert "WROS_SESSION=wayland" in environ.splitlines(), environ
        assert "WROS_LIVE_SESSION=1" in environ.splitlines(), environ

        # Well past any start-up allowance, on slow live media: the same app, still running (#129).
        time.sleep(30)
        still = live.succeed("pgrep -u wros-live -x grimoire -o").strip()
        assert still == pid, f"the writing app restarted or exited ({pid} then {still})"
        # Sign-in never took the live session's place.
        live.fail("pgrep -x wros-greeter")

        # Live session keeps screen-off and resume wake-up, but must never idle-lock wros-live out.
        idle_conf = live.succeed("cat /etc/wros/swayidle-writing.conf")
        assert "output * power off" in idle_conf, idle_conf
        assert "wros-outputs-on" in idle_conf, idle_conf
        assert "wros-session-lock" not in idle_conf, idle_conf
        live.fail("su -s /bin/sh wros-live -c '/run/current-system/sw/libexec/wros-session-lock'")
        live.fail("su -s /bin/sh wros-live -c '/run/current-system/sw/libexec/wros-session-lock --suspend'")
        live.fail("pgrep -u wros-live -f '^[^ ]*/wros-wayland-locker( |$)'")
        live.succeed("pgrep -u wros-live -x sway")

        # Gate on the live prompt marker (above); capture screenshot and print OCR for the record.
        time.sleep(1)
        capture_screen(live, "wayland-live-session")

    with subtest("Forced tty7 installer sway failure falls back to console installer on tty7"):
        live.succeed(
            "true > /run/wros-empty-inst-sway.conf"
            " && mount --bind /run/wros-empty-inst-sway.conf /etc/wros/sway-installer.conf"
        )
        time.sleep(1)
        # The live prompt from the boot subtest is still showing: Up selects
        # "Install WrOS to disk", Enter launches it. Run before the full install, so the
        # disk is still blank and the cancel happens at the first screen.
        live.send_key("up")
        time.sleep(0.5)
        live.send_key("ret")

        # Wayland tty7 sway times out (~15s) and falls back to console wros-installer on tty7.
        live.wait_until_succeeds("pgrep -u _wros-installer -x wros-installer", timeout=90)
        time.sleep(1)
        capture_screen(live, "wayland-live-fallback-console")
        live.fail("pgrep -u _wros-installer -x sway")
        fpid = live.succeed("pgrep -u _wros-installer -x wros-installer -o").strip()
        fcmd = live.succeed(f"tr '\\0' ' ' < /proc/{fpid}/cmdline")
        assert "--frontend-fd" in fcmd, fcmd

        # Cancel the console installer and verify clean return to tty1 Wayland session.
        time.sleep(1)
        live.send_key("ctrl-c")
        live.wait_until_fails("pgrep -u _wros-installer -x wros-installer", timeout=30)
        # The worker writes outcome.json first; root's cleanup adds "host_cleanup" after the
        # worker exits. Wait for that part, or the record is read half-done.
        live.wait_until_succeeds("grep -q '\"host_cleanup\":' /run/wros-installer/outcome.json", timeout=30)
        cancel_outcome = json.loads(live.succeed("cat /run/wros-installer/outcome.json"))
        assert cancel_outcome.get("outcome") == "cancelled", cancel_outcome
        assert cancel_outcome.get("host_cleanup_verified") is True, cancel_outcome
        live.succeed("pgrep -u wros-live -x sway")
        live.succeed("pgrep -u wros-live -x grimoire")
        live.succeed("umount /etc/wros/sway-installer.conf")

    with subtest("Installer runs on tty7 under its own sway as _wros-installer and completes encrypted install"):
        # A fresh live session shows the install prompt again (greetd runs its autologin once
        # per boot and records that in /run/greetd.run, so forget the record first).
        old_g = live.succeed("pgrep -u wros-live -x grimoire -o").strip()
        # /run/user/1000 outlives a quick session restart, so drop the old session's prompt
        # marker first: the wait below must see the new session's prompt.
        live.succeed("rm -f /run/user/1000/wros-live-install-prompt")
        live.succeed("rm -f /run/greetd.run && systemctl restart greetd.service")
        live.wait_until_fails(f"test -d /proc/{old_g}", timeout=60)
        live.wait_until_succeeds("pgrep -u wros-live -x grimoire", timeout=120)
        live.wait_until_succeeds("test -f /run/user/1000/wros-live-install-prompt", timeout=120)
        time.sleep(2)
        # The console installer above asked for the layout too. Only this one's visits count.
        def asked(step):
            return int(live.succeed(
                f"(journalctl -b --no-pager --grep 'wros-installer-backend: asking step {step}$' -o cat || true) | wc -l"))

        earlier = {step: asked(step) for step in ("keyboard-layout", "hostname")}
        # Live prompt starts on "Try it first"; Up selects "Install WrOS to disk", Enter launches it.
        live.send_key("up")
        time.sleep(0.5)
        live.send_key("ret")

        live.wait_until_succeeds("pgrep -u _wros-installer -x sway", timeout=60)
        live.wait_until_succeeds("pgrep -u _wros-installer -x wros-installer", timeout=60)
        live.wait_until_succeeds("test -f /run/wros-installer/frontend/ready", timeout=30)

        # Verify frontend socket isolation, DRM groups, and Wayland backend.
        fdir_stat = live.succeed("stat -c '%a %U' /run/wros-installer/frontend").strip()
        assert fdir_stat == "700 _wros-installer", fdir_stat
        sock_stat = live.succeed("stat -c '%a %U' /run/wros-installer/frontend/debconf.sock").strip()
        assert sock_stat == "600 _wros-installer", sock_stat

        inst_groups = live.succeed("id -Gn _wros-installer").split()
        assert "video" in inst_groups and "render" in inst_groups, inst_groups
        sway_pid = live.succeed("pgrep -u _wros-installer -x sway -o").strip()
        sway_status = live.succeed(f"grep '^Groups:' /proc/{sway_pid}/status")
        video_gid = live.succeed("getent group video | cut -d: -f3").strip()
        render_gid = live.succeed("getent group render | cut -d: -f3").strip()
        sway_gids = sway_status.split(":", 1)[1].split()
        assert video_gid in sway_gids and render_gid in sway_gids, (sway_gids, video_gid, render_gid)
        drm_denied = live.succeed("journalctl -b --no-pager | grep 'Failed to open DRM node' || true")
        assert "Permission denied" not in drm_denied, drm_denied

        ipid = live.succeed("pgrep -u _wros-installer -x wros-installer -o").strip()
        ienv = live.succeed(f"tr '\\0' '\\n' < /proc/{ipid}/environ")
        assert any(line.startswith("WAYLAND_DISPLAY=") for line in ienv.splitlines()), ienv
        icmd = live.succeed(f"tr '\\0' ' ' < /proc/{ipid}/cmdline")
        assert "--frontend-socket" in icmd, icmd

        # Drive each installer step gated on wros-installer-backend's journal trail (never OCR).
        live.wait_until_succeeds(
            "journalctl -b --no-pager --grep 'wros-installer-backend: starting installer dialog$'",
            timeout=30,
        )

        def wait_visit(step, visit):
            live.wait_until_succeeds(
                f"test $(journalctl -b --no-pager --grep 'wros-installer-backend: asking step {step}$' -o cat | wc -l) -ge {earlier[step] + visit}",
                timeout=45,
            )
            time.sleep(0.8)

        # Only inspect visible hostname input. Back discards the probe.
        wait_visit("keyboard-layout", 1)
        wait_installer_step(live, "keyboard-layout", "wayland-installer-01-layout", timeout=45)
        for visit, direction, letter in [(1, "down", "f"), (2, "up", "e")]:
            with subtest(f"Physical E types {letter} on hostname visit {visit}"):
                live.send_key(direction)
                live.send_key("ret")
                wait_visit("hostname", visit)
                for _ in range(4):
                    live.send_key("e")
                live.wait_for_text(letter * 4, timeout=20)
                live.send_key("esc")
                wait_visit("keyboard-layout", visit + 1)

        # Install with Colemak. The unchanged default hostname must still work.
        live.send_key("down")
        live.send_key("ret")
        wait_visit("hostname", 3)
        live.send_key("ret")

        # 3. Writer display name (Writer default)
        wait_installer_step(live, "display-name", "wayland-installer-03-display-name", timeout=45)
        live.send_key("ret")

        # 4. Writer account username (writer default)
        wait_installer_step(live, "username", "wayland-installer-04-username", timeout=45)
        live.send_key("ret")

        # 5. Writer account password
        wait_installer_step(live, "user-password", "wayland-installer-05-password", timeout=45)
        for _ in range(11):
            live.send_key("a")
        time.sleep(0.3)
        live.send_key("ret")

        # 6. Disk encryption passphrase
        wait_installer_step(live, "disk-passphrase", "wayland-installer-06-passphrase", timeout=45)
        for _ in range(12):
            live.send_key("e")
        time.sleep(0.3)
        live.send_key("ret")

        # 7. Erase confirmation (default No -> Down selects Yes)
        wait_installer_step(live, "confirm-erase", "wayland-installer-07-confirm", timeout=45)
        live.send_key("down")
        time.sleep(0.4)
        live.send_key("ret")

        # Confirm the backend entered the install phase before waiting for completion.
        live.wait_until_succeeds(
            "journalctl -b --no-pager --grep 'wros-installer-backend: starting installation$'",
            timeout=60,
        )
        time.sleep(0.5)
        capture_screen(live, "wayland-installer-08-progress")

        # The backend then shows a last note ("Encrypted WrOS installation complete") and waits
        # for Enter before the installer exits.
        live.wait_until_succeeds(
            "journalctl -b --no-pager --grep 'wros-installer-backend: installation complete$'",
            timeout=900,
        )
        time.sleep(1)
        capture_screen(live, "wayland-installer-09-complete")
        live.send_key("ret")
        live.wait_until_fails("pgrep -u _wros-installer -x wros-installer", timeout=120)
        live.wait_until_fails("pgrep -u _wros-installer -x sway", timeout=60)
        # The worker writes outcome.json first; root's cleanup adds "host_cleanup" after the
        # worker exits. Wait for that part, or the record is read half-done.
        live.wait_until_succeeds("grep -q '\"host_cleanup\":' /run/wros-installer/outcome.json", timeout=60)

        # Verify journal recorded completion and never logged any secret.
        inst_log = live.succeed("journalctl -b --no-pager --grep 'wros-installer-backend:'")
        assert "wros-installer-backend: installation complete" in inst_log, inst_log
        assert "a" * 11 not in inst_log
        assert "f" * 12 not in inst_log and "e" * 12 not in inst_log

        outcome = json.loads(live.succeed("cat /run/wros-installer/outcome.json"))
        assert outcome.get("outcome") == "completed", outcome
        assert outcome.get("target_verified") is True, outcome
        assert outcome.get("host_cleanup_verified") is True, outcome
        proof = outcome.get("target_proof") or {}
        assert proof.get("passed") is True, proof
        assert proof.get("root_locked") is True, proof
        assert proof.get("live_account_absent") is True, proof
        assert proof.get("encrypted_root_chain", {}).get("format") == "LUKS2", proof

        # Verify GPT + encrypted target labels and tty1 Wayland live session resumed.
        live.succeed("blkid -L WROS-ESP")
        live.succeed("blkid -L WROS-LUKS")
        # Generate the synthetic input inside the guest, with no secret in argv.
        live.succeed("head -c 12 /dev/zero | tr '\\000' '\\146' | "
                     "cryptsetup open --test-passphrase --key-file - /dev/disk/by-label/WROS-LUKS")
        live.succeed("pgrep -u wros-live -x sway")
        live.succeed("pgrep -u wros-live -x grimoire")

    with subtest("Forced sway startup failure on live ISO falls back to console"):
        live.succeed(
            "true > /run/wros-empty-live-sway.conf"
            " && mount --bind /run/wros-empty-live-sway.conf /etc/wros/sway-writing.conf"
        )
        # greetd runs initial_session (the wros-live autologin) once per boot and records that in
        # /run/greetd.run, so a plain restart shows the greeter instead. Forget the record first.
        live.succeed("rm -f /run/greetd.run && systemctl restart greetd.service")
        live.wait_until_succeeds("pgrep -u wros-live -x grimoire", timeout=120)
        live.fail("pgrep -u wros-live -x sway")
        gpid = live.succeed("pgrep -u wros-live -x grimoire -o").strip()
        genv = live.succeed(f"tr '\\0' '\\n' < /proc/{gpid}/environ")
        assert "WROS_SESSION=console" in genv.splitlines(), genv
        assert "WROS_LIVE_SESSION=1" in genv.splitlines(), genv
        live.succeed("umount /etc/wros/sway-writing.conf")
  '';
}
