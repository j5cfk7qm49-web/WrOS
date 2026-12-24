{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-live-rescue";

  nodes.live = {
    imports = [ liveModule ];
    virtualisation = {
      memorySize = 2560;
      cores = 2;
      emptyDiskImages = [ 8192 256 ];
    };
    # The test driver usually connects once multi-user.target starts.
    specialisation.rescue.configuration.systemd.services.backdoor.wantedBy = [
      "wros-live-rescue.target"
    ];
  };

  testScript = { nodes, ... }: ''
    ${encryptedDisk.pythonPreamble}

    disk_img = build_encrypted_disk(live, keyboard_layout="qwerty")
    rescue = create_machine(
        start_command=(
            "${nodes.live.specialisation.rescue.configuration.system.build.vm}"
            "/bin/run-live-vm"
        ),
        name="rescue",
    )
    shutil.copyfile(disk_img, rescue.state_dir / "empty0.qcow2")

    rescue.start()
    try:
        rescue.wait_for_unit("wros-live-rescue.target")
        rescue.wait_for_unit("wros-live-rescue.service")
        rescue.wait_until_tty_matches("1", "Enter passphrase for /dev/vdb2:")
        assert rescue.succeed("ps -C wros-rescue -o euid=,tty=").split() == ["0", "tty1"]
        rescue.fail(
            "systemctl is-active greetd.service wros-live-session.service getty@tty1.service"
        )
        # The whole repair: unlock, mount, run the installed system's engine in the chroot, and
        # lock the disk again; then the menu offers the next step.
        rescue.send_chars("colemak-passphrase\n")
        rescue.wait_until_tty_matches("1", "Rescue finished", timeout=600)
        rescue.wait_until_tty_matches("1", "Choose:")
        rescue.fail("test -e /dev/mapper/wros_crypt")
        rescue.fail("mountpoint -q /target")
        # Duplicate labels on a second disposable disk. Intercept chroot
        # so the probes never switch profiles or run a bootloader.
        rescue.succeed("mkdir -p /run/probes /mnt; head -c 32 /dev/urandom > /run/probes/key")
        rescue.succeed("printf 'label: gpt\\nsize=64M,type=U\\ntype=L\\n' | sfdisk /dev/vdc; udevadm settle")
        rescue.succeed("${pkgs.dosfstools}/bin/mkfs.vfat -n WROS-ESP /dev/vdc1")
        rescue.succeed("cryptsetup luksFormat --batch-mode --label WROS-LUKS --pbkdf pbkdf2 "
                       "--key-file /run/probes/key /dev/vdc2")
        rescue.succeed("set -e; cryptsetup open --key-file /run/probes/key /dev/vdc2 fixture; "
                       "mkfs.ext4 -L WROS-ROOT /dev/mapper/fixture; mount /dev/mapper/fixture /mnt; "
                       "mkdir -p /mnt/etc/wros; touch /mnt/etc/wros/release; umount /mnt; "
                       "cryptsetup close fixture; udevadm settle")

        def wrap(name, body):
            path = f"/run/probes/{name}"
            rescue.succeed(f"printf '%s\\n' '#!${pkgs.bash}/bin/bash' {shlex.quote(body)} > {path}; chmod 700 {path}")

        wrap("cryptsetup", """
            if [ "$1" = open ]; then
                shift
                exec ${pkgs.cryptsetup}/bin/cryptsetup open --key-file /run/probes/key "$@"
            fi
            exec ${pkgs.cryptsetup}/bin/cryptsetup "$@"
        """)
        wrap("mount", """
            if [ "$MODE" = fail ] && [[ "$*" == *" /target/proc" ]]; then exit 1; fi
            exec ${pkgs.util-linux}/bin/mount "$@"
        """)
        wrap("chroot", """
            touch /run/probes/entered
            case $MODE in
              pair) findmnt -rn -M /target/boot -S /dev/vdc1 || exit 1 ;;
              interrupt) kill -INT "$PPID" ;;
              transient|busy)
                seconds=1
                if [ "$MODE" = busy ]; then seconds=60; fi
                rm -f /run/probes/holding
                (touch /run/probes/holding; exec sleep "$seconds") </dev/mapper/wros_crypt >/dev/null 2>&1 &
                echo $! >/run/probes/holder
                # Until it has the disk open, the cleanup could win.
                until [ -e /run/probes/holding ]; do
                  kill -0 "$!" || exit 1
                  sleep 0.05
                done
                ;;
            esac
        """)

        def probe(mode, args="--device /dev/vdc2", ok=False):
            rescue.succeed("rm -f /run/probes/entered")
            cmd = f"MODE={mode} WROS_RESCUE_TEST_PATH=/run/probes:$PATH ${wrosPackages.paths.helperPaths.rescue} {args}"
            code, output = rescue.execute(f"script -qec {shlex.quote(cmd)} /dev/null </dev/null", timeout=60)
            assert (code == 0) == ok, (code, output)
            if not ok:
                assert "Rescue finished" not in output, output
            rescue.fail("mountpoint -q /target")
            if mode != "busy":
                rescue.fail("test -e /dev/mapper/wros_crypt")
            return output

        with subtest("test_rescue_device_pair"):
            foreign = rescue.succeed("sha256sum /dev/vdb1")
            assert "several LUKS" in probe("auto", "")
            # Repair and rollback both work on this disk's own boot partition.
            for args in ("--device /dev/vdc2", "--device /dev/vdc2 --rollback"):
                probe("pair", args, ok=True)
                rescue.succeed("test -f /run/probes/entered")
            rescue.succeed("${pkgs.dosfstools}/bin/fatlabel /dev/vdc1 OTHER; udevadm trigger /dev/vdc1; udevadm settle")
            for args in ("--device /dev/vdc2", "--device /dev/vdc2 --rollback"):
                probe("missing", args)
                rescue.fail("test -e /run/probes/entered")
            assert rescue.succeed("sha256sum /dev/vdb1") == foreign

        with subtest("test_rescue_busy_mapper"):
            rescue.succeed("${pkgs.dosfstools}/bin/fatlabel /dev/vdc1 WROS-ESP; udevadm trigger /dev/vdc1; udevadm settle")
            probe("fail")
            rescue.fail("test -e /run/probes/entered")
            probe("interrupt")
            probe("transient", ok=True)
            assert "may remain unlocked" in probe("busy")
            # The holder may already have gone with the probe's terminal.
            rescue.execute("kill $(cat /run/probes/holder)")
            rescue.wait_until_succeeds("cryptsetup close wros_crypt")
        rescue.shutdown()
    finally:
        rescue.release()
  '';
}
