self:
{ config, lib, pkgs, ... }:

let
  cfg = config.services.workstation;
  packages = self.packages.${pkgs.stdenv.hostPlatform.system};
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
  options.services.workstation = {
    fromSource = lib.mkEnableOption "building the system jobs from the locked commit instead of the last release";

    usage = {
      enable = lib.mkEnableOption "recording what each app uses each minute, kept per minute for 2 days and per hour for 90 days";
      package = lib.mkOption {
        type = lib.types.package;
        default = if cfg.fromSource then packages.usage-collector-source else packages.usage-collector;
        defaultText = lib.literalExpression "workstation.packages.\${system}.usage-collector";
      };
    };
  };

  config = {
    launchd.daemons.workstation-usage = lib.mkIf cfg.usage.enable {
      serviceConfig = {
        ProgramArguments = [ (lib.getExe cfg.usage.package) ];
        StartInterval = 60;
        RunAtLoad = true;
        ProcessType = "Standard";
        StandardErrorPath = "/Library/Logs/workstation-usage.log";
      };
    };

    environment.launchDaemons = lib.mapAttrs' (name: daemon:
      lib.nameValuePair "${daemon.serviceConfig.Label}.plist" { source = lib.mkForce named.plists.${name}; }
    ) config.launchd.daemons;

    system.activationScripts.launchd.text = lib.mkBefore named.install;
  };
}
