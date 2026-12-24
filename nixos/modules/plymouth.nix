{ config, lib, pkgs, wrosPkgs, wrosRoot, ... }:
let
  cfg = config.wros.boot.plymouth;
  plymouth = lib.getExe' config.boot.plymouth.package "plymouth";
  timeout = "${pkgs.coreutils}/bin/timeout 0.5s";
  wrosPlymouthTheme = pkgs.runCommand "wros-plymouth-theme" { } ''
    mkdir -p "$out/share/plymouth/themes/wros"
    install -m 644 ${wrosRoot + "/nixos/plymouth/wros.plymouth"} "$out/share/plymouth/themes/wros/wros.plymouth"
    install -m 644 ${wrosRoot + "/nixos/plymouth/wros.script.in"} "$out/share/plymouth/themes/wros/wros.script.in"
  '';
  wrosPlymouthPlan = pkgs.runCommand "wros-plymouth-plan" { } ''
    mkdir -p "$out/bin"
    install -m 755 ${wrosRoot + "/nixos/scripts/wros-plymouth-plan"} "$out/bin/wros-plymouth-plan"
  '';
  # The captions' font (#194). NixOS puts one font file in the boot image, DejaVu Sans by default,
  # and Plymouth draws in that whatever the script asks for. Unifont whole is 5 MB: keep Latin
  # letters, the dashes and quotes a message may hold, and the block the script cuts its bars from.
  startFont = pkgs.runCommand "wros-start-font" { nativeBuildInputs = [ pkgs.python3Packages.fonttools ]; } ''
    mkdir -p "$out"
    pyftsubset ${pkgs.unifont.out}/share/fonts/opentype/unifont/unifont.otf       --unicodes=U+0020-007E,U+00A0-00FF,U+2010-2026,U+2588       --output-file="$out/unifont-start.otf"
  '';
in
{
  options.wros.boot.plymouth.enable = lib.mkEnableOption
    "Plymouth graphical disk unlock and boot progress in stage 1";

  config = lib.mkIf cfg.enable {
    boot.plymouth = {
      enable = true;
      theme = "wros";
      themePackages = [ wrosPlymouthTheme ];
      font = "${startFont}/unifont-start.otf";
    };
    # The same Plymouth goes on drawing after the switch to the installed system, where it finds
    # the font under the same name. The desk's own font list doesn't include this folder.
    environment.etc."plymouth/fonts".source = startFont;

    boot.initrd.systemd.extraBin = {
      wros-plymouth-plan = "${wrosPlymouthPlan}/bin/wros-plymouth-plan";
    };
    boot.initrd.systemd.storePaths = [
      wrosPlymouthTheme
      wrosPlymouthPlan
    ];
    boot.initrd.systemd.contents."/etc/plymouth/wros/wros.script.in".source =
      "${wrosPlymouthTheme}/share/plymouth/themes/wros/wros.script.in";

    # Prepare validated keyboard layout and numeric palette script before plymouthd and cryptsetup.
    boot.initrd.systemd.services.wros-plymouth-prepare = {
      description = "Validate WrOS stage-1 layout and Plymouth palette";
      wantedBy = [ "initrd.target" "plymouth-start.service" ]
        ++ lib.optional (config.boot.initrd.luks.devices ? wros_crypt) "systemd-cryptsetup@wros_crypt.service";
      before = [ "plymouth-start.service" "initrd-switch-root.target" ]
        ++ lib.optional (config.boot.initrd.luks.devices ? wros_crypt) "systemd-cryptsetup@wros_crypt.service";
      after = [ "systemd-modules-load.service" "systemd-udev-settle.service" ];
      wants = [ "systemd-udev-settle.service" ];
      unitConfig.DefaultDependencies = "no";
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
      };
      script = ''
        note() { echo "<6>wros-plymouth-prepare: $*" > /dev/kmsg 2>/dev/null || true; }
        mkdir -p /etc/wros /run/plymouth

        ${lib.optionalString (config.boot.initrd.luks.devices ? wros_crypt) ''
        mkdir -p /run/wros-boot-esp
        udevadm wait --timeout=15 /dev/disk/by-label/WROS-ESP 2>/dev/null || note "WROS-ESP did not appear"
        if mount -t vfat -o ro,nodev,nosuid,noexec /dev/disk/by-label/WROS-ESP /run/wros-boot-esp 2>/dev/null; then
          for name in keyboard.json boot-screen; do
            src="/run/wros-boot-esp/wros-boot/$name"
            if [ -f "$src" ] && [ ! -L "$src" ]; then
              head -c 8192 "$src" > "/etc/wros/$name" 2>/dev/null || rm -f "/etc/wros/$name"
            fi
          done
          umount /run/wros-boot-esp 2>/dev/null || true
        fi
        ''}

        plan=$(/bin/wros-plymouth-plan \
          --template /etc/plymouth/wros/wros.script.in \
          --output-script /run/plymouth/wros.script) || true

        layout=qwerty
        if [[ $plan =~ \"layout\":[[:space:]]*\"([a-z0-9-]+)\" ]]; then
          layout=''${BASH_REMATCH[1]}
        fi
        case "$layout" in
          qwerty) ;;
          colemak|colemak-dh-ansi|colemak-dh-iso)
            /bin/loadkeys --unicode "/etc/wros/keymaps/$layout.map" >/dev/null 2>&1 \
              && note "keyboard layout $layout" \
              || note "loadkeys failed for $layout; using qwerty"
            ;;
        esac

        if [[ $plan == *'"use_plymouth": false'* ]]; then
          note "text unlock requested; skipping Plymouth"
          systemctl stop --no-block plymouth-start.service 2>/dev/null || true
        else
          # Plymouth reads XKB settings here for evdev. Keep KEYMAP for the console.
          variant=""
          if [[ $plan =~ \"xkb_variant\":[[:space:]]*\"([a-z0-9_]*)\" ]]; then
            variant=''${BASH_REMATCH[1]}
          fi
          # The initrd's vconsole.conf can be a symlink into the store.
          vconsole=$(mktemp /etc/.vconsole.conf.XXXXXX)
          if ! { cat /etc/vconsole.conf && printf '\nXKBLAYOUT=us\nXKBVARIANT=%s\n' "$variant"; } > "$vconsole" \
            || ! mv -f "$vconsole" /etc/vconsole.conf; then
            rm -f "$vconsole"
            note "could not set Plymouth keyboard layout"
          fi
        fi
      '';
    };

    # Report an unlocked mapper before mounting root. A failed notification
    # cannot stop the mount, and text start need not have a Plymouth daemon.
    boot.initrd.systemd.services.wros-plymouth-disk-unlocked =
      lib.mkIf (config.boot.initrd.luks.devices ? wros_crypt) {
        description = "Tell Plymouth the WrOS disk is unlocked";
        wantedBy = [ "sysroot.mount" ];
        before = [ "sysroot.mount" ];
        after = [ "systemd-cryptsetup@wros_crypt.service" ];
        unitConfig = {
          DefaultDependencies = false;
          ConditionPathExists = "/dev/mapper/wros_crypt";
        };
        serviceConfig = {
          Type = "oneshot";
          TimeoutStartSec = "1s";
          ExecStart = "-/bin/plymouth update --status=wros-disk-unlocked";
        };
      };

    # The packaged unit runs after local-fs.target. Its regular read-write
    # notification still runs first.
    systemd.services.plymouth-read-write.serviceConfig.ExecStartPost = [
      "-${timeout} ${plymouth} update --status=wros-local-filesystems-ready"
    ];

    # Plymouth is startup-only in rc34; disable shutdown/reboot splash units.
    systemd.services.plymouth-halt.enable = false;
    systemd.services.plymouth-poweroff.enable = false;
    systemd.services.plymouth-reboot.enable = false;
    systemd.services.plymouth-kexec.enable = false;

    # Bounded release before greetd takes tty1.
    systemd.services.plymouth-quit = {
      before = [ "greetd.service" ];
      # The packaged unit waits for systemd-user-sessions. Give the completed
      # frame time to draw before the unit's regular quit command releases tty1.
      preStart = ''
        if ${timeout} ${plymouth} update --status=wros-opening-sign-in; then
          ${pkgs.coreutils}/bin/sleep 0.2
        fi
      '';
    };
    systemd.services.plymouth-quit-wait = {
      before = [ "greetd.service" ];
      serviceConfig.TimeoutStartSec = lib.mkForce "10s";
    };
  };
}
