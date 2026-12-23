{ flake, host, user }:
let
  revisionNames = {
    rev = null;
    shortRev = null;
    dirtyRev = null;
    dirtyShortRev = null;
    revCount = null;
    lastModified = null;
    lastModifiedDate = null;
  };

  markRevision = sourceInfo:
    sourceInfo // builtins.mapAttrs (_: builtins.trace "wsctl-revision")
      (builtins.intersectAttrs revisionNames sourceInfo);

  reevaluated = sourceInfo: flake:
    if (flake._type or null) != "flake" || flake.inputs == { } then flake
    else
      let
        inputs = builtins.mapAttrs
          (_: input: builtins.trace "wsctl-input ${input.narHash or ""}" (reevaluated (input.sourceInfo or { }) input))
          flake.inputs;
        outputs = (import "${flake}/flake.nix").outputs (inputs // { self = result; });
        result = outputs // sourceInfo // {
          inherit inputs outputs sourceInfo;
          inherit (flake) outPath;
          _type = "flake";
        };
      in
      result;

  root = builtins.getFlake flake;
  configurations = reevaluated (markRevision root.sourceInfo) root;
  darwin = configurations.darwinConfigurations.${host};
  linux = configurations.systemConfigs.${host};
  home = configurations.homeConfigurations."${user}@${host}" or configurations.homeConfigurations.${user} or null;
in
if builtins.match ".*-darwin" builtins.currentSystem != null then {
  applied."/run/current-system" = darwin.system.outPath;
  tracked = darwin.config.home-manager.users.${user}.services.workstation.trackInputs or [ ];
} else {
  applied = {
    "/nix/var/nix/profiles/system-manager-profiles/system-manager" = linux.outPath;
  } // (if home == null then { } else { home-manager = home.activationPackage.outPath; });
  tracked = home.config.services.workstation.trackInputs or [ ];
  snapshot = linux.config.pacman.snapshot or null;
  packages = [ (linux.config.pacman or null) (linux.config.aur or null) ];
}
