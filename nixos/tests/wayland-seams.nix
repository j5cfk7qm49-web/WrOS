{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-wayland-seams";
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

    with subtest("clean restart and shut down from sway session without Plymouth"):
        wl_disk = build_encrypted_disk(
            installer,
            keyboard_layout="qwerty",
            luks_passphrase="seams-wayland-passphrase",
            username="writer",
            user_password="writer-secret-password",
            hostname="wros-seams-wl",
        )
        prepare_installed_disk(wayland, wl_disk)
        drain_console(wayland)
        wayland.start(allow_reboot=True)
        wait_for_plymouth_prompt(wayland)
        wayland.send_chars("seams-wayland-passphrase")
        wayland.send_key("ret")

        wayland.wait_for_unit("multi-user.target", timeout=180)
        wayland.wait_for_unit("greetd.service", timeout=180)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)
        time.sleep(2)
        wayland.send_chars("writer")
        wayland.send_key("ret")
        time.sleep(1)
        wayland.send_chars("writer-secret-password")
        wayland.send_key("ret")
        wayland.wait_until_succeeds("pgrep -u writer -x sway", timeout=120)
        wayland.wait_until_succeeds("pgrep -u writer -x grimoire", timeout=120)
        wayland.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=60)

        # Plymouth shutdown/reboot units must stay disabled/masked.
        for unit in ("plymouth-poweroff.service", "plymouth-reboot.service", "plymouth-halt.service"):
            wayland.fail(f"systemctl is-enabled {unit}")

        # Clean restart from the sway session returns to the Plymouth unlock prompt without a Plymouth shutdown splash.
        drain_console(wayland)
        # Schedule the reboot so this command returns before the shell goes away,
        # then let the driver reconnect after it (what Machine.reboot() does).
        wayland.succeed("systemd-run --on-active=1 systemctl reboot")
        wayland.connected = False
        wait_for_plymouth_prompt(wayland, timeout=180)
        wayland.send_chars("seams-wayland-passphrase")
        wayland.send_key("ret")
        wayland.wait_for_unit("multi-user.target", timeout=180)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)
        time.sleep(2)
        wayland.send_chars("writer")
        wayland.send_key("ret")
        time.sleep(1)
        wayland.send_chars("writer-secret-password")
        wayland.send_key("ret")
        wayland.wait_until_succeeds("pgrep -u writer -x sway", timeout=120)
        wayland.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=60)

        # Clean shut down from the sway session completes without Plymouth.
        wayland.succeed("systemd-run --on-active=1 systemctl poweroff")
        wayland.wait_for_shutdown()
  '';
}
