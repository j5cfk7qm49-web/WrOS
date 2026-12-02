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

        time.sleep(2)
        live.screenshot("wayland-live-session")
        screen_text = live.get_screen_text()
        print(f"wayland live OCR: {screen_text!r}")
        assert len(screen_text.strip()) > 0, "wayland live session screen is blank"

    with subtest("Installer runs on tty7 under its own sway as _wros-installer and completes encrypted install"):
        # Live prompt starts on "Try it first"; Up selects "Install WrOS to disk", Enter launches it.
        live.send_key("up")
        time.sleep(0.5)
        live.send_key("ret")

        live.wait_until_succeeds("pgrep -u _wros-installer -x sway", timeout=60)
        live.wait_until_succeeds("pgrep -u _wros-installer -x wros-installer", timeout=60)
        live.wait_until_succeeds("test -f /run/wros-installer/frontend/ready", timeout=30)

        # Verify frontend socket isolation and Wayland backend.
        fdir_stat = live.succeed("stat -c '%a %U' /run/wros-installer/frontend").strip()
        assert fdir_stat == "700 _wros-installer", fdir_stat
        sock_stat = live.succeed("stat -c '%a %U' /run/wros-installer/frontend/debconf.sock").strip()
        assert sock_stat == "600 _wros-installer", sock_stat

        ipid = live.succeed("pgrep -u _wros-installer -x wros-installer -o").strip()
        ienv = live.succeed(f"tr '\\0' '\\n' < /proc/{ipid}/environ")
        assert any(line.startswith("WAYLAND_DISPLAY=") for line in ienv.splitlines()), ienv
        icmd = live.succeed(f"tr '\\0' ' ' < /proc/{ipid}/cmdline")
        assert "--frontend-socket" in icmd, icmd

        time.sleep(2)
        live.screenshot("wayland-live-installer")
        inst_text = live.get_screen_text()
        print(f"wayland installer OCR: {inst_text!r}")
        assert any(word in inst_text.lower() for word in ("install", "keyboard", "wros")), inst_text

        # Step through the 7 installer screens:
        # 1. Keyboard layout (qwerty default)
        live.send_key("ret")
        time.sleep(0.8)
        # 2. Hostname (wros default)
        live.send_key("ret")
        time.sleep(0.8)
        # 3. Full name (Writer default)
        live.send_key("ret")
        time.sleep(0.8)
        # 4. Username (writer default)
        live.send_key("ret")
        time.sleep(0.8)
        # 5. User password
        live.send_chars("writer-secret-password")
        live.send_key("ret")
        time.sleep(0.8)
        # 6. LUKS disk passphrase
        live.send_chars("disk-secret-passphrase")
        live.send_key("ret")
        time.sleep(0.8)
        # 7. Confirm erase (default No -> Down selects Yes)
        live.send_key("down")
        time.sleep(0.3)
        live.send_key("ret")

        live.wait_until_fails("pgrep -u _wros-installer -x wros-installer", timeout=900)
        live.wait_until_fails("pgrep -u _wros-installer -x sway", timeout=60)
        live.wait_until_succeeds("test -f /run/wros-installer/outcome.json", timeout=60)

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
        live.succeed("pgrep -u wros-live -x sway")
        live.succeed("pgrep -u wros-live -x grimoire")

    with subtest("Forced tty7 installer sway failure falls back to console installer on tty7"):
        live.succeed(
            "true > /run/wros-empty-inst-sway.conf"
            " && mount --bind /run/wros-empty-inst-sway.conf /etc/wros/sway-installer.conf"
        )
        # Open Find anything -> Install WrOS to disk -> confirm (Down + Enter).
        live.send_key("ctrl-k")
        time.sleep(0.5)
        live.send_chars("Install WrOS to disk")
        time.sleep(0.5)
        live.send_key("ret")
        time.sleep(2.0)
        live.send_key("down")
        time.sleep(0.3)
        live.send_key("ret")

        # Wayland tty7 sway times out (~15s) and falls back to console wros-installer on tty7.
        live.wait_until_succeeds("pgrep -u _wros-installer -x wros-installer", timeout=90)
        live.fail("pgrep -u _wros-installer -x sway")
        fpid = live.succeed("pgrep -u _wros-installer -x wros-installer -o").strip()
        fcmd = live.succeed(f"tr '\\0' ' ' < /proc/{fpid}/cmdline")
        assert "--frontend-fd" in fcmd, fcmd

        # Cancel the console installer and verify clean return to tty1 Wayland session.
        time.sleep(1)
        live.send_key("ctrl-c")
        live.wait_until_fails("pgrep -u _wros-installer -x wros-installer", timeout=30)
        live.wait_until_succeeds("test -f /run/wros-installer/outcome.json", timeout=30)
        cancel_outcome = json.loads(live.succeed("cat /run/wros-installer/outcome.json"))
        assert cancel_outcome.get("outcome") == "cancelled", cancel_outcome
        assert cancel_outcome.get("host_cleanup_verified") is True, cancel_outcome
        live.succeed("pgrep -u wros-live -x sway")
        live.succeed("pgrep -u wros-live -x grimoire")
        live.succeed("umount /etc/wros/sway-installer.conf")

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
