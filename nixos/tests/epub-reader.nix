{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
  usbImage = pkgs.runCommand "wros-epub-reader-usb.img" {
    nativeBuildInputs = [ pkgs.python3 pkgs.dosfstools pkgs.mtools pkgs.util-linux ];
  } ''
    python3 - <<'PY'
    import struct
    import zipfile
    import zlib

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    pixels = (b"\0" + bytes((12, 245, 29)) * 320) * 160
    picture = (b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">2I5B", 320, 160, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))
    with zipfile.ZipFile("Estuary.epub", "w") as book:
        book.writestr("mimetype", "application/epub+zip")
        book.writestr("META-INF/container.xml", """<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
          <rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>""")
        book.writestr("book.opf", """<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
          <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
            <dc:title>Along the Estuary</dc:title><dc:creator id="author">Mira Rao</dc:creator>
            <meta refines="#author" property="file-as">Rao, Mira</meta></metadata>
          <manifest><item id="ch" href="read.xhtml" media-type="application/xhtml+xml"/>
            <item id="plate" href="plate.xhtml" media-type="application/xhtml+xml"/>
            <item id="png" href="bank.png" media-type="image/png"/></manifest>
          <spine><itemref idref="ch"/><itemref idref="plate" properties="rendition:layout-pre-paginated"/></spine></package>""")
        book.writestr("read.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml"><body>
          <h1>Chapter 3: The waterline</h1><p>The tide reached the marker at dawn.</p>
          <figure><img src="bank.png" alt="Reeds at the waterline"/><figcaption>The west bank</figcaption></figure>
          </body></html>""")
        book.writestr("plate.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml"><body>
          <img src="bank.png" alt="The full green plate"/></body></html>""")
        book.writestr("bank.png", picture)
    PY
    truncate -s 32M "$out"
    printf 'label: dos\nstart=2048, type=6\n' | sfdisk "$out"
    truncate -s 31M partition.img
    mkfs.vfat -F 16 -n ESTUARY partition.img
    mcopy -i partition.img Estuary.epub ::/
    dd if=partition.img of="$out" bs=1M seek=1 conv=notrunc
  '';
in
pkgs.testers.runNixOSTest {
  name = "wros-epub-reader";
  enableOCR = true;

  nodes = {
    installer = { nodes, ... }: {
      imports = [ (encryptedDisk.mkInstallerNode nodes.reader.system.build.toplevel) ];
    };
    reader = encryptedDisk.mkInstalledNode {
      wros.boot.plymouth.enable = true;
      wros.wayland.enable = true;
      virtualisation.qemu.options = [
        "-device qemu-xhci,id=epub-xhci"
        "-drive if=none,id=epub-stick,format=raw,readonly=on,file=${usbImage}"
        "-device usb-storage,bus=epub-xhci.0,drive=epub-stick,removable=on"
      ];
    };
  };

  testScript = ''
    ${encryptedDisk.pythonPreamble}
    import subprocess
    import tempfile
    from typing import cast

    def wait_picture():
        # The fixture uses a flat green absent from the text and the default theme.
        # This checks raster pixels as well as saving the frame for review.
        with tempfile.TemporaryDirectory() as tmp:
            frame = Path(tmp) / "reader.ppm"
            for _ in range(30):
                reader.send_monitor_command(f"screendump {frame}")
                rgb = subprocess.check_output(["magick", str(frame), "-depth", "8", "rgb:-"])
                if sum(r < 50 and g > 180 and b < 80 for r, g, b in zip(rgb[0::3], rgb[1::3], rgb[2::3])) >= 10_000:
                    return
                time.sleep(0.25)
        raise AssertionError("the EPUB picture did not reach the sway surface")

    def wait_ocr(pattern, timeout=60):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            text = reader.get_screen_text()
            if re.search(pattern, text, re.I):
                return
            time.sleep(0.3)
        raise AssertionError(f"screen did not show {pattern!r}:\n{text}")

    def sway(arguments):
        command = "SWAYSOCK=$(echo /run/user/1000/sway-ipc.*.sock) swaymsg " + arguments
        return reader.succeed("su -s /bin/sh writer -c " + shlex.quote(command))

    divider_log = "/run/user/1000/epub-divider.log"

    def enable_divider_trace():
        # The installed sway config is read-only. Trace the normal writing client in this VM.
        config = "/etc/wros/sway-writing.conf"
        traced = "/run/epub-divider-sway.conf"
        reader.succeed(
            "sed -E 's|^exec (/nix/store/[^ ]+-wros-writing-client)$|"
            f'exec "env WROS_TRACE_PAIR_DRAG=1 WAYLAND_DEBUG=client \\1 2>{divider_log}"|'
            f"' {config} >{traced}"
            f" && grep -q WROS_TRACE_PAIR_DRAG=1 {traced}"
            f" && chmod 0444 {traced}"
            f" && mount --bind {traced} {config}"
        )

    def dump_divider_trace():
        print("=== EPUB divider: sway seats ===")
        try:
            print(sway("-t get_seats"))
        except Exception as error:
            print(f"could not read sway seats: {error}")
        print("=== EPUB divider: guest input and session journal ===")
        status, journal = reader.execute(
            "journalctl -b --no-pager -o short-monotonic -n 80"
            " -u greetd.service -u wros-epub-input-probe.service"
        )
        print(f"journalctl exit {status}:\n{journal}")
        print("=== EPUB divider: Wayland and desk ===")
        status, trace = reader.execute(
            "grep -E 'wros-divider|wl_seat[@#][0-9]+\\.capabilities[(,]"
            "|wl_pointer[@#][0-9]+\\.(enter|motion|button|leave)[(,]' "
            + divider_log
        )
        print(f"trace grep exit {status}:\n{trace}")

    def drag_divider(x, y, end_x, end_y, output):
        # Use the same QMP tablet sequence as the last run so the trace shows where it stops.
        mice = reader.send_monitor_command("info mice")
        print(f"EPUB divider: QEMU mouse devices:\n{mice}")
        tablet = re.search(r"Mouse #(\d+): QEMU (?:HID|USB) Tablet", mice)
        assert tablet is not None, mice
        selected = reader.send_monitor_command(f"mouse_set {tablet[1]}")
        print(f"EPUB divider: selected tablet {tablet[1]}: {selected!r}")
        qmp = reader.qmp_client
        assert qmp is not None

        def send_input(*events):
            # The driver's type annotation only covers string arguments. QMP takes JSON.
            reply = qmp.send("input-send-event", cast(dict[str, str], {"events": list(events)}))
            print(f"EPUB divider: QMP input {events!r} -> {reply!r}")

        def move(px, py):
            # QEMU's absolute mouse coordinates run from 0 to 0x7fff.
            ax = round((px - output["x"]) * 0x7fff / output["width"])
            ay = round((py - output["y"]) * 0x7fff / output["height"])
            send_input(
                {"type": "abs", "data": {"axis": "x", "value": ax}},
                {"type": "abs", "data": {"axis": "y", "value": ay}},
            )

        # The USB tablet sends position and buttons together in periodic HID reports, so a
        # press sent right before a move arrives at the new position. Pause between steps so
        # each one is its own report, the way a person's press, drag and release are.
        move(x, y)
        time.sleep(0.2)
        send_input({"type": "btn", "data": {"button": "left", "down": True}})
        time.sleep(0.2)
        move(end_x, end_y)
        time.sleep(0.2)
        send_input({"type": "btn", "data": {"button": "left", "down": False}})
        time.sleep(0.2)

    def find_action(action):
        reader.send_key("ctrl-k")
        time.sleep(0.25)
        reader.send_chars(action)
        time.sleep(0.25)
        reader.send_key("ret")

    def siblings(node):
        children = node.get("nodes", [])
        ids = {"wros.grimoire", "wros.grimoire.companion"}
        if {child.get("app_id") for child in children} == ids:
            primary, companion = children
            if primary["app_id"] != "wros.grimoire":
                return None
            assert primary["pid"] == companion["pid"]
            return node, primary, companion
        for child in children:
            found = siblings(child)
            if found is not None:
                return found
        return None

    def wait_pair(layout, ratio=None, focus=None, fullscreen=False):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            tree = json.loads(sway("-t get_tree"))
            pair = siblings(tree)
            if pair is not None:
                parent, first, second = pair
                a, b = first["rect"], second["rect"]
                focused = first if focus == 0 else second
                if (focus is None or focused["focused"]) and parent["layout"] == layout:
                    if fullscreen and focused["fullscreen_mode"] != 0:
                        return pair
                    if not fullscreen and first["fullscreen_mode"] == second["fullscreen_mode"] == 0:
                        coord, extent = ("x", "width") if layout == "splith" else ("y", "height")
                        if a[coord] + a[extent] == b[coord]:
                            if ratio is None or abs(a[extent] / (a[extent] + b[extent]) - ratio) < .015:
                                assert min(a["width"], b["width"]) >= 34 * 8
                                assert min(a["height"], b["height"]) >= 10 * 16
                                return pair
            time.sleep(.2)
        raise AssertionError(f"no {layout} siblings at {ratio} focus={focus}: {tree}")

    def wait_solo():
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            if "wros.grimoire.companion" not in sway("-t get_tree"):
                return
            time.sleep(.2)
        raise AssertionError("companion stayed mapped")

    with subtest("Import a local illustrated EPUB from removable USB in sway"):
        disk = build_encrypted_disk(
            installer, keyboard_layout="qwerty", luks_passphrase="epub-disk-passphrase",
            username="writer", user_password="writer-secret-password", hostname="wros-epub",
        )
        prepare_installed_disk(reader, disk)
        drain_console(reader)
        reader.start(allow_reboot=True)
        wait_for_plymouth_prompt(reader)
        reader.send_chars("epub-disk-passphrase")
        reader.send_key("ret")
        reader.wait_until_succeeds("pgrep -u _greetd -x wros-greeter", timeout=120)
        enable_divider_trace()
        reader.send_chars("writer")
        reader.send_key("ret")
        time.sleep(1)
        reader.send_chars("writer-secret-password")
        reader.send_key("ret")
        reader.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=120)
        reader.succeed(f"grep -q 'wros-divider: trace enabled' {divider_log}")
        reader.wait_until_succeeds("test -b /dev/disk/by-label/ESTUARY", timeout=60)
        reader.send_key("meta_l-2")
        time.sleep(0.5)
        reader.send_chars("a")
        wait_ocr(r"US[BE8] stick")  # OCR sometimes reads the B as E or 8
        reader.send_key("home")
        reader.send_key("down")
        reader.send_key("ret")
        wait_ocr(r"Estuary\.epub")
        reader.send_key("ret")
        # The first row, "New work and edition", is highlighted and OCR cannot read it.
        # The next screen only appears on the new-work path, which proves the choice.
        wait_ocr("Type to filter editions")
        reader.send_key("ret")
        # Box titles sit in the border and OCR can't read them; wait for the footer instead.
        wait_ocr("Enter Add EPUB")
        reader.send_key("ret")
        reader.wait_until_succeeds("test -f /home/writer/Documents/Commonplace/Books/Rao_Mira/Along_the_Estuary.epub")
        reader.send_key("ret")
        wait_ocr("the waterline")
        wait_picture()
        reader.screenshot("epub-inline-picture")

    with subtest("Pair the book with Write, resize and swap the two views"):
        find_action("Pair with Write")
        wait_pair("splith", .50, focus=0)
        wait_picture()
        reader.screenshot("epub-two-panes")
        reader.send_key("ctrl-alt-right")
        parent, first, _ = wait_pair("splith", .55)
        reader.send_key("ctrl-alt-down")
        wait_pair("splith", .55)
        rect = first["rect"]
        x = rect["x"] + rect["width"] - 4
        y = rect["y"] + rect["height"] // 2
        output, = [screen["rect"] for screen in json.loads(sway("-t get_outputs")) if screen["active"]]
        end_x = x - 85
        ratio = (end_x - rect["x"]) / parent["rect"]["width"]
        try:
            # Read the same guest devices in a separate libinput context without grabbing them.
            try:
                reader.succeed(
                    "systemd-run --quiet --unit=wros-epub-input-probe --property=Type=exec"
                    " --property=RuntimeMaxSec=60s "
                    "${pkgs.coreutils}/bin/stdbuf -oL ${lib.getExe' pkgs.libinput "libinput"}"
                    " debug-events --udev seat0"
                )
                reader.wait_until_succeeds(
                    "journalctl -b -u wros-epub-input-probe.service --no-pager | grep -q DEVICE_ADDED",
                    timeout=10,
                )
            except Exception as error:
                print(f"could not start the guest input trace: {error}")
            drag_divider(x, y, end_x, y, output)
            wait_pair("splith", ratio)
        finally:
            dump_divider_trace()
        find_action("Split top-bottom")
        wait_pair("splitv", ratio)  # The release keeps the new ratio when the orientation changes.
        find_action("Set split to 60:40")
        wait_pair("splitv", .60, focus=0)
        reader.send_key("ctrl-alt-s")
        wait_pair("splitv", .60, focus=1)
        reader.screenshot("epub-top-bottom")
        reader.send_key("ctrl-d")
        wait_pair("splitv", focus=1, fullscreen=True)
        reader.send_key("ctrl-d")
        wait_pair("splitv", .60, focus=1)

    with subtest("Keep the draft and both sides covered through lock and unlock"):
        reader.send_key("ctrl-alt-tab")
        wait_pair("splitv", .60, focus=0)
        find_action("Scene One")
        reader.send_chars("Paired draft remains editable.")
        reader.wait_until_succeeds("grep -rF 'Paired draft remains editable.' /home/writer/Documents/Grimoire/manuscript")
        find_action("lock")
        # Use swaylock until the wros-wayland-locker changes in PR #205 merge.
        reader.wait_until_succeeds("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=20)
        reader.screenshot("epub-pair-locked")
        reader.send_chars("DO_NOT_WRITE_WHILE_LOCKED_wrongpass\n")
        time.sleep(3)
        reader.fail("grep -rF 'DO_NOT_WRITE_WHILE_LOCKED' /home/writer/Documents")
        reader.send_chars("writer-secret-password\n")
        reader.wait_until_fails("pgrep -u writer -f '^[^ ]*/swaylock( |$)'", timeout=30)
        wait_pair("splitv", .60, focus=0)

    with subtest("Remember the arrangement independently for each project"):
        find_action("New project")
        wait_ocr(r"What.s it called")  # the New project box's prompt; its title is in the border
        reader.send_chars("Tidal Field Notes")
        reader.send_key("ret")
        reader.wait_until_succeeds("test -f '/home/writer/Documents/Tidal Field Notes/.grimoire/novel.toml' || test -d '/home/writer/Documents/Tidal Field Notes/manuscript'")
        wait_solo()
        find_action("Grimoire")
        wait_pair("splitv", .60, focus=0)
        reader.send_key("meta_l-2")
        wait_pair("splitv", .60, focus=1)
        wait_ocr("the waterline")
        find_action("Close side-by-side")
        wait_solo()

    with subtest("Fit the fixed picture page and retain the text alternative on a console"):
        reader.send_chars("]")
        wait_ocr("The full green plate")
        wait_picture()
        reader.screenshot("epub-fixed-picture")
        reader.succeed("command -v openvt && command -v runuser")
        reader.succeed("openvt -c 3 -s -f -- runuser -u writer -- env TERM=linux WROS_SESSION=console grimoire")
        reader.send_key("meta_l-2")
        reader.wait_until_tty_matches("3", "Along the Estuary")
        reader.send_key("ret")
        reader.send_key("ret")
        reader.wait_until_tty_matches("3", "(Reeds at the waterline|The full green plate)")
        reader.screenshot("epub-console-alternative")
  '';
}
