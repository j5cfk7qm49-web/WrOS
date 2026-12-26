{ pkgs, lib, version, src, rustPlatform, paths, wros-prose-runtime }:
let
  rustSrc = lib.fileset.toSource {
    root = src;
    fileset = lib.fileset.unions [
      (src + "/Cargo.toml")
      (src + "/Cargo.lock")
      (src + "/src")
      (src + "/crates")
      (src + "/assets")
      (src + "/tests")
    ];
  };

  # The programs the Python screen tests drive: debug builds of the app (without audio, with the
  # pty-qa hook the lock test needs) and of the installer. Never shipped: pty-qa is test-only.
  app-test-binary = rustPlatform.buildRustPackage ({
    pname = "grimoire-test-binary";
    inherit version;
    src = rustSrc;
    cargoLock.lockFile = src + "/Cargo.lock";
    dontCargoUseSystemLibs = true;
    buildType = "debug";
    buildNoDefaultFeatures = true;
    buildFeatures = [ "grimoire-tui/pty-qa" ];
    cargoBuildFlags = [ "-p" "grimoire-tui" "--bin" "grimoire" "-p" "wros-installer" "--bin" "wros-installer" ];
    doCheck = false;
    nativeBuildInputs = [ pkgs.pkg-config ];
    buildInputs = [ pkgs.alsa-lib pkgs.openssl pkgs.libdrm pkgs.libinput pkgs.systemd pkgs.seatd pkgs.libxkbcommon pkgs.wayland pkgs.mesa pkgs.libGL ];
  } // paths.rustPathEnv // {
    WROS_TYPST = lib.getExe pkgs.typst;
    WROS_MLA_FONT_DIR = "${pkgs.liberation_ttf}/share/fonts/truetype";
  });

  # Every Python test in os/tests except the Debian-only ones tools/nix-python-suite.py lists, run
  # and recorded by `run`. runCommandCC: the display-bridge and console-reset tests compile small
  # C programs.
  mkAppSuite = { name, python ? pkgs.python3.withPackages (ps: [ ps.pillow ps.qrcode ]), run }:
    pkgs.runCommandCC name {
    buildInputs = [ pkgs.libdrm pkgs.wayland pkgs.pixman pkgs.libxkbcommon ];
    nativeBuildInputs = [
      python
      pkgs.git
      pkgs.gnupg
      pkgs.kmod
      pkgs.nix
      pkgs.systemd
      pkgs.restic
      pkgs.rclone
      pkgs.e2fsprogs
      pkgs.dosfstools
      pkgs.mtools
      pkgs.libarchive
      pkgs.squashfsTools
      pkgs.xorriso
      pkgs.util-linux
      pkgs.procps
      pkgs.which
      pkgs.kbd
      pkgs.console-setup
      pkgs.xkeyboard_config
      pkgs.rsync
      pkgs.pkg-config
      pkgs.wayland
      pkgs.wayland-scanner
      # Headless sway without the dbus-run-session wrapper (no session bus in the sandbox).
      pkgs.sway-unwrapped
      pkgs.foot
      pkgs.libreoffice
      pkgs.poppler-utils
      pkgs.jre_headless
      pkgs.epubcheck
    ];
  } ''
    cp -r ${src} source
    chmod -R u+w source
    cd source
    export HOME="$TMPDIR/home" TMPDIR="$TMP"
    mkdir -p "$HOME"
    patchShebangs --build os/scripts nixos/scripts tools os/tests >/dev/null
    # The shared updater uses an absolute path to gpgv, as on the installed system.
    substituteInPlace nixos/scripts/wros_update_common.py \
      --replace-fail "/usr/bin/gpgv" "${pkgs.gnupg}/bin/gpgv"
    substituteInPlace nixos/scripts/wros-update-engine.py \
      --replace-fail "/run/current-system/sw/bin/systemctl" "${pkgs.systemd}/bin/systemctl"
    sed -i -e 's#/usr/bin/rclone#${pkgs.rclone}/bin/rclone#g' -e 's#/usr/bin/restic#${pkgs.restic}/bin/restic#g' \
      -e 's#/usr/bin/python3#${python}/bin/python3#g' \
      os/scripts/wros-backup os/scripts/wros-sync os/scripts/wros-ytm os/scripts/wros-link.py
    # After the rewrites: some tests read the tree through git (ls-files, show).
    git init -q && git add -A
    git -c user.name=t -c user.email=t@t.invalid commit -qm source
    git config --global user.name "WrOS test"
    git config --global user.email "test@wros.invalid"
    # Foot needs a font configuration to draw; LibreOffice needs the metric-compatible Liberation
    # fonts (as Debian and NixOS provide) for the manuscript layout the footnote checks measure.
    export FONTCONFIG_FILE=${pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts pkgs.liberation_ttf ]; }}
    # ckbcomp finds XKB under /usr/share/X11/xkb on Debian; here it is told (as keymaps.nix does).
    mkdir -p "$TMPDIR/wros-ckbcomp"
    printf '#!%s\nexec %s -I%s "$@"\n' \
      "${pkgs.runtimeShell}" \
      "${pkgs.console-setup}/bin/ckbcomp" \
      "${pkgs.xkeyboard_config}/share/X11/xkb" > "$TMPDIR/wros-ckbcomp/ckbcomp"
    chmod +x "$TMPDIR/wros-ckbcomp/ckbcomp"
    export PATH="$TMPDIR/wros-ckbcomp:$PATH"
    export GRIMOIRE_BINARY=${app-test-binary}/bin/grimoire
    export WROS_HEADLESS_GRIMOIRE=$GRIMOIRE_BINARY
    export WROS_CAPTURE_PTY=1 WROS_QA_PTY=1
    export WROS_TOOLS_PYTHON=${wros-prose-runtime}/bin/python3
    export WROS_WORDNET_DIR=${pkgs.wordnet}/dict
    export WROS_TEST_ZONEINFO="${pkgs.tzdata}/share/zoneinfo"
    export WROS_INSTALLER_BINARY=${app-test-binary}/bin/wros-installer
    export WROS_EPUBCHECK=${pkgs.epubcheck}/bin/epubcheck
    # As the Rust suites (rust-packages.nix): flushes to disk do nothing during the tests.
    export LD_PRELOAD="${pkgs.libeatmydata}/lib/libeatmydata.so"
    ${run}
  '';
in
{
  inherit app-test-binary;

  app-suite = mkAppSuite {
    name = "wros-app-suite";
    run = ''
      python3 tools/nix-python-suite.py
      mkdir -p "$out"
      echo "pass" > "$out/result"
    '';
  };

  # Which lines of the Python scripts and tools the same tests reach (a report, not a check:
  # tools/coverage-summary.py reads it). `patch = subprocess` also counts scripts a test starts,
  # unless the test clears their environment.
  coverage-python = mkAppSuite {
    name = "wros-coverage-python";
    python = pkgs.python3.withPackages (ps: [ ps.pillow ps.qrcode ps.coverage ]);
    run = ''
      {
        echo "[run]"
        echo "source = $PWD/os/scripts,$PWD/nixos/scripts,$PWD/tools"
        echo "parallel = True"
        echo "patch = subprocess"
        echo "data_file = $TMPDIR/coverage/data"
      } > "$TMPDIR/coveragerc"
      export COVERAGE_RCFILE="$TMPDIR/coveragerc"
      mkdir -p "$TMPDIR/coverage" "$out"
      started=$SECONDS
      python3 -m coverage run tools/nix-python-suite.py
      echo $(( SECONDS - started )) > "$out/seconds.txt"
      python3 -m coverage combine --quiet
      python3 -m coverage json --ignore-errors -o "$out/python.json"
    '';
  };
}
