self:
{ config, lib, pkgs, ... }:

let
  cfg = config.services.workstation;
  inherit (pkgs.stdenv) isDarwin isLinux;
  packages = self.packages.${pkgs.stdenv.hostPlatform.system};
  toml = pkgs.formats.toml { };
  app = "${config.home.homeDirectory}/Applications/Workstation.app/Contents/MacOS";
  installedInApp = isDarwin && cfg.app.enable;
  wsctl = if installedInApp then "${app}/wsctl" else lib.getExe cfg.package;
  appCommands = pkgs.runCommand "wsctl-in-app" { } ''
    mkdir -p $out/bin
    ln -s ${app}/wsctl ${app}/wsctl-askpass ${app}/wsctl-defaults $out/bin/
  '';
  agentSource = lib.types.submodule {
    options = {
      file = lib.mkOption {
        type = lib.types.str;
        description = "JSON file relative to $HOME. `{pid}` stands for the agent's process id.";
      };
      id = lib.mkOption {
        type = lib.types.str;
        description = "JSON pointer to the session id.";
      };
      name = lib.mkOption {
        type = lib.types.str;
        description = "JSON pointer to the session name.";
      };
    };
  };
  namedAgents = pkgs.callPackage ../../job-launchers.nix { } {
    directory = "${config.home.homeDirectory}/Library/Application Support/workstation/launchers";
    jobs = lib.mapAttrs (_: agent: {
      inherit (agent) config;
      command = lib.optional (agent.config.Program != null) agent.config.Program
        ++ lib.optionals (agent.config.ProgramArguments != null) agent.config.ProgramArguments;
    }) (lib.filterAttrs (_: agent: agent.enable) config.launchd.agents);
  };
in
{
  options.services.workstation = {
    fromSource = lib.mkEnableOption "building wsctl, the app and the remote Docker proxy from the locked commit instead of the last release";

    package = lib.mkOption {
      type = lib.types.package;
      default = if cfg.fromSource then packages.wsctl-source else packages.wsctl;
      defaultText = lib.literalExpression "workstation.packages.\${system}.wsctl";
    };

    pinentry.package = lib.mkOption {
      type = lib.types.package;
      default = if isDarwin then pkgs.pinentry_mac else pkgs.pinentry-qt;
      defaultText = lib.literalExpression "if isDarwin then pkgs.pinentry_mac else pkgs.pinentry-qt";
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
          session = lib.mkOption {
            default = null;
            description = "How to find the session a running agent has open, and how to resume it.";
            type = lib.types.nullOr (lib.types.submodule {
              options = {
                record = lib.mkOption {
                  type = lib.types.nullOr agentSource;
                  default = null;
                  description = "File the agent writes for each running process.";
                };
                lock = lib.mkOption {
                  type = lib.types.nullOr lib.types.str;
                  default = null;
                  description = "File the agent holds open while a session runs, relative to $HOME. `{id}` stands for the session id.";
                  example = ".codex/thread-writer-locks/{id}.lock";
                };
                names = lib.mkOption {
                  type = lib.types.nullOr agentSource;
                  default = null;
                  description = "JSON Lines file that names sessions, for agents found by lock.";
                };
                resume = lib.mkOption {
                  type = lib.types.nonEmptyListOf lib.types.str;
                  description = "Command that resumes session `{id}`.";
                  example = [ "claude" "--resume" "{id}" ];
                };
                keepFlags = lib.mkOption {
                  type = lib.types.listOf lib.types.str;
                  default = [ ];
                  description = "Flags to pass again on resume when the session was running with them.";
                };
              };
            });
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
      schemes = lib.mkOption {
        type = lib.types.attrsOf lib.types.str;
        default = { };
        description = "URL schemes, each mapped to the bundle id of the app that opens it (macOS).";
        example = { mailto = "studio.margin.mail"; };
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
      description = "Relay `wsctl share` streams tabs to; also installs the Rex actions as rex/workstation-share.lua.";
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
      enable = lib.mkOption {
        type = lib.types.bool;
        default = isDarwin;
        description = "Install the Workstation menu bar app, which runs the background tasks (macOS).";
      };
      package = lib.mkOption {
        type = lib.types.package;
        default = if cfg.fromSource then packages.workstation-app-source else packages.workstation-app;
        defaultText = lib.literalExpression "workstation.packages.\${system}.workstation-app";
      };
      signingIdentity = lib.mkOption {
        type = lib.types.str;
        default = "-";
        description = "Keychain identity that signs the app on install. The default signs ad hoc, and macOS asks for permissions again after every update.";
        example = "Developer ID Application: Jane Doe (ABCDE12345)";
      };
    };

    devices = lib.mkOption {
      type = lib.types.listOf (lib.types.strMatching "[^-].*");
      default = [ ];
      description = "ssh hosts the menu bar app also shows and manages. Each one only needs wsctl and key login.";
      example = [ "workbench" ];
    };

    trackInputs = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Flake inputs `wsctl apply` moves to their latest commit; every other input moves only on `wsctl upgrade`.";
      example = [ "workstation" ];
    };

    backup = lib.mkOption {
      default = null;
      description = "Folders `wsctl backup` keeps a versioned copy of, and restores on a new machine.";
      type = lib.types.nullOr (lib.types.submodule {
        options = {
          destination = lib.mkOption {
            type = lib.types.str;
            description = "Where the copies live, as an rclone path.";
            example = "storage:my-backups";
          };
          interval = lib.mkOption {
            type = lib.types.ints.positive;
            default = 24 * 60 * 60;
            description = "Seconds between backups.";
          };
          sets = lib.mkOption {
            type = lib.types.attrsOf (lib.types.submodule {
              options = {
                path = lib.mkOption {
                  type = lib.types.str;
                  description = "Absolute folder. A `*` stands for a version number, and the newest one is used.";
                };
                filters = lib.mkOption {
                  type = lib.types.listOf lib.types.str;
                  default = [ ];
                  description = "rclone filter rules choosing the files.";
                  example = [ "+ *.ttf" "- *" ];
                };
                receiveOnly = lib.mkOption {
                  type = lib.types.bool;
                  default = false;
                  description = "Follow the copy another machine backs up, without writing to it.";
                };
              };
            });
          };
        };
      });
    };

    tabs = {
      enable = lib.mkEnableOption "keeping a history of open Rex and browser tabs, with the agent session in each";
      rex.resume = lib.mkEnableOption "resuming the agents a Rex restart cut off, each in its old tab or a new one";
      safari = lib.mkEnableOption "recording Safari tabs, which needs Full Disk Access for Workstation";
      chromium = lib.mkOption {
        type = lib.types.attrsOf lib.types.str;
        default = { };
        description = "Chromium browsers to record, each mapped to its user data folder inside ~/Library/Application Support or ~/.config.";
        example = { Brave = "BraveSoftware/Brave-Browser"; };
      };
    };

    clipboard = {
      enable = lib.mkEnableOption "sharing the clipboard with another machine";
      peer = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        description = "ssh host to connect to. The other machine only enables clipboard sharing.";
      };
    };

    remoteDocker.host = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "ssh host whose Docker engine answers on this Mac as if it were local.";
    };

    updates.vulnixWhitelist = lib.mkOption {
      type = toml.type;
      default = { };
      description = "vulnix whitelist for the Updates task: each section names a package, optionally with its version, and the CVEs to ignore. See vulnix-whitelist(5).";
      example = {
        "openssl-3.0.0" = {
          cve = [ "CVE-2024-0001" ];
          comment = "Not reachable on this machine";
        };
      };
    };

    tasks = lib.mkOption {
      default = { };
      description = "Work Workstation does in the background. Each task runs as its own process.";
      type = lib.types.attrsOf (lib.types.submodule ({ name, ... }: {
        options = {
          title = lib.mkOption {
            type = lib.types.str;
            default = name;
            description = "Name shown in the menu.";
          };
          description = lib.mkOption {
            type = lib.types.nullOr lib.types.str;
            default = null;
            description = "Plain sentence that says what the task does.";
          };
          command = lib.mkOption {
            type = lib.types.nonEmptyListOf lib.types.str;
          };
          environment = lib.mkOption {
            type = lib.types.attrsOf lib.types.str;
            default = { };
          };
          interval = lib.mkOption {
            type = lib.types.nullOr lib.types.ints.positive;
            default = null;
            description = "Seconds between runs.";
          };
          watch = lib.mkOption {
            type = lib.types.listOf lib.types.str;
            default = [ ];
            description = "Files that start a run when they change.";
          };
          keepRunning = lib.mkEnableOption "restarting the command whenever it ends";
        };
      }));
    };
  };

  config = lib.mkMerge [
    {
      home.packages = [ (if installedInApp then appCommands else cfg.package) ];
      xdg.configFile."workstation/tasks.json".text = builtins.toJSON { inherit (cfg) tasks; };
      services.workstation.tasks.disk = {
        title = "Disk";
        description = "Measures disk use for the disk report."
          + lib.optionalString isDarwin " It skips folders that macOS would ask permission to open."
          + lib.optionalString isLinux " It measures as root when sudo needs no password.";
        command = [ wsctl "disk" "refresh" ];
        interval = lib.mkDefault (6 * 60 * 60);
      };
      services.workstation.tasks.mcp = {
        title = "MCP servers";
        description = "Starts each user level stdio MCP server of Claude Code, asks it to initialize, and stops it again. It saves which ones did not answer. It does not check project or remote servers.";
        command = [ wsctl "mcp" "check" ];
        interval = lib.mkDefault (60 * 60);
      };
      services.workstation.tasks.updates = {
        title = "Updates";
        description = "Checks for newer flake inputs and packages, known vulnerabilities in the installed Nix generations, and security advisories. It saves the result for the Updates view.";
        command = [ wsctl "updates" "check" ];
        environment = {
          HOMEBREW_NO_ANALYTICS = "1";
          HOMEBREW_NO_AUTO_UPDATE = "1";
        };
        interval = lib.mkDefault (6 * 60 * 60);
      };
      home.sessionVariables.WORKSTATION_PINENTRY = lib.getExe cfg.pinentry.package;
    }

    (lib.mkIf (cfg.devices != [ ]) {
      xdg.configFile."workstation/devices.json".text = builtins.toJSON { inherit (cfg) devices; };
    })

    (lib.mkIf (cfg.updates.vulnixWhitelist != { }) {
      xdg.configFile."workstation/vulnix-whitelist.toml".source =
        toml.generate "vulnix-whitelist.toml" cfg.updates.vulnixWhitelist;
    })

    (lib.mkIf (cfg.agents != [ ]) {
      xdg.configFile."workstation/agents.json".text = builtins.toJSON { inherit (cfg) agents; };
      services.workstation.tasks.cleanup = {
        title = "Cleanup";
        description = "Looks for leftovers of coding agents: orphaned agent processes, temporary clones and abandoned git worktrees. It only reports them and removes nothing.";
        command = [ wsctl "agents" "leftovers" ];
        interval = lib.mkDefault (24 * 60 * 60);
      };
    })

    (lib.mkIf (cfg.backup != null) {
      xdg.configFile."workstation/backup.json".text = builtins.toJSON {
        inherit (cfg.backup) destination sets;
        rclone = lib.getExe pkgs.rclone;
      };
      services.workstation.tasks.backup = {
        title = "Backup";
        description = "Copies the declared folders to the backup destination with rclone, keeping earlier versions.";
        command = [ wsctl "backup" "run" ];
        inherit (cfg.backup) interval;
      };
    })

    (lib.mkIf cfg.tabs.enable {
      xdg.configFile."workstation/tabs.json".text = builtins.toJSON { inherit (cfg.tabs) rex safari chromium; };
      services.workstation.tasks.tabs = {
        title = "Tabs";
        description = "Records the open tabs of the terminal${lib.optionalString isDarwin ", Safari"} and Chromium browsers. After a terminal restart it resumes the coding agents that ran in them.";
        command = [ wsctl "tabs" "record" ];
        interval = lib.mkDefault 60;
      };
    })

    (lib.mkIf cfg.clipboard.enable { home.packages = [ packages.clipboard ]; })

    (lib.mkIf (cfg.clipboard.enable && cfg.clipboard.peer != null) {
      services.workstation.tasks.clipboard = {
        title = "Clipboard";
        description = "Keeps the clipboard in sync with the host set in services.workstation.clipboard, over SSH, both ways.";
        command = [ (lib.getExe packages.clipboard) "connect" cfg.clipboard.peer ];
        environment.PATH = "/usr/bin:/bin";
        keepRunning = true;
      };
    })

    (lib.mkIf (cfg.remoteDocker.host != null) {
      services.workstation.tasks.remote-docker = {
        title = "Remote Docker";
        description = "Lets local docker commands use the engine on the host set in services.workstation.remoteDocker, through an SSH tunnel. It also syncs bind-mounted folders to that host.";
        command = [ (lib.getExe (if cfg.fromSource then packages.remote-docker-source else packages.remote-docker)) "-host" cfg.remoteDocker.host ];
        environment.PATH = "${pkgs.mutagen}/bin:/usr/local/bin:/usr/bin:/bin";
        keepRunning = true;
      };
    })

    (lib.mkIf (cfg.merges != { }) {
      xdg.configFile."workstation/merges.json".text = builtins.toJSON (lib.mapAttrs (_: merge: {
        script = "${merge.script}";
        inherit (merge) files;
      }) cfg.merges);
      home.activation = lib.mapAttrs' (name: merge: lib.nameValuePair "workstation-merge-${name}"
        (lib.hm.dag.entryAfter [ "linkGeneration" ] "run ${merge.script}")) cfg.merges;
    })

    (lib.mkIf (cfg.checks != { }) {
      xdg.configFile."workstation/checks.json".text = builtins.toJSON (lib.mapAttrs (_: check: check.command) cfg.checks);
    })

    (lib.mkIf (isDarwin && cfg.xcode.version != null) {
      xdg.configFile."workstation/xcode.json".text = builtins.toJSON {
        inherit (cfg.xcode) version appleId;
        xcodes = lib.getExe' pkgs.xcodes "xcodes";
      };
      services.workstation.checks.xcode.command =
        "${lib.getExe' pkgs.xcodes "xcodes"} installed | grep -F '(Selected)' | grep -q '^${cfg.xcode.version} ' && ! test -e \"$(xcode-select -p)/../_MASReceipt\"";
    })

    (lib.mkIf (cfg.share != null) {
      xdg.configFile."workstation/share.json".text = builtins.toJSON {
        relay_url = cfg.share.relayUrl;
        secret_file = cfg.share.secretFile;
      };
      xdg.configFile."rex/workstation-share.lua".source = ./workstation-share.lua;
    })

    (lib.mkIf (isDarwin && (cfg.defaultApps.types != { } || cfg.defaultApps.replace != { } || cfg.defaultApps.schemes != { })) {
      xdg.configFile."workstation/default-apps.json".text = builtins.toJSON cfg.defaultApps;
    })

    (lib.mkIf isDarwin {
      home.extraBuilderCommands = lib.mkAfter ''
        ln -sfn ${pkgs.linkFarmFromDrvs "named-agents" (lib.attrValues namedAgents.plists)} $out/LaunchAgents
      '';
      home.activation.jobLaunchers = lib.hm.dag.entryBetween [ "setupLaunchAgents" ] [ "writeBoundary" ]
        "run ${pkgs.writeShellScript "install-job-launchers" "set -eu\n${namedAgents.install}"}";
    })

    (lib.mkIf (isDarwin && cfg.app.enable) {
      home.activation.workstationApp = lib.hm.dag.entryBetween [ "linkGeneration" "setupLaunchAgents" ] [ "writeBoundary" ]
        "run ${pkgs.bash}/bin/bash ${./install-app.sh} ${cfg.app.package} ${lib.escapeShellArg cfg.app.signingIdentity}";

      launchd.agents.Workstation = {
        enable = true;
        config = {
          ProgramArguments = [ "${app}/workstation" ];
          EnvironmentVariables.WORKSTATION_BUILD = "${cfg.app.package}";
          RunAtLoad = true;
          KeepAlive.SuccessfulExit = false;
          ProcessType = "Interactive";
          LimitLoadToSessionType = "Aqua";
          StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/workstation/app.log";
        };
      };
    })

    (lib.mkIf (isDarwin && cfg.display.enable) {
      xdg.configFile."workstation/display.json".text = builtins.toJSON (
        lib.optionalAttrs (cfg.display.preferredMain != null) { preferred_main = cfg.display.preferredMain; }
      );

      services.workstation.tasks.displays = {
        title = "Displays";
        description = "Keeps the main display on the one pinned in services.workstation.display. It runs again when the display layout changes.";
        command = [ wsctl "-v" "display" "apply" ];
        watch = [ "/Library/Preferences/com.apple.windowserver.displays.plist" ];
        interval = 60;
      };
    })

    (lib.mkIf isLinux {
      systemd.user.services.workstation = {
        Unit.Description = "Workstation background tasks";
        Service = {
          ExecStart = "${wsctl} worker";
          Restart = "on-failure";
        };
        Install.WantedBy = [ "default.target" ];
      };
    })
  ];
}
