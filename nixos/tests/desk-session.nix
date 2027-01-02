{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-desk-session";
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
    };
  };

  testScript = ''
    ${encryptedDisk.pythonPreamble}
    import subprocess
    import tempfile

    PASSWORD = "writer-secret-password"
    DISK_PASSWORD = "pair-disk-passphrase"
    GREETER = "pgrep -u _greetd -x wros-greeter"
    GRIMOIRE = "pgrep -u writer -x grimoire"
    SWAY = "pgrep -u writer -x sway"
    READY = "test -f /run/user/1000/wros-session-ready"
    LOCKER = "pgrep -u writer -f '^[^ ]*/wros-wayland-locker( |$)'"
    PROJECT = "/home/writer/Documents/Grimoire"
    MANUSCRIPT = f"{PROJECT}/manuscript"
    RECOVERY = f"{PROJECT}/.grimoire/recovery"
    PRIMARY = "wros.grimoire"
    VIEW_1 = "wros.grimoire.view-1"
    VIEW_2 = "wros.grimoire.view-2"
    VIEW_3 = "wros.grimoire.view-3"
    COMPANION = VIEW_1
    ALL_VIEWS = (PRIMARY, VIEW_1, VIEW_2, VIEW_3)

    def lid(closed):
        # A lid switch the way logind sees a laptop's: an input device that udev marks as a switch.
        if desk.execute("systemctl is-active test-lid")[0] != 0:
            desk.succeed("modprobe uinput; echo 0 > /run/test-lid")
            desk.succeed("systemd-run --unit=test-lid ${pkgs.python3}/bin/python3 ${./lid-switch.py} /run/test-lid")
            desk.wait_until_succeeds("journalctl -b -u systemd-logind --grep 'Watching system buttons.*WrOS test lid'")
        desk.succeed(f"echo {int(closed)} > /run/test-lid")
        desk.wait_until_succeeds(
            "busctl get-property org.freedesktop.login1 /org/freedesktop/login1 "
            f"org.freedesktop.login1.Manager LidClosed | grep -w {str(closed).lower()}")

    def sway(arguments):
        # Derive the socket from the live writer sway PID. SIGKILL can leave a stale socket.
        path = f"/run/user/1000/sway-ipc.1000.{desk.succeed(SWAY).strip()}.sock"
        command = f"swaymsg -s {path} {arguments}"
        return desk.succeed("su -s /bin/sh writer -c " + shlex.quote(command))

    def sway_exit():
        # sway closes the IPC socket as it exits, before replying, so swaymsg reports
        # "Unable to receive IPC response". The callers check the session really ended.
        path = f"/run/user/1000/sway-ipc.1000.{desk.succeed(SWAY).strip()}.sock"
        desk.execute("su -s /bin/sh writer -c " + shlex.quote(f"swaymsg -s {path} exit"))

    def sway_tree():
        return json.loads(sway("-t get_tree"))

    def nodes_in(node):
        yield node
        for child in node.get("nodes", []) + node.get("floating_nodes", []):
            yield from nodes_in(child)

    def siblings(tree):
        for parent in nodes_in(tree):
            children = parent.get("nodes", [])
            if [child.get("app_id") for child in children] == [PRIMARY, COMPANION]:
                first, second = children
                assert first["pid"] == second["pid"]
                return parent, first, second
        return None

    def wait_pair(layout, ratio, focus):
        deadline = time.monotonic() + 25
        tree = sway_tree()
        while time.monotonic() < deadline:
            pair = siblings(tree)
            if pair is not None:
                parent, first, second = pair
                a, b = first["rect"], second["rect"]
                pos, size = ("x", "width") if layout == "splith" else ("y", "height")
                if (parent["layout"] == layout and pair[focus + 1]["focused"]
                        and first["fullscreen_mode"] == second["fullscreen_mode"] == 0
                        and min(a[size], b[size]) > 0
                        and a[pos] + a[size] == b[pos]
                        and abs(a[size] / (a[size] + b[size]) - ratio) < 0.015):
                    return first, second
            time.sleep(0.2)
            tree = sway_tree()
        print(desk.execute("journalctl -b -o cat | grep -F wros-desk: | tail -20")[1])
        raise AssertionError(f"no {layout} pair at {ratio} with slot {focus} focused: {tree}")

    def wait_three_nested(focus_app_id):
        """Wait for Write | (read over Outline): splith([PRIMARY, splitv([VIEW_1, VIEW_2])])."""
        deadline = time.monotonic() + 25
        tree = sway_tree()
        while time.monotonic() < deadline:
            for parent in nodes_in(tree):
                children = parent.get("nodes", [])
                if parent.get("layout") == "splith" and len(children) == 2:
                    left, right = children
                    sub = right.get("nodes", [])
                    if (left.get("app_id") == PRIMARY
                            and right.get("layout") == "splitv"
                            and [c.get("app_id") for c in sub] == [VIEW_1, VIEW_2]):
                        all_three = [left, sub[0], sub[1]]
                        if (all(w["pid"] == left["pid"] and w["fullscreen_mode"] == 0 for w in all_three)
                                and [w["app_id"] for w in all_three if w["focused"]] == [focus_app_id]):
                            return left, sub[0], sub[1]
            time.sleep(0.2)
            tree = sway_tree()
        print(desk.execute("journalctl -b -o cat | grep -F wros-desk: | tail -20")[1])
        desk.screenshot("three-views-failure")
        print("screen:", desk.get_screen_text())
        raise AssertionError(f"no 3-view nested layout with {focus_app_id} focused: {tree}")

    def only_window():
        tree = sway_tree()
        windows = [n for n in nodes_in(tree) if n.get("app_id") in ALL_VIEWS]
        assert len(windows) == 1 and windows[0]["app_id"] == PRIMARY, tree
        assert windows[0]["focused"] and not windows[0]["fullscreen_mode"], windows
        between_bars(windows[0], tree)
        return windows[0]

    def between_bars(window, tree):
        # One row of 16 pixels above and two below, for the bars.
        output = next(n for n in nodes_in(tree) if n.get("type") == "output" and n["name"] != "__i3")
        at, screen = window["rect"], output["rect"]
        assert (at["y"], at["height"]) == (screen["y"] + 16, screen["height"] - 48), (at, screen)

    def full_screen(app_id):
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline:
            tree = sway_tree()
            full = [n["app_id"] for n in nodes_in(tree) if n.get("app_id") in ALL_VIEWS and n["fullscreen_mode"]]
            if full == [app_id]:
                return
            time.sleep(0.2)
        raise AssertionError(f"{app_id} does not cover the screen: {tree}")

    def wait_solo():
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline:
            try:
                return only_window()
            except AssertionError:
                time.sleep(0.2)
        return only_window()

    def wait_ocr(pattern, timeout=45):
        deadline = time.monotonic() + timeout
        readings = []
        while time.monotonic() < deadline:
            readings = desk.get_screen_text_variants()
            if any(re.search(pattern, reading, re.I) for reading in readings):
                return
            time.sleep(0.3)
        desk.screenshot("desk-session-ocr-failure")
        raise AssertionError(f"screen did not show {pattern!r}: {readings}")

    def wait_tabs(timeout=45):
        # The names of the views in one tile, on the second row of the screen: " Write " is dark
        # on gold and " Outline " light on the bar's grey. No reading of the whole screen has
        # both, so each is read from its own cells of 8x16. The bold W can read as an H.
        names = {"56x16+0+16": r"^[WH]rite$", "72x16+56+16": r"^Outline$"}
        deadline = time.monotonic() + timeout
        found = {}
        while time.monotonic() < deadline:
            with tempfile.TemporaryDirectory() as tmp:
                frame = Path(tmp) / "tabs.ppm"
                desk.send_monitor_command(f"screendump {frame}")
                for cells in names:
                    pixels = subprocess.check_output([
                        "magick", str(frame), "-crop", cells, "+repage",
                        "-scale", "300%", "-depth", "8", "ppm:-",
                    ])
                    found[cells] = subprocess.check_output(
                        ["tesseract", "stdin", "stdout", "--psm", "7"], input=pixels,
                    ).decode().strip()
            if all(re.search(pattern, found[cells]) for cells, pattern in names.items()):
                return
            time.sleep(0.3)
        desk.screenshot("desk-session-tabs-failure")
        raise AssertionError(f"the tabs don't read Write and Outline: {found}")

    def find_action(text):
        desk.send_key("ctrl-k")
        time.sleep(0.25)
        desk.send_chars(text)
        time.sleep(0.25)
        desk.send_key("ret")

    def sign_in():
        wait_for_greeter(desk, settle=8)
        # The last session's file can still be there, and would pass for this one's.
        desk.succeed("rm -f /run/user/1000/wros-session-ready")
        desk.send_chars("writer\n")
        time.sleep(1)
        desk.send_chars(PASSWORD + "\n")
        try:
            desk.wait_until_succeeds(READY, timeout=45)
        except Exception:
            desk.screenshot("desk-session-sign-in-retry")
            if desk.execute(READY)[0] != 0 and desk.execute(GREETER)[0] == 0:
                desk.send_chars(PASSWORD + "\n")
            desk.wait_until_succeeds(READY, timeout=90)
        desk.wait_until_succeeds(GRIMOIRE, timeout=30)
        desk.wait_until_succeeds(SWAY, timeout=30)

    def signed_out(old_sway, old_app):
        desk.wait_until_fails(SWAY, timeout=30)
        desk.wait_until_fails(GRIMOIRE, timeout=30)
        desk.wait_until_succeeds(GREETER, timeout=60)
        desk.fail(f"test -d /proc/{old_sway} -o -d /proc/{old_app}")

    def writer_pids():
        return desk.succeed(SWAY).strip(), desk.succeed(GRIMOIRE).strip()

    def marker_in(marker, directory=MANUSCRIPT):
        return f"grep -rFq -- {shlex.quote(marker)} {shlex.quote(directory)}"

    def saved(marker):
        desk.wait_until_succeeds(marker_in(marker), timeout=25)

    def type_draft(marker):
        desk.send_key("ctrl-end")
        desk.send_key("ret")
        desk.send_chars(marker)

    def crash_paths(control):
        # Every chapter has a Scene One. The open one holds the words this test already saved.
        project = "/home/writer/Documents/Grimoire"
        scene = desk.succeed(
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

    def signal_dirty(signal, pid, marker):
        wait_ocr(r"Scene *One")
        scene, recovery = crash_paths("Killed draft")
        probe = dirty_probe(marker, scene, recovery)
        start = time.monotonic()
        type_draft(marker)
        final = time.monotonic()
        # Keys arrive in order. One more after the marker, and time to handle it, means the
        # marker itself is in the editor. Autosave waits two seconds after the last key.
        desk.send_key("x")
        time.sleep(1)
        desk.succeed(probe + f"kill -{signal} {int(pid)}")
        end = time.monotonic()
        assert end - final < 2 and end - start < 20, "Cannot prove signal preceded autosave"
        return scene, recovery

    def power_row(index):
        desk.send_key("f10")
        desk.send_key("w")  # Power's underlined mnemonic
        desk.send_key("home")
        for _ in range(index):
            desk.send_key("down")
        desk.send_key("ret")
        wait_ocr(r"Yes,? proceed")
        desk.send_key("right")

    def pick_up_recovery(marker):
        desk.succeed(marker_in(marker, RECOVERY))
        wait_ocr(r"[wu]ere never saved|[wu]ords kept")
        desk.send_key("ret")  # Keep the recovered words (default).
        saved(marker)

    def click_inside(window):
        rect = window["rect"]
        x, y = rect["x"] + rect["width"] // 2, rect["y"] + rect["height"] // 2
        sway(shlex.quote(f"seat seat0 cursor set {x} {y}; seat seat0 cursor press button1; seat seat0 cursor release button1"))

    def cpu_times(label):
        pids = writer_pids()
        hz = int(desk.succeed("getconf CLK_TCK"))

        def ticks():
            times = []
            for line in desk.succeed("cat " + " ".join(f"/proc/{pid}/stat" for pid in pids)).splitlines():
                fields = line.rsplit(")", 1)[1].split()
                times.append((int(fields[11]) + int(fields[12]), int(fields[19])))
            sway_time, app_time = times
            return sway_time, app_time

        before = ticks()
        desk.succeed("sleep 60", timeout=75)
        after = ticks()
        assert writer_pids() == pids and [t[1] for t in before] == [t[1] for t in after]
        sway_ticks = after[0][0] - before[0][0]
        app_ticks = after[1][0] - before[1][0]
        result = f"idle CPU {label}, 60 s: Grimoire {app_ticks / hz:.3f} s, sway {sway_ticks / hz:.3f} s (CLK_TCK={hz})"
        print(result)
        with (desk.out_dir / "desk-idle-cpu.txt").open("a") as report:
            print(result, file=report)
        return app_ticks

    def wait_for_lock_form(pid):
        desk.wait_until_succeeds(
            f"journalctl -b _PID={pid} --grep 'first form committed' && "
            f"journalctl -b _PID={pid} --grep 'compositor locked'", timeout=15,
        )

    def check_lock_scanout():
        # Same lock-form palette as wayland-lock.nix. Read every pixel, so neither
        # pane can remain visible outside the lock form. Park sway's cursor first.
        with tempfile.TemporaryDirectory() as tmp:
            frame = Path(tmp) / "pair-sleep.ppm"
            desk.send_monitor_command(f"screendump {frame}")
            with frame.open("rb") as ppm:
                assert ppm.readline() == b"P6\n"
                width, height = map(int, ppm.readline().split())
                assert ppm.readline() == b"255\n"
                pixels = bytearray(ppm.read())
            assert len(pixels) == width * height * 3 and any(pixels)
            for y in range(min(height, 40)):
                start = (y * width + 96) * 3
                pixels[start:start + 48 * 3] = bytes(48 * 3)
            ink = {(0, 0, 0), (255, 255, 255), (108, 108, 122), (222, 220, 212),
                   (70, 70, 84), (214, 173, 96), (75, 63, 44)}
            # The logo's four tiles, in the header's 17 rows of 16 pixels and nowhere else.
            tiles = {(74, 118, 248), (74, 248, 99), (248, 186, 74), (248, 74, 132)}
            form = 17 * 16 * width * 3
            for part, allowed in ((pixels[:form], ink | tiles), (pixels[form:], ink)):
                colours = set(zip(part[::3], part[1::3], part[2::3]))
                assert len(colours) > 1 and colours <= allowed, f"unexpected lock scanout colours: {colours - allowed}"

    with subtest("Sign out and restore Write above Outline at 60:40 with Outline focused"):
        disk = build_encrypted_disk(
            installer, keyboard_layout="qwerty", luks_passphrase=DISK_PASSWORD,
            username="writer", user_password=PASSWORD, hostname="wros-desk-session",
        )
        prepare_installed_disk(desk, disk)
        drain_console(desk)
        desk.start(allow_reboot=True)
        wait_for_plymouth_prompt(desk)
        desk.send_chars(DISK_PASSWORD + "\n")
        sign_in()
        wait_solo()
        find_action("Scene One")
        wait_ocr(r"Scene\s*One")
        find_action("Open Outline beside")
        wait_pair("splith", 0.50, 0)
        find_action("Split top-bottom")
        wait_pair("splitv", 0.50, 0)
        find_action("Set split to 60:40")
        wait_pair("splitv", 0.60, 0)
        type_draft("Signout draft")
        desk.send_key("ctrl-alt-tab")
        wait_pair("splitv", 0.60, 1)
        old_sway, old_app = writer_pids()
        sway_exit()
        signed_out(old_sway, old_app)
        sign_in()
        wait_pair("splitv", 0.60, 1)
        saved("Signout draft")
        wait_ocr(r"Ne[wu] (?:page|note)|Save search")

    with subtest("Restart WrOS and restore the same project, pair and focused view"):
        desk.send_key("ctrl-alt-tab")
        wait_pair("splitv", 0.60, 0)
        find_action("Scene One")
        type_draft("Restart draft")
        desk.send_key("ctrl-alt-tab")
        wait_pair("splitv", 0.60, 1)
        power_row(2)  # Power > Restart, then confirm.
        old_boot = desk.succeed("cat /proc/sys/kernel/random/boot_id").strip()
        drain_console(desk)
        desk.send_key("ret")
        desk.connected = False
        wait_for_plymouth_prompt(desk, timeout=180)
        desk.send_chars(DISK_PASSWORD + "\n")
        sign_in()
        assert desk.succeed("cat /proc/sys/kernel/random/boot_id").strip() != old_boot
        wait_pair("splitv", 0.60, 1)
        saved("Signout draft")
        saved("Restart draft")
        wait_ocr(r"Ne[wu] (?:page|note)|Save search")

    with subtest("SIGKILL of Grimoire keeps the autosaved draft and leaves no orphan window"):
        # Autosave runs two seconds after typing stops. A kill inside that window loses
        # those seconds in every mode; the pair must not make it worse.
        desk.send_key("ctrl-alt-tab")
        wait_pair("splitv", 0.60, 0)
        find_action("Scene One")
        old_sway, old_app = writer_pids()
        type_draft("Killed draft")
        saved("Killed draft")
        with subtest("test_signal_dirty_rejects_autosaved_marker"):
            scene, recovery = crash_paths("Killed draft")
            assert desk.execute(dirty_probe("Killed draft", scene, recovery) + "true")[0] == 10
        desk.succeed(f"kill -KILL {old_app}")
        signed_out(old_sway, old_app)
        sign_in()
        desk.succeed(marker_in("Killed draft"))
        first, second = wait_pair("splitv", 0.60, 0)
        assert str(first["pid"]) == str(second["pid"]) == desk.succeed(GRIMOIRE).strip()

    with subtest("SIGTERM of Grimoire saves the unsaved draft and signs out cleanly"):
        find_action("Scene One")
        old_sway, old_app = writer_pids()
        scene, recovery = signal_dirty("TERM", old_app, "Terminated draft")
        signed_out(old_sway, old_app)
        desk.succeed(marker_in("Terminated draft", scene))
        desk.fail(marker_in("Terminated draft", recovery))

    with subtest("SIGKILL of sway returns to sign-in with the draft saved or recoverable"):
        sign_in()
        wait_pair("splitv", 0.60, 0)
        find_action("Scene One")
        old_sway, old_app = writer_pids()
        scene, recovery = signal_dirty("KILL", old_sway, "Compositor draft")
        signed_out(old_sway, old_app)
        saved_by_exit = desk.execute(marker_in("Compositor draft", scene))[0] == 0
        if not saved_by_exit:
            desk.succeed(marker_in("Compositor draft", recovery))
        print(f"Compositor failure saved directly: {saved_by_exit}")
        sign_in()
        if not saved_by_exit:
            pick_up_recovery("Compositor draft")
        saved("Compositor draft")
        wait_pair("splitv", 0.60, 0)

    with subtest("Write and Study keep keyboard focus in their boxes after a click on the other tile"):
        desk.send_key("ctrl-alt-tab")
        wait_pair("splitv", 0.60, 1)
        find_action("Close this view")
        wait_solo()
        find_action("Open Study beside")
        wait_pair("splith", 0.50, 0)
        find_action("Split top-bottom")
        wait_pair("splitv", 0.50, 0)
        find_action("Set split to 60:40")
        _, study_window = wait_pair("splitv", 0.60, 0)
        desk.send_key("ctrl-k")
        wait_ocr(r"type to search")
        click_inside(study_window)
        desk.send_chars("ziggurat")
        wait_ocr(r"ziggurat")
        wait_ocr(r"nothing by that name")
        desk.send_key("esc")
        wait_pair("splitv", 0.60, 0)
        desk.send_key("ctrl-alt-tab")  # This must work after Esc dismisses Write's box.
        write_window, _ = wait_pair("splitv", 0.60, 1)
        desk.send_key("f")
        wait_ocr(r"saved search title")
        click_inside(write_window)
        desk.send_chars("waterwheel")
        wait_ocr(r"[wu]ater[wu]heel")
        desk.send_key("esc")
        wait_pair("splitv", 0.60, 1)
        desk.send_key("ctrl-alt-tab")
        wait_pair("splitv", 0.60, 0)
        desk.send_key("ctrl-s")
        time.sleep(4)  # saving has had its time
        desk.fail(marker_in("waterwheel"))
        desk.fail(marker_in("ziggurat"))

    with subtest("Three views (Write | read over Outline): directional focus, restore, close back to one, and idle CPU"):
        desk.send_key("ctrl-alt-tab")
        wait_pair("splitv", 0.60, 1)
        find_action("Close this view")
        wait_solo()
        wait_ocr(r"Compositor draft")
        time.sleep(3)
        solo = cpu_times("Write alone")
        # Build Write | (read over Outline)
        find_action("Open read beside")
        wait_pair("splith", 0.50, 0)
        desk.send_key("ctrl-alt-right")
        wait_pair("splith", 0.50, 1)
        find_action("Open Outline below")
        wait_three_nested(VIEW_1)
        # Directional focus across all three views
        desk.send_key("ctrl-alt-down")
        wait_three_nested(VIEW_2)
        desk.send_key("ctrl-alt-left")
        wait_three_nested(PRIMARY)
        desk.send_key("ctrl-alt-right")
        wait_three_nested(VIEW_1)
        # Idle CPU with three open views must stay within twice single-view CPU
        wait_ocr(r"Compositor draft")
        time.sleep(3)
        three_cpu = cpu_times("Write with read over Outline")
        assert three_cpu <= 2 * solo, f"3-view Grimoire CPU {three_cpu} ticks exceeds twice single-view {solo} ticks"
        # Sign out and restore the 3-view layout
        old_sway, old_app = writer_pids()
        sway_exit()
        signed_out(old_sway, old_app)
        sign_in()
        wait_three_nested(VIEW_1)
        # Close back to one view. Closing read hands focus to Outline, the neighbour that
        # takes its space; closing Outline then leaves Write alone.
        find_action("Close this view")
        wait_pair("splith", 0.50, 1)
        find_action("Close this view")
        wait_solo()
        # Re-open Write beside Outline for the sleep subtest
        find_action("Open Outline beside")
        wait_pair("splith", 0.50, 0)

    with subtest("A keyboard layout on trial is on the desk, and goes again"):
        def colemak():
            inputs = json.loads(sway("-t get_inputs"))
            names = [i["xkb_active_layout_name"] for i in inputs if i["type"] == "keyboard"]
            assert names, inputs
            return ["colemak" in name.lower() for name in names]

        assert not any(colemak())
        desk.succeed("/run/current-system/sw/libexec/wros-keyboard preview colemak")
        for wanted in (True, False):
            deadline = time.monotonic() + 30
            while not all(now == wanted for now in colemak()):
                assert time.monotonic() < deadline, f"Colemak is wanted: {wanted}"
                time.sleep(0.5)

    with subtest("Tabs, focus mode, desks and boxes over the desk"):
        # Tabs: one window, the names of both views at its top. Again twice: side by side.
        desk.send_key("ctrl-alt-t")
        wait_solo()
        wait_tabs()
        desk.send_key("ctrl-alt-t")
        desk.send_key("ctrl-alt-t")
        wait_pair("splith", 0.50, 0)
        # Focus mode covers the bars, and gives them back.
        desk.send_key("ctrl-d")
        full_screen(PRIMARY)
        desk.send_key("ctrl-d")
        wait_pair("splith", 0.50, 0)
        # A box of the desk is wider than half the screen and changes no window.
        desk.send_key("ctrl-k")
        wait_ocr(r"type to search")
        wait_pair("splith", 0.50, 0)
        desk.send_key("esc")
        # Outline goes to the second desk, and Write stays on the first.
        desk.send_key("ctrl-alt-tab")
        wait_pair("splith", 0.50, 1)
        desk.send_key("meta_l-ctrl-shift-2")
        wait_solo()
        wait_ocr(r"Ne[wu] (?:page|note)|Save search")
        old_sway, old_app = writer_pids()
        sway_exit()
        signed_out(old_sway, old_app)
        sign_in()
        wait_solo()
        wait_ocr(r"Ne[wu] (?:page|note)|Save search")
        desk.send_key("meta_l-ctrl-1")
        wait_solo()
        wait_ocr(r"Compositor draft")
        # And back beside Write for the sleep below.
        desk.send_key("meta_l-ctrl-2")
        wait_ocr(r"Ne[wu] (?:page|note)|Save search")
        desk.send_key("meta_l-ctrl-shift-1")
        wait_pair("splith", 0.50, 1)
        desk.send_key("ctrl-alt-tab")
        wait_pair("splith", 0.50, 0)

    with subtest("Power Sleep covers both views before suspend and restores the focused tile after resume"):
        find_action("Scene One")
        type_draft("Before sleep draft")
        desk.send_key("ctrl-alt-tab")
        wait_pair("splith", 0.50, 1)
        # Keep the real assert-suspend guard and sleep payload. A VM-only pre-start
        # step gives the host time to inspect coverage after the guard has passed,
        # then arranges an RTC wake immediately before the VM goes to sleep.
        desk.succeed("grep -w mem /sys/power/state && test -w /sys/class/rtc/rtc0/wakealarm")
        override_dir = "/run/systemd/system/systemd-suspend.service.d"
        override = f"{override_dir}/zz-pair-sleep-probe.conf"
        reached, release = "/run/pair-sleep-guarded", "/run/pair-sleep-release"
        payload = (f"touch {reached}; until test -f {release}; do sleep 0.1; done; "
                   "exec ${pkgs.util-linux}/bin/rtcwake -m no -s 8")
        # Use a separate test script to avoid nested shell quoting in the unit.
        probe = "/run/pair-sleep-probe.sh"
        config = f"[Service]\nExecStartPre=/bin/sh -c 'timeout 35 /bin/sh {probe}'\n"
        desk.succeed(f"mkdir -p {override_dir}; printf %s {shlex.quote(payload)} > {probe}; "
                     f"printf %s {shlex.quote(config)} > {override}; systemctl daemon-reload")
        try:
            unit = desk.succeed("systemctl cat systemd-suspend.service")
            assert unit.index("assert-suspend") < unit.index(f"timeout 35 /bin/sh {probe}"), unit
            sway(shlex.quote("seat seat0 cursor set 100 8"))
            power_row(1)  # Power > Sleep, then confirm.
            cursor = desk.succeed("journalctl -b -n 1 -o cat --show-cursor | sed -n 's/^-- cursor: //p'").strip()
            assert cursor
            desk.send_key("ret")
            desk.wait_until_succeeds(f"test -f {reached}", timeout=30)
            pid = desk.succeed(LOCKER + " -o").strip()
            wait_for_lock_form(pid)
            journal = desk.succeed(f"journalctl --sync && journalctl -b -o cat --after-cursor={shlex.quote(cursor)}")
            # The handoff logs coverage just before it asks logind to sleep. The
            # compositor must have confirmed it first, and nothing is unlocked yet.
            assert journal.index("compositor locked") < journal.index("lock screen covers the desk"), journal
            assert "locker exited" not in journal, journal
            desk.screenshot("pair-before-suspend")
            check_lock_scanout()
            desk.succeed(f"touch {release}")
            desk.wait_until_succeeds(
                f"journalctl -b -k --after-cursor={shlex.quote(cursor)} --grep 'PM: suspend exit'", timeout=35,
            )
            assert desk.succeed(LOCKER + " -o").strip() == pid
            check_lock_scanout()
            # Awake but still locked: writing must wait for the password (#243).
            time.sleep(2)
            journal = desk.succeed(f"journalctl --sync && journalctl -b -o cat --after-cursor={shlex.quote(cursor)}")
            assert "writing display resumed" not in journal, journal

            # Still locked, the lid closes: it sleeps again behind the same lock (#289).
            desk.succeed(f"rm -f {reached} {release}")
            again = desk.succeed("journalctl -b -n 1 -o cat --show-cursor | sed -n 's/^-- cursor: //p'").strip()
            lid(closed=True)
            desk.wait_until_succeeds(f"test -f {reached}", timeout=30)
            assert desk.succeed(LOCKER + " -o").strip() == pid
            check_lock_scanout()
            lid(closed=False)
            desk.succeed(f"touch {release}")
            desk.wait_until_succeeds(
                f"journalctl -b -k --after-cursor={shlex.quote(again)} --grep 'PM: suspend exit'", timeout=35,
            )
            # Open again, it stays awake for the password.
            desk.succeed(f"rm -f {reached}")
            time.sleep(5)
            desk.fail(f"test -f {reached}")
            assert desk.succeed(LOCKER + " -o").strip() == pid
            journal = desk.succeed(f"journalctl --sync && journalctl -b -o cat --after-cursor={shlex.quote(cursor)}")
            assert "asking for sleep behind the lock" in journal, journal
            assert "writing display resumed" not in journal, journal

            desk.send_chars(PASSWORD + "\n")
            desk.wait_until_fails(LOCKER, timeout=30)
            desk.wait_until_succeeds(
                f"journalctl -b -o cat --after-cursor={shlex.quote(cursor)} | grep 'writing display resumed after unlock'",
                timeout=15,
            )
            # Writing came back only after the lock itself had let go.
            journal = desk.succeed(f"journalctl --sync && journalctl -b -o cat --after-cursor={shlex.quote(cursor)}")
            assert journal.count("writing display resumed") == 1, journal
            assert journal.index("locker exited with exit status: 0") < journal.index("writing display resumed"), journal
            wait_pair("splith", 0.50, 1)
            saved("Before sleep draft")
            desk.send_key("ctrl-alt-tab")
            wait_pair("splith", 0.50, 0)
            find_action("Scene One")
            type_draft("Resumed draft")
            saved("Resumed draft")

            # Sleep can be refused. It stays locked and on, with the writing session behind it (#298).
            def refused_sleep():
                desk.succeed("systemd-run --unit=test-no-sleep systemd-inhibit --what=sleep --mode=block $(command -v sleep) infinity")
                desk.wait_until_succeeds("systemd-inhibit --list --no-legend | grep -w sleep | grep -w block", timeout=30)
                power_row(1)
                cursor = desk.succeed("journalctl -b -n 1 -o cat --show-cursor | sed -n 's/^-- cursor: //p'").strip()
                desk.send_key("ret")
                desk.wait_until_succeeds(
                    f"journalctl -b -o cat --after-cursor={shlex.quote(cursor)} | grep 'sleep was refused'", timeout=30,
                )
                wait_for_lock_form(desk.succeed(LOCKER + " -o").strip())
                return cursor

            app = writer_pids()
            refused_sleep()
            desk.succeed("systemctl stop test-no-sleep")
            desk.send_chars(PASSWORD + "\n")
            desk.wait_until_fails(LOCKER, timeout=30)
            wait_ocr("didn.t sleep")
            assert writer_pids() == app

            # Shut, it asks again until it can sleep. Then there's nothing to say.
            cursor = refused_sleep()
            desk.succeed(f"touch {release}")
            lid(closed=True)
            # Refused with the lid shut too, and nothing but WrOS asks after that.
            desk.wait_until_succeeds(
                f"test $(journalctl -b -o cat --after-cursor={shlex.quote(cursor)} | grep -c 'sleep was refused') -ge 3",
                timeout=150,
            )
            desk.succeed("systemctl stop test-no-sleep")
            desk.wait_until_succeeds(
                f"journalctl -b -k --after-cursor={shlex.quote(cursor)} --grep 'PM: suspend exit'", timeout=75,
            )
            lid(closed=False)
            # At once, while the screen comes back on: nothing typed may go missing (#315).
            desk.send_chars(PASSWORD + "\n")
            desk.wait_until_fails(LOCKER, timeout=30)
            assert writer_pids() == app
            find_action("Scene One")
            type_draft("Slept in the end")
            saved("Slept in the end")
        finally:
            desk.succeed(f"touch {release}; rm -f {override}; systemctl daemon-reload")
  '';
}
