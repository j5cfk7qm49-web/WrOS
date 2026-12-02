{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-wayland-session";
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
    with subtest("Greeter signs writer in and hands tty1 to Grimoire under kiosk sway"):
        disk_img = build_encrypted_disk(
            installer,
            keyboard_layout="qwerty",
            luks_passphrase="session-disk-passphrase",
            username="writer",
            user_password="writer-secret-password",
            hostname="wros-session-wl",
        )
        prepare_installed_disk(wayland, disk_img)
        drain_console(wayland)
        wayland.start(allow_reboot=True)
        wait_for_plymouth_prompt(wayland)
        wayland.send_chars("session-disk-passphrase")
        wayland.send_key("ret")

        wayland.wait_for_unit("multi-user.target", timeout=180)
        wayland.wait_for_unit("greetd.service", timeout=180)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)
        time.sleep(2)

        # Sign in as writer through the sway greeter.
        wayland.send_chars("writer")
        wayland.send_key("ret")
        time.sleep(1)
        wayland.send_chars("writer-secret-password")
        wayland.send_key("ret")

        wayland.wait_until_succeeds("pgrep -u writer -x sway", timeout=120)
        wayland.wait_until_succeeds("pgrep -u writer -x grimoire", timeout=120)
        wayland.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=60)

        # Verify Grimoire runs with WROS_SESSION=wayland and kiosk sway-writing.conf.
        pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
        wayland.succeed(f"tr '\\0' '\\n' < /proc/{pid}/environ | grep -qx 'WROS_SESSION=wayland'")
        writing_conf = wayland.succeed("cat /etc/wros/sway-writing.conf")
        assert 'app_id="wros.grimoire"' in writing_conf, writing_conf

        time.sleep(2)
        wayland.screenshot("wayland-session")
        screen_text = wayland.get_screen_text()
        print(f"wayland session OCR: {screen_text!r}")
        assert len(screen_text.strip()) > 0, "writing session screen is blank"

    with subtest("Kiosk sway blocks default bindings while Grimoire stays fullscreen"):
        sway_pid = wayland.succeed("pgrep -u writer -x sway | head -1").strip()
        grimoire_pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
        for combo in ("meta_l-ret", "meta_l-d", "meta_l-shift-q", "meta_l-shift-c"):
            wayland.send_key(combo)
            time.sleep(0.4)
        time.sleep(1)
        assert wayland.succeed("pgrep -u writer -x sway | head -1").strip() == sway_pid
        assert wayland.succeed("pgrep -u writer -x grimoire | head -1").strip() == grimoire_pid

    with subtest("Mid-session sway crash flushes recovery and returns to greetd without a second editor"):
        # First launch opens on the read-only Project Format guide with focus in
        # the tree. Jump to Scene One via Ctrl-K so focus lands in the editor.
        wayland.send_key("ctrl-k")
        time.sleep(0.5)
        wayland.send_chars("Scene One")
        time.sleep(0.5)
        wayland.send_key("ret")
        time.sleep(1)
        # Type unsaved words into Scene One, then kill sway abruptly before autosave.
        # OCR reads the title bar reliably but not the typed marker, so the screen check only
        # proves Scene One is open; the marker on disk after the crash is the real proof.
        wayland.send_chars("CRASHRECOVERYMARKER")
        time.sleep(1)
        wayland.screenshot("wayland-session-before-crash")
        before_text = wayland.get_screen_text()
        print(f"before-crash OCR: {before_text!r}")
        assert "SceneOne" in before_text.replace(" ", ""), (
            f"Scene One is not open before the crash: {before_text!r}"
        )
        wayland.succeed("pkill -KILL -u writer -x sway")
        wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=30)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)
        # Never start a second editor after a mid-session crash.
        wayland.fail("pgrep -u writer -x grimoire")
        # The unsaved marker must be flushed to the project or recovery file on disk.
        wayland.succeed("grep -rn 'CRASHRECOVERYMARKER' /home/writer")

    with subtest("Forced writing-sway startup failure falls back to console and latches after two failures"):
        # greetd does not pass its service environment into sessions, so the
        # failure is forced through sway's config: an empty writing config
        # starts sway without Grimoire, which never writes the ready file.
        wayland.succeed(
            "true > /run/wros-empty-sway.conf"
            " && mount --bind /run/wros-empty-sway.conf /etc/wros/sway-writing.conf"
        )
        wayland.succeed("systemctl restart greetd.service")

        for expected_count in (1, 2):
            wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)
            time.sleep(2)
            wayland.send_chars("writer")
            wayland.send_key("ret")
            time.sleep(1)
            wayland.send_chars("writer-secret-password")
            wayland.send_key("ret")
            wayland.wait_until_succeeds("pgrep -u writer -x grimoire", timeout=60)
            wayland.fail("pgrep -u writer -x sway")
            gpid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
            genv = wayland.succeed(f"tr '\\0' '\\n' < /proc/{gpid}/environ")
            assert "WROS_SESSION=console" in genv.splitlines(), genv
            state = json.loads(wayland.succeed("cat /home/writer/.local/state/wros/session.json"))
            assert state.get("backend") == "wayland" and state.get("failures") == expected_count, state
            if expected_count == 1:
                # End the first fallback console session cleanly so greetd returns for attempt 2.
                wayland.succeed("pkill -TERM -u writer -x grimoire")
                wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=30)

        wayland.succeed("umount /etc/wros/sway-writing.conf")
  '';
}
