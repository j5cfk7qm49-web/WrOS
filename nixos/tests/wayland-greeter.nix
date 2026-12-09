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

    def greeter_sway():
        pid = wayland.succeed("pgrep -u _greetd -x sway").strip()
        socket = wayland.succeed(
            f"find /run/user /tmp -type s -name 'sway-ipc.*.{pid}.sock' -print -quit"
        ).strip()
        assert socket, f"greeter sway IPC socket not found for PID {pid}"
        ipc = f"SWAYSOCK={shlex.quote(socket)} swaymsg -r -t get_inputs"
        return pid, "su -s /bin/sh _greetd -c " + shlex.quote(ipc)

    with subtest("Plymouth to sway greeter hand-off and rendered login frame"):
        disk_img = build_encrypted_disk(
            installer,
            keyboard_layout="colemak",
            luks_passphrase="wayland-disk-passphrase",
            username="writer",
            user_password="writer-secret-password",
            hostname="wros-wayland",
        )
        prepare_installed_disk(wayland, disk_img)
        drain_console(wayland)
        wayland.start(allow_reboot=True)
        wait_for_plymouth_prompt(wayland)
        wayland.send_chars(colemak_keys("wayland-disk-passphrase"))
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
        assert any(w in screen_text.lower() for w in ("usual session", "console session")), f"unexpected greeter OCR: {screen_text!r}"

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

    with subtest("Colemak install uses the saved layout on tty2 and at graphical sign-in"):
        sway_pid, get_inputs = greeter_sway()
        keyboard_config = "/run/wros/sway-keyboard.conf"
        print(wayland.succeed(f"stat -c '%n modified %y' {keyboard_config}"))
        print(wayland.succeed(f"ps -p {sway_pid} -o pid,lstart,args"))
        config = wayland.succeed(f"cat {keyboard_config}")
        print(f"{keyboard_config}:\n{config}")
        assert 'xkb_variant "colemak"' in config, config
        inputs = json.loads(wayland.succeed(get_inputs))
        print(f"greeter sway inputs at startup: {inputs!r}")
        keyboards = [device for device in inputs if device["type"] == "keyboard"]
        assert keyboards and all(
            "colemak" in device["xkb_active_layout_name"].lower() for device in keyboards
        ), inputs

        wayland.succeed("systemctl restart systemd-vconsole-setup.service")
        # Linux keytables are shared by the VTs. The physical E key is F in Colemak.
        wayland.succeed(r"dumpkeys --console=/dev/tty2 --keys-only | grep -E '^keycode +18 += +\+?f( |$)'")

        try:
            wait_for_greeter(wayland)
            # The kiosk binding probe sends Super+Enter, which can advance the form.
            # Escape clears pending input and puts the cursor back in Local account.
            wayland.send_key("esc", delay=1)
            # QEMU holds each injected key for 100 ms by default. Let it release
            # the key before typing another, especially the repeated password key.
            wayland.send_chars(colemak_keys("writer"), delay=0.15)
            wayland.send_key("ret", delay=1)
            wayland.send_chars(colemak_keys("writer-secret-password"), delay=0.15)
            wayland.send_key("ret")
            wayland.wait_until_succeeds("loginctl list-sessions --no-legend | grep -w writer", timeout=30)
            wayland.wait_until_succeeds("pgrep -u writer -x sway && pgrep -u writer -x grimoire", timeout=120)
            # Exiting before the first frame opens the fallback console instead of signing out.
            wayland.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=60)
        except Exception:
            wayland.screenshot("wayland-colemak-sign-in-failed")
            print(f"Colemak sign-in screen: {wayland.get_screen_text()!r}")
            print(wayland.succeed("journalctl -b -u greetd --no-pager"))
            raise
        wayland.succeed("pkill -TERM -u writer -x grimoire")
        wayland.wait_until_fails("pgrep -u writer -x sway", timeout=15)
        wait_for_greeter(wayland)

    with subtest("Live QWERTY preview and 15-second revert to Colemak via sway IPC"):
        kb_helper = "/run/current-system/sw/libexec/wros-keyboard"
        wayland.succeed(f"{kb_helper} preview qwerty")
        wayland.succeed('grep -q \'xkb_variant ""\' /run/wros/sway-keyboard.conf')
        # Greeter picks up the published config and applies it to its own sway via swaymsg.
        _, get_inputs = greeter_sway()
        wayland.wait_until_succeeds(
            f"inputs=$({get_inputs}) && ! printf '%s' \"$inputs\" | grep -i colemak >/dev/null",
            timeout=15,
        )
        # Wait past the 15-second safety timer and confirm revert to Colemak via successful IPC.
        wayland.wait_until_succeeds(
            'grep -q \'xkb_variant "colemak"\' /run/wros/sway-keyboard.conf',
            timeout=30,
        )
        wayland.wait_until_succeeds(
            f"inputs=$({get_inputs}) && printf '%s' \"$inputs\" | grep -i colemak >/dev/null",
            timeout=15,
        )

    with subtest("Forced sway failure falls back cleanly to console wros-greeter"):
        # greetd does not pass its own service environment into the greeter
        # session, so the failure is forced through sway's config instead: an
        # empty greeter config starts sway but never draws the greeter, which
        # is the startup-timeout path.
        wayland.succeed(
            "true > /run/wros-empty-sway.conf"
            " && mount --bind /run/wros-empty-sway.conf /etc/wros/sway-greeter.conf"
        )
        wayland.succeed("systemctl restart greetd.service")
        wayland.wait_until_succeeds(
            "journalctl -b --grep 'did not draw a greeter frame' --no-pager", timeout=60
        )
        wayland.wait_until_succeeds(
            "pgrep -u _greetd -x wros-greeter && ! pgrep -u _greetd -x sway", timeout=30
        )
        fallback_pid = wayland.succeed("pgrep -u _greetd -x wros-greeter | head -1").strip()
        fallback_env = wayland.succeed(f"tr '\\0' '\\n' < /proc/{fallback_pid}/environ")
        # The environ must split into lines, or the check below passes on an unsplit blob.
        assert len(fallback_env.splitlines()) > 1, fallback_env
        assert not any(line.startswith("WAYLAND_DISPLAY=") for line in fallback_env.splitlines()), fallback_env
        # Restore the real greeter config.
        wayland.succeed("umount /etc/wros/sway-greeter.conf")

    with subtest("Flag-off configuration keeps greetd on wros-greeter without sway"):
        flagoff_greetd = "${nodes.flagoff.environment.etc."greetd/config.toml".source}"
        assert "wros-greeter-session" not in open(flagoff_greetd).read()
        assert "sway" not in open(flagoff_greetd).read()
  '';
}
