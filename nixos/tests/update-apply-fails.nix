{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };

  nextVersion = "${version}+next";
  nextVersion2 = "${version}+next2";
  testKeysDir = ./keys;
  secretKeyFile = ./keys/test-signer.sec.asc;

  # A minimal target closure whose bootloader step always fails, reproducing #188
  # without building a second full NixOS system.
  failingSwitch = pkgs.writeShellScript "wros-test-failing-switch" ''
    echo "simulated bootloader failure for update-apply-fails test" >&2
    exit 1
  '';
  failingToplevel = pkgs.runCommand "wros-failing-update-system" { } ''
    mkdir -p "$out/bin"
    ln -s ${failingSwitch} "$out/bin/switch-to-configuration"
  '';

  mkSignedBundle = { bundleName, bundleVersion, systemToplevel, offsetMinutes ? 0 }:
    let
      unsigned = import ../pkgs/update-bundle.nix {
        inherit pkgs lib;
        version = bundleVersion;
        src = ../..;
        inherit systemToplevel;
      };
    in
    pkgs.runCommand "wros-signed-bundle-${bundleName}" {
      nativeBuildInputs = [ pkgs.gnupg pkgs.python3 ];
    } ''
      mkdir -p "$out"
      cp -r "${unsigned}/." "$out/"
      chmod -R u+w "$out"
      python3 - "$out" "${toString offsetMinutes}" <<'EOF'
import hashlib, sys
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
from pathlib import Path
out = Path(sys.argv[1])
offset = int(sys.argv[2])
manifest = (out / "closure-manifest.json").read_bytes()
now = datetime.now(timezone.utc).replace(microsecond=0) + timedelta(minutes=offset)
stamp = lambda moment: format_datetime(moment, usegmt=True).replace("GMT", "UTC")
(out / "Release").write_text(
    "Origin: WrOS\nLabel: WrOS NixOS updates\nSuite: wros-nixos-updates\nCodename: nixos-26.05\n"
    f"Date: {stamp(now)}\nValid-Until: {stamp(now + timedelta(days=14))}\nArchitectures: amd64\n"
    f"SHA256:\n {hashlib.sha256(manifest).hexdigest()} {len(manifest)} closure-manifest.json\n",
    encoding="utf-8")
EOF
      export GNUPGHOME="$TMPDIR/gnupg"
      mkdir -p -m 0700 "$GNUPGHOME"
      gpg --batch --import "${secretKeyFile}"
      fpr=$(gpg --batch --with-colons --fingerprint --list-secret-keys | awk -F: '/^fpr:/ { print $10; exit }')
      gpg --batch --yes --local-user "$fpr" --clearsign --output "$out/InRelease" "$out/Release"
    '';

  failingBundle = mkSignedBundle {
    bundleName = "apply-fails";
    bundleVersion = nextVersion;
    systemToplevel = failingToplevel;
  };
in
pkgs.testers.runNixOSTest {
  name = "wros-update-apply-fails";

  nodes = {
    installer = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.installed.system.build.toplevel) ]; };
    installed = encryptedDisk.mkInstalledNode ({ ... }: {
      wros.updates.trustDir = testKeysDir;
    });
    updated = encryptedDisk.mkInstalledNode ({ ... }: {
      wros.updates.trustDir = testKeysDir;
      environment.etc."wros/version".text = lib.mkForce "${nextVersion2}\n";
    });
  };

  testScript = { nodes, ... }:
    let
      goodBundle = mkSignedBundle {
        bundleName = "apply-recovers";
        bundleVersion = nextVersion2;
        systemToplevel = nodes.updated.system.build.toplevel;
        offsetMinutes = 5;
      };
    in ''
    ${encryptedDisk.pythonPreamble}
    import queue, re

    def wait_offline_update(machine):
        """Follow wros-offline-update in the update boot until it finishes and reboots."""
        ended = re.compile(r"Stopped Apply verified WrOS offline generation updates|wros-offline-update\.service: Deactivated successfully")
        buf = ""
        finished = False
        deadline = time.monotonic() + 2400
        while not finished and time.monotonic() < deadline:
            try:
                buf += machine.last_lines.get(timeout=1) + "\n"
            except queue.Empty:
                continue
            finished = ended.search(buf) is not None
        assert finished, "wros-offline-update did not finish"
        if "offline update failed" in buf:
            machine.wait_for_unit("multi-user.target")
            print(machine.succeed("journalctl -b -u wros-offline-update --no-pager -o cat"))
            raise Exception("offline update failed; the engine's report is above")

    disk_img = build_encrypted_disk(
        installer,
        keyboard_layout="qwerty",
        luks_passphrase="update-disk-passphrase",
        username="writer",
        user_password="writer-update-password",
    )
    prepare_installed_disk(installed, disk_img)

    installed.start(allow_reboot=True)
    wait_for_disk_prompt(installed)
    installed.send_chars("update-disk-passphrase")
    installed.send_key("ret")
    installed.wait_for_unit("multi-user.target")
    installed.wait_for_unit("greetd.service")
    installed.wait_for_unit("wros-boot-ok.service")

    assert installed.succeed("cat /etc/wros/version").strip() == "${version}"
    orig_system = installed.succeed("readlink -f /run/current-system").strip()
    orig_gens = installed.succeed("nix-env -p /nix/var/nix/profiles/system --list-generations").splitlines()
    installed.succeed(f"grep -Fxq '{Path(orig_system).name}' /var/lib/wros/booted-generations")

    installed.succeed("mkdir -p /media/wros-update/failing && mount --bind ${failingBundle} /media/wros-update/failing")

    UPDATE = "/run/current-system/sw/libexec/wros-update"
    STAGE = "PKEXEC_UID=1000 /run/current-system/sw/libexec/wros-update-stage"

    review = json.loads(installed.succeed(f"{UPDATE} review /media/wros-update/failing"))
    assert review["packages"][0]["action"] == "upgrade", review
    stage_res = json.loads(
        installed.succeed(f"{STAGE} /media/wros-update/failing {review['review_id']}")
    )
    assert stage_res["status"] == "staged", stage_res
    installed.succeed("test -L /system-update")
    installed.succeed("sync")

    # Restart into system-update.target. switch-to-configuration boot fails; with no key
    # pressed, the machine must carry on into graphical.target and greetd on the old generation,
    # and the failed generation must be removed so later updates are not blocked (#191).
    restart(installed)
    wait_for_disk_prompt(installed)
    installed.send_chars("update-disk-passphrase")
    installed.send_key("ret")

    installed.wait_for_unit("multi-user.target", timeout=180)
    installed.wait_for_unit("greetd.service", timeout=180)

    assert installed.succeed("cat /etc/wros/version").strip() == "${version}"
    assert installed.succeed("readlink -f /run/current-system").strip() == orig_system
    assert installed.succeed("readlink -f /nix/var/nix/profiles/system").strip() == orig_system
    installed.succeed("test ! -e /system-update && test ! -L /system-update")

    after_fail_gens = installed.succeed("nix-env -p /nix/var/nix/profiles/system --list-generations").splitlines()
    assert len(after_fail_gens) == len(orig_gens), (orig_gens, after_fail_gens)
    installed.succeed(f"grep -qF '{orig_system}' /boot/grub/grub.cfg")

    recovery = json.loads(installed.succeed(f"{UPDATE} recovery-status"))
    assert recovery["update_state"] == "failed", recovery
    assert recovery["staged_update"] is False, recovery

    status = json.loads(installed.succeed("cat /var/lib/wros-update/public/status.json"))
    assert status["update_state"] == "failed", status
    assert "switch-to-configuration boot failed" in status.get("error", ""), status
    assert status.get("cleaned_generations"), status
    assert not status.get("cleanup_errors"), status

    # Now stage and apply a second, good update; follow both LUKS prompts (apply boot, then
    # the new generation after the engine reboots) and confirm the new version boots (#191).
    installed.succeed("mkdir -p /media/wros-update/good && mount --bind ${goodBundle} /media/wros-update/good")
    review2 = json.loads(installed.succeed(f"{UPDATE} review /media/wros-update/good"))
    assert review2["packages"][0]["action"] == "upgrade", review2
    stage_res2 = json.loads(
        installed.succeed(f"{STAGE} /media/wros-update/good {review2['review_id']}")
    )
    assert stage_res2["status"] == "staged", stage_res2
    installed.succeed("sync")

    restart(installed)
    wait_for_disk_prompt(installed)
    installed.send_chars("update-disk-passphrase")
    installed.send_key("ret")
    wait_offline_update(installed)

    wait_for_disk_prompt(installed)
    installed.send_chars("update-disk-passphrase")
    installed.send_key("ret")

    installed.wait_for_unit("multi-user.target", timeout=180)
    installed.wait_for_unit("greetd.service", timeout=180)
    assert installed.succeed("cat /etc/wros/version").strip() == "${nextVersion2}"
    assert installed.succeed("readlink -f /run/current-system").strip() != orig_system
  '';
}
