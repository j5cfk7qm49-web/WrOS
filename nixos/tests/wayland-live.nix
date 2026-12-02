{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-wayland-live";
  enableOCR = true;

  nodes.live = { config, pkgs, ... }: {
    imports = [ liveModule ];
    wros.wayland.enable = true;
    virtualisation = {
      memorySize = 2560;
      cores = 2;
    };
  };

  testScript = ''
    ${encryptedDisk.pythonPreamble}
    with subtest("Live ISO with wros.wayland.enable boots into sway writing session"):
        live.start()
        live.wait_for_unit("multi-user.target", timeout=180)
        live.wait_for_unit("greetd.service", timeout=180)
        live.fail("test -e /home/wros-live/.config/wros/session.json")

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
