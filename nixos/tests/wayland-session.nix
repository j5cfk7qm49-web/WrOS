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
      # Sound that hangs while it stops, but only once the test asks for it.
      systemd.user.services.pipewire.serviceConfig.ExecStop =
        "${pkgs.runtimeShell} -c 'test ! -e /run/wros-test-sound-stuck || ${pkgs.coreutils}/bin/sleep 600'";
      # Ten seconds on a laptop. Here the test says when, once the greeter is ready.
      services.logind.settings.Login.UserStopDelaySec = "10min";
    };
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}
    ${import ./night-light-vm.nix { inherit pkgs; }}
    WLUMA_PROCESS = "pgrep -u writer -x 'wluma|[.]wluma-wrapped'"

    def kms_gamma(label):
        code, report = wayland.execute(
            "for card in /dev/dri/card*; do "
            "${lib.getBin pkgs.libdrm}/bin/modetest -D \"$card\" -a -p; done"
        )
        crtcs = report.partition("CRTCs:")[2].partition("Planes:")[0]
        if code == 0 and "GAMMA_LUT" in crtcs:
            print(f"KMS gamma {label}:\n{crtcs}")
        else:
            print(f"KMS gamma {label}: no readable GAMMA_LUT on the guest (modetest status {code})")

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
        kms_gamma("at sign-in")
        # The greeter resets the colours before it draws, and says so in the journal either way.
        # QEMU's virtio display has no colour table, so here it reports "not done".
        wayland.wait_until_succeeds(
            "journalctl -b -t wros-reset-gamma -o cat | grep -E 'standard colours sent to [1-9]|not done:'",
            timeout=30)
        # The console's Warm screen table is not applied at boot under sway: nothing even
        # tried to start the unit (a skipped condition would still set its timestamp).
        never = wayland.succeed(
            "systemctl show wros-display.service -p ConditionTimestampMonotonic "
            "-p InactiveExitTimestampMonotonic")
        assert sorted(never.split()) == ["ConditionTimestampMonotonic=0", "InactiveExitTimestampMonotonic=0"], never
        wayland.fail("test -e /etc/systemd/system/multi-user.target.wants/wros-display.service")
        enable_night_light_trace(wayland, fake_backlight=True, constant_warmth=2200)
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
        wayland.succeed(f"tr '\\0' '\\n' < /proc/{pid}/environ | grep -x 'WROS_SESSION=wayland' >/dev/null")
        writing_conf = wayland.succeed("cat /etc/wros/sway-writing.conf")
        assert 'app_id="wros.grimoire"' in writing_conf, writing_conf

        time.sleep(2)
        wayland.screenshot("wayland-session")
        screen_text = wayland.get_screen_text()
        print(f"wayland session OCR: {screen_text!r}")
        assert len(screen_text.strip()) > 0, "writing session screen is blank"

    with subtest("Grimoire uses less than one CPU second over 20 seconds idle"):
        # Read utime and stime after the first writing frame, in guest clock ticks.
        def cpu_ticks():
            stat = wayland.succeed(f"cat /proc/{pid}/stat")
            fields = stat.rsplit(")", 1)[1].split()
            return int(fields[11]) + int(fields[12])

        ticks_per_second = int(wayland.succeed("getconf CLK_TCK"))
        before = cpu_ticks()
        wayland.succeed("sleep 20")
        idle_cpu = (cpu_ticks() - before) / ticks_per_second
        print(f"Grimoire CPU over 20 s idle: {idle_cpu:.2f} s")
        assert idle_cpu < 1, f"Grimoire used {idle_cpu:.2f} CPU seconds while idle"

    with subtest("The helpers' own lines are in the journal, and the writing app's aren't"):
        wayland.wait_until_succeeds("journalctl -b -t wros-night-light -o cat | grep -q .", timeout=30)
        helper = wayland.succeed("pgrep -u writer -o -x swayidle").strip()
        output = wayland.succeed(f"readlink /proc/{helper}/fd/1").strip()
        assert output.startswith("socket:"), f"swayidle writes to {output}, not the journal"
        # QEMU may reject the gamma table before we can read sunsetr's fd.
        code, output = wayland.execute(
            'helper=$(pgrep -u writer -o -x sunsetr) && readlink "/proc/$helper/fd/1"'
        )
        if code == 0:
            assert output.startswith("socket:"), f"sunsetr writes to {output}, not the journal"
        else:
            assert not gamma_owner(wayland), "sunsetr is present but its stdout could not be read"
        # What the app prints can quote the writing, and the journal outlives a deleted page.
        output = wayland.succeed(f"readlink /proc/{pid}/fd/1 /proc/{pid}/fd/2").split()
        assert len(output) == 2 and all(name in ("/dev/tty1", "/dev/tty", "/dev/null")
                                        for name in output), output

    with subtest("Night light owns gamma and stopping it releases the only client"):
        gamma_owner(wayland)
        kms_gamma("with Night light running")
        status = night_light(wayland, "status")
        assert status["available"] and status["night"]["enabled"], status
        assert status["night"]["day_kelvin"] == 2200, status
        wayland.succeed("grep -Fx 'day_temp = 2200' /run/user/1000/wros-night-light-*.d/sunsetr/sunsetr.toml")
        wayland.fail(WLUMA_PROCESS)
        token = night_light(wayland, "preview", {**status["night"], "enabled": False})["token"]
        night_light(wayland, "keep", token)
        wayland.fail("pgrep -x sunsetr")
        assert not night_light(wayland, "status")["night"]["enabled"]
        kms_gamma("after disabling Night light")

    with subtest("Camera-free automatic brightness responds to screen contents"):
        def writer_sway(command):
            ipc = "SWAYSOCK=$(echo /run/user/1000/sway-ipc.*.sock) swaymsg " + shlex.quote(command)
            wayland.succeed("su -s /bin/sh writer -c " + shlex.quote(ipc))

        # The first start's welcome page lies over every workspace. Enter is "Start writing".
        wayland.send_key("ret")
        time.sleep(1)
        writer_sway("workspace 2; output * bg #000000 solid_color")
        time.sleep(2)
        backlight = "/run/test-backlight/vm/brightness"
        status = night_light(wayland, "automatic", True, False)
        assert status["automatic"] and status["brightness_available"] and not status["webcam"], status
        # The black sample sets the baseline. A screen all white would add 30%, which is 65. The
        # bars keep 48 of the 800 rows on every workspace, so it is 64. Returning to black
        # restores it. grim sends its PPM sample over stdout.
        wayland.succeed(f"grep -Fxq 50 {backlight}")
        writer_sway("output * bg #ffffff solid_color")
        wayland.wait_until_succeeds(f"grep -Fxq 64 {backlight}", timeout=20)
        writer_sway("output * bg #000000 solid_color")
        wayland.wait_until_succeeds(f"grep -Fxq 50 {backlight}", timeout=20)
        wayland.fail(WLUMA_PROCESS)
        night_light(wayland, "automatic", False, False)
        writer_sway("workspace 1")

    with subtest("Kiosk sway blocks default bindings while Grimoire stays fullscreen"):
        sway_pid = wayland.succeed("pgrep -u writer -x sway | head -1").strip()
        grimoire_pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
        for combo in ("meta_l-ret", "meta_l-d", "meta_l-shift-q", "meta_l-shift-c"):
            wayland.send_key(combo)
            time.sleep(0.4)
        time.sleep(1)
        assert wayland.succeed("pgrep -u writer -x sway | head -1").strip() == sway_pid
        assert wayland.succeed("pgrep -u writer -x grimoire | head -1").strip() == grimoire_pid

    def crash_paths(control):
        # Every chapter has a Scene One. The open one holds the words this test already saved.
        project = "/home/writer/Documents/Grimoire"
        scene = wayland.succeed(
            f"grep -rlF --include='*.md' -- {shlex.quote(control)} {project}/manuscript"
        ).splitlines()
        assert len(scene) == 1, scene
        return scene[0], project + "/.grimoire/recovery" + scene[0][len(project):]

    def dirty_probe(marker, scene, recovery):
        # 10 means already saved. Any read error must also prevent the kill.
        return (
            f"for path in {shlex.quote(scene)} {shlex.quote(recovery)}; do "
            f"if [ \"$path\" = {shlex.quote(recovery)} ] && [ ! -e \"$path\" ] && [ ! -L \"$path\" ]; then continue; fi; "
            f"if grep -F -- {shlex.quote(marker)} \"$path\" >/dev/null; then exit 10; "
            "else test $? = 1 || exit 11; fi; done; "
        )

    with subtest("test_crash_preserves_dirty_scene"):
        # First launch opens on the read-only Project Format guide with focus in
        # the tree. Jump to Scene One via Ctrl-K so focus lands in the editor.
        wayland.send_key("ctrl-k")
        time.sleep(0.5)
        wayland.send_chars("Scene One")
        time.sleep(0.5)
        wayland.send_key("ret")
        time.sleep(1)
        wayland.screenshot("wayland-session-before-crash")
        before_text = wayland.get_screen_text()
        print(f"before-crash OCR: {before_text!r}")
        assert "SceneOne" in before_text.replace(" ", ""), (
            f"Scene One is not open before the crash: {before_text!r}"
        )
        control = "SAVEDCONTROL"
        wayland.send_chars(control)
        wayland.wait_until_succeeds(
            f"grep -rFq {control} /home/writer/Documents/Grimoire/manuscript", timeout=25
        )
        scene, recovery = crash_paths(control)
        # The previous broad postcondition passes even before a crash.
        wayland.succeed(f"grep -rFq {control} /home/writer")
        assert wayland.execute(dirty_probe(control, scene, recovery) + "true")[0] == 10

        marker = "CRASHRECOVERYMARKER"
        probe = dirty_probe(marker, scene, recovery)
        start = time.monotonic()
        wayland.send_chars(marker)
        final = time.monotonic()
        # Keys arrive in order. One more after the marker, and time to handle it, means the
        # marker itself is in the editor. Autosave waits two seconds after the last key.
        wayland.send_chars("x")
        time.sleep(1)
        wayland.succeed(probe + "pkill -KILL -u writer -x sway")
        end = time.monotonic()
        assert end - final < 2 and end - start < 20, "Cannot prove signal preceded autosave"
        wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=30)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)
        # Never start a second editor after a mid-session crash.
        wayland.fail("pgrep -u writer -x grimoire")
        # The unsaved marker must be flushed to the project or recovery file on disk.
        found = wayland.execute(f"grep -oa 'CRASHRECOVER[A-Za-z]*' {shlex.quote(scene)} {shlex.quote(recovery)}")[1]
        assert wayland.execute(probe + "true")[0] == 10, f"Missing crash marker after exit: {found!r}"

    with subtest("Sound that won't stop doesn't hold up the next sign-in"):
        # Ten seconds after a sign-out, systemd stops the writer's background services, and a
        # sign-in in that moment waits for them. Sound got stuck there once. How long the greeter
        # takes differs, so the test says when they stop, once it has the name.
        before_password = "/run/wros-test-before-sign-in"
        ready = f"pgrep -u writer -x grimoire && test /run/user/1000/wros-session-ready -nt {before_password}"

        # The session's script takes this file away before it starts a greeter, and the greeter
        # makes it with its first picture. It throws away any key that came before that.
        drawn = (
            "pgrep -u _greetd -x wros-greeter && "
            # It's in one of two places, and a pipe fails here when any part of it does.
            "(ls /run/user/*/wros-greeter-ready /tmp/wros-greeter-rt.*/wros-greeter-ready || true) | grep ."
        )

        def enter_name():
            wayland.wait_until_succeeds(drawn, timeout=60)
            wayland.send_chars("writer\n")
            # Keys that come before greetd's answer go too, and nothing outside shows it.
            time.sleep(3)

        def enter_password():
            wayland.succeed(f"touch {before_password}")
            wayland.send_chars("writer-secret-password\n")

        enter_name()
        enter_password()
        wayland.wait_until_succeeds(ready, timeout=150)
        wayland.succeed("touch /run/wros-test-sound-stuck")
        wayland.succeed("pkill -TERM -u writer -x sway")
        wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=30)
        stopping = "systemctl show -P ActiveState user@1000.service | grep -x deactivating"
        enter_name()
        # Logind does it, as after the delay: it starts them again only if it stopped them.
        wayland.succeed("loginctl terminate-user writer")
        wayland.wait_until_succeeds(stopping, timeout=2)
        enter_password()
        begun = time.monotonic()
        wayland.wait_until_succeeds(ready, timeout=25)
        print(f"signed in {time.monotonic() - begun:.1f} s after the password, with sound stuck")
        wayland.succeed("rm /run/wros-test-sound-stuck")
        wayland.wait_until_succeeds("pgrep -u writer -x pipewire", timeout=30)
        wayland.succeed("pkill -TERM -u writer -x sway")
        wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=30)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)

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
