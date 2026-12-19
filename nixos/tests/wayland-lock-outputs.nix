{ pkgs, lib, version, wrosPackages, installedModule, liveModule }@args:
import ./wayland-lock.nix (args // { twoOutputs = true; })
