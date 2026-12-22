self:
{ config, lib, pkgs, ... }:
let
  distros = import ./distros.nix { inherit lib; };
  cfg = config.services.workstation;
  packages = self.packages.${pkgs.stdenv.hostPlatform.system};
  usageSlice = "usage\\x2dcollector";
in
{
  imports = [ ./packages.nix ];

  options.distro = lib.mkOption {
    type = lib.types.enum (builtins.attrNames distros);
    description = "The Linux distribution underneath. Selects the users and groups kept as the distribution made them.";
  };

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

  config = lib.mkMerge [
    {
      system-manager.allowAnyDistro = true;
      users = distros.${config.distro};
    }
    (lib.mkIf cfg.usage.enable {
      systemd.slices.${usageSlice}.description = "Recorder of what each app uses";

      systemd.services.usage-collector = {
        description = "Record what each app uses";
        serviceConfig = {
          Type = "oneshot";
          ExecStart = lib.getExe cfg.usage.package;
          Slice = "${usageSlice}.slice";
          TimeoutStartSec = 30;
          UMask = "0022";
          SyslogLevel = "warning";
          LogLevelMax = "notice";
        };
      };

      systemd.timers.usage-collector = {
        description = "Record what each app uses every minute";
        wantedBy = [ "timers.target" ];
        timerConfig = {
          OnBootSec = 60;
          OnUnitActiveSec = 60;
          AccuracySec = "1s";
        };
      };
    })
  ];
}
