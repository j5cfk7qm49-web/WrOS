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
        reader.send_chars("writer")
        reader.send_key("ret")
        time.sleep(1)
        reader.send_chars("writer-secret-password")
        reader.send_key("ret")
        reader.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=120)
        reader.wait_until_succeeds("test -b /dev/disk/by-label/ESTUARY", timeout=60)
        reader.send_key("meta_l-2")
        time.sleep(0.5)
        reader.send_chars("a")
        wait_ocr("USB stick")
        reader.send_key("home")
        reader.send_key("down")
        reader.send_key("ret")
        wait_ocr(r"Estuary\.epub")
        reader.send_key("ret")
        wait_ocr("New work and edition")
        reader.send_key("ret")
        wait_ocr("Review the new EPUB edition")
        reader.send_key("ret")
        reader.wait_until_succeeds("test -f /home/writer/Documents/Commonplace/Books/Rao_Mira/Along_the_Estuary.epub")
        reader.send_key("ret")
        wait_ocr("the waterline")
        wait_picture()
        reader.screenshot("epub-inline-picture")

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
