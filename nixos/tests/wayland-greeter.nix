{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-wayland-greeter";
  enableOCR = true;

  nodes = {
    installer = { nodes, ... }: {
      imports = [ (encryptedDisk.mkInstallerNode nodes.wayland.system.build.toplevel) ];
    };
    wayland = encryptedDisk.mkInstalledNode {
      wros.boot.plymouth.enable = true;
      wros.wayland.enable = true;
    };
    flagoff = encryptedDisk.mkInstalledNode { };
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}
    import queue

    def drain_console(machine):
        lines = []
        while True:
            try:
                lines.append(machine.last_lines.get_nowait())
            except queue.Empty:
                break
        return lines

    def wait_for_plymouth_prompt(machine, timeout=120):
        deadline = time.monotonic() + timeout
        seen = False
        while time.monotonic() < deadline:
            try:
                line = machine.last_lines.get(timeout=0.5)
                if ("Started Forward Password Requests to Plymouth" in line
                        or "Please enter passphrase for disk" in line):
                    seen = True
            except queue.Empty:
                pass
            if seen:
                text = machine.get_screen_text()
                if "unlock" in text.lower():
                    return text
                time.sleep(0.5)
        raise AssertionError("Plymouth unlock prompt did not appear")

    with subtest("Plymouth to sway greeter hand-off and rendered login frame"):
        disk_img = build_encrypted_disk(
            installer,
            keyboard_layout="qwerty",
            luks_passphrase="wayland-disk-passphrase",
            username="writer",
            user_password="writer-secret-password",
            hostname="wros-wayland",
        )
        prepare_installed_disk(wayland, disk_img)
        drain_console(wayland)
        wayland.start(allow_reboot=True)
        wait_for_plymouth_prompt(wayland)
        wayland.send_chars("wayland-disk-passphrase")
        wayland.send_key("ret")

        wayland.wait_for_unit("multi-user.target", timeout=180)
        wayland.wait_for_unit("greetd.service", timeout=180)
        wayland.wait_until_succeeds("pgrep -u _greetd -x sway", timeout=60)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)

        # Bounded Plymouth release before greetd, and startup-only Plymouth (no shutdown splash).
        timeout_val = wayland.succeed(
            "systemctl show --property=TimeoutStartUSec --value plymouth-quit-wait.service"
        ).strip()
        assert timeout_val == "10s", timeout_val
        for unit in ("plymouth-poweroff.service", "plymouth-reboot.service", "plymouth-halt.service"):
            wayland.fail(f"systemctl is-enabled {unit}")

        time.sleep(3)
        wayland.screenshot("wayland-greeter")
        screen_text = wayland.get_screen_text()
        print(f"wayland greeter OCR: {screen_text!r}")
        assert any(w in screen_text.lower() for w in ("wros", "sign", "user", "login")), f"unexpected greeter OCR: {screen_text!r}"

    with subtest("Kiosk sway config blocks default bindings"):
        base_conf = wayland.succeed("cat /etc/wros/sway-base.conf")
        for line in ("xwayland disable", "swaynag_command false", "default_border none",
                     "floating_modifier none", "focus_follows_mouse no",
                     "include /run/wros/sway-keyboard.conf"):
            assert line in base_conf, (line, base_conf)
        greeter_conf = wayland.succeed("cat /etc/wros/sway-greeter.conf")
        assert 'app_id="wros.greeter"' in greeter_conf, greeter_conf

        sway_pid = wayland.succeed("pgrep -u _greetd -x sway").strip()
        greeter_pid = wayland.succeed("pgrep -u _greetd -x wros-greeter").strip()
        for combo in ("meta_l-ret", "meta_l-d", "meta_l-shift-q", "meta_l-shift-c"):
            wayland.send_key(combo)
            time.sleep(0.4)
        time.sleep(1)
        assert wayland.succeed("pgrep -u _greetd -x sway").strip() == sway_pid
        assert wayland.succeed("pgrep -u _greetd -x wros-greeter").strip() == greeter_pid

    with subtest("Live Colemak preview and 15-second revert via sway IPC"):
        kb_helper = "/run/current-system/sw/libexec/wros-keyboard"
        wayland.succeed(f"{kb_helper} preview colemak")
        wayland.succeed('grep -q \'xkb_variant "colemak"\' /run/wros/sway-keyboard.conf')
        # Greeter picks up the published config and applies it to its own sway via swaymsg.
        swaysock = wayland.succeed("find /run/user /tmp -name 'sway-ipc.*.sock' 2>/dev/null | head -1").strip()
        assert swaysock, "greeter sway IPC socket not found"
        wayland.wait_until_succeeds(
            f"inputs=$(su -s /bin/sh _greetd -c 'SWAYSOCK={swaysock} swaymsg -t get_inputs') && printf '%s' \"$inputs\" | grep -qi colemak",
            timeout=15,
        )
        # Wait past the 15-second safety timer and confirm revert to QWERTY via successful IPC.
        wayland.wait_until_succeeds(
            'grep -q \'xkb_variant ""\' /run/wros/sway-keyboard.conf',
            timeout=30,
        )
        wayland.wait_until_succeeds(
            f"inputs=$(su -s /bin/sh _greetd -c 'SWAYSOCK={swaysock} swaymsg -t get_inputs') && ! printf '%s' \"$inputs\" | grep -qi colemak",
            timeout=15,
        )

    with subtest("Flag-off configuration keeps greetd on wros-greeter without sway"):
        flagoff_greetd = "${nodes.flagoff.environment.etc."greetd/config.toml".source}"
        assert "wros-greeter-session" not in open(flagoff_greetd).read()
        assert "sway" not in open(flagoff_greetd).read()
  '';
}
