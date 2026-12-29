# Views on two screens: taking one there, unplugging it, and plugging it in again.
{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-desk-two-screens";
  enableOCR = true;

  nodes = {
    installer = { nodes, ... }: {
      imports = [ (encryptedDisk.mkInstallerNode nodes.desk.system.build.toplevel) ];
      virtualisation.restrictNetwork = true;
    };
    desk = encryptedDisk.mkInstalledNode {
      wros.boot.plymouth.enable = true;
      wros.wayland.enable = true;
      virtualisation.restrictNetwork = true;
      environment.systemPackages = [ pkgs.grim ];
      boot.kernelParams = [ "video=Virtual-2:1024x768e" ];
      virtualisation.qemu.options = [
        "-vga none"
        "-device virtio-vga,id=wros-display,max_outputs=2,edid=on"
      ];
    };
  };

  testScript = ''
    ${encryptedDisk.pythonPreamble}
    import base64
    import gzip
    import subprocess

    PASSWORD = "writer-secret-password"
    DISK_PASSWORD = "two-screens-passphrase"
    FIRST, SECOND = "Virtual-1", "Virtual-2"
    MANUSCRIPT = "/home/writer/Documents/Grimoire/manuscript"

    def sway(arguments):
        pid = desk.succeed("pgrep -u writer -x sway").strip()
        command = f"swaymsg -s /run/user/1000/sway-ipc.1000.{pid}.sock {arguments}"
        return desk.succeed("su -s /bin/sh writer -c " + shlex.quote(command))

    def nodes_in(node):
        yield node
        for child in node.get("nodes", []) + node.get("floating_nodes", []):
            yield from nodes_in(child)

    def screens():
        """The number of WrOS windows on each screen, and the screen with the keyboard."""
        tree = json.loads(sway("-t get_tree"))
        windows, keyboard = {}, None
        for output in nodes_in(tree):
            if output.get("type") != "output" or output["name"] == "__i3":
                continue
            there = [n for n in nodes_in(output) if (n.get("app_id") or "").startswith("wros.grimoire")]
            windows[output["name"]] = len(there)
            if any(n["focused"] for n in there):
                keyboard = output["name"]
        return windows, keyboard

    def wait_screens(windows, keyboard):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            if screens() == (windows, keyboard):
                return
            time.sleep(0.2)
        print(desk.execute("journalctl -b -o cat | grep -F wros-desk: | tail -30")[1])
        raise AssertionError(f"wanted {windows} with the keyboard on {keyboard}: {screens()}")

    def wait_outline_on_second_screen():
        pid = desk.succeed("pgrep -u writer -o -x grimoire").strip()
        display = desk.succeed(f"tr '\\0' '\\n' < /proc/{pid}/environ | sed -n 's/^WAYLAND_DISPLAY=//p'").strip()
        assert display, "the writing app has no Wayland display"
        capture = f"XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY={shlex.quote(display)} grim -t ppm -o {SECOND} -"
        command = "su -s /bin/sh writer -c " + shlex.quote(capture + " | gzip -1 | base64 -w0")
        deadline = time.monotonic() + 30
        reading = ""
        while time.monotonic() < deadline:
            # The test driver's ImageMagick reads no PNG.
            frame = gzip.decompress(base64.b64decode(desk.succeed(command)))
            if frame:
                pixels = subprocess.check_output(
                    ["magick", "ppm:-", "-scale", "200%", "ppm:-"], input=frame,
                )
                reading = subprocess.check_output(
                    ["tesseract", "stdin", "stdout", "--psm", "11"], input=pixels,
                ).decode()
                # What only Outline shows. Its small title doesn't read reliably.
                if all(words in reading for words in ("matching notes", "Today", "Save search")):
                    return
            time.sleep(0.2)
        raise AssertionError(f"Outline did not return to {SECOND}: {reading!r}")

    def find_action(text):
        desk.send_key("ctrl-k")
        time.sleep(0.4)
        desk.send_chars(text)
        time.sleep(0.4)
        desk.send_key("ret")

    def type_draft(words):
        desk.send_key("ctrl-end")
        desk.send_key("ret")
        desk.send_chars(words)

    def saved(words):
        desk.wait_until_succeeds(f"grep -rFq -- {shlex.quote(words)} {MANUSCRIPT}", timeout=25)

    disk = build_encrypted_disk(
        installer, keyboard_layout="qwerty", luks_passphrase=DISK_PASSWORD,
        username="writer", user_password=PASSWORD, hostname="wros-two-screens",
    )
    prepare_installed_disk(desk, disk)
    drain_console(desk)
    desk.start(allow_reboot=True)
    wait_for_plymouth_prompt(desk)
    desk.send_chars(DISK_PASSWORD + "\n")
    wait_for_greeter(desk, settle=8)
    desk.send_chars("writer\n")
    time.sleep(1)
    desk.send_chars(PASSWORD + "\n")
    desk.wait_until_succeeds("test -f /run/user/1000/wros-session-ready", timeout=120)

    # Start from the first screen, wherever sway opened the window.
    deadline = time.monotonic() + 60
    while screens()[1] is None and time.monotonic() < deadline:
        time.sleep(0.5)
    if screens()[1] == SECOND:
        desk.send_key("meta_l-ctrl-tab")
    wait_screens({FIRST: 1, SECOND: 0}, FIRST)
    find_action("Scene One")
    type_draft("Before the second screen")
    saved("Before the second screen")

    with subtest("Outline goes to the second screen, and the keys cross over"):
        find_action("Open Outline beside")
        wait_screens({FIRST: 2, SECOND: 0}, FIRST)
        desk.send_key("ctrl-alt-tab")
        desk.send_key("meta_l-ctrl-tab")
        wait_screens({FIRST: 1, SECOND: 1}, SECOND)
        desk.send_key("ctrl-alt-tab")
        wait_screens({FIRST: 1, SECOND: 1}, FIRST)

    with subtest("Unplugging the second screen loses no words"):
        type_draft("Typed just before it went")
        sway(shlex.quote(f"output {SECOND} disable"))
        wait_screens({FIRST: 1}, FIRST)
        type_draft("Typed after it went")
        saved("Typed just before it went")
        saved("Typed after it went")

    with subtest("Plugged in again, the views are where they were"):
        sway(shlex.quote(f"output {SECOND} enable"))
        wait_screens({FIRST: 1, SECOND: 1}, FIRST)
        wait_outline_on_second_screen()

    with subtest("Unplugging the screen with the keyboard leaves a view to write in"):
        desk.send_key("ctrl-alt-tab")
        wait_screens({FIRST: 1, SECOND: 1}, SECOND)
        sway(shlex.quote(f"output {SECOND} disable"))
        wait_screens({FIRST: 1}, FIRST)
        find_action("Scene One")
        type_draft("Still writing")
        saved("Still writing")
  '';
}
