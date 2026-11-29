{ pkgs, lib, version, wrosPackages, installedModule, liveModule }:
let
  encryptedDisk = import ./encrypted-disk.nix {
    inherit pkgs lib version wrosPackages installedModule liveModule;
  };

  nextVersion = "${version}+next";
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

  unsigned = import ../pkgs/update-bundle.nix {
    inherit pkgs lib;
    version = nextVersion;
    src = ../..;
    systemToplevel = failingToplevel;
  };

  failingBundle = pkgs.runCommand "wros-signed-bundle-apply-fails" {
    nativeBuildInputs = [ pkgs.gnupg pkgs.python3 ];
  } ''
    mkdir -p "$out"
    cp -r "${unsigned}/." "$out/"
    chmod -R u+w "$out"
    python3 - "$out" <<'EOF'
import hashlib, sys
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
from pathlib import Path
out = Path(sys.argv[1])
manifest = (out / "closure-manifest.json").read_bytes()
now = datetime.now(timezone.utc).replace(microsecond=0)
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
in
pkgs.testers.runNixOSTest {
  name = "wros-update-apply-fails";

  nodes = {
    installer = { nodes, ... }: { imports = [ (encryptedDisk.mkInstallerNode nodes.installed.system.build.toplevel) ]; };
    installed = encryptedDisk.mkInstalledNode ({ ... }: {
      wros.updates.trustDir = testKeysDir;
    });
  };

  testScript = ''
    ${encryptedDisk.pythonPreamble}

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

    assert installed.succeed("cat /etc/wros/version").strip() == "${version}"
    orig_system = installed.succeed("readlink -f /run/current-system").strip()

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
    # pressed, the machine must carry on into multi-user.target and greetd on the old generation.
    restart(installed)
    wait_for_disk_prompt(installed)
    installed.send_chars("update-disk-passphrase")
    installed.send_key("ret")

    installed.wait_for_unit("multi-user.target", timeout=180)
    installed.wait_for_unit("greetd.service", timeout=180)

    assert installed.succeed("cat /etc/wros/version").strip() == "${version}"
    assert installed.succeed("readlink -f /run/current-system").strip() == orig_system
    installed.succeed("test ! -e /system-update && test ! -L /system-update")

    recovery = json.loads(installed.succeed(f"{UPDATE} recovery-status"))
    assert recovery["update_state"] == "failed", recovery
    assert recovery["staged_update"] is False, recovery

    status = json.loads(installed.succeed("cat /var/lib/wros-update/public/status.json"))
    assert status["update_state"] == "failed", status
    assert "switch-to-configuration boot failed" in status.get("error", ""), status
  '';
}
