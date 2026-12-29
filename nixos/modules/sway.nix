{ config, lib, pkgs, wrosPkgs, wrosRoot, ... }:
let
  nightLightLaunch = pkgs.writeShellScript "wros-start-night-light" ''
    # Retry only if journal setup fails before it dispatches the helper.
    ${pkgs.systemd}/bin/systemd-cat -t wros-night-light ${pkgs.runtimeShell} -c '
      "$@"
      exit 0
    ' wros-night-light "$@" || exec "$@"
  '';
  cfg = config.wros.wayland;
  swayBaseConf = ''
    # WrOS kiosk sway base config: zero default bindings, no bar, no Xwayland.
    xwayland disable
    swaynag_command false
    default_border none
    floating_modifier none
    focus_follows_mouse no
    bar {
        mode invisible
    }
    include /run/wros/sway-keyboard.conf
  '';
  swayGreeterConf = ''
    include /etc/wros/sway-base.conf
    for_window [app_id="wros.greeter"] fullscreen enable
    exec "${wrosPkgs.grimoire}/bin/grimoire --wros-reset-gamma 2>&1 | ${pkgs.systemd}/bin/systemd-cat -t wros-reset-gamma || true; ${wrosPkgs.wros-greeter}/bin/wros-greeter; ${pkgs.sway}/bin/swaymsg exit"
  '';
  swayInstallerConf = ''
    include /etc/wros/sway-base.conf
    for_window [app_id="wros.installer"] fullscreen enable
    exec "${wrosPkgs.wros-installer}/bin/wros-installer --frontend-socket /run/wros-installer/frontend/debconf.sock; printf '%d\n' $? > /run/wros-installer/frontend/exit-code; ${pkgs.sway}/bin/swaymsg exit"
  '';
  wrosSessionLock = pkgs.runCommand "wros-session-lock" { } ''
    mkdir -p "$out/libexec"
    install -m 755 ${wrosRoot + "/nixos/scripts/wros-session-lock"} "$out/libexec/wros-session-lock"
    substituteInPlace "$out/libexec/wros-session-lock" \
      --replace-fail "#!/usr/bin/python3 -I" "#!${pkgs.python3}/bin/python3 -I" \
      --replace-fail "/usr/lib/wros/wros-wayland-locker" "${wrosPkgs.wros-greeter}/bin/wros-wayland-locker" \
      --replace-fail "/usr/lib/wros/sway-unwrapped" "${pkgs.sway-unwrapped}/bin/sway"
  '';
  wrosOutputsOn = pkgs.runCommand "wros-outputs-on" { } ''
    mkdir -p "$out/libexec"
    install -m 755 ${wrosRoot + "/nixos/scripts/wros-outputs-on"} "$out/libexec/wros-outputs-on"
    substituteInPlace "$out/libexec/wros-outputs-on"       --replace-fail "#!/usr/bin/python3 -I" "#!${pkgs.python3}/bin/python3 -I"       --replace-fail "/usr/bin/swaymsg" "${pkgs.sway}/bin/swaymsg"
  '';
  idleScreenOffSec = 300;
  idleLockSec = 600;
  swayidleWritingConf = ''
    # WrOS writing-session idle rules: screen off after ${toString idleScreenOffSec}s${
      lib.optionalString cfg.idleLock
        ", supervised lock after ${toString idleLockSec}s, confirm compositor coverage before sleep,"
    }
    # and power outputs back on after resume.
    # Logind keeps os/config/60-wros-power-guard.conf (IdleAction=ignore; no auto-suspend).
    timeout ${toString idleScreenOffSec} '${pkgs.sway}/bin/swaymsg "output * power off"' resume '${wrosOutputsOn}/libexec/wros-outputs-on'
    ${lib.optionalString cfg.idleLock ''
      # swayidle -w waits for every command, and the idle lock's supervisor runs until unlock, so
      # it is started through sway (still in the writer's session) and swayidle stays free to run
      # resume: a key press must light the screen while it is locked.
      timeout ${toString idleLockSec} '${pkgs.sway}/bin/swaymsg exec ${wrosSessionLock}/libexec/wros-session-lock'
      before-sleep '${wrosSessionLock}/libexec/wros-session-lock --suspend'
    ''}after-resume '${wrosOutputsOn}/libexec/wros-outputs-on'
  '';
  writingClient = pkgs.writeShellScript "wros-writing-client" ''
    /run/current-system/sw/bin/grimoire
    # Give the display service time to restore gamma, then exit even if the client stalls.
    if ! ${pkgs.coreutils}/bin/timeout --signal=KILL 3s ${wrosPkgs.paths.helperPaths.nightLight} --finish; then
      echo 'wros-writing-client: night-light cleanup failed or timed out. Signing out.' >&2
    fi
    exec ${pkgs.sway}/bin/swaymsg exit
  '';
  swayWritingConf = ''
    include /etc/wros/sway-base.conf
    for_window [app_id="wros.grimoire"] fullscreen enable
    exec "${pkgs.systemd}/bin/systemd-cat -t wros-swayidle ${pkgs.swayidle}/bin/swayidle -w -C /etc/wros/swayidle-writing.conf || ${pkgs.swayidle}/bin/swayidle -w -C /etc/wros/swayidle-writing.conf"
    exec "WROS_SUNSETR=${lib.getExe pkgs.sunsetr} WROS_WLUMA=${lib.getExe pkgs.wluma} WROS_GAMMA_RESET=${wrosPkgs.grimoire}/bin/grimoire ${nightLightLaunch} ${wrosPkgs.paths.helperPaths.nightLight}"
    exec ${writingClient}
  '';
  wrosGreeterSession = pkgs.runCommand "wros-greeter-session" { } ''
    mkdir -p "$out/libexec"
    install -m 755 ${wrosRoot + "/nixos/scripts/wros-greeter-session"} "$out/libexec/wros-greeter-session"
    substituteInPlace "$out/libexec/wros-greeter-session" \
      --replace-fail "#!/usr/bin/python3 -I" "#!${pkgs.python3}/bin/python3 -I" \
      --replace-fail "/usr/bin/swaymsg" "${pkgs.sway}/bin/swaymsg" \
      --replace-fail "/usr/bin/sway" "${pkgs.sway}/bin/sway" \
      --replace-fail "/usr/bin/wros-greeter" "${wrosPkgs.wros-greeter}/bin/wros-greeter"
  '';
in
{
  options.wros.wayland = {
    enable = lib.mkEnableOption
      "Wayland graphical greeter and writing session under minimal sway";
    idleLock = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Lock the Wayland writing session after idle timeout and before sleep.";
    };
    greeterLauncher = lib.mkOption {
      type = lib.types.str;
      internal = true;
      readOnly = true;
      default = "${wrosGreeterSession}/libexec/wros-greeter-session";
      description = "Packaged Wayland greeter launcher evaluated only when wros.wayland.enable is true.";
    };
  };

  config = lib.mkIf cfg.enable {
    programs.sway = {
      enable = true;
      # The module rebuilds any package it is given (isNixOS = true), which would put a
      # second sway on the system next to the pkgs.sway the greeter launcher and wros-lock
      # trust. Install pkgs.sway ourselves so every launcher and check sees one sway.
      package = null;
      extraPackages = [ pkgs.swayidle ];
    };

    environment.etc."wros/sway-base.conf" = {
      mode = "0444";
      text = swayBaseConf;
    };

    environment.etc."wros/sway-greeter.conf" = {
      mode = "0444";
      text = swayGreeterConf;
    };

    environment.etc."wros/sway-writing.conf" = {
      mode = "0444";
      text = swayWritingConf;
    };

    environment.etc."wros/sway-installer.conf" = {
      mode = "0444";
      text = swayInstallerConf;
    };

    environment.etc."wros/swayidle-writing.conf" = {
      mode = "0444";
      text = swayidleWritingConf;
    };

    environment.systemPackages = [ pkgs.sway wrosSessionLock wrosOutputsOn ];
  };
}
