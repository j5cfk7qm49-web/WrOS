{ pkgs, lib, version, src, rustPlatform, rustToolchain, paths }:
let
  defaultVersion = version;
  pdfiumLibrary = "${lib.getLib pkgs.pdfium}/lib/libpdfium.so";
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

  commonNativeBuildInputs = [
    pkgs.pkg-config
    pkgs.patchelf
  ];

  commonBuildInputs = [
    pkgs.alsa-lib
    pkgs.openssl
    pkgs.libdrm
    pkgs.linux-pam
    pkgs.libinput
    pkgs.systemd
    pkgs.seatd
    pkgs.libxkbcommon
    pkgs.wayland
    pkgs.mesa
    pkgs.libGL
  ];

  wgpuRuntimeLibs = lib.makeLibraryPath [
    pkgs.wayland
    pkgs.libxkbcommon
    pkgs.libGL
    pkgs.mesa
    pkgs.vulkan-loader
  ];

  # The start screens go into the initrd, which an update re-sends whole (35 MB) whenever a byte
  # in it changes (rc23). So wros-boot is built from only what it uses: its crate and the two it
  # depends on, the vendored crossterm, its two font files, and the other workspace members'
  # manifests (Cargo reads every member's), with empty stand-ins for their sources. Grimoire's
  # code changing, or the release number, no longer rebuilds it.
  otherMembers = [ "grimoire-core" "grimoire-app" "grimoire-brain" "wros-sys" "wros-greeter" "wros-input" "wros-installer" "wros-media-key" "wros-wayland" ];
  bootSrc = lib.fileset.toSource {
    root = src;
    fileset = lib.fileset.unions ([
      (src + "/Cargo.toml")
      (src + "/Cargo.lock")
      (src + "/crates/wros-boot")
      (src + "/crates/wros-shell")
      (src + "/crates/wros-graphics")
      (src + "/crates/crossterm-upstream")
      (src + "/assets/fonts/unifont-18.0.02.hex.gz")
      (src + "/assets/fonts/wros-narrow.txt")
    ] ++ map (member: src + "/crates/${member}/Cargo.toml") otherMembers);
  };
  bootStandIns = ''
    mkdir -p src tests
    touch src/main.rs tests/driven.rs tests/colour_process.rs
    ${lib.concatMapStrings (member: ''
      mkdir -p crates/${member}/src
      touch crates/${member}/src/lib.rs
    '') otherMembers}
    mkdir -p crates/grimoire-brain/src/bin
    touch crates/grimoire-brain/src/bin/brain-bench.rs
  '';

  mkWrosRustPkg = { pname, cargoBuildFlags, buildFeatures ? [], pathEnv, postFixup ? "", doCheck ? false,
                    version ? defaultVersion, src ? rustSrc, postPatch ? "", installCheckPhase ? null }:
    rustPlatform.buildRustPackage ({
      inherit pname version doCheck postFixup src postPatch;
      # Keep the Cargo-selected native libraries, including the bundled SQLite in Brain.
      dontCargoUseSystemLibs = true;
      cargoLock = {
        lockFile = src + "/Cargo.lock";
      };
      nativeBuildInputs = commonNativeBuildInputs;
      buildInputs = commonBuildInputs;
      buildNoDefaultFeatures = buildFeatures != [];
      inherit buildFeatures cargoBuildFlags;
    } // lib.optionalAttrs (installCheckPhase != null) {
      doInstallCheck = true;
      inherit installCheckPhase;
    } // pathEnv);

  # Release features from docs/RELEASE_CHECKLIST.md: gui-drm,gui-wgpu,audio (never test-driver).
  # Add DT_RUNPATH for dlopen-loaded Wayland/EGL/xkbcommon/GL/Vulkan libraries (H5) without wrapping
  # the binary (so /proc/<pid>/exe remains grimoire for wros-lock and wros-install-session).
  grimoire = mkWrosRustPkg {
    pname = "grimoire";
    buildFeatures = [ "gui-drm" "gui-wgpu" "audio" ];
    cargoBuildFlags = [ "-p" "grimoire-tui" "--bin" "grimoire" "--bin" "wros-epub-picture" "--bin" "wros-pdf-reader" ];
    postPatch = ''
      # Harper's blanket macro emits trait impls in HashSet order, changing their Rust symbols.
      substituteInPlace "$cargoDepsCopy/blanket-0.4.0/src/lib.rs" --replace-fail HashSet BTreeSet
      substituteInPlace "$cargoDepsCopy/blanket-0.4.0/src/types/mod.rs" \
        --replace-fail 'PartialEq, Eq, Hash' 'PartialEq, Eq, PartialOrd, Ord'
    '';
    pathEnv = paths.rustPathEnv // {
      # Harper's no_std Burn backend otherwise embeds a seed drawn from OS entropy at compile time.
      CONST_RANDOM_SEED = "wros-grimoire";
      WROS_TYPST = lib.getExe pkgs.typst;
      WROS_MLA_FONT_DIR = "${pkgs.liberation_ttf}/share/fonts/truetype";
      WROS_PDFIUM_LIB = pdfiumLibrary;
    };
    postFixup = ''
      patchelf --add-rpath "${wgpuRuntimeLibs}" "$out/bin/grimoire"
      install -Dm644 assets/csl/README.md "$out/share/doc/grimoire/csl/README.md"
      install -Dm644 assets/csl/modern-language-association.csl "$out/share/doc/grimoire/csl/modern-language-association.csl"
      install -Dm644 assets/csl/locales-en-US.xml "$out/share/doc/grimoire/csl/locales-en-US.xml"
    '';
    installCheckPhase = ''
      runHook preInstallCheck
      ${lib.getExe pkgs.python3} -I tests/pdf_reader_smoke.py \
        "$out/bin/wros-pdf-reader" "$WROS_PDFIUM_LIB" \
        ${src + "/docs/superpowers/specs/pdf-fixtures/06-rotated-90.pdf"} \
        tests/fixtures/pdf-password.pdf
      runHook postInstallCheck
    '';
  };

  wros-greeter = mkWrosRustPkg {
    pname = "wros-greeter";
    cargoBuildFlags = [ "-p" "wros-greeter" ];
    pathEnv = paths.greeterPathEnv;
  };

  wros-boot = mkWrosRustPkg {
    pname = "wros-boot";
    # Its own crate version, not the release: see bootSrc.
    version = (lib.importTOML (src + "/crates/wros-boot/Cargo.toml")).package.version;
    src = bootSrc;
    postPatch = bootStandIns;
    cargoBuildFlags = [ "-p" "wros-boot" ];
    pathEnv = paths.bootPathEnv;
  };

  wros-installer = mkWrosRustPkg {
    pname = "wros-installer";
    cargoBuildFlags = [ "-p" "wros-installer" ];
    pathEnv = paths.installerPathEnv;
  };

  brain-bench = mkWrosRustPkg {
    pname = "brain-bench";
    buildFeatures = [ "grimoire-brain/qualification" ];
    cargoBuildFlags = [ "-p" "grimoire-brain" "--bin" "brain-bench" ];
    pathEnv = {};
  };

  # The tests see the same tool paths as the shipped app (rustPathEnv), so they run the Nix
  # python3, WordNet data and so on rather than looking under /usr (#131).
  # The Debian CI's Rust runs, as Nix checks: the workspace in both audio configurations, and
  # the feature-gated tests that need test-only features.
  mkRustSuite = { pname, commands, extraNativeBuildInputs ? [], pathEnv ? paths.rustPathEnv
                , result ? ''echo "pass" > "$out/result"'' }: rustPlatform.buildRustPackage ({
    inherit pname;
    inherit version;
    dontCargoUseSystemLibs = true;
    # The packages' sources, plus the gamma-control protocol and test server the
    # compositor-warmth tests build (kept out of rustSrc so the shipped packages don't rebuild).
    src = lib.fileset.toSource {
      root = src;
      fileset = lib.fileset.unions [
        (src + "/Cargo.toml")
        (src + "/Cargo.lock")
        (src + "/clippy.toml")
        (src + "/src")
        (src + "/crates")
        (src + "/assets")
        (src + "/tests")
        # The PDF fixtures the reader tests open (src/ui_tests/pdf.rs, tests/pdf_reader.rs).
        (src + "/docs/superpowers/specs/pdf-fixtures")
        (src + "/os/tests/wlr-gamma-control-unstable-v1.xml")
        (src + "/os/tests/wayland-gamma-server.c")
        (src + "/os/tests/gamma-frozen-parent.py")
        # The driven Wayland test's virtual keyboard client.
        (src + "/os/tests/protocols")
        (src + "/os/tests/wayland-keys.c")
      ];
    };
    cargoLock = {
      lockFile = src + "/Cargo.lock";
    };
    # git: grimoire-core's writing-session history is a Git repository, and its tests make real ones.
    # wayland-scanner: the compositor-warmth tests build a small gamma-control server.
    nativeBuildInputs = commonNativeBuildInputs ++ [ rustToolchain pkgs.git pkgs.wayland-scanner ] ++ extraNativeBuildInputs;
    buildInputs = commonBuildInputs;
    # The tests build what they need themselves (dev and test profiles); the release build
    # buildRustPackage would otherwise make first took six minutes and was never used (rc31).
    dontCargoBuild = true;
    doCheck = true;
    checkPhase = ''
      runHook preCheck
      export HOME="$TMPDIR"
      # Every save the app makes is flushed to disk twice (crates/grimoire-core/src/atomic.rs),
      # and each UI test writes a whole new book: the flushes were nine tenths of the tests'
      # time (rc31: 378 s to 52 s). A test can't tell a flushed file from an unflushed one, so
      # here they do nothing. The shipped app is unchanged.
      export LD_PRELOAD="${pkgs.libeatmydata}/lib/libeatmydata.so"
      # The pinned prose engine runtime the app itself uses.
      export WROS_TOOLS_PYTHON="${paths.toolPaths.toolsPython}"
      export WROS_PDFIUM_LIB="${pdfiumLibrary}"
      # Debug info dominates target/ on disk; Rust still prints "panicked at file:line" from
      # the binary itself, and the checks don't print backtraces.
      export CARGO_PROFILE_DEV_DEBUG=0
      export CARGO_PROFILE_TEST_DEBUG=0
      # Each check builds once in a fresh sandbox, so cargo's incremental cache is never reused.
      export CARGO_INCREMENTAL=0
      git config --global user.name "WrOS test"
      git config --global user.email "test@wros.invalid"
      ${commands}
      runHook postCheck
    '';
    installPhase = ''
      mkdir -p "$out"
      ${result}
    '';
  } // pathEnv);

  # Every crate's tests run even after one fails, so one failure doesn't hide the rest.
  workspaceCommands = flags: ''
    cargo clippy --workspace --all-targets ${flags} --locked -- -D warnings
    # Drop clippy's target/ artifacts before cargo test compiles the workspace again, so the
    # two builds don't share the same build directory at peak disk use.
    cargo clean
    cargo test --workspace ${flags} --locked --no-fail-fast
  '';
  rust-suite = mkRustSuite { pname = "wros-rust-suite"; commands = workspaceCommands ""; };
  rust-suite-no-audio = mkRustSuite {
    pname = "wros-rust-suite-no-audio";
    commands = workspaceCommands "--no-default-features";
  };
  # Which lines the workspace's tests reach (a report, not a check: tools/coverage-summary.py reads
  # it). rust.json has each file's totals, rust.lcov every line. Dependencies aren't counted.
  coverage-rust = let
    llvm = "${rustToolchain.override { extensions = [ "llvm-tools" ]; }}/lib/rustlib/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/bin";
  in mkRustSuite {
    pname = "wros-coverage-rust";
    extraNativeBuildInputs = [ pkgs.cargo-llvm-cov ];
    commands = ''
      export LLVM_COV="${llvm}/llvm-cov" LLVM_PROFDATA="${llvm}/llvm-profdata"
      started=$SECONDS
      cargo llvm-cov test --no-report --workspace --locked --no-fail-fast
      echo $(( SECONDS - started )) > seconds.txt
      skip='(cargo-vendor-dir/|/crossterm-upstream/|/tests/|/ui_tests/|_tests?\.rs$)'
      # Without -p, `report` leaves out every crate but the app's own, and says nothing.
      cargo llvm-cov report -p '*' --ignore-filename-regex "$skip" --json --summary-only --output-path rust.json
      cargo llvm-cov report -p '*' --ignore-filename-regex "$skip" --lcov --output-path rust.lcov
      sed -i "s#$PWD/##g" rust.json rust.lcov
      for crate in crates/*/; do
        [ "$crate" = crates/crossterm-upstream/ ] || grep -q "^SF:$crate" rust.lcov           || { echo "the coverage report has nothing from $crate" >&2; exit 1; }
      done
    '';
    result = ''cp rust.json rust.lcov seconds.txt "$out/"'';
  };
  # The app in a terminal and in its Wayland window under headless sway (tests/driven.rs), and the
  # lock action's readiness check; both need the test-only test-driver feature.
  # Its Settings snapshots record an app whose update helper is not installed (as in a
  # development build), so that one path stays the uninstalled default.
  rust-driven-suite = mkRustSuite {
    pname = "wros-rust-driven-suite";
    extraNativeBuildInputs = [ pkgs.sway-unwrapped pkgs.mesa ];
    pathEnv = paths.rustPathEnv // { WROS_PATH_HELPER_UPDATE = "/usr/libexec/wros-update"; };
    commands = ''
      # sway-unwrapped: the wrapped sway starts dbus-run-session, which the sandbox lacks.
      export WROS_TEST_SWAY="${pkgs.sway-unwrapped}/bin/sway"
      # As the shipped grimoire (postFixup above): the colour worker starts with a clean
      # environment, so the dlopened Wayland/GL libraries come from the binary's own search path.
      export RUSTFLAGS="-C link-arg=-Wl,-rpath,${wgpuRuntimeLibs}"
      export LIBGL_DRIVERS_PATH="${pkgs.mesa}/lib/dri" __EGL_VENDOR_LIBRARY_DIRS="${pkgs.mesa}/share/glvnd/egl_vendor.d"
      export LD_LIBRARY_PATH="${lib.makeLibraryPath [ pkgs.wayland pkgs.libxkbcommon pkgs.libGL pkgs.mesa pkgs.vulkan-loader ]}"
      export XDG_RUNTIME_DIR="$TMPDIR/xdg"; mkdir -m 700 -p "$XDG_RUNTIME_DIR"
      cargo test --no-default-features --features test-driver,gui-wgpu,pty-qa --test driven --locked
      cargo test --no-default-features --features test-driver --bin grimoire locking_is_not_advertised --locked
    '';
  };
in
{
  inherit grimoire wros-greeter wros-boot wros-installer brain-bench rust-suite rust-suite-no-audio rust-driven-suite coverage-rust;
}
