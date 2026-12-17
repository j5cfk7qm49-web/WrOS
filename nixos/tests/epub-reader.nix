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
            <item id="mixed" href="mixed.xhtml" media-type="application/xhtml+xml"/>
            <item id="png" href="bank.png" media-type="image/png"/></manifest>
          <spine><itemref idref="ch"/><itemref idref="plate" properties="rendition:layout-pre-paginated"/><itemref idref="mixed"/></spine></package>""")
        book.writestr("read.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
          <h1>Chapter 3: The waterline</h1><p>The tide reached the marker at dawn.<a epub:type="noteref" role="doc-noteref" href="#fn1">[1]</a></p>
          <figure><img src="bank.png" alt="Reeds at the waterline"/><figcaption>The west bank</figcaption></figure>
          <aside id="fn1" epub:type="footnote" role="doc-footnote"><p>Measured from the stone gauge at low tide.</p></aside>
          </body></html>""")
        book.writestr("plate.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml"><body>
          <img src="bank.png" alt="The full green plate"/></body></html>""")
        book.writestr("mixed.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml"><body>
          <h1>Mixed scripts</h1>
          <p>Tide log 2026: &#x05e9;&#x05dc;&#x05d5;&#x05dd; 123 (estuary) &#x2014; &#x6cb3;&#x53e3; &#x6f6e;&#x6c50; &#x2014; cafe&#x0301; nai&#x0308;ve.</p>
          </body></html>""")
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
    from datetime import timedelta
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

    wait_tty = reader.wait_until_tty_matches

    def wait_tty_or_dump(tty: str, regexp: str, timeout: timedelta | float = 30) -> None:
        try:
            wait_tty(tty, regexp, timeout=timeout)
        except Exception:
            reader.screenshot(f"epub-tty{tty}-fail")
            print(f"tty {tty} at failure:\n{reader.get_tty_text(tty)}")
            raise

    reader.wait_until_tty_matches = wait_tty_or_dump

    def wait_ocr(pattern, timeout=60):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            # Tesseract can read nothing from one rendering of the dark blue panes,
            # so look through the driver's differently processed readings too.
            texts = reader.get_screen_text_variants()
            text = "\n---\n".join(texts)
            if any(re.search(pattern, variant, re.I) for variant in texts):
                return
            time.sleep(0.3)
        reader.screenshot("epub-ocr-fail")
        print(f"sway tree at OCR failure: {sway('-t get_tree')}")
        raise AssertionError(f"screen did not show {pattern!r}:\n{text}")

    def sway(arguments):
        command = "SWAYSOCK=$(echo /run/user/1000/sway-ipc.*.sock) swaymsg " + arguments
        return reader.succeed("su -s /bin/sh writer -c " + shlex.quote(command))

    def drag_divider(x, y, end_x, end_y, output):
        # Sway's IPC cursor commands rebase the pointer. While the button is down,
        # that path skips motion delivery. QEMU's USB tablet sends guest input for
        # the press, motion and release, including motion through the pointer grab.
        mice = reader.send_monitor_command("info mice")
        tablet = re.search(r"Mouse #(\d+): QEMU (?:HID|USB) Tablet", mice)
        assert tablet is not None, mice
        reader.send_monitor_command(f"mouse_set {tablet[1]}")
        qmp = reader.qmp_client
        assert qmp is not None

        def send_input(*events):
            # The driver's type annotation only covers string arguments. QMP takes JSON.
            qmp.send("input-send-event", cast(dict[str, str], {"events": list(events)}))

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
        ids = {"wros.grimoire", "wros.grimoire.view-1"}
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
            if "wros.grimoire.view-1" not in sway("-t get_tree"):
                return
            time.sleep(.2)
        raise AssertionError("companion stayed mapped")

    def stay_solo(seconds=2.0):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            tree = sway("-t get_tree")
            assert "wros.grimoire.view-1" not in tree, f"companion reopened while solo: {tree}"
            time.sleep(.2)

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
        greeter = "pgrep -u _greetd -x wros-greeter"
        session_ready = "test -f /run/user/1000/wros-session-ready"
        reader.wait_until_succeeds(greeter, timeout=120)
        # The greeter process starts before its form takes keys; typing at once loses
        # characters (epub12: pam AUTH_ERR). Let it settle, and retry the password once.
        time.sleep(8)
        reader.send_chars("writer")
        reader.send_key("ret")
        time.sleep(1)
        reader.send_chars("writer-secret-password")
        reader.send_key("ret")
        try:
            reader.wait_until_succeeds(session_ready, timeout=45)
        except Exception:
            reader.screenshot("epub-sign-in-retry")
            time.sleep(10)  # PAM's failure delay, then the form takes the password again
            if reader.execute(session_ready)[0] != 0 and reader.execute(greeter)[0] == 0:
                reader.send_chars("writer-secret-password")
                reader.send_key("ret")
            reader.wait_until_succeeds(session_ready, timeout=120)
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
        find_action("Open Write beside")
        wait_pair("splith", .50, focus=0)
        wait_picture()
        reader.screenshot("epub-two-panes")
        reader.send_key("ctrl-alt-shift-right")
        parent, first, _ = wait_pair("splith", .55)
        reader.send_key("ctrl-alt-shift-down")
        wait_pair("splith", .55)
        rect = first["rect"]
        x = rect["x"] + rect["width"] - 4
        y = rect["y"] + rect["height"] // 2
        output, = [screen["rect"] for screen in json.loads(sway("-t get_outputs")) if screen["active"]]
        end_x = x - 85
        ratio = (end_x - rect["x"]) / parent["rect"]["width"]
        drag_divider(x, y, end_x, y, output)
        wait_pair("splith", ratio)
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
        locker = "pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'"
        reader.wait_until_succeeds(locker, timeout=20)
        locker_pid = reader.succeed(f"{locker} -o").strip()
        reader.screenshot("epub-pair-locked")
        reader.send_chars("DO_NOT_WRITE_WHILE_LOCKED_wrongpass\n")
        # The locker logs the rejection; the box is ready again after it.
        reader.wait_until_succeeds(f"journalctl -b _PID={locker_pid} --grep 'password rejected'", timeout=15)
        assert reader.succeed(f"{locker} -o").strip() == locker_pid
        reader.fail("grep -rF 'DO_NOT_WRITE_WHILE_LOCKED' /home/writer/Documents")
        time.sleep(1)
        reader.send_chars("writer-secret-password\n")
        reader.wait_until_fails(locker, timeout=30)
        wait_pair("splitv", .60, focus=0)
        reader.send_chars(" AFTER_UNLOCK_OK")
        reader.wait_until_succeeds("grep -rF 'AFTER_UNLOCK_OK' /home/writer/Documents/Grimoire/manuscript", timeout=30)
        reader.fail("grep -rF 'DO_NOT_WRITE_WHILE_LOCKED' /home/writer/Documents")

    with subtest("Remember the arrangement independently for each project"):
        find_action("New project")
        wait_ocr(r"What.s it called")  # the New project box's prompt; its title is in the border
        reader.send_chars("Tidal Field Notes")
        reader.send_key("ret")
        reader.wait_until_succeeds("test -f '/home/writer/Documents/Tidal Field Notes/.grimoire/novel.toml' || test -d '/home/writer/Documents/Tidal Field Notes/manuscript'")
        wait_solo()
        stay_solo(2.0)
        find_action("Open the project Grimoire")
        wait_ocr("Paired draft remains editable")
        wait_pair("splitv", .60, focus=0)
        wait_ocr("the waterline")
        reader.send_key("meta_l-2")
        wait_pair("splitv", .60, focus=1)
        wait_ocr("the waterline")
        # Close Write, so the book is the view that stays for the picture page.
        reader.send_key("meta_l-1")
        wait_pair("splitv", .60, focus=0)
        find_action("Close this view")
        wait_solo()
        wait_ocr("the waterline")

    with subtest("Fit the fixed picture page and retain the text alternative on a console"):
        reader.send_chars("]")
        wait_ocr("The full green plate")
        wait_picture()
        reader.screenshot("epub-fixed-picture")
        reader.succeed("command -v openvt && command -v runuser")
        picture_worker = "pgrep -f '^[^ ]*/wros-epub-picture( |$)'"
        reader.wait_until_fails(picture_worker, timeout=15)
        # End the sway session's Grimoire cleanly (SIGTERM saves and exits) so the
        # console instance can take the Brain write lock.
        grimoire_proc = "pgrep -f '^[^ ]*/grimoire( |$)'"
        reader.succeed("pkill -TERM -u writer -f '^[^ ]*/grimoire( |$)'")
        reader.wait_until_fails(grimoire_proc, timeout=30)
        # The writer's sway session ends with Grimoire. Let greetd bring its login
        # screen back before openvt takes the console, so the greeter's VT switch
        # can't pull the keyboard away from tty 3 later on.
        reader.wait_until_fails("pgrep -u writer -x sway", timeout=30)
        reader.wait_until_succeeds("pgrep -f '^[^ ]*/wros-greeter( |$)'", timeout=60)
        worker_log = "/run/console-picture-worker-launches"
        reader.succeed(f"rm -f {worker_log} /run/stop-worker-watch /run/worker-watch.pid")
        reader.succeed(f"nohup sh -c 'while [ ! -e /run/stop-worker-watch ]; do pgrep -af \"^[^ ]*/wros-epub-picture( |$)\" >> {worker_log} 2>/dev/null || true; sleep 0.05; done' >/dev/null 2>&1 & echo $! > /run/worker-watch.pid")
        reader.succeed("openvt -c 3 -s -f -- runuser -u writer -- env TERM=linux WROS_SESSION=console grimoire")
        reader.wait_until_tty_matches("3", "File  Edit  View", timeout=30)
        find_action("read")
        reader.wait_until_tty_matches("3", "Along the Estuary", timeout=30)
        reader.send_key("ret")
        reader.send_key("ret")
        reader.wait_until_tty_matches("3", "(Reeds at the waterline|The full green plate)", timeout=30)

        # 1. Picture shows both its caption and its own distinct text alternative;
        # no picture worker is started on the text console.
        reader.send_chars("[")
        reader.wait_until_tty_matches("3", "Reeds at the waterline", timeout=30)
        reader.wait_until_tty_matches("3", "The west bank", timeout=30)
        reader.fail(picture_worker)
        reader.screenshot("epub-console-alternative")

        # 2. F1 opens read help; F10 opens the menu bar; a note opens and Back returns.
        reader.send_key("f1")
        reader.wait_until_tty_matches("3", "Read an EPUB", timeout=30)
        reader.send_key("esc")
        reader.wait_until_tty_matches("3", "The west bank", timeout=30)

        reader.send_key("f10")
        reader.send_key("ret")
        reader.wait_until_tty_matches("3", "Add an EPUB", timeout=30)
        reader.send_key("esc")
        reader.wait_until_tty_matches("3", "The west bank", timeout=30)

        reader.send_key("tab")
        reader.send_key("ret")
        reader.wait_until_tty_matches("3", "Measured from the stone gauge", timeout=30)
        reader.send_key("backspace")
        reader.wait_until_tty_matches("3", "The west bank", timeout=30)

        # 3. read -> Write -> read: draft text and reading place (section 2) both survive.
        reader.send_chars("]")
        reader.wait_until_tty_matches("3", "The full green plate", timeout=30)
        find_action("Write")
        reader.wait_until_tty_matches("3", "Paired draft remains editable", timeout=30)
        find_action("Scene One")
        reader.send_chars(" Console draft survives.")
        reader.wait_until_succeeds(
            "grep -rF 'Console draft survives.' /home/writer/Documents/Grimoire/manuscript",
            timeout=30,
        )
        find_action("read")
        reader.wait_until_tty_matches("3", "The full green plate", timeout=30)
        reader.succeed("grep -rF 'Console draft survives.' /home/writer/Documents/Grimoire/manuscript")
        reader.fail(picture_worker)

        # 4. Mixed Hebrew, Latin, digits, punctuation, CJK and combining marks chapter.
        reader.send_chars("]")
        reader.wait_until_tty_matches("3", "Mixed scripts", timeout=30)
        reader.wait_until_tty_matches("3", "Tide log 2026", timeout=30)
        reader.wait_until_tty_matches("3", "estuary", timeout=30)
        reader.fail(picture_worker)
        reader.succeed("touch /run/stop-worker-watch && while kill -0 $(cat /run/worker-watch.pid) 2>/dev/null; do sleep 0.05; done")
        reader.fail(f"test -s {worker_log}")
        reader.screenshot("epub-console-mixed-script")
  '';
}
