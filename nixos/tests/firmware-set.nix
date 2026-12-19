{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };

  generation = name: { config, pkgs, lib, ... }:
    let
      inherit (config.boot.kernelPackages) kernel kernelModuleMakeFlags;
      testFirmware = kernel.stdenv.mkDerivation {
        name = "test-firmware-${kernel.modDirVersion}";
        nativeBuildInputs = kernel.moduleBuildDependencies;
        hardeningDisable = [ "pic" "format" ];
        dontStrip = true;  # Kbuild strips before signing.
        unpackPhase = ''
          tar -xOf ${kernel.src} --wildcards '*/lib/test_firmware.c' > test_firmware.c
          printf '%s\n' 'obj-m := test_firmware.o' > Makefile
        '';
        buildPhase = ''
          make -C ${kernel.dev}/lib/modules/${kernel.modDirVersion}/build \
            ${lib.escapeShellArgs kernelModuleMakeFlags} M="$PWD" modules
        '';
        installPhase = ''
          # Nixpkgs' Kbuild flags generate the .ko.cer that the module aggregator needs.
          make -C ${kernel.dev}/lib/modules/${kernel.modDirVersion}/build \
            ${lib.escapeShellArgs kernelModuleMakeFlags} M="$PWD" modules_install \
            DEPMOD=true INSTALL_MOD_PATH="$out" INSTALL_MOD_DIR=extra INSTALL_MOD_STRIP=1
          test -s "$out/lib/modules/${kernel.modDirVersion}/extra/test_firmware.ko.cer"
        '';
      };
      firmware = phase: pkgs.writeTextFile {
        name = "wros-test-firmware-${phase}-${name}";
        destination = "/lib/firmware/wros-test-${phase}.bin";
        text = "${phase} ${name}\n";
      };
    in
    {
      # Build the test driver against the stock kernel used by WrOS.
      boot.extraModulePackages = [ testFirmware ];
      boot.initrd.kernelModules = [ "test_firmware" ];
      boot.initrd.systemd.services.wros-test-firmware = {
        wantedBy = [ "initrd.target" ];
        before = [ "initrd.target" ];
        after = [ "systemd-modules-load.service" ];
        unitConfig.DefaultDependencies = false;
        serviceConfig.Type = "oneshot";
        script = ''
          test "$(cat /sys/module/firmware_class/parameters/path)" = /wros-firmware
          printf '%s' wros-test-early.bin > /sys/devices/virtual/misc/test_firmware/trigger_request
          test "$(cat /dev/test_firmware)" = 'early ${name}'
          test ! -e /wros-firmware/wros-test-late.bin
          printf '%s\n' 'early ${name}' > /run/wros-test-firmware
        '';
      };

      # The QEMU disk and its PCI transport give detection two different modules.
      # The fixture packages come with the system, as the Stream's seed packages do.
      system.systemBuilderCommands = lib.mkAfter ''
        describe_firmware() {
          local nar="$TMPDIR/wros-test-firmware.nar"
          ${pkgs.nix}/bin/nix-store --dump "$1" > "$nar"
          ${pkgs.jq}/bin/jq -n --arg store_path "$1" --arg module "$2" --argjson initrd "$3" \
            --arg nar_sha256 "$(sha256sum "$nar" | cut -d' ' -f1)" \
            --argjson nar_size "$(stat -c %s "$nar")" \
            '{$store_path, $nar_sha256, $nar_size, modules: [$module], $initrd}'
        }
        ${pkgs.jq}/bin/jq \
          --argjson early "$(describe_firmware ${firmware "early"} virtio_blk true)" \
          --argjson late "$(describe_firmware ${firmware "late"} virtio_pci false)" \
          '.packages += {"wros-test-early": $early, "wros-test-late": $late}' \
          "$out/wros-firmware.json" > "$out/test-table.json"
        mv "$out/test-table.json" "$out/wros-firmware.json"
      '';
    };
in
pkgs.testers.runNixOSTest {
  name = "wros-firmware-set";
  defaults.virtualisation.restrictNetwork = true;

  nodes = {
    installer = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.installed.system.build.toplevel) ]; };
    installed = encryptedDisk.mkInstalledNode {
      imports = [ (generation "first") ];
      wros.updates.trustDir = ./keys;
      environment.systemPackages = [ pkgs.python3 ];
      environment.etc."wros/update-upstream-url".text = "http://127.0.0.1:8000/upstream/\n";
    };
    updated = encryptedDisk.mkInstalledNode {
      imports = [ (generation "second") ];
      environment.etc."wros/version".text = lib.mkForce "0.1.0~rc33\n";
    };
  };

  testScript = { nodes, ... }:
    let
      rc32 = import ./rc32-update-engines.nix { inherit pkgs; };
      unsigned = import ../pkgs/update-bundle.nix {
        inherit pkgs lib;
        version = "0.1.0~rc33";
        src = ../..;
        baselineToplevel = nodes.installed.system.build.toplevel;
        systemToplevel = nodes.updated.system.build.toplevel;
      };
      signed = pkgs.runCommand "wros-rc32-firmware-test-channel" {
        nativeBuildInputs = [ pkgs.coreutils pkgs.gnupg pkgs.python3 ];
      } ''
        mkdir "$out"
        cp -r ${unsigned}/. "$out/"
        chmod u+w "$out/cache" "$out/cache/nar" "$out/closure-manifest.json"
        # Serve a non-firmware package from the local upstream mirror. Keep the early and
        # late firmware with the system cache, as the signed release does for the Stream seed.
        python3 - "$out" <<'PY'
        import json, sys
        from pathlib import Path
        bundle = Path(sys.argv[1])
        manifest_path = bundle / 'closure-manifest.json'
        manifest = json.loads(manifest_path.read_bytes())
        files = manifest['cache_files']
        package = next(item['store_path'] for item in files
                       if item['path'].startswith('cache/nar/') and item['store_path']
                       and item['store_path'] != manifest['toplevel']
                       and 'firmware' not in Path(item['store_path']).name)
        for item in files:
            if item.get('store_path') == package:
                relative = item['path'].removeprefix('cache/')
                mirror = bundle / 'upstream' / relative
                mirror.parent.mkdir(parents=True, exist_ok=True)
                (bundle / item['path']).rename(mirror)
                item['url'] = 'https://cache.nixos.org/' + relative
        manifest['thin'] = True
        manifest_path.write_text(json.dumps(manifest) + '\n')
        PY
        hash=$(sha256sum "$out/closure-manifest.json" | cut -d' ' -f1)
        size=$(stat -c %s "$out/closure-manifest.json")
        {
          echo 'Origin: WrOS'
          echo 'Label: WrOS NixOS updates'
          echo 'Suite: wros-nixos-updates'
          # The rc32 test driver also uses a fixed clock, so cached fixtures stay valid.
          echo 'Date: Sun, 01 Jan 2040 00:00:00 +0000'
          echo 'Valid-Until: Sun, 15 Jan 2040 00:00:00 +0000'
          echo 'Architectures: amd64'
          echo 'SHA256:'
          echo " $hash $size closure-manifest.json"
        } > "$out/Release"
        export GNUPGHOME="$TMPDIR/gnupg"
        mkdir -m 0700 "$GNUPGHOME"
        gpg --batch --import ${./keys/test-signer.sec.asc}
        gpg --batch --yes --clearsign --output "$out/InRelease" "$out/Release"
      '';
    in ''
    ${encryptedDisk.pythonPreamble}

    first = "${nodes.installed.system.build.toplevel}"
    second = "${nodes.updated.system.build.toplevel}"
    profile = "/nix/var/nix/profiles/system"
    trigger = "/sys/devices/virtual/misc/test_firmware/trigger_request"
    disk_password = "writer-disk-passphrase"

    disk_img = build_encrypted_disk(installer, keyboard_layout="qwerty", luks_passphrase=disk_password)
    prepare_installed_disk(installed, disk_img)

    def boot_and_unlock():
        installed.start(allow_reboot=True)
        wait_for_disk_prompt(installed)
        unlock_at_prompt(installed, disk_password)
        installed.wait_for_unit("multi-user.target")
        installed.wait_for_unit("wros-boot-ok.service")

    def check_firmware(system, name):
        generation = Path(system).name
        expected = f"/nix/var/wros/firmware/{generation}/lib/firmware"
        assert installed.succeed("readlink -f /run/current-system").strip() == system
        assert installed.succeed("readlink /lib/firmware").strip() == expected
        installed.succeed(f"test -s /boot/kernels/{generation}-secrets")
        assert installed.succeed("cat /run/wros-test-firmware").strip() == f"early {name}"
        installed.succeed(
            f'test "$(cat /sys/module/firmware_class/parameters/path)" = "$(readlink {system}/firmware)"'
        )
        installed.succeed(f"printf %s wros-test-late.bin > {trigger}")
        assert installed.succeed("cat /dev/test_firmware").strip() == f"late {name}"

    with subtest("GRUB boots the first installed firmware set"):
        boot_and_unlock()
        check_firmware(first, "first")

    with subtest("GRUB boots the firmware brought by the shipped rc32 online updater"):
        second_set = f"/nix/var/wros/firmware/{Path(second).name}"
        installed.fail(f"test -e {second_set}")
        installed.fail(f"nix-store --check-validity {second}")
        installed.copy_from_host("${signed}", "/srv/rc33-channel")
        installed.copy_from_host("${rc32}", "/srv/rc32")
        installed.copy_from_host("${./rc32-stage.py}", "/srv/rc32-stage.py")
        installed.succeed("systemd-run --unit channel -p WorkingDirectory=/srv/rc33-channel python3 -m http.server 8000 --bind 127.0.0.1")
        installed.wait_for_open_port(8000)
        installed.succeed(
            "python3 -I /srv/rc32-stage.py /srv/rc32/nixos/scripts/wros-update-engine.py "
            "http://127.0.0.1:8000/ 2040-01-02T00:00:00+00:00"
        )
        installed.succeed("journalctl -u channel | grep -F 'GET /upstream/nar/'")
        installed.succeed(f"test -f {second_set}/packages.json")
        installed.shutdown()
        boot_and_unlock()
        check_firmware(second, "second")
        assert installed.succeed("cat /etc/wros/version").strip() == "0.1.0~rc33"

    with subtest("An older generation keeps its existing archive when regeneration fails"):
        first_name = Path(first).name
        first_set = f"/nix/var/wros/firmware/{first_name}/packages.json"
        archive = f"/boot/kernels/{first_name}-secrets"
        installed.succeed(f"sha256sum {archive} > /run/wros-original-archive")
        installed.succeed(f"mv {first_set} {first_set}.saved; echo broken > {first_set}")
        installed.succeed(f"{second}/bin/switch-to-configuration boot")
        installed.succeed(f"grep -F {first_name}-secrets /boot/grub/grub.cfg")
        installed.succeed("sha256sum -c /run/wros-original-archive")

    with subtest("A failed older appender without an archive blocks menu publication"):
        installed.succeed("sha256sum /boot/grub/grub.cfg > /run/wros-original-menu")
        installed.succeed(f"mv {archive} {archive}.saved")
        installed.fail(f"{second}/bin/switch-to-configuration boot")
        installed.succeed("sha256sum -c /run/wros-original-menu")
        installed.succeed(f"mv {archive}.saved {archive}")
        installed.succeed(f"mv {first_set}.saved {first_set}")

    with subtest("A failed default appender blocks menu publication even with an archive"):
        second_set = f"/nix/var/wros/firmware/{Path(second).name}/packages.json"
        installed.succeed(f"mv {second_set} {second_set}.saved; echo broken > {second_set}")
        installed.fail(f"{second}/bin/switch-to-configuration boot")
        installed.succeed("sha256sum -c /run/wros-original-menu")
        installed.succeed(f"mv {second_set}.saved {second_set}")

    with subtest("Go back restores the first generation's early and late firmware"):
        installed.succeed(f"nix-env --option substitute false --profile {profile} --rollback")
        installed.succeed(f"{first}/bin/switch-to-configuration boot")
        installed.shutdown()
        boot_and_unlock()
        check_firmware(first, "first")

    with subtest("GRUB initrd load order and palette refresh keep firmware bytes intact"):
        first_name = Path(first).name
        archive = f"/boot/kernels/{first_name}-secrets"
        receipt_path = f"/var/lib/wros/initrd-receipts/{first_name}.json"
        initrd_line = installed.succeed(f"grep -m1 -F '{first_name}-secrets' /boot/grub/grub.cfg").strip()
        parts = initrd_line.split()
        assert parts[0] == "initrd" and len(parts) >= 3 and parts[-1].endswith(f"{first_name}-secrets"), initrd_line
        receipt = json.loads(installed.succeed(f"cat {receipt_path}"))
        orig_fw_sha = receipt["firmware_sha256"]
        orig_fw_size = receipt["firmware_size"]
        theme_toml = 'name = "Candlelight"\naccent = "#d4a373"\ntext = "#f4efe6"\n'
        installed.succeed(f"/run/current-system/sw/libexec/wros-boot-settings theme '{theme_toml}'")
        installed.wait_until_succeeds(
            f"python3 -c 'from pathlib import Path; assert b\"accent=#d4a373\" in Path(\"{archive}\").read_bytes()'",
            timeout=60,
        )
        prefix_sha = installed.succeed(
            f"python3 -c 'import hashlib; from pathlib import Path; print(hashlib.sha256(Path(\"{archive}\").read_bytes()[:{orig_fw_size}]).hexdigest())'"
        ).strip()
        assert prefix_sha == orig_fw_sha, (prefix_sha, orig_fw_sha)

    with subtest("Activation logs a refused link and still boots with regdb"):
        installed.succeed("mv /lib/firmware /lib/firmware.saved && mkdir /lib/firmware")
        installed.shutdown()
        boot_and_unlock()
        installed.succeed("test -d /lib/firmware && test ! -L /lib/firmware")
        installed.succeed(
            f'test "$(cat /sys/module/firmware_class/parameters/path)" = "$(readlink {first}/firmware)"'
        )
        installed.succeed("journalctl -b --grep='wros-firmware.*Expected a trusted symlink' | grep wros-firmware")
        installed.fail(f"printf %s wros-test-late.bin > {trigger}")
        installed.succeed(f"printf %s regulatory.db > {trigger}")
        installed.succeed('test -n "$(od -An -N 1 -tx1 /dev/test_firmware)"')
  '';
}
