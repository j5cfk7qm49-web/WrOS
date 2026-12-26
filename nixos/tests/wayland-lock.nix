{ pkgs, lib, version, wrosPackages, installedModule, liveModule, twoOutputs ? false }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = if twoOutputs then "wros-wayland-lock-outputs" else "wros-wayland-lock";
  enableOCR = true;

  nodes = {
    installer = { nodes, ... }: {
      imports = [ (encryptedDisk.mkInstallerNode nodes.wayland.system.build.toplevel) ];
    };
    wayland = encryptedDisk.mkInstalledNode {
      wros.boot.plymouth.enable = true;
      wros.wayland.enable = true;
      boot.kernelParams = lib.optionals twoOutputs [ "video=Virtual-2:1024x768e" ];
      virtualisation.qemu.options = lib.optionals twoOutputs [
        "-vga none"
        "-device virtio-vga,id=wros-display,max_outputs=2,edid=on"
      ];
    };
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}
    ${import ./night-light-vm.nix { inherit pkgs; }}

    import subprocess
    import tempfile

    LOCKER = "pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'"
    TWO_OUTPUTS = ${if twoOutputs then "True" else "False"}
    ASSERT_SUSPEND = "systemd-run --wait --pipe --quiet --collect /run/current-system/sw/libexec/wros-lock assert-suspend"

    def wait_or_dump(machine, label, action):
        try:
            return action()
        except Exception:
            try:
                machine.screenshot(f"wayland-lock-fail-{label}")
            except Exception as shot_err:
                print(f"screenshot failed for {label}: {shot_err}")
            try:
                print(f"=== journalctl -b -n 150 ({label}) ===")
                print(machine.succeed("journalctl -b --no-pager -n 150 || true"))
                print(f"=== pgrep -a -u writer ({label}) ===")
                print(machine.succeed("pgrep -a -u writer || true"))
            except Exception as diag_err:
                print(f"diagnostics failed for {label}: {diag_err}")
            if label in ("focus-after-unlock", "typing-after-unlock"):
                try:
                    print(run_in_sway(machine, "swaymsg -t get_seats"))
                    print(json.dumps([
                        {key: node.get(key) for key in ("id", "type", "app_id", "focused")}
                        for node in sway_nodes(json.loads(run_in_sway(machine, "swaymsg -t get_tree")))
                    ]))
                except Exception as diag_err:
                    print(f"sway focus diagnostics failed: {diag_err}")
            raise

    def writer_sway_env(machine):
        # sway sets WAYLAND_DISPLAY and SWAYSOCK for its children after it starts, so its own
        # /proc environ never has them. Grimoire, which sway starts, does.
        child_pid = machine.succeed("pgrep -u writer -x grimoire | head -1").strip()
        env_raw = machine.succeed(f"tr '\\0' '\\n' < /proc/{child_pid}/environ")
        wayland_display = ""
        swaysock = ""
        for line in env_raw.splitlines():
            if line.startswith("WAYLAND_DISPLAY="):
                wayland_display = line.split("=", 1)[1]
            elif line.startswith("SWAYSOCK="):
                swaysock = line.split("=", 1)[1]
        assert wayland_display, "WAYLAND_DISPLAY missing from the session environment"
        assert swaysock, "SWAYSOCK missing from the session environment"
        return wayland_display, swaysock

    def run_in_sway(machine, command):
        wayland_display, swaysock = writer_sway_env(machine)
        inner = (
            f"XDG_RUNTIME_DIR=/run/user/1000 WROS_SWAY_SESSION=1 "
            f"WAYLAND_DISPLAY={shlex.quote(wayland_display)} "
            f"SWAYSOCK={shlex.quote(swaysock)} "
            f"{command}"
        )
        return machine.succeed(f"su -s /bin/sh writer -c {shlex.quote(inner)}")

    def sway_nodes(node):
        yield node
        for child in node.get("nodes", []) + node.get("floating_nodes", []):
            yield from sway_nodes(child)

    def assert_writing_focus(machine):
        seat = next(seat for seat in json.loads(run_in_sway(machine, "swaymsg -t get_seats"))
                    if seat["name"] == "seat0")
        tree = json.loads(run_in_sway(machine, "swaymsg -t get_tree"))
        assert any(node["id"] == seat["focus"] and node.get("app_id") == "wros.grimoire"
                   for node in sway_nodes(tree)), f"seat0 focus {seat['focus']} is outside Grimoire"

    def click_file_menu(machine):
        # ViewTiles reserves a leading space, two cells for each of four tiles, and
        # a divider. TopBar starts File there, with a space before its label.
        cell_width, cell_height = 8, 16
        file_start = 1 + 4 * 2 + 1
        file_column = file_start + 1 + len("File") // 2
        x = file_column * cell_width + cell_width // 2
        y = cell_height // 2
        run_in_sway(machine, f"swaymsg 'seat seat0 cursor set {x} {y}; seat seat0 cursor press button1; seat seat0 cursor release button1'")

        # Full-screen OCR can drop the dropdown against the rest of the desk. Read
        # its first few unselected rows directly below the title.
        crop = f"{30 * cell_width}x{4 * cell_height}+{file_start * cell_width}+{2 * cell_height}"
        with tempfile.TemporaryDirectory() as tmp:
            frame = Path(tmp) / "file-menu.ppm"
            for _ in range(5):
                time.sleep(0.2)
                machine.send_monitor_command(f"screendump {frame}")
                menu = subprocess.check_output([
                    "magick", str(frame), "-crop", crop, "+repage", "-scale", "300%", "ppm:-",
                ])
                text = subprocess.check_output(
                    ["tesseract", "stdin", "stdout", "--psm", "6"], input=menu,
                ).decode()
                if "open another project" in " ".join(text.lower().split()):
                    return
        raise AssertionError(f"File menu did not open: {text!r}")

    def wait_for_form(machine, pid):
        machine.wait_until_succeeds(
            f"journalctl -b _PID={pid} --grep 'first form committed' && "
            f"journalctl -b _PID={pid} --grep 'compositor locked'", timeout=15,
        )

    def wait_for_replacement_unlock(machine, pid):
        journal = f"journalctl -b --no-pager -o cat _PID={pid}"
        deadline = time.monotonic() + 20
        while True:
            lines = machine.succeed(journal)
            if "password rejected" in lines or "attempt failed" in lines:
                raise AssertionError(f"replacement locker {pid} failed to unlock:\n{lines}")
            if "compositor confirmed unlock" in lines and machine.execute(LOCKER)[0] == 1:
                return
            if time.monotonic() >= deadline:
                raise AssertionError(f"replacement locker {pid} did not confirm unlock:\n{lines}")
            time.sleep(0.2)

    def click_through_lock(machine):
        run_in_sway(machine, "swaymsg 'seat seat0 cursor set 100 8; seat seat0 cursor press button1; seat seat0 cursor release button1'")

    def scanout(machine, path, head=None):
        suffix = f" wros-display {head or 0}" if TWO_OUTPUTS else ""
        machine.send_monitor_command(f"screendump {path}{suffix}")
        return path

    def rgb(frame, crop):
        return subprocess.check_output([
            "magick", str(frame), "-crop", crop, "+repage", "-depth", "8", "rgb:-",
        ])

    def ocr(frame, crop, psm, scale=1):
        pixels = subprocess.check_output([
            "magick", str(frame), "-crop", crop, "+repage", "-scale", f"{300 / scale:g}%", "ppm:-",
        ])
        return subprocess.check_output(["tesseract", "stdin", "stdout", "--psm", str(psm)], input=pixels).decode().strip()

    def output_scale(machine, head):
        outputs = json.loads(run_in_sway(machine, "swaymsg -t get_outputs"))
        # The virtio-vga scanouts are ordered like sway's Virtual-1 and Virtual-2.
        outputs = sorted((o for o in outputs if not o.get("non_desktop")), key=lambda o: o["name"])
        # A disabled output has no scale: its scanout is blank, so measure it at 1.
        scale = outputs[head or 0].get("scale") or 1
        assert scale >= 1 and scale == int(scale), f"expected integer scale on scanout {head}: {outputs}"
        return int(scale)

    def lock_grid(frame, cell_w, cell_h):
        width, height = map(int, subprocess.check_output([
            "magick", str(frame), "-format", "%w %h", "info:",
        ]).split())
        return width // cell_w, height // cell_h

    def logo_size(cols, rows):
        # render_header reserves 14 rows for the form. The header is as high as the full or the
        # compact logo where that fits, with the tiles in it: large, or small if only those
        # leave room for the clock.
        available = rows - 14
        height = 17 if cols >= 35 and available >= 17 else 11 if cols >= 19 and available >= 11 else 1
        clock = available >= 9 and cols >= 11 + 3 + 40
        tiles = 11 if clock and cols < 24 + 3 + 40 else 24
        return tiles, max(height, min(9 if clock else 4, available))

    def matches_glyph(frame, x, y, scale, expected):
        width, height = 8 * scale, 16 * scale
        pixels = rgb(frame, f"{width}x{height}+{x}+{y}")
        return [pixels[i:i + 3] != pixels[:3] for i in range(0, len(pixels), 3)] == [
            expected[row // scale * 8 + col // scale]
            for row in range(height) for col in range(width)
        ]

    def regular_glyph(hex_rows):
        return [
            bool(ink & (128 >> bit))
            for ink in bytes.fromhex(hex_rows) for bit in range(8)
        ]

    def bold_glyph(hex_rows):
        return [
            bool((ink | ink >> 1) & (128 >> bit))
            for ink in bytes.fromhex(hex_rows) for bit in range(8)
        ]

    # Unifont 18.0.02 glyphs for "WrOS · Locked", with the lock renderer's one-pixel bold expansion.
    TITLE_GLYPHS = [
        ("W", bold_glyph("00000000424242425A5A666642420000")),
        ("r", bold_glyph("0000000000005C624240404040400000")),
        ("O", bold_glyph("000000003C42424242424242423C0000")),
        ("S", bold_glyph("000000003C424240300C0242423C0000")),
        (" ", bold_glyph("00000000000000000000000000000000")),
        ("·", bold_glyph("00000000000000001818000000000000")),
        (" ", bold_glyph("00000000000000000000000000000000")),
        ("L", bold_glyph("000000004040404040404040407E0000")),
        ("o", bold_glyph("0000000000003C4242424242423C0000")),
        ("c", bold_glyph("0000000000003C4240404040423C0000")),
        ("k", bold_glyph("00000040404044485060504844420000")),
        ("e", bold_glyph("0000000000003C42427E4040423C0000")),
        ("d", bold_glyph("0000000202023A4642424242463A0000")),
    ]
    # Unifont 18.0.02 regular-weight glyphs for the password box title " Password ".
    PASSWORD_GLYPHS = [
        ("P", regular_glyph("000000007C4242427C40404040400000")),
        ("a", regular_glyph("0000000000003C42023E4242463A0000")),
        ("s", regular_glyph("0000000000003C4240300C02423C0000")),
        ("s", regular_glyph("0000000000003C4240300C02423C0000")),
        ("w", regular_glyph("00000000000041494949494949360000")),
        ("o", regular_glyph("0000000000003C4242424242423C0000")),
        ("r", regular_glyph("0000000000005C624240404040400000")),
        ("d", regular_glyph("0000000202023A4642424242463A0000")),
    ]
    W_GLYPH = TITLE_GLYPHS[0][1]

    def edit_distance(a, b):
        prev = list(range(len(b) + 1))
        for i, ca in enumerate(a, 1):
            curr = [i]
            for j, cb in enumerate(b, 1):
                curr.append(min(prev[j] + 1, curr[j - 1] + 1, prev[j - 1] + (ca != cb)))
            prev = curr
        return prev[-1]

    def check_look(machine, head=None):
        scale = output_scale(machine, head)
        cell_w, cell_h = 8 * scale, 16 * scale
        with tempfile.TemporaryDirectory() as tmp:
            frame = Path(tmp) / "lock.ppm"
            for _ in range(10):
                scanout(machine, frame, head)
                cols, rows = lock_grid(frame, cell_w, cell_h)
                logo_cols, header_rows = logo_size(cols, rows)
                title_x, title_y = 2 * cell_w, header_rows * cell_h
                if matches_glyph(frame, title_x, title_y, scale, W_GLYPH):
                    break
                time.sleep(0.2)
            else:
                subprocess.run([
                    "magick", str(frame), str(machine.out_dir / f"wayland-lock-fail-scanout-{head}.png"),
                ], check=False)
                print(run_in_sway(machine, "swaymsg -t get_outputs"))
                raise AssertionError(
                    f"lock title did not start with the Unifont W on scanout {head}, "
                    f"{cols}x{rows} cells at scale {scale}, title at ({title_x}, {title_y})"
                )
            for col, (ch, expected) in enumerate(TITLE_GLYPHS):
                assert matches_glyph(frame, title_x + col * cell_w, title_y, scale, expected), (
                    f"lock title cell {col} ({ch!r}) did not match Unifont glyph"
                )
            title_crop = f"{(len(TITLE_GLYPHS) + 1) * cell_w}x{cell_h}+{title_x}+{title_y}"
            title = ocr(frame, title_crop, 13, scale)
            # Tesseract at 3x --psm 13 can confuse bold Unifont W->H and O->o (e.g. "HroS - Locked")
            # and substitute or drop the middle dot. Pair exact "Locked" + edit distance <= 2 on
            # the collapsed title with the 13-cell Unifont glyph check above.
            assert "locked" in title.lower(), f"lock title OCR missing 'locked': {title!r}"
            compact = re.sub(r"[\s\-·.]+", "", title)
            assert edit_distance(compact, "WrOSLocked") <= 2, f"lock title OCR too far from 'WrOSLocked': {title!r}"
            # render_header puts the 40x9 clock three columns to the logo's right if both fit.
            has_clock = cols >= logo_cols + 3 + 40 and header_rows >= 9
            header_cols = logo_cols + (3 + 40 if has_clock else 0)
            logo_x = (cols - header_cols) // 2 * cell_w
            crops = [f"{logo_cols * cell_w}x{title_y}+{logo_x}+0"]
            if has_clock:
                clock_x = logo_x + (logo_cols + 3) * cell_w
                crops.append(f"{40 * cell_w}x{title_y}+{clock_x}+0")
            for crop in crops:
                colors = rgb(frame, crop)
                assert any(colors[i:i + 3] != colors[:3] for i in range(0, len(colors), 3)), f"header region empty: {crop}"
            accent = bytes.fromhex("d6ad60")
            title_pixels = rgb(frame, title_crop)
            assert any(title_pixels[i:i + 3] == accent for i in range(0, len(title_pixels), 3)), "theme accent missing in title"
            # Form::render centres a box at most 48 cells wide, eight rows below the panel title.
            field_x = ((cols - min(cols - 2, 48)) // 2) * cell_w
            field_y = title_y + 8 * cell_h
            for col, (ch, expected) in enumerate(PASSWORD_GLYPHS):
                assert matches_glyph(frame, field_x + (2 + col) * cell_w, field_y, scale, expected), (
                    f"password label cell {col} ({ch!r}) did not match Unifont glyph"
                )
            pw_ocr = ocr(frame, f"{10 * cell_w}x{cell_h}+{field_x + cell_w}+{field_y}", 7, scale)
            print(f"password label OCR (informational): {pw_ocr!r}")

    def qemu_inactive_frame(pixels, width, height):
        # QEMU draws "Display output is not active." near the centre of an inactive scanout.
        left, right = (width // 2 - 128) * 3, (width // 2 + 128) * 3
        top, bottom = height // 2 - 16, height // 2 + 16
        if left < 0 or top < 0:
            return False
        stride = width * 3
        message_colours = set()
        for y in range(height):
            row = pixels[y * stride:(y + 1) * stride]
            if top <= y < bottom:
                if any(row[:left]) or any(row[right:]):
                    return False
                message = row[left:right]
                message_colours.update(zip(message[::3], message[1::3], message[2::3]))
            elif any(row):
                return False
        return message_colours == {(0, 0, 0), (170, 170, 170)}

    def covered_frame(frame, scale, *, allow_inactive=False):
        with frame.open("rb") as ppm:
            assert ppm.readline() == b"P6\n"
            width, height = map(int, ppm.readline().split())
            assert ppm.readline() == b"255\n"
            pixels = bytearray(ppm.read())
        assert len(pixels) == width * height * 3
        if allow_inactive and qemu_inactive_frame(pixels, width, height):
            return True
        stride = width * 3
        # The top-left pixel is outside the cursor mask. Sway uses solid red
        # while the lock is active but no lock client is connected.
        sway_red = b"\xff\x00\x00"
        fallback = sway_red if pixels[:3] == sway_red else bytes(3)
        # click_through_lock parks the cursor at (100, 8). Mask its small bounding box.
        cursor_left, cursor_right = min(width, 96), min(width, 144)
        cursor_fill = fallback * (cursor_right - cursor_left)
        for y in range(min(height, 40)):
            start = y * stride + cursor_left * 3
            pixels[start:start + len(cursor_fill)] = cursor_fill
        if fallback == sway_red:
            return pixels == sway_red * (width * height)
        if not any(pixels):
            return True

        cell_w, cell_h = 8 * scale, 16 * scale
        cols, rows = width // cell_w, height // cell_h
        logo_cols, header_rows = logo_size(cols, rows)
        header_cols = logo_cols + 43 if cols >= logo_cols + 43 and header_rows >= 9 else logo_cols
        header_x = (cols - header_cols) // 2
        field_cols = min(cols - 2, 48)
        field_x = (cols - field_cols) // 2

        # Check every pixel of the rendered frame. The default theme provides the
        # ink colours and the remaining raster is black outside the lock widgets.
        ink = {(0, 0, 0), (255, 255, 255), (108, 108, 122), (222, 220, 212),
               (70, 70, 84), (214, 173, 96), (75, 63, 44)}
        # wros_shell::tile_colours for that theme. Only the logo has them.
        tiles = {(74, 118, 248), (74, 248, 99), (248, 186, 74), (248, 74, 132)}
        form = header_rows * cell_h * stride
        for part, colours in ((pixels[:form], ink | tiles), (pixels[form:], ink)):
            if not set(zip(part[::3], part[1::3], part[2::3])) <= colours:
                return False
        for y in range(height):
            row = pixels[y * stride:(y + 1) * stride]
            cell_y = y // cell_h
            if cell_y < header_rows:
                regions = [(header_x, header_x + header_cols)]
            elif cell_y == header_rows or rows - 3 <= cell_y < rows:
                regions = [(0, cols)]
            elif cell_y < rows:
                regions = [(0, 1), (cols - 1, cols)]
                if header_rows + 4 <= cell_y < header_rows + 7 or header_rows + 8 <= cell_y < header_rows + 11:
                    regions.insert(1, (field_x, field_x + field_cols))
            else:
                regions = []
            end = 0
            for left, right in regions:
                if any(row[end:left * cell_w * 3]):
                    return False
                end = right * cell_w * 3
            if any(row[end:]):
                return False

        def cell_has_ink(x, y):
            start = y * cell_h * stride + x * cell_w * 3
            return any(any(pixels[i:i + cell_w * 3]) for i in range(start, start + cell_h * stride, stride))

        # A cropped lock can have the right colours and title. Require the lock
        # panel border at both sides and across the bottom of the scanout too.
        return (all(cell_has_ink(x, rows - 1) for x in range(cols))
                and all(cell_has_ink(x, y) for x in (0, cols - 1) for y in range(header_rows, rows))
                and all(matches_glyph(frame, (2 + col) * cell_w, header_rows * cell_h, scale, glyph)
                        for col, (_, glyph) in enumerate(TITLE_GLYPHS)))

    def check_cover(machine, head=None, frame=None, scale=None, *, allow_inactive=False):
        if frame is None:
            scale = output_scale(machine, head)
            with tempfile.TemporaryDirectory() as tmp:
                check_cover(machine, head, scanout(machine, Path(tmp) / "cover.ppm", head), scale,
                            allow_inactive=allow_inactive)
            return
        if not covered_frame(frame, scale, allow_inactive=allow_inactive):
            artifact = machine.out_dir / f"wayland-lock-fail-cover-{head or 0}.png"
            # Like the VM driver's screenshot method, use its PNG-capable converter.
            artifact.write_bytes(subprocess.check_output(["pnmtopng", str(frame)]))
            raise AssertionError(f"scanout {head or 0} shows neither a solid fallback cover nor the lock form")

    def probe_logind_cycle(machine, pid, fail, submit_during_sleep=True, *, allow_inactive=False):
        # Keep the real ExecStartPre and substitute only the sleep payload. This
        # observes the root challenge and gives deterministic time to inject input.
        override_dir = "/run/systemd/system/systemd-suspend.service.d"
        override = f"{override_dir}/99-test-cycle.conf"
        marker = "/run/wros-tested-sleep"
        release = "/run/wros-release-tested-sleep"
        payload = (f'touch {marker}; timeout 20 /bin/sh -c "until test -f {release}; do sleep 0.1; done"'
                   f" || exit 125; exit {int(fail)}")
        config = f"[Service]\nExecStart=\nExecStart=/bin/sh -c '{payload}'\n"
        preparing = ("busctl get-property org.freedesktop.login1 /org/freedesktop/login1 "
                     "org.freedesktop.login1.Manager PreparingForSleep")
        machine.succeed(
            f"rm -f {marker} {release}; mkdir -p {override_dir}; "
            f"printf %s {shlex.quote(config)} > {override}; systemctl daemon-reload"
        )
        try:
            machine.send_chars("partial-entry")
            machine.succeed("systemctl suspend")
            machine.wait_until_succeeds(f"test -f {marker}", timeout=15)
            if submit_during_sleep:
                cursor = machine.succeed(
                    "journalctl -b -n 1 -o cat --show-cursor | sed -n 's/^-- cursor: //p'"
                ).strip()
                assert cursor, "could not mark the journal before Enter"
                assert machine.succeed(preparing).strip() == "b true"
                machine.send_key("ret")
                assert machine.succeed(preparing).strip() == "b true"
            machine.succeed(f"touch {release}")
            machine.wait_until_succeeds(
                f"{preparing} | grep -Fx 'b false' >/dev/null", timeout=15,
            )
            if submit_during_sleep:
                lines = machine.succeed(
                    f"journalctl --sync && journalctl -b -o cat _PID={pid} --after-cursor={shlex.quote(cursor)}"
                )
                assert "checking password" not in lines, f"Enter during sleep started PAM: {lines}"
            assert machine.succeed(LOCKER + " -o").strip() == pid
            check_cover(machine, allow_inactive=allow_inactive)
        finally:
            machine.succeed(
                f"touch {release}; rm -f {override}; systemctl daemon-reload; "
                "systemctl reset-failed systemd-suspend.service || true"
            )

    def start_manual_lock(machine):
        pid = machine.succeed("pgrep -u writer -x grimoire").strip()
        for _ in range(10):
            cursor = machine.succeed(
                "journalctl -b -n 1 -o cat --show-cursor | sed -n 's/^-- cursor: //p'"
            ).strip()
            assert cursor, "could not mark the journal before requesting lock"
            machine.send_key("ctrl-k")
            time.sleep(0.5)
            machine.send_chars("lock")
            time.sleep(0.5)
            machine.send_key("ret")
            request = machine.wait_until_succeeds(
                f"journalctl -b _PID={pid} --after-cursor={shlex.quote(cursor)} -o cat "
                "--grep 'wros-lock: request_console_lock entered' | grep 'request_console_lock entered'",
                timeout=5,
            )
            if "live=false, available=true, busy=true," not in request:
                return machine.wait_until_succeeds(LOCKER + " -o", timeout=15).strip()

            # The progress row shows the refusal. Verify it before trying the shortcut again.
            with tempfile.TemporaryDirectory() as tmp:
                frame = Path(tmp) / "lock-waiting.ppm"
                for _ in range(5):
                    scanout(machine, frame)
                    cols, rows = lock_grid(frame, 8, 16)
                    notice = ocr(frame, f"{cols * 8}x16+0+{(rows - 1) * 16}", 7)
                    words = " ".join(re.findall(r"[a-z]+", notice.lower()))
                    if "lock waiting a system request is pending" in words:
                        break
                    time.sleep(0.2)
                else:
                    raise AssertionError(f"expected the system-request lock notice, read {notice!r}")
            time.sleep(2)
        raise AssertionError("Grimoire was still busy after 10 manual lock attempts")

    with subtest("Boot into kiosk sway writing session and verify lock and idle plumbing"):
        disk_img = build_encrypted_disk(
            installer,
            keyboard_layout="qwerty",
            luks_passphrase="lock-disk-passphrase",
            username="writer",
            user_password="writer-secret-password",
            hostname="wros-lock-wl",
        )
        prepare_installed_disk(wayland, disk_img)
        drain_console(wayland)
        wayland.start(allow_reboot=True)
        wait_for_plymouth_prompt(wayland)
        wayland.send_chars("lock-disk-passphrase")
        wayland.send_key("ret")

        wayland.wait_for_unit("multi-user.target", timeout=180)
        wayland.wait_for_unit("greetd.service", timeout=180)
        wait_or_dump(wayland, "greeter", lambda: wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60))
        enable_night_light_trace(wayland, constant_warmth=3300)
        time.sleep(2)

        wayland.send_chars("writer")
        wayland.send_key("ret")
        time.sleep(1)
        wayland.send_chars("writer-secret-password")
        wayland.send_key("ret")

        wait_or_dump(wayland, "sway", lambda: wayland.wait_until_succeeds("pgrep -u writer -x sway", timeout=120))
        wait_or_dump(wayland, "grimoire", lambda: wayland.wait_until_succeeds("pgrep -u writer -x grimoire", timeout=120))
        wait_or_dump(wayland, "ready", lambda: wayland.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=60))
        wait_or_dump(wayland, "swayidle", lambda: wayland.wait_until_succeeds("pgrep -u writer -x swayidle", timeout=30))
        gamma_before_lock = gamma_owner(wayland)
        assert gamma_before_lock, "expected one live sunsetr before locking"

        # Verify every Wayland lock_available precondition visible in the VM.
        grimoire_pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
        grimoire_env = wayland.succeed(f"tr '\\0' '\\n' < /proc/{grimoire_pid}/environ")
        assert "WROS_OS=1" in grimoire_env.splitlines(), grimoire_env
        assert "WROS_SESSION=wayland" in grimoire_env.splitlines(), grimoire_env
        assert any(line.startswith("WAYLAND_DISPLAY=") and line.split("=", 1)[1] for line in grimoire_env.splitlines()), grimoire_env
        wayland.succeed("test -x /run/current-system/sw/libexec/wros-session-lock")
        wayland.fail("test -e /etc/wros/VM-DEMO-ONLY")
        wayland.fail("test -e /run/wros-live/session.json")

        # Wait for first-boot theme sync and the startup splash. Other system
        # requests may still be running when start_manual_lock sends Ctrl-K.
        wait_or_dump(
            wayland,
            "boot-theme-sync",
            lambda: wayland.wait_until_succeeds(
                "test -f /etc/wros/boot-theme.toml && ! pgrep -f '[w]ros-boot-settings'",
                timeout=60,
            ),
        )
        time.sleep(2)

        pam = wayland.succeed("cat /etc/pam.d/wros-wayland-locker")
        assert "pam_succeed_if.so" in pam and "common-auth" in pam, pam
        writing_conf = wayland.succeed("cat /etc/wros/sway-writing.conf")
        assert "swayidle -w -C /etc/wros/swayidle-writing.conf" in writing_conf, writing_conf
        idle_conf = wayland.succeed("cat /etc/wros/swayidle-writing.conf")
        for expected in ("timeout 300", "output * power off", "wros-outputs-on", "timeout 600", "before-sleep", "after-resume", "wros-session-lock --suspend"):
            assert expected in idle_conf, (expected, idle_conf)
        timeout_600_lines = [line for line in idle_conf.splitlines() if line.strip().startswith("timeout 600")]
        assert timeout_600_lines and "--suspend" not in timeout_600_lines[0], idle_conf
        # swayidle -w blocks on every command: the idle lock must go through sway, or swayidle
        # cannot run resume while the screen is locked.
        assert "swaymsg exec" in timeout_600_lines[0], idle_conf
        wayland.succeed("grep -q 'IdleAction=ignore' /etc/systemd/logind.conf /etc/systemd/logind.conf.d/*.conf 2>/dev/null")

        # Missing wros-wayland-locker must refuse both assert-suspend and systemd-suspend.service.
        wayland.fail(ASSERT_SUSPEND)
        wayland.fail("systemctl start systemd-suspend.service")

    if TWO_OUTPUTS:
        with subtest("Cover both scanouts through enable, reconfigure, and replacement"):
            outputs = json.loads(run_in_sway(wayland, "swaymsg -t get_outputs"))
            connected = sorted(o["name"] for o in outputs if not o.get("non_desktop"))
            assert len(connected) == 2, outputs
            first, second = connected
            run_in_sway(wayland, f"swaymsg 'output {second} disable'")
            # Standard XKB Colemak maps the physical Caps Lock key to Backspace.
            run_in_sway(wayland, "swaymsg 'input type:keyboard xkb_variant colemak; input type:keyboard xkb_options caps:capslock'")
            run_in_sway(wayland, "swaymsg exec /run/current-system/sw/libexec/wros-session-lock")
            pid = wayland.wait_until_succeeds(LOCKER + " -o", timeout=15).strip()
            wait_for_form(wayland, pid)
            click_through_lock(wayland)
            check_look(wayland, 0)
            run_in_sway(wayland, f"swaymsg 'output {second} enable'")
            check_cover(wayland, 1)
            check_look(wayland, 1)
            run_in_sway(wayland, f"swaymsg 'output {second} disable; output {second} enable'")
            run_in_sway(wayland, f"swaymsg 'output {second} scale 2'")
            check_look(wayland, 1)
            run_in_sway(wayland, f"swaymsg 'output {second} scale 1'")
            run_in_sway(wayland, f"swaymsg 'output {second} power off; output {second} power on'")
            check_look(wayland, 1)
            scales = [output_scale(wayland, head) for head in (0, 1)]
            with tempfile.TemporaryDirectory() as tmp:
                started = time.monotonic()
                wayland.succeed(f"kill -KILL {pid}")
                frames = [scanout(wayland, Path(tmp) / f"restart-{head}.ppm", head) for head in (0, 1)]
                elapsed = time.monotonic() - started
                assert elapsed < 0.3, f"scanout captures took {elapsed:.3f}s, outside the locker retry gap"
                for head, frame in enumerate(frames):
                    check_cover(wayland, head, frame, scales[head])
            wayland.wait_until_succeeds(
                f"replacement=$({LOCKER} -o); test -n \"$replacement\" && test \"$replacement\" != {pid}",
                timeout=15,
            )
            replacement = wayland.succeed(LOCKER + " -o").strip()
            wait_for_form(wayland, replacement)
            check_look(wayland, 0)
            check_look(wayland, 1)
            run_in_sway(wayland, f"swaymsg 'focus output {second}'")
            wayland.send_key("caps_lock")
            with tempfile.TemporaryDirectory() as tmp:
                frame = Path(tmp) / "colemak.ppm"
                deadline = time.monotonic() + 10
                while True:
                    scanout(wayland, frame, 1)
                    _, rows = lock_grid(frame, 8, 16)
                    status = ocr(frame, f"480x16+8+{(rows - 3) * 16}", 7)
                    if "Colemak" in status and "Caps Lock" in status:
                        break
                    if time.monotonic() >= deadline:
                        subprocess.run([
                            "magick", str(frame), str(wayland.out_dir / "wayland-lock-fail-caps-lock.png"),
                        ], check=False)
                        raise AssertionError(f"lock status on scanout 1 did not show Colemak and Caps Lock: {status!r}")
                    time.sleep(0.2)
            # Shift reverses Caps Lock while these physical keys produce Colemak letters.
            wayland.send_chars(colemak_keys("writer-secret-password".upper()) + "\n")
            wait_for_replacement_unlock(wayland, replacement)
            wayland.send_key("caps_lock")
            run_in_sway(wayland, "swaymsg 'input type:keyboard xkb_variant \"\"; input type:keyboard xkb_options \"\"'")
            run_in_sway(wayland, f"swaymsg 'focus output {first}; output {second} disable'")

    with subtest("Grimoire locks with its theme, blocks input, rejects wrong password and unlocks on right password"):
        grimoire_pid = wayland.succeed("pgrep -u writer -x grimoire | head -1").strip()
        # Display changes in the outputs case restart night light. Take the baseline once one
        # sunsetr has stayed up for two seconds, so the check below covers only the lock.
        wayland.wait_until_succeeds(
            "a=$(pgrep -x sunsetr); sleep 2; b=$(pgrep -x sunsetr); "
            "test -n \"$a\" && test \"$a\" = \"$b\" && test $(echo \"$a\" | wc -l) -eq 1",
            timeout=30,
        )
        gamma_before_lock = gamma_owner(wayland)
        assert gamma_before_lock, "expected one live sunsetr before locking"

        # Use the same writable scene for the click before locking and after unlocking.
        wayland.send_key("ctrl-k")
        time.sleep(0.5)
        wayland.send_chars("Scene One")
        time.sleep(0.5)
        wayland.send_key("ret")
        wait_or_dump(wayland, "click-before-lock", lambda: click_file_menu(wayland))
        wayland.send_key("esc")
        wayland.send_chars("BEFORELOCKMARKER")
        wait_or_dump(wayland, "typing-before-lock", lambda: wayland.wait_until_succeeds(
            "grep -rF 'BEFORELOCKMARKER' /home/writer/Documents/Grimoire/manuscript", timeout=15,
        ))

        locker_pid = wait_or_dump(wayland, "wros-wayland-locker-first", lambda: start_manual_lock(wayland))
        gamma_locked = gamma_owner(wayland)
        assert gamma_locked == gamma_before_lock, f"sunsetr changed during lock: {gamma_before_lock} -> {gamma_locked}"
        wayland.fail(ASSERT_SUSPEND)

        wait_for_form(wayland, locker_pid)
        wayland.screenshot("wayland-lock-active")
        check_look(wayland)
        click_through_lock(wayland)
        wayland.send_key("esc")

        # Wrong password must keep wros-wayland-locker active and never leak into Grimoire.
        wayland.send_chars("LEAKED_WHILE_LOCKED_wrongpass\n")
        wayland.wait_until_succeeds(f"journalctl -b _PID={locker_pid} --grep 'password rejected'", timeout=10)
        assert wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip() == locker_pid
        wayland.fail("grep -rn 'LEAKED_WHILE_LOCKED' /home/writer")

        # Change sway's remembered focus without changing the lock surface on this output.
        # Grimoire must get the keyboard back even when sway has an empty workspace to restore.
        run_in_sway(wayland, "swaymsg workspace wros-lock-empty")
        workspaces = json.loads(run_in_sway(wayland, "swaymsg -t get_workspaces"))
        assert any(ws["name"] == "wros-lock-empty" and ws["focused"] for ws in workspaces), workspaces

        # Right password unlocks and returns to the same Grimoire process.
        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "wros-wayland-locker-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=30))
        wait_or_dump(wayland, "locker-exit", lambda: wayland.wait_until_fails("pgrep -u writer -f '/libexec/wros-session-lock( |$)'", timeout=30))
        assert wayland.succeed("pgrep -u writer -x grimoire | head -1").strip() == grimoire_pid

        wayland.send_chars("AFTERUNLOCKMARKER")
        wait_or_dump(wayland, "focus-after-unlock", lambda: assert_writing_focus(wayland))
        wait_or_dump(wayland, "typing-after-unlock", lambda: wayland.wait_until_succeeds(
            "grep -rF 'AFTERUNLOCKMARKER' /home/writer/Documents/Grimoire/manuscript", timeout=15,
        ))
        wayland.fail("grep -rE 'writer-secret-password|LEAKED_WHILE_LOCKED' /home/writer/Documents/Grimoire/manuscript")

        wait_or_dump(wayland, "click-after-unlock", lambda: click_file_menu(wayland))
        wayland.send_key("esc")
        gamma_unlocked = gamma_owner(wayland)
        assert gamma_unlocked == gamma_before_lock, f"sunsetr changed during unlock: {gamma_before_lock} -> {gamma_unlocked}"
        wayland.fail(ASSERT_SUSPEND)

    with subtest("Killing wros-wayland-locker restarts it under supervision without unlocking"):
        time.sleep(2)
        wayland.send_key("ctrl-k")
        time.sleep(1)
        wayland.send_chars("lock")
        time.sleep(1)
        wayland.send_key("ret")

        wait_or_dump(wayland, "wros-wayland-locker-kill-start", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=30))
        first_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip()
        wait_for_form(wayland, first_pid)
        wayland.send_chars("LEAKED_BEFORE_CRASH\n")
        wayland.wait_until_succeeds(f"journalctl -b _PID={first_pid} --grep 'checking password'", timeout=10)
        click_through_lock(wayland)
        wayland.succeed(f"kill -KILL {first_pid}")
        check_cover(wayland)
        wayland.send_chars("LEAKED_DURING_RESTART")
        check_cover(wayland)

        # wros-session-lock restarts wros-wayland-locker while sway holds the session locked.
        wait_or_dump(
            wayland,
            "wros-wayland-locker-restart",
            lambda: wayland.wait_until_succeeds(
                f"pid=$(pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o); test -n \"$pid\" && test \"$pid\" != {first_pid}",
                timeout=30,
            ),
        )
        restarted = wayland.succeed(LOCKER + " -o").strip()
        wait_for_form(wayland, restarted)
        click_through_lock(wayland)
        wayland.send_key("esc")
        wayland.fail(ASSERT_SUSPEND)

        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "wros-wayland-locker-restart-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=30))
        wayland.fail("grep -rF 'LEAKED_' /home/writer/Documents/Grimoire/manuscript")

    with subtest("wros-session-lock --suspend is idempotent and session stays locked after wake"):
        def outputs_power(machine):
            outs = json.loads(run_in_sway(machine, "swaymsg -t get_outputs"))
            return [o.get("power", o.get("dpms")) for o in outs if o.get("active", True)]

        def wait_outputs_power(machine, want, label, timeout=10):
            seen = None
            for _ in range(timeout * 2):
                seen = outputs_power(machine)
                if seen and all(p is want for p in seen):
                    return
                time.sleep(0.5)
            machine.screenshot(f"outputs-{label}")
            raise Exception(f"outputs never reached power={want} ({label}): {seen}")

        # wros-lock only trusts a wros-wayland-locker in the same logind session as sway, so start the
        # locker from inside sway (as swayidle's before-sleep does), not from su.
        run_in_sway(wayland, "swaymsg exec '/run/current-system/sw/libexec/wros-session-lock --suspend'")
        wait_or_dump(wayland, "wros-wayland-locker-suspend", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=15))
        lock_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip()
        pids_before = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'").splitlines())
        wayland.fail(ASSERT_SUSPEND)

        # Second --suspend call (as swayidle before-sleep fires) must be a harmless no-op.
        run_in_sway(wayland, "/run/current-system/sw/libexec/wros-session-lock --suspend </dev/null >/dev/null 2>&1")
        pids_after = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'").splitlines())
        assert lock_pid in pids_after and pids_after == pids_before, (
            f"expected unchanged wros-wayland-locker {lock_pid} ({pids_before}), got {pids_after}"
        )
        wayland.fail(ASSERT_SUSPEND)

        probe_logind_cycle(wayland, lock_pid, fail=False)
        probe_logind_cycle(wayland, lock_pid, fail=True)
        # A real suspend and resume, on one output only. With QEMU's two-head virtio-vga the guest
        # restores its scanout (kernel CRTC active with a new framebuffer) but QEMU keeps showing
        # the boot console on head 0, so the later cover checks would read a stale screen
        # (ci/vm-lockprobe2). The one-output test covers suspend; HARDWARE_CHECKLIST step 8 covers
        # sleep and wake with two displays.
        if not TWO_OUTPUTS and wayland.execute("grep -w mem /sys/power/state >/dev/null && test -w /sys/class/rtc/rtc0/wakealarm")[0] == 0:
            wayland.succeed("rtcwake -m no -s 8 && systemctl suspend")
            wayland.wait_until_succeeds("journalctl -b -k --grep 'PM: suspend exit'", timeout=30)
            assert wayland.succeed(LOCKER + " -o").strip() == lock_pid

        # Power outputs off and back on (after-resume): session stays locked by the same wros-wayland-locker.
        run_in_sway(wayland, "swaymsg 'output * power off'")
        wait_outputs_power(wayland, False, "locked-off")
        run_in_sway(wayland, "/run/current-system/sw/libexec/wros-outputs-on")
        wait_outputs_power(wayland, True, "locked-on")
        assert wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip() == lock_pid
        wayland.fail(ASSERT_SUSPEND)

        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "wros-wayland-locker-suspend-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=30))
        wayland.fail(ASSERT_SUSPEND)

    with subtest("swayidle screen-off and idle lock fire cleanly inside writing sway"):
        wayland_display, swaysock = writer_sway_env(wayland)
        # Start the short-timeout swayidle from inside sway, so its locker lands in the writer's
        # session the way the real swayidle's does. A script avoids nesting quotes in swaymsg exec.
        test_idle_script = (
            "#!/bin/sh\n"
            "exec ${pkgs.swayidle}/bin/swayidle -d -w "
            "timeout 2 '${pkgs.sway}/bin/swaymsg \"output * power off\"' "
            "resume '/run/current-system/sw/libexec/wros-outputs-on' "
            "timeout 4 '${pkgs.sway}/bin/swaymsg exec /run/current-system/sw/libexec/wros-session-lock' "
            "</dev/null >/run/user/1000/test-swayidle.log 2>&1\n"
        )
        wayland.succeed(
            f"printf %s {shlex.quote(test_idle_script)} > /run/wros-test-swayidle.sh"
            " && chmod 755 /run/wros-test-swayidle.sh"
        )
        run_in_sway(wayland, "swaymsg exec /run/wros-test-swayidle.sh")
        test_idle_pid = wayland.wait_until_succeeds(
            "pgrep -u writer -f '^[^ ]*swayidle[^ ]* -d -w timeout 2 ' -o", timeout=15
        ).strip()
        try:
            def outputs_off():
                # sway can miss one IPC reply while it powers off two scanouts. Keep polling,
                # and log it so a real hang still shows up as "never powered off" below.
                wayland_display, swaysock = writer_sway_env(wayland)
                inner = (
                    f"XDG_RUNTIME_DIR=/run/user/1000 WROS_SWAY_SESSION=1 "
                    f"WAYLAND_DISPLAY={shlex.quote(wayland_display)} "
                    f"SWAYSOCK={shlex.quote(swaysock)} swaymsg -t get_outputs"
                )
                status, raw = wayland.execute(f"su -s /bin/sh writer -c {shlex.quote(inner)}")
                if status != 0:
                    print(f"swaymsg get_outputs failed during power-off (exit {status}): {raw.strip()}")
                    return False
                outs = json.loads(raw)
                active = [o for o in outs if o.get("active", True)]
                return bool(active) and all(not o.get("dpms", True) for o in active)

            def wait_active_outputs_off():
                for _ in range(30):
                    if outputs_off():
                        return
                    time.sleep(0.5)
                raise Exception(
                    f"active outputs never powered off: {run_in_sway(wayland, 'swaymsg -t get_outputs')}"
                )

            wait_or_dump(wayland, "swayidle-dpms-off", wait_active_outputs_off)
            wait_or_dump(wayland, "swayidle-lock", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=15))
            wayland.fail(ASSERT_SUSPEND)

            # Input wakes the output while wros-wayland-locker keeps the session locked.
            # Keep pressing a key while polling: with a 2 s idle timeout, swayidle would power the
            # outputs off again between one input and the next check.
            def outputs_back_on_after_input():
                check = (
                    f"su -s /bin/sh writer -c {shlex.quote(f'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY={wayland_display} SWAYSOCK={swaysock} swaymsg -t get_outputs')}"
                    " | grep '\"dpms\": true' >/dev/null"
                )
                for _ in range(15):
                    # A plain key: in sway 1.12 a modifier pressed alone (Shift) is not idle
                    # activity, and Esc only clears what was typed into wros-wayland-locker.
                    wayland.send_key("esc")
                    time.sleep(0.5)
                    if wayland.execute(check)[0] == 0:
                        return
                    time.sleep(0.5)
                print(wayland.execute("tail -n 80 /run/user/1000/test-swayidle.log")[1])
                raise Exception("outputs never came back on after input")

            wait_or_dump(wayland, "swayidle-dpms-on", outputs_back_on_after_input)
            idle_lock_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip()
            # Supervised idle lock must restart if wros-wayland-locker is killed, without unlocking.
            wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/wros-wayland-locker( |$)'")
            wait_or_dump(
                wayland,
                "swayidle-lock-restart",
                lambda: wayland.wait_until_succeeds(
                    f"pid=$(pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o); test -n \"$pid\" && test \"$pid\" != {idle_lock_pid}",
                    timeout=30,
                ),
            )
            restarted_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip()
            pids_before = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'").splitlines())
            # A subsequent before-sleep --suspend while idle lock is active must stay a single locker.
            run_in_sway(wayland, "/run/current-system/sw/libexec/wros-session-lock --suspend </dev/null >/dev/null 2>&1")
            pids_after = set(wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'").splitlines())
            assert restarted_pid in pids_after and pids_after == pids_before, (
                f"expected single idle locker {restarted_pid} ({pids_before}), got {pids_after}"
            )
            # The short idle timer can power off the scanout again during the sleep probe.
            probe_logind_cycle(wayland, restarted_pid, fail=False, submit_during_sleep=False,
                               allow_inactive=True)
            wayland.fail(ASSERT_SUSPEND)
        finally:
            wayland.execute(f"kill {test_idle_pid} 2>/dev/null || true")

        # Submit once the screen is awake. Enter during sleep may be discarded.
        run_in_sway(wayland, "/run/current-system/sw/libexec/wros-outputs-on")
        wait_outputs_power(wayland, True, "idle-lock-after-resume")
        check_cover(wayland)
        wayland.send_chars("wrong-password\n")
        wait_or_dump(wayland, "swayidle-password-rejected", lambda: wayland.wait_until_succeeds(
            f"journalctl -b _PID={restarted_pid} --grep 'password rejected'", timeout=10,
        ))
        wayland.send_chars("writer-secret-password\n")
        wait_or_dump(wayland, "swayidle-unlock", lambda: wayland.wait_until_fails("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=30))
        wayland.fail(ASSERT_SUSPEND)

    with subtest("Three consecutive wros-wayland-locker crashes exit sway cleanly back to greetd without unlocking"):
        time.sleep(2)
        wayland.send_key("ctrl-k")
        time.sleep(1)
        wayland.send_chars("lock")
        time.sleep(1)
        wayland.send_key("ret")

        wait_or_dump(wayland, "wros-wayland-locker-3crash-1", lambda: wayland.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'", timeout=30))
        prev_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip()
        # A stopped locker is still covered. The watchdog must retire it.
        wait_for_form(wayland, prev_pid)
        click_through_lock(wayland)
        wayland.succeed(f"kill -STOP {prev_pid}")
        check_cover(wayland)
        wait_or_dump(
            wayland,
            "wros-wayland-locker-3crash-2",
            lambda: wayland.wait_until_succeeds(
                f"pid=$(pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o); test -n \"$pid\" && test \"$pid\" != {prev_pid}",
                timeout=30,
            ),
        )
        prev_pid = wayland.succeed("pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o").strip()
        # Crash attempt 2 -> supervisor restarts wros-wayland-locker (attempt 3).
        wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/wros-wayland-locker( |$)'")
        wait_or_dump(
            wayland,
            "wros-wayland-locker-3crash-3",
            lambda: wayland.wait_until_succeeds(
                f"pid=$(pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)' -o); test -n \"$pid\" && test \"$pid\" != {prev_pid}",
                timeout=30,
            ),
        )
        # Crash attempt 3 -> supervisor exits sway cleanly to greetd without unlocking.
        wayland.succeed("pkill -KILL -u writer -f '^[^ ]*/wros-wayland-locker( |$)'")
        wait_or_dump(wayland, "wros-wayland-locker-3crash-sway-exit", lambda: wayland.wait_until_fails("pgrep -u writer -x sway", timeout=30))
        wait_or_dump(wayland, "wros-wayland-locker-3crash-grimoire-exit", lambda: wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=30))
        wait_or_dump(wayland, "wros-wayland-locker-3crash-greeter", lambda: wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60))

    def sign_in_again(machine):
        time.sleep(2)
        machine.send_chars("writer\n")
        time.sleep(0.5)
        machine.send_chars("writer-secret-password\n")
        machine.wait_until_succeeds("pgrep -u writer -x grimoire && test -f /run/user/1000/wros-session-ready", timeout=60)
        time.sleep(2)

    with subtest("Killing the lock supervisor keeps the desk covered and returns to sign-in"):
        sign_in_again(wayland)
        pid = start_manual_lock(wayland)
        wait_for_form(wayland, pid)
        click_through_lock(wayland)
        owner = wayland.succeed(f"awk '$1 == \"PPid:\" {{print $2}}' /proc/{pid}/status").strip()
        watcher = wayland.succeed(f"pgrep -P {owner} -f 'wros-session-lock --watch-owner'").strip()
        # Hold only the recovery process so we can sample the compositor after
        # the owner and its locker have died, before the transition to sign-in.
        wayland.succeed(f"kill -STOP {watcher}")
        try:
            wayland.succeed(f"kill -KILL {owner}")
            wayland.wait_until_fails(LOCKER, timeout=10)
            check_cover(wayland)
        finally:
            wayland.succeed(f"kill -CONT {watcher}")
        wayland.wait_until_fails("pgrep -u writer -x sway", timeout=15)
        wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=20)
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)

    with subtest("A compositor crash while locked requires fresh sign-in"):
        sign_in_again(wayland)
        pid = start_manual_lock(wayland)
        wait_for_form(wayland, pid)
        wayland.succeed("pkill -KILL -u writer -x sway")
        wayland.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=60)
        wayland.wait_until_fails("pgrep -u writer -x grimoire", timeout=20)
        wayland.wait_until_fails(LOCKER, timeout=20)
  '';
}
