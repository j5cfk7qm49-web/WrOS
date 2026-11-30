{ config, lib, pkgs, wrosPkgs, ... }:
let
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
    exec "${wrosPkgs.wros-greeter}/bin/wros-greeter; ${pkgs.sway}/bin/swaymsg exit"
  '';
in
{
  options.wros.wayland.enable = lib.mkEnableOption
    "Wayland graphical greeter and writing session under minimal sway";

  config = lib.mkIf cfg.enable {
    programs.sway = {
      enable = true;
      wrapperFeatures.gtk = false;
      extraPackages = [ ];
      extraSessionCommands = "";
    };

    environment.etc."wros/sway-base.conf" = {
      mode = "0444";
      text = swayBaseConf;
    };

    environment.etc."wros/sway-greeter.conf" = {
      mode = "0444";
      text = swayGreeterConf;
    };
  };
}
