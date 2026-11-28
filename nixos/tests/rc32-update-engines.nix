{ pkgs }:
pkgs.runCommand "wros-rc32-test-engines" { } ''
  mkdir -p "$out"
  tar -xzf ${../../os/tests/rc32-update-engines.tar.gz} -C "$out"
  substituteInPlace "$out/os/scripts/wros-update-engine.py" \
    --replace-fail /usr/bin/gpgv ${pkgs.gnupg}/bin/gpgv
  for engine in "$out/"{os,nixos}/scripts/wros-update-engine.py; do
    substituteInPlace "$engine" --replace-fail /usr/sbin:/usr/bin:/sbin:/bin \
      ${pkgs.lib.makeBinPath [ pkgs.nix pkgs.coreutils pkgs.systemd ]}
  done
''
