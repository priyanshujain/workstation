{ config, lib, pkgs, ... }:

let
  jobOf = name: { command, serviceConfig, ... }: {
    config = serviceConfig;
    command =
      if command != "" then [ "${pkgs.writeShellScript name "exec ${command}"}" ]
      else if serviceConfig.ProgramArguments != null then serviceConfig.ProgramArguments
      else [ serviceConfig.Program ];
  };
  named = pkgs.callPackage ../../job-launchers.nix { } {
    directory = "/Library/Application Support/workstation/launchers";
    jobs = lib.mapAttrs jobOf config.launchd.daemons;
  };
in
{
  environment.launchDaemons = lib.mapAttrs' (name: daemon:
    lib.nameValuePair "${daemon.serviceConfig.Label}.plist" { source = lib.mkForce named.plists.${name}; }
  ) config.launchd.daemons;

  system.activationScripts.launchd.text = lib.mkMerge [
    (lib.mkBefore named.install)
    (lib.mkAfter ''
      rm -rf "/Library/Application Support/wsctl"
    '')
  ];
}
