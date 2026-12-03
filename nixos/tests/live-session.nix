{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-live-session";

  nodes.live = { config, pkgs, ... }: {
    imports = [ liveModule ];
    virtualisation = {
      memorySize = 2560;  # was 4096: a 4 GiB guest starves the 16 GB qualification host
      cores = 2;
      emptyDiskImages = [ 8192 ];
    };
    # Test only: the live account's own session setting (docs/GRAPHICAL_SESSION.md) set to
    # console, so the desk is text on tty1 that the checks below can read. The live medium
    # itself keeps the graphical default.
    systemd.tmpfiles.rules = [
      "d /home/wros-live/.config 0700 wros-live wros-live -"
      "d /home/wros-live/.config/wros 0700 wros-live wros-live -"
      "f+ /home/wros-live/.config/wros/session.json 0600 wros-live wros-live - {\"version\":1,\"session\":\"console\"}"
    ];
  };

  testScript = ''
    ${encryptedDisk.pythonPreamble}

    live.start()
    live.wait_for_unit("multi-user.target")
    live.wait_for_unit("wros-live-session.service")
    live.wait_for_unit("greetd.service")

    # 1. Verify the live writing desk (grimoire) is running automatically as wros-live on tty1 (T7)
    live.succeed("grep -q 'wros.live=1' /proc/cmdline")
    marker = json.loads(live.succeed("cat /run/wros-live/session.json"))
    assert marker["user"] == "wros-live" and marker["uid"] == 1000 and marker["automatic"] is True
    live.wait_until_succeeds("pgrep -u wros-live grimoire")
    # PipeWire and WirePlumber start with the session, before anything asks them for audio: the
    # visualizer's recorder used to start them itself and find no output yet (#161).
    live.wait_until_succeeds("pgrep -u wros-live -x pipewire", timeout=60)
    live.wait_until_succeeds("pgrep -u wros-live -x wireplumber", timeout=60)
    # 2. The startup prompt defaults to trying the live desk. The WrOS menu keeps the installer
    #    available, with a confirmation that also defaults to staying in the live session (T7).
    live.wait_until_tty_matches("1", "Install WrOS to disk")
    live.wait_until_tty_matches("1", "Try it first")
    assert "Try it first" in highlighted(live), screen(live)
    live.send_key("ret")
    live.wait_until_fails("grep -aq 'Try it first' /dev/vcs1", timeout=30)
    live.fail("pgrep -u _wros-installer wros-installer")
    # Esc then W opens the Power menu (the ⏻ tile keeps the WrOS menu's letter, rc30). Esc and a key
    # sent together read as Alt and that key.
    time.sleep(1)
    live.send_key("esc")
    time.sleep(1)
    live.send_key("w")
    live.wait_until_tty_matches("1", "Shut down")
    choose(live, r"Install WrOS to disk")
    live.send_key("ret")
    live.wait_until_tty_matches("1", "Cancel and remain in the live writing session", timeout=60)
    assert any(re.search(r"Cancel and remain", row) for row in highlighted(live)), screen(live)
    live.send_key("ret")
    time.sleep(2)
    live.fail("pgrep -u _wros-installer wros-installer")
    live.succeed("[ $(fgconsole) = 1 ]")
    live.succeed("pgrep -u wros-live grimoire")

    # 3. Open the confirmation again and choose to start the installer: it runs as
    #    _wros-installer on tty7.
    live.send_key("ret")
    live.wait_until_tty_matches("1", "Start encrypted WrOS installer")
    choose(live, r"Start encrypted WrOS installer")
    live.send_key("ret")
    live.wait_until_succeeds("pgrep -u _wros-installer -x sway", timeout=60)
    live.wait_until_succeeds("pgrep -u _wros-installer -x wros-installer", timeout=60)
    live.wait_until_succeeds("[ $(fgconsole) = 7 ]", timeout=30)
    live.wait_until_succeeds("test -f /run/wros-installer/frontend/ready", timeout=30)

    def wait_installer_step(step):
        live.wait_until_succeeds(
            f"journalctl -b --no-pager --grep 'wros-installer-backend: asking step {step}$'",
            timeout=60,
        )
        # As in wayland-live, let the frontend receive GO, drain typeahead and draw.
        time.sleep(0.8)

    # Step through the Wayland installer's questions to the final disk-erase confirmation.
    # Step 1: Keyboard layout (default qwerty)
    wait_installer_step("keyboard-layout")
    live.screenshot("installer-keyboard-layout")
    live.send_key("ret")
    wait_installer_step("hostname")
    # Step 2: Hostname (default wros)
    live.send_key("ret")
    wait_installer_step("display-name")
    # Step 3: Full name (default Writer)
    live.send_key("ret")
    wait_installer_step("username")
    # Step 4: Username (default writer)
    live.send_key("ret")
    wait_installer_step("user-password")
    # Step 5: Writer password
    live.send_chars("writer-live-password\n")
    wait_installer_step("disk-passphrase")
    # Step 6: LUKS passphrase
    live.send_chars("luks-live-passphrase\n")
    wait_installer_step("confirm-erase")

    # 4. Verify confirmation defaults to "No" (staying in the live session) and pressing Enter
    #    cancels without writing to /dev/vdb and returns cleanly to grimoire on tty1 (T7).
    live.screenshot("installer-confirm-erase")
    live.send_key("ret")

    live.wait_until_succeeds(
        "journalctl -b --no-pager --grep 'wros-installer-backend: cancelled at confirm-erase$'",
        timeout=30,
    )
    live.wait_until_succeeds("[ $(fgconsole) = 1 ]")
    live.wait_until_fails("pgrep -x wros-installer")
    live.succeed("pgrep -u wros-live grimoire")
    live.fail("blkid -L WROS-LUKS")
  '';
}
