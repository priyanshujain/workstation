self:
{ config, lib, pkgs, ... }:

let
  cfg = config.services.wsctl;
  program = job: [ (lib.getExe cfg.package) ] ++ job.command;
  namedAgents = pkgs.callPackage ../../job-launchers.nix { } {
    directory = "${config.home.homeDirectory}/Library/Application Support/wsctl/launchers";
    jobs = lib.mapAttrs (_: agent: {
      inherit (agent) config;
      command = lib.optional (agent.config.Program != null) agent.config.Program
        ++ lib.optionals (agent.config.ProgramArguments != null) agent.config.ProgramArguments;
    }) (lib.filterAttrs (_: agent: agent.enable) config.launchd.agents);
  };
in
{
  options.services.wsctl = {
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.wsctl;
      defaultText = lib.literalExpression "workstation.packages.\${system}.wsctl";
    };

    pinentry.package = lib.mkOption {
      type = lib.types.package;
      default = if pkgs.stdenv.isDarwin then pkgs.pinentry_mac else pkgs.pinentry-qt;
      defaultText = lib.literalExpression "if pkgs.stdenv.isDarwin then pkgs.pinentry_mac else pkgs.pinentry-qt";
      description = "pinentry that shows the password dialog when wsctl needs root without a terminal.";
    };

    agents = lib.mkOption {
      default = [ ];
      description = "Commands that start coding agents, and the environment variable each one sets in its children.";
      type = lib.types.listOf (lib.types.submodule {
        options = {
          command = lib.mkOption {
            type = lib.types.str;
            example = "claude";
          };
          marker = lib.mkOption {
            type = lib.types.nullOr lib.types.str;
            default = null;
            example = "CLAUDE_CODE_SESSION_ID";
          };
        };
      });
    };

    display = {
      enable = lib.mkEnableOption "keeping the menu bar on the preferred display (macOS)";
      preferredMain = lib.mkOption {
        type = lib.types.nullOr (lib.types.submodule {
          options = {
            vendor = lib.mkOption { type = lib.types.int; };
            model = lib.mkOption { type = lib.types.int; };
            serial = lib.mkOption { type = lib.types.int; };
          };
        });
        default = null;
        description = "Display that should hold the menu bar whenever it is connected.";
      };
    };

    merges = lib.mkOption {
      default = { };
      description = "Scripts run on every activation that merge declared settings into files apps also write; doctor reruns them on copies to find drift.";
      type = lib.types.attrsOf (lib.types.submodule {
        options = {
          script = lib.mkOption {
            type = lib.types.package;
            description = "Executable that edits the files under $HOME in place.";
          };
          files = lib.mkOption {
            type = lib.types.listOf lib.types.str;
            description = "Files the script edits, relative to $HOME; shell globs allowed.";
          };
        };
      });
    };

    checks = lib.mkOption {
      default = { };
      description = "Shell commands doctor runs; each exits 0 when the live state matches what is declared elsewhere.";
      type = lib.types.attrsOf (lib.types.submodule {
        options.command = lib.mkOption { type = lib.types.str; };
      });
    };

    defaultApps = {
      types = lib.mkOption {
        type = lib.types.attrsOf lib.types.str;
        default = { };
        description = "Content types or filename extensions, each mapped to the bundle id of the app that opens it (macOS).";
        example = { "public.plain-text" = "dev.zed.Zed"; yaml = "dev.zed.Zed"; };
      };
      replace = lib.mkOption {
        type = lib.types.attrsOf lib.types.str;
        default = { };
        description = "Apps that must not stay a default handler, each mapped to the app that takes the types it holds (macOS).";
        example = { "com.apple.TextEdit" = "dev.zed.Zed"; };
      };
    };

    xcode = {
      version = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        description = "Xcode version `wsctl apply` installs with xcodes, without simulators, and selects (macOS).";
        example = "27.1";
      };
      appleId = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        description = "rbw entry holding the Apple ID that downloads Xcode; without it xcodes asks.";
      };
    };

    share = lib.mkOption {
      default = null;
      description = "Relay `wsctl share` streams tabs to; also installs the Rex actions as rex/wsctl-share.lua.";
      type = lib.types.nullOr (lib.types.submodule {
        options = {
          relayUrl = lib.mkOption {
            type = lib.types.str;
            example = "wss://share.example.com";
          };
          secretFile = lib.mkOption {
            type = lib.types.str;
            description = "File holding the secret the relay expects from agents.";
          };
        };
      });
    };

    app = {
      enable = lib.mkEnableOption "the Workstation menu bar app (macOS)";
      package = lib.mkOption {
        type = lib.types.package;
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.workstation-app;
        defaultText = lib.literalExpression "workstation.packages.\${system}.workstation-app";
      };
      signingIdentity = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        description = "Keychain identity that signs the app on install; without one it stays ad-hoc signed.";
        example = "Developer ID Application: Jane Doe (ABCDE12345)";
      };
    };

    trackInputs = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Flake inputs `wsctl apply` moves to their latest commit; every other input moves only on `wsctl upgrade`.";
      example = [ "workstation" ];
    };

    jobs = lib.mkOption {
      default = { };
      description = "wsctl subcommands run on a timer as the user; each run exits when done.";
      type = lib.types.attrsOf (lib.types.submodule {
        options = {
          command = lib.mkOption {
            type = lib.types.listOf lib.types.str;
            example = [ "disk" "refresh" ];
          };
          interval = lib.mkOption {
            type = lib.types.ints.positive;
            description = "Seconds between runs.";
          };
        };
      });
    };
  };

  config = lib.mkMerge [
    {
      home.packages = [ cfg.package ];
      home.sessionVariables.WSCTL_PINENTRY = lib.getExe cfg.pinentry.package;
    }

    (lib.mkIf (cfg.agents != [ ]) {
      xdg.configFile."wsctl/agents.json".text = builtins.toJSON { inherit (cfg) agents; };
    })

    (lib.mkIf (cfg.merges != { }) {
      xdg.configFile."wsctl/merges.json".text = builtins.toJSON (lib.mapAttrs (_: merge: {
        script = "${merge.script}";
        inherit (merge) files;
      }) cfg.merges);
      home.activation = lib.mapAttrs' (name: merge: lib.nameValuePair "wsctl-merge-${name}"
        (lib.hm.dag.entryAfter [ "linkGeneration" ] "run ${merge.script}")) cfg.merges;
    })

    (lib.mkIf (cfg.checks != { }) {
      xdg.configFile."wsctl/checks.json".text = builtins.toJSON (lib.mapAttrs (_: check: check.command) cfg.checks);
    })

    (lib.mkIf (pkgs.stdenv.isDarwin && cfg.xcode.version != null) {
      xdg.configFile."wsctl/xcode.json".text = builtins.toJSON {
        inherit (cfg.xcode) version appleId;
        xcodes = lib.getExe' pkgs.xcodes "xcodes";
      };
      services.wsctl.checks.xcode.command =
        "${lib.getExe' pkgs.xcodes "xcodes"} installed | grep -F '(Selected)' | grep -q '^${cfg.xcode.version} '";
    })

    (lib.mkIf (cfg.share != null) {
      xdg.configFile."wsctl/share.json".text = builtins.toJSON {
        relay_url = cfg.share.relayUrl;
        secret_file = cfg.share.secretFile;
      };
      xdg.configFile."rex/wsctl-share.lua".source = ./wsctl-share.lua;
    })

    (lib.mkIf (pkgs.stdenv.isDarwin && (cfg.defaultApps.types != { } || cfg.defaultApps.replace != { })) {
      xdg.configFile."wsctl/default-apps.json".text = builtins.toJSON cfg.defaultApps;
    })

    (lib.mkIf pkgs.stdenv.isDarwin {
      home.extraBuilderCommands = lib.mkAfter ''
        ln -sfn ${pkgs.linkFarmFromDrvs "named-agents" (lib.attrValues namedAgents.plists)} $out/LaunchAgents
      '';
      home.activation.jobLaunchers = lib.hm.dag.entryBetween [ "setupLaunchAgents" ] [ "writeBoundary" ]
        "run ${pkgs.writeShellScript "install-job-launchers" "set -eu\n${namedAgents.install}"}";

      launchd.agents = lib.mapAttrs' (name: job: lib.nameValuePair "wsctl-${name}" {
        enable = true;
        config = {
          ProgramArguments = program job;
          EnvironmentVariables.WSCTL_UNATTENDED = "1";
          StartInterval = job.interval;
          RunAtLoad = false;
          ProcessType = "Background";
          LowPriorityIO = true;
          StandardOutPath = "${config.home.homeDirectory}/Library/Logs/wsctl-${name}.log";
          StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/wsctl-${name}.log";
        };
      }) cfg.jobs;
    })

    (lib.mkIf (pkgs.stdenv.isDarwin && cfg.app.enable) {
      home.activation.wsctl-app = lib.hm.dag.entryAfter [ "linkGeneration" ]
        "run ${pkgs.bash}/bin/bash ${./install-app.sh} ${cfg.app.package} ${lib.escapeShellArg (toString cfg.app.signingIdentity)}";

      launchd.agents.Workstation = {
        enable = true;
        config = {
          ProgramArguments = [ "/usr/bin/open" "-g" "${config.home.homeDirectory}/Applications/Workstation.app" ];
          RunAtLoad = true;
        };
      };
    })

    (lib.mkIf (pkgs.stdenv.isDarwin && cfg.display.enable) {
      xdg.configFile."wsctl/display.json".text = builtins.toJSON (
        lib.optionalAttrs (cfg.display.preferredMain != null) { preferred_main = cfg.display.preferredMain; }
      );

      launchd.agents.wsctl-display = {
        enable = true;
        config = {
          ProgramArguments = [ (lib.getExe cfg.package) "-v" "display" "apply" ];
          EnvironmentVariables.WSCTL_UNATTENDED = "1";
          RunAtLoad = true;
          WatchPaths = [ "/Library/Preferences/com.apple.windowserver.displays.plist" ];
          StartInterval = 5;
          ProcessType = "Background";
          StandardOutPath = "${config.home.homeDirectory}/Library/Logs/wsctl-display.log";
          StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/wsctl-display.log";
        };
      };
    })

    (lib.mkIf pkgs.stdenv.isLinux {
      systemd.user.services = lib.mapAttrs' (name: job: lib.nameValuePair "wsctl-${name}" {
        Unit.Description = "wsctl ${lib.concatStringsSep " " job.command}";
        Service = {
          Type = "oneshot";
          ExecStart = lib.escapeShellArgs (program job);
          Environment = "WSCTL_UNATTENDED=1";
          Nice = 19;
          IOSchedulingClass = "idle";
        };
      }) cfg.jobs;

      systemd.user.timers = lib.mapAttrs' (name: job: lib.nameValuePair "wsctl-${name}" {
        Unit.Description = "Run wsctl ${name} every ${toString job.interval}s";
        Timer = {
          OnBootSec = "${toString job.interval}s";
          OnUnitActiveSec = "${toString job.interval}s";
        };
        Install.WantedBy = [ "timers.target" ];
      }) cfg.jobs;
    })
  ];
}
