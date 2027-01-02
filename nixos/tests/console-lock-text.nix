{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-console-lock-text";

  nodes = {
    installer = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.installed.system.build.toplevel) ]; };
    # The text start (#158): every WrOS screen draws as text, so the lock screen holds the
    # VT itself (hold_text_vt) instead of through the DRM renderer.
    installed = encryptedDisk.mkInstalledNode { boot.kernelParams = [ "wros.session=console" ]; };
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}

    # 1. Build and boot the encrypted disk with qwerty layout
    disk_img = build_encrypted_disk(
        installer,
        keyboard_layout="qwerty",
        luks_passphrase="writer-lock-passphrase",
        username="writer",
        user_password="writer-lock-password",
    )
    prepare_installed_disk(installed, disk_img)

    installed.start()
    wait_for_disk_prompt(installed)
    installed.send_chars("writer-lock-passphrase")
    installed.send_key("ret")
    installed.wait_for_unit("multi-user.target")
    installed.wait_for_unit("greetd.service")

    # 2. Verify suspend-lock drop-in path agreement (H7) and masked sleep/tty8 units
    installed.succeed("test -f /etc/systemd/system/systemd-suspend.service.d/overrides.conf")
    installed.succeed(
        "grep -q 'wros-lock assert-suspend' /etc/systemd/system/systemd-suspend.service.d/overrides.conf"
    )
    installed.succeed("test \"$(systemctl is-enabled hibernate.target || true)\" = masked")
    installed.succeed("test \"$(systemctl is-enabled hybrid-sleep.target || true)\" = masked")
    installed.succeed("test \"$(systemctl is-enabled suspend-then-hibernate.target || true)\" = masked")
    installed.succeed("test \"$(systemctl is-enabled getty@tty8.service || true)\" = masked")
    installed.succeed("test \"$(systemctl is-enabled autovt@tty8.service || true)\" = masked")
    sleep_is_refused(installed)

    # 3. Log in as writer on tty1 via wros-greeter and open the writing editor
    # The console session draws the editor as text on tty1, which is what the screen
    # checks below read (the default session draws on DRM, which tty text cannot see).
    log_in(installed, "writer", "writer-lock-password", colemak=False, console=True)
    to_editor(installed)
    installed.wait_until_tty_matches("1", "File  Edit  View")

    # 4. Settings -> System -> Battery and power -> Lock writing session, the way rc13's own VM
    #    chain does it (os/tests/rc_vm_phases.py grim_open_settings, grim_to_panel, choose).
    #    In rc13 Esc opens the menu bar, so it is not pressed first.

    time.sleep(2)
    installed.send_key("ctrl-k")
    time.sleep(1)
    installed.send_chars("wros settings")
    installed.wait_until_tty_matches("1", "WrOS settings")
    installed.send_key("ret")
    installed.wait_until_tty_matches("1", "Look and keyboard|Interface")
    choose(installed, r"^System")
    installed.send_key("ret")
    installed.wait_until_tty_matches("1", "Wi-Fi and networking")
    choose(installed, r"^Battery and power")
    installed.send_key("ret")
    time.sleep(1)
    choose(installed, r"^Lock writing session$")
    installed.send_key("ret")

    # 5. wros-lock switches to tty8 and starts WrOS's lock screen in vlock-main's place (#158):
    #    it runs as the writer (root only opened tty8 and the display), SysRq is off, the
    #    screen is drawn (DRM, so read it with a screendump and OCR), and VT switches are refused.
    installed.wait_until_succeeds("[ $(fgconsole) = 8 ]")
    installed.wait_until_succeeds("pgrep -f '^[^ ]*wros-lock-screen --user'")
    installed.fail("pgrep -x vlock-main")
    pid = installed.succeed("pgrep -f '^[^ ]*wros-lock-screen --user'").strip()
    writer = installed.succeed("id -u writer").strip()
    ids = installed.succeed(f"grep -E '^(Uid|Gid):' /proc/{pid}/status")
    print(ids)
    for line in ids.splitlines():
        values = line.split()[1:]
        expected = writer if line.startswith("Uid") else installed.succeed("id -g writer").strip()
        assert values == [expected] * 4, f"the lock screen is not running as the writer: {line}"
    installed.succeed("[ $(cat /proc/sys/kernel/sysrq) = 0 ]")
    time.sleep(3)
    # A text lock screen: tty8 holds its text.
    installed.wait_until_tty_matches("8", "press Enter to unlock")
    installed.send_key("ctrl-alt-f1")
    installed.send_key("ctrl-alt-f2")
    time.sleep(1)
    installed.succeed("[ $(fgconsole) = 8 ]")

    # 6. Type characters while locked (must not reach the editor), then a wrong password: still
    #    locked, by the same lock screen.
    installed.send_chars("LEAKED_WHILE_LOCKED_wrongpass\n")
    time.sleep(5)
    installed.succeed("[ $(fgconsole) = 8 ]")
    assert installed.succeed("pgrep -f '^[^ ]*wros-lock-screen --user'").strip() == pid
    installed.wait_until_tty_matches("8", "didn.t work")
    assert "LEAKED" not in installed.get_tty_text("8")

    # 7. Type the right password to unlock and return to tty1
    installed.send_chars("writer-lock-password\n")
    installed.wait_until_succeeds("[ $(fgconsole) = 1 ]")
    installed.wait_until_fails("pgrep -f '^[^ ]*wros-lock-screen --user'")
    installed.succeed("pgrep -u writer grimoire")

    # 8. Confirm keys typed while locked never reached tty1 or any manuscript file. Words are
    #    saved 2 seconds after the last key, so look once that is over.
    time.sleep(4)
    tty1_text = installed.get_tty_text("1")
    assert "LEAKED_WHILE_LOCKED" not in tty1_text, tty1_text
    assert "writer-lock-password" not in tty1_text, tty1_text
    installed.fail("grep -rn 'LEAKED_WHILE_LOCKED' /home/writer")

    # 9. Killing the lock screen never unlocks: the lock fails and the writing session closes
    #    through its save/rescue path, so the writer has to log in again. After the unlock the
    #    app is back where it was: Settings > System > Battery and power.
    installed.wait_until_tty_matches("1", "Lock writing session")
    choose(installed, r"^Lock writing session$")
    installed.send_key("ret")
    installed.wait_until_succeeds("pgrep -f '^[^ ]*wros-lock-screen --user'")
    installed.succeed("pkill -KILL -f '^[^ ]*wros-lock-screen --user'")
    installed.wait_until_fails("pgrep -u writer -x grimoire", timeout=60)
    installed.wait_until_succeeds("pgrep -x wros-greeter", timeout=60)
    installed.fail("pgrep -f '^[^ ]*wros-lock-screen --user'")
  '';
}
