{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-console-lock";

  nodes = {
    installer = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.installed.system.build.toplevel) ]; };
    installed = encryptedDisk.mkInstalledNode {};
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}

    # 1. Build and boot the encrypted disk with qwerty layout
    boot_installed_disk(installed, "${encryptedDisk.installedDisk}", "${nodes.installed.system.build.toplevel}")

    installed.start()
    wait_for_disk_prompt(installed)
    installed.send_chars("writer-disk-passphrase")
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
    # checks below read (the default session draws under sway, which tty text cannot see).
    log_in(installed, "writer", "writer-secret-password", colemak=False, console=True)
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
    app = installed.succeed("pgrep -u writer -x grimoire -o").strip()
    installed.send_key("ret")

    # 5. The text locker owns tty8, runs as the writer, disables SysRq and refuses VT switches.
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
    installed.wait_until_tty_matches("8", "press Enter to unlock")
    installed.screenshot("lock-screen")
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
    installed.screenshot("lock-screen-after-wrong-password")

    # 7. Type the right password to unlock and return to tty1
    installed.send_chars("writer-secret-password\n")
    installed.wait_until_succeeds("[ $(fgconsole) = 1 ]")
    installed.wait_until_fails("pgrep -f '^[^ ]*wros-lock-screen --user'")
    assert installed.succeed("pgrep -u writer -x grimoire -o").strip() == app, "the app restarted"

    # 8. Confirm keys typed while locked never reached tty1 or any manuscript file. Words are
    #    saved 2 seconds after the last key, so look once that is over.
    time.sleep(4)
    tty1_text = installed.get_tty_text("1")
    assert "LEAKED_WHILE_LOCKED" not in tty1_text, tty1_text
    assert "writer-secret-password" not in tty1_text, tty1_text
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
