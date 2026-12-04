{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
  plymouthNode = encryptedDisk.mkInstalledNode {
    wros.boot.plymouth.enable = true;
    wros.wayland.enable = true;
    # bochs is already loaded in the initrd. Keep ttyS0 for the driver, but let
    # Plymouth use DRM instead of choosing its text splash for the serial console.
    boot.kernelParams = [ "plymouth.ignore-serial-consoles" "plymouth.force-scale=1" ];
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-boot-unlock-login";
  enableOCR = true;

  nodes = {
    installer = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.installed.system.build.toplevel) ]; };
    plymouthInstaller = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.plymouth.system.build.toplevel) ]; };
    plymouth = plymouthNode;
    colemakInstaller = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.colemak.system.build.toplevel) ]; };
    colemak = plymouthNode;
    installed = encryptedDisk.mkInstalledNode {
      # Test only: from the moment the start screen starts, record systemd's boot progress the
      # way the start screen reads it (systemctl), and the way it used to (busctl), so the test
      # can show the bar has something to move with.
      systemd.services.wros-test-progress = {
        unitConfig.DefaultDependencies = false;
        wantedBy = [ "sysinit.target" ];
        after = [ "systemd-vconsole-setup.service" ];
        serviceConfig.Type = "simple";
        script = ''
          for i in $(seq 1 1200); do
            p=$(${pkgs.systemd}/bin/systemctl show --property=Progress --value 2>&1 | tr -d '\n')
            b=$(${pkgs.coreutils}/bin/timeout 0.3 ${pkgs.systemd}/bin/busctl get-property org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager Progress 2>&1 | tr -d '\n')
            echo "$(cut -d' ' -f1 /proc/uptime)|$p|$b" >> /run/wros-test-progress.log
            [ "$p" = 1 ] && break
            sleep 0.05
          done
        '';
      };
    };
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}
    import base64
    import subprocess
    import tempfile

    def start_mark(ppm):
        magic, size, maximum, pixels = ppm.split(b"\n", 3)
        width, height = map(int, size.split())
        assert magic == b"P6" and maximum == b"255" and len(pixels) == width * height * 3

        def count_colour(x, y, w, h, rgb):
            count = 0
            for row in range(y, y + h):
                for col in range(x, x + w):
                    offset = 3 * (row * width + col)
                    if all(abs(pixels[offset + k] - rgb[k]) <= 8 for k in range(3)):
                        count += 1
            return count

        # wros.script lays out four 48 px tiles centered 80 px above the screen center.
        tile = 48
        x, y = width // 2 - 2 * tile, height // 2 - 80 - tile // 2
        inks = [(0x4a, 0x76, 0xf8), (0x4a, 0xf8, 0x63), (0xf8, 0xba, 0x4a), (0xf8, 0x4a, 0x84)]
        tiles = [count_colour(x + i * tile, y, tile, tile, ink) for i, ink in enumerate(inks)]
        # The inset excludes the outline. Most of it is blue once W fills, even around the glyph.
        w_fill = count_colour(x + 10, y + 10, 28, 28, inks[0])
        # The password callback draws its label here in the default palette's text colour.
        prompt = count_colour(width // 2 - 100, height // 2 - 20, 200, 30, (0xde, 0xdc, 0xd4))
        # The step's words ("Opening the disk") in the default palette's dim colour.
        words = count_colour(width // 2 - 100, height // 2 + 40, 200, 30, (0x6c, 0x6c, 0x7a))
        return tiles, w_fill, prompt, words

    def capture_start_frame(machine, name, *, locked):
        # Capture the matching frame before the handoff to greetd. The QEMU monitor also
        # carries keys, so only start polling after sending them has finished.
        with tempfile.TemporaryDirectory() as tmp:
            ppm = Path(tmp) / "frame.ppm"
            deadline = time.monotonic() + 15
            while True:
                machine.send_monitor_command(f"screendump {ppm}")
                tiles, w_fill, prompt, words = start_mark(ppm.read_bytes())
                w_is_filled = w_fill >= 28 * 28 // 2
                prompt_is_visible = prompt >= 20
                matched = (min(tiles) >= 40 and w_is_filled != locked and prompt_is_visible == locked
                           and (locked or words >= 20))
                if matched or time.monotonic() >= deadline:
                    break
                time.sleep(0.1)
            png = machine.out_dir / f"{name}.png"
            with png.open("wb") as shot:
                subprocess.run(["pnmtopng", str(ppm)], stdout=shot, check=True)
        print(f"START-FRAME {png.name} {base64.b64encode(png.read_bytes()).decode()}")
        assert matched, (f"{name}: tile pixels {tiles}, blue W interior {w_fill}, prompt pixels {prompt},"
                         f" words pixels {words}")

    # 1. Build the encrypted disk with wros-install-core using Colemak layout
    disk_img = build_encrypted_disk(
        installer,
        keyboard_layout="colemak",
        luks_passphrase="colemak-passphrase",
        username="writer",
        user_password="writer-secret-password",
        hostname="wros-book",
    )
    prepare_installed_disk(installed, disk_img)

    # 2. Boot the encrypted disk and unlock at the graphical prompt (wros-boot unlock)
    #    typing the passphrase in the configured Colemak layout (T1, B1, B2, B5).
    installed.start(allow_reboot=True)
    wait_for_disk_prompt(installed)
    unlock_at_prompt(installed, colemak_keys("colemak-passphrase"))
    # No screenshots of the start screen here: QEMU shows WrOS's native drawing as black, and a
    # burst of screendump commands right after the typed password went with Enter being lost.

    installed.wait_for_unit("multi-user.target")
    installed.wait_for_unit("greetd.service")
    installed.wait_for_unit("wros-boot-ok.service")

    # 2b. The start screen's bar has a moving figure to show: from the first moment after the
    #     unlock, systemctl reports systemd's progress and it rises through several values
    #     before the boot finishes. (busctl, which the bar used to ask, needs D-Bus.)
    installed.wait_until_fails("systemctl is-active --quiet wros-test-progress", timeout=120)
    samples = [line.split("|") for line in installed.succeed("cat /run/wros-test-progress.log").splitlines()]
    def as_float(text):
        try:
            return float(text)
        except ValueError:
            return None
    readings = [as_float(s[1]) for s in samples]
    busctl_ok = [s[0] for s in samples if as_float(s[2].removeprefix("d ")) is not None]
    print(f"progress samples: {len(samples)} from {samples[0][0]}s to {samples[-1][0]}s; "
          f"first: {samples[:3]}; busctl first answered at "
          f"{busctl_ok[0] if busctl_ok else 'never'}s ({len(samples) - len(busctl_ok)} failures)")
    print("progress readings: " + " ".join(f"{s[0]}={s[1]}" for s in samples[::max(1, len(samples) // 40)]))
    assert readings[0] is not None, f"systemctl gave no progress at the start: {samples[0]}"
    assert all(r is not None for r in readings), [s for s, r in zip(samples, readings) if r is None]
    before_done = sorted({r for r in readings if r < 1.0})
    assert len(before_done) >= 3, f"progress barely moved: {before_done}"
    assert readings[-1] == 1.0, samples[-1]

    # 2b'. The start screen covers the boot from the unlock on, and systemd's lines stay off it:
    #     - systemd shows only failures on the screen (quiet), in the initrd and after it, while the
    #       text start and recovery entries keep every line;
    #     - the initrd's screen ran once the disk was open, until the switch, and left its figure;
    #     - the installed system's screen no longer waits for tmpfiles (and so for every local
    #       filesystem and the journal flush) before it starts.
    installed.succeed("grep -qw quiet /proc/cmdline")
    show_status = installed.succeed("systemctl show --property=ShowStatus --value").strip()
    assert show_status != "yes", f"systemd still prints a line per unit: ShowStatus={show_status}"
    # The text start and recovery entries are the ones that pass wros.unlock=text.
    kernel_lines = installed.succeed("grep -E '^[[:space:]]*linux ' /boot/grub/grub.cfg").splitlines()
    text_lines = [line for line in kernel_lines if "wros.unlock=text" in line]
    assert len(text_lines) >= 2, kernel_lines
    assert all("systemd.show_status=true" in line for line in text_lines), text_lines
    initrd_splash = installed.succeed("journalctl -b -o short-monotonic -u wros-initrd-splash.service")
    print("initrd start screen: " + initrd_splash)
    assert "Started" in initrd_splash, initrd_splash
    left = float(installed.succeed("cat /run/wros-boot/progress").strip())
    assert 0.0 < left <= 0.3, f"the initrd's screen left {left}"
    after = installed.succeed("systemctl show --property=After --value wros-boot-splash.service")
    assert "systemd-tmpfiles-setup.service" not in after, after
    splash_started = int(installed.succeed(
        "systemctl show --property=ExecMainStartTimestampMonotonic --value wros-boot-splash.service").strip())
    tmpfiles_done = int(installed.succeed(
        "systemctl show --property=ActiveEnterTimestampMonotonic --value systemd-tmpfiles-setup.service").strip())
    print(f"start screen started at {splash_started / 1e6:.2f}s; tmpfiles done at {tmpfiles_done / 1e6:.2f}s")

    # 2c. WrOS, not NixOS, wherever the system names itself.
    installed.succeed("grep -qx 'PRETTY_NAME=\"WrOS ${version}\"' /etc/os-release")
    installed.succeed("grep -q 'menuentry \"WrOS' /boot/grub/grub.cfg")
    installed.fail("grep -q 'menuentry \"NixOS' /boot/grub/grub.cfg")
    installed.succeed("grep -q theme.txt /boot/grub/grub.cfg")

    # 3. Verify encrypted root mount, non-empty grubenv with cleared wros_boot_pending (B3),
    #    and initrd emergency shell disabled (B5).
    installed.succeed("mount | grep -q '/dev/mapper/wros_crypt on / type ext4'")
    installed.succeed("test -s /boot/grub/grubenv")
    installed.fail("grub-editenv /boot/grub/grubenv list | grep -q '^wros_boot_pending=1$'")

    # 4. Log in through wros-greeter on tty1 as writer and verify the session is not root (T1).
    #    First rerun the console setup the way the boot can (NixOS's reload unit, or udev when a
    #    console appears): it loads the configured "us" keymap, and the writer's Colemak must
    #    still be the layout the login screen reads.
    installed.succeed("systemctl restart systemd-vconsole-setup.service")
    installed.wait_until_succeeds("systemctl is-active --quiet wros-keyboard.service")
    # #175 (rc30): a wrong password first. The same greeter asks again, with the name kept and
    #     the cursor in the password field: until rc30, greetd's failed cancel made the greeter
    #     exit and the login screen restart.
    wait_for_greeter(installed)
    greeter = installed.succeed("pgrep -u _greetd -x wros-greeter").strip()
    installed.send_chars(colemak_keys("writer"))
    installed.send_key("ret")
    installed.send_chars(colemak_keys("wrong-password"))
    installed.send_key("ret")
    time.sleep(10)  # PAM's failure delay, then the cancel and the form again
    installed.fail("pgrep -u writer grimoire")
    after = installed.succeed("pgrep -u _greetd -x wros-greeter").strip()
    assert after == greeter, f"the greeter restarted after a wrong password: {greeter} -> {after}"
    installed.send_chars(colemak_keys("writer-secret-password"))
    installed.send_key("ret")
    installed.wait_until_succeeds("pgrep -u writer grimoire", timeout=120)
    session_users = installed.succeed("ps -o user= -C grimoire").strip().splitlines()
    assert session_users and all(u == "writer" for u in session_users), session_users
    assert installed.succeed("su - writer -c 'id -u'").strip() == "1000"
    installed.succeed("loginctl list-sessions --no-legend | grep -q 'writer'")

    # 4a. rc15: the writer administers the laptop with sudo behind their own password (#142)
    #     and root stays locked; the writer's session joins Wi-Fi without a password prompt
    #     (#141). pkcheck asks polkit about the running grimoire, which sits in the writer's
    #     active session, exactly as nmcli's request from the app is judged.
    installed.fail("su - writer -c 'sudo -n true'")
    installed.succeed("su - writer -c 'echo writer-secret-password | sudo -S -p \"\" true'")
    installed.fail("su - writer -c 'echo wrong-password | sudo -S -p \"\" true'")
    installed.succeed("grep -q '^root:!' /etc/shadow")
    grimoire_pid = installed.succeed("pgrep -u writer -x grimoire | head -1").strip()
    for action in ("settings.modify.system", "network-control", "enable-disable-wifi", "wifi.scan"):
        installed.succeed(
            f"${pkgs.polkit.bin}/bin/pkcheck --action-id org.freedesktop.NetworkManager.{action}"
            f" --process {grimoire_pid}")
    # A process outside any session (timesyncd's own system user) does not get it.
    installed.fail(
        "${pkgs.polkit.bin}/bin/pkcheck --action-id org.freedesktop.NetworkManager.settings.modify.system"
        " --process $(pgrep -x systemd-timesyn | head -1)")
    # A test build carries no Google clients: the phone QR option stays hidden (#140; the
    # release build is checked for the file before it is signed).
    installed.fail("test -e /etc/wros/google-client.json")

    # 4b. Backups work on NixOS: an encrypted backup of a book to a local folder restores whole
    #     into a new folder. Moving from rc13 to rc14 is backup, install, restore.
    as_writer = lambda cmd: installed.succeed(f"su - writer -c '{cmd}'")
    as_writer("grimoire wros tutorial-demo /home/writer/demo-book")
    as_writer("grimoire wros backup create /home/writer/backup-repo")
    as_writer("grimoire wros backup snapshot /home/writer/demo-book")
    listed = json.loads(as_writer("grimoire wros backup list"))
    assert listed["configured"] and listed["snapshots"], listed
    snapshot = listed["snapshots"][0]["id"]
    as_writer(f"grimoire wros backup restore {snapshot} /home/writer/restored-book")
    original = as_writer("cd /home/writer/demo-book && find . -type f -not -path \"./.git/*\" -print0 | sort -z | xargs -0 sha256sum")
    restored_root = as_writer("find /home/writer/restored-book -name project.toml -printf %h").strip()
    restored = as_writer(f"cd {restored_root} && find . -type f -not -path \"./.git/*\" -print0 | sort -z | xargs -0 sha256sum")
    manuscript = lambda listing: [l for l in listing.splitlines() if "manuscript/" in l]
    assert manuscript(original) and manuscript(original) == manuscript(restored), (original, restored)

    # 5. Sync start-screen settings to /boot/wros-boot via wros-boot-settings
    theme_toml = 'name = "Candlelight"\naccent = "#d4a373"\ntext = "#f4efe6"\n'
    installed.succeed(
        f"/run/current-system/sw/libexec/wros-boot-settings screen ratatui '{theme_toml}'"
    )
    installed.wait_until_succeeds("test -f /boot/wros-boot/boot-theme.toml")
    # The service writes the theme, then the screen choice: wait for both.
    installed.wait_until_succeeds("test -f /boot/wros-boot/boot-screen")

    # 6. Activate the text-start specialisation ("WrOS (text start)", wros.unlock=text)
    #    and reboot to verify fallback to systemd's plain-text passphrase prompt (B1, B4, T1).
    installed.succeed("/run/current-system/specialisation/text-start/bin/switch-to-configuration boot")
    # Mark this boot as one that never reached login, so GRUB shows its (WrOS-themed) menu for
    # 30 seconds on the way back up: a picture of it for the record, then Enter starts the default.
    installed.succeed("${pkgs.grub2}/bin/grub-editenv /boot/grub/grubenv set wros_boot_pending=1")
    installed.succeed("sync")
    restart(installed)
    time.sleep(8)
    installed.screenshot("grub-menu")
    installed.send_key("ret")

    installed.wait_for_console_text("Please enter passphrase for disk")
    installed.send_chars(colemak_keys("colemak-passphrase") + "\n")
    installed.wait_for_unit("multi-user.target")
    installed.wait_for_unit("greetd.service")
    installed.succeed("grep -q 'wros.unlock=text' /proc/cmdline")
    installed.shutdown()

    # 7. Behind wros.boot.plymouth.enable = true: Plymouth stage-1 prompt unlocks cleanly
    #    (wrong-then-right passphrase), renders WrOS's wording on screen, falls back to the
    #    default palette on a malformed palette, and leaves no credentials in logs or /run.
    with subtest("Plymouth stage-1 unlock works behind its flag with no credential leaks"):
        ply_pass = "plymouth-disk-passphrase"
        wrong_pass = "wrong-disk-passphrase"
        ply_disk = build_encrypted_disk(
            plymouthInstaller,
            keyboard_layout="qwerty",
            luks_passphrase=ply_pass,
            username="writer",
            user_password="writer-secret-password",
            hostname="wros-plymouth",
        )
        prepare_installed_disk(plymouth, ply_disk)
        serial_log = []
        drain_console(plymouth)
        plymouth.start(allow_reboot=True)
        wait_for_plymouth_prompt(plymouth, serial_log=serial_log)
        capture_start_frame(plymouth, "plymouth-unlock", locked=True)
        screen_text = plymouth.get_screen_text()
        print(f"plymouth unlock screen text: {screen_text!r}")

        # Wrong passphrase first: must not echo and must re-prompt cleanly.
        plymouth.send_chars(wrong_pass)
        plymouth.send_key("ret")
        time.sleep(5)
        after_wrong = plymouth.get_screen_text()
        assert wrong_pass not in after_wrong.lower(), "wrong passphrase echoed on screen"
        # Back at the prompt, W is outlined again: a wrong passphrase unlocks nothing (#178).
        capture_start_frame(plymouth, "plymouth-retry", locked=True)

        # Now send the right passphrase and confirm boot reaches greetd.
        plymouth.send_chars(ply_pass)
        plymouth.send_key("ret", delay=0.15)
        capture_start_frame(plymouth, "plymouth-opening", locked=False)
        plymouth.wait_for_unit("multi-user.target", timeout=180)
        plymouth.wait_for_unit("greetd.service", timeout=180)
        serial_log.extend(drain_console(plymouth))
        plymouth.succeed("test ! -e /crypt-ramfs/passphrase")
        plymouth.succeed("grep -q 'accent.r = 0.8392;' /run/plymouth/wros.script")
        plymouth.fail("grep -q '@ACCENT_R@' /run/plymouth/wros.script")
        # The start-up mark's tiles (#178): Grimoire's four, with nothing left unsubstituted.
        plymouth.succeed("grep -qF 'ink[0].r = 0.2902;' /run/plymouth/wros.script")
        plymouth.fail("grep -q '@TILE_' /run/plymouth/wros.script")
        plymouth.succeed("python3 ${./append-test-palette.py} check-no-secrets")
        for secret in (ply_pass, wrong_pass):
            assert not any(secret in line for line in serial_log), "passphrase appeared in serial log"

        # 1. Control check: append a valid non-default palette (#112233 -> accent.r = 0.0667)
        #    to prove the appended initrd archive actually reaches stage 1.
        plymouth.succeed("python3 ${./append-test-palette.py} control && sync")
        serial_log_ctrl = []
        drain_console(plymouth)
        restart(plymouth)
        wait_for_plymouth_prompt(plymouth, serial_log=serial_log_ctrl)
        plymouth.send_chars(ply_pass)
        plymouth.send_key("ret")
        plymouth.wait_for_unit("multi-user.target", timeout=180)
        plymouth.wait_for_unit("greetd.service", timeout=180)
        plymouth.succeed("grep -q 'accent.r = 0.0667;' /run/plymouth/wros.script")

        # 2. Malformed palette appended over the control palette must fall back to defaults (0.8392).
        plymouth.succeed("python3 ${./append-test-palette.py} malformed && sync")
        serial_log2 = []
        drain_console(plymouth)
        restart(plymouth)
        wait_for_plymouth_prompt(plymouth, serial_log=serial_log2)
        plymouth.send_chars(ply_pass)
        plymouth.send_key("ret")
        plymouth.wait_for_unit("multi-user.target", timeout=180)
        plymouth.wait_for_unit("greetd.service", timeout=180)
        serial_log2.extend(drain_console(plymouth))
        plymouth.succeed("grep -q 'accent.r = 0.8392;' /run/plymouth/wros.script")
        plymouth.succeed("python3 ${./append-test-palette.py} check-no-secrets")
        assert not any(ply_pass in line for line in serial_log2), "passphrase appeared in serial log"
        plymouth.shutdown()

    with subtest("Plymouth unlock uses the installed Colemak layout"):
        colemak_pass = "colemak-passphrase"
        colemak_disk = build_encrypted_disk(
            colemakInstaller,
            keyboard_layout="colemak",
            luks_passphrase=colemak_pass,
            hostname="wros-colemak",
        )
        prepare_installed_disk(colemak, colemak_disk)
        colemak.start(allow_reboot=True)
        wait_for_plymouth_prompt(colemak)
        capture_start_frame(colemak, "plymouth-colemak-unlock", locked=True)
        colemak.send_chars(colemak_keys(colemak_pass))
        colemak.send_key("ret")
        colemak.wait_for_unit("greetd.service", timeout=180)
  '';
}
