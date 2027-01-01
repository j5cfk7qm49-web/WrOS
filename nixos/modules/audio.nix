{ config, lib, pkgs, ... }:
{
  services.dbus.enable = true;

  services.pipewire = {
    enable = true;
    alsa.enable = true;
    pulse.enable = true;
    wireplumber.enable = true;
  };
  # Start PipeWire (and with it WirePlumber) with the writer's session, not only when something
  # first connects: WirePlumber needs a second or two to set up the speakers, and a recorder that
  # connects first finds no output (#161). The sockets stay, so a restart is still on demand.
  systemd.user.services.pipewire.wantedBy = [ "default.target" ];
  # About ten seconds after a sign-out systemd stops these, and a sign-in in that moment waits for
  # them. PipeWire has hung there, so none of them gets longer than this. They hold no writing.
  systemd.user.services.pipewire.serviceConfig.TimeoutStopSec = 3;
  systemd.user.services.pipewire-pulse.serviceConfig.TimeoutStopSec = 3;
  systemd.user.services.wireplumber.serviceConfig.TimeoutStopSec = 3;

  environment.systemPackages = [
    pkgs.pipewire
    pkgs.wireplumber
    pkgs.alsa-lib
    pkgs.playerctl
    pkgs.mpv
    pkgs.yt-dlp
    (pkgs.espeak-ng.override { mbrolaSupport = false; })
  ];
}
