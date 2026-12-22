{ pkgs, lib, wrosPackages }:
let
  stickFirmware = pkgs.runCommand "wros-stick-test-firmware" {} ''
    mkdir -p "$out/lib/firmware"
    printf 'mountless stick firmware payload\n' > "$out/lib/firmware/wros-stick-test.bin"
    ln -s wros-stick-test.bin "$out/lib/firmware/wros-stick-alias.bin"
  '';

  stickMeta = pkgs.runCommand "wros-stick-test-firmware.json" {
    nativeBuildInputs = [ pkgs.coreutils pkgs.jq pkgs.nix ];
  } ''
    nar="$TMPDIR/fw.nar"
    nix-store --dump ${stickFirmware} > "$nar"
    jq -n \
      --arg store_path "${stickFirmware}" \
      --arg nar_sha256 "$(sha256sum "$nar" | cut -d' ' -f1)" \
      --argjson nar_size "$(stat -c %s "$nar")" \
      '{$store_path, $nar_sha256, $nar_size}' > "$out"
  '';

  vfatStickImage = pkgs.runCommand "wros-fw-stick-vfat.img" {
    nativeBuildInputs = [ pkgs.dosfstools pkgs.mtools pkgs.squashfsTools pkgs.util-linux ];
  } ''
    mkdir -p stage
    cp -a ${stickFirmware} "stage/$(basename ${stickFirmware})"
    mksquashfs stage nix-store.squashfs -quiet -noappend
    truncate -s 40M "$out"
    printf 'label: dos\nstart=2048, type=c\n' | sfdisk "$out"
    truncate -s 39M part.img
    mkfs.vfat -F 32 -n WROS_LIVE part.img
    mcopy -i part.img nix-store.squashfs ::/nix-store.squashfs
    dd if=part.img of="$out" bs=1M seek=1 conv=notrunc
  '';
in
pkgs.testers.runNixOSTest {
  name = "wros-firmware-stick-mountless";
  defaults.virtualisation.restrictNetwork = true;

  nodes.machine = { ... }: {
    environment.systemPackages = [
      pkgs.python3
      pkgs.util-linux
      wrosPackages.wros-helpers
    ];
    nix.settings.experimental-features = [ "nix-command" ];
    virtualisation.qemu.options = [
      "-device qemu-xhci,id=fw-xhci"
      "-drive if=none,id=fw-stick,format=raw,readonly=on,file=${vfatStickImage}"
      "-device usb-storage,bus=fw-xhci.0,drive=fw-stick,removable=on"
    ];
  };

  testScript = ''
    import json
    import textwrap
    from pathlib import Path

    meta = json.loads(Path("${stickMeta}").read_text())
    store_path = meta["store_path"]
    nar_sha256 = meta["nar_sha256"]
    nar_size = meta["nar_size"]
    engine_path = "${wrosPackages.wros-helpers}/lib/wros-update/engine.py"

    machine.start()
    machine.wait_for_unit("multi-user.target")

    # Wait for the QEMU removable USB stick partition with label WROS_LIVE to appear.
    machine.wait_until_succeeds(
        "lsblk -rn -o PATH,FSTYPE,LABEL,TYPE,RM,TRAN,PKNAME,NAME | grep -F 'WROS_LIVE'",
        timeout=60,
    )
    stick_dev = machine.succeed(
        "lsblk -rn -o PATH,LABEL | awk '$2 == \"WROS_LIVE\" { print $1; exit }'"
    ).strip()
    assert stick_dev.startswith("/dev/"), f"unexpected stick device: {stick_dev!r}"

    with subtest("Test firmware package is absent from /nix/store before stick import"):
        machine.fail(f"nix-store --check-validity {store_path}")
        # The test VM shares the host's /nix/store, where this package was built, so the files
        # can be visible; the guest's Nix database is what says it is not installed.

    with subtest("Import verified firmware from unmounted USB stick via sandboxed reader"):
        runner_script = textwrap.dedent(f"""
            import importlib.machinery, importlib.util
            from pathlib import Path

            loader = importlib.machinery.SourceFileLoader("wros_engine", "{engine_path}")
            spec = importlib.util.spec_from_loader(loader.name, loader)
            engine = importlib.util.module_from_spec(spec)
            loader.exec_module(engine)

            entries = {{
                "wros_stick_test": {{
                    "store_path": {store_path!r},
                    "nar_size": {nar_size!r},
                    "nar_sha256": {nar_sha256!r},
                }},
            }}
            outcome = engine.import_stick_firmware(
                entries,
                media_root=Path("/run/wros-update/media"),
                sets_dir=Path("/nix/var/wros/firmware"),
                run=engine._base.default_runner,
            )
            assert outcome is None, f"unexpected outcome: {{outcome!r}}"
        """)
        # Leave a partial image in the same DynamicUser cache as an interrupted reader.
        # A failed import must clean it without granting the parser any mount privileges.
        for attempt in range(2):
            machine.fail(
                "systemd-run --wait --collect -p DynamicUser=yes -p CacheDirectory=wros-stick-reader "
                "-p Environment=PATH=/run/current-system/sw/bin "
                "sh -ec 'cd \"$CACHE_DIRECTORY\"; mkdir wros-stick-abcdefgh; "
                "head -c 1048576 /dev/zero > wros-stick-abcdefgh/nix-store.squashfs; kill -KILL $$'"
            )
            machine.succeed("test -f /var/cache/wros-stick-reader/wros-stick-abcdefgh/nix-store.squashfs")
            wrong = ("0" if nar_sha256[0] != "0" else "1") + nar_sha256[1:]
            refused = runner_script.replace(nar_sha256, wrong)
            machine.fail(f"python3 -I - <<'PY'\n{refused}\nPY")
            machine.fail(f"nix-store --check-validity {store_path}")
            machine.fail("test -e /var/cache/wros-stick-reader/wros-stick-abcdefgh")
            assert stick_dev not in machine.succeed("cat /proc/self/mountinfo")

        machine.succeed(f"python3 -I - <<'PY'\n{runner_script}\nPY")

        # Verify the package landed in /nix/store with exact payload and relative symlink.
        machine.succeed(f"nix-store --check-validity {store_path}")
        payload = machine.succeed(f"cat {store_path}/lib/firmware/wros-stick-test.bin").strip()
        assert payload == "mountless stick firmware payload", payload
        alias = machine.succeed(f"readlink {store_path}/lib/firmware/wros-stick-alias.bin").strip()
        assert alias == "wros-stick-test.bin", alias

        # Verify no kernel mount of the stick device or squashfs occurred.
        mountinfo = machine.succeed("cat /proc/self/mountinfo")
        assert stick_dev not in mountinfo, f"stick device appeared in mountinfo: {mountinfo}"
        assert "/run/wros-update/media" not in mountinfo, f"media mount appeared: {mountinfo}"
        machine.fail("test -e /run/wros-update/media")
        kernel_log = machine.succeed("journalctl -k --no-pager")
        assert "FAT-fs" not in kernel_log, f"unexpected kernel FAT-fs log: {kernel_log}"
        assert "squashfs:" not in kernel_log, f"unexpected kernel squashfs log: {kernel_log}"

    with subtest("Tampered expected hash is refused without mounting the stick"):
        bad_sha = ("0" if nar_sha256[0] != "0" else "1") + nar_sha256[1:]
        bad_script = textwrap.dedent(f"""
            import importlib.machinery, importlib.util
            from pathlib import Path

            loader = importlib.machinery.SourceFileLoader("wros_engine", "{engine_path}")
            spec = importlib.util.spec_from_loader(loader.name, loader)
            engine = importlib.util.module_from_spec(spec)
            loader.exec_module(engine)

            entries = {{
                "wros_stick_test": {{
                    "store_path": {store_path!r},
                    "nar_size": {nar_size!r},
                    "nar_sha256": {bad_sha!r},
                }},
            }}
            try:
                engine.import_stick_firmware(
                    entries,
                    media_root=Path("/run/wros-update/media"),
                    sets_dir=Path("/nix/var/wros/firmware"),
                    run=engine._base.default_runner,
                )
            except ValueError as exc:
                assert "failed SHA-256 or size check" in str(exc), str(exc)
            else:
                raise AssertionError("expected hash mismatch to fail")
        """)
        machine.succeed(f"python3 -I - <<'PY'\n{bad_script}\nPY")
        mountinfo_after = machine.succeed("cat /proc/self/mountinfo")
        assert stick_dev not in mountinfo_after
        assert "/run/wros-update/media" not in mountinfo_after
  '';
}
