{ lib, stdenv, rustPlatform, pinentry_mac, pinentry-qt, vulnix, withPinentry ? true, withVulnix ? true, src, switcher }:
let
  pinentry = if stdenv.hostPlatform.isDarwin then pinentry_mac else pinentry-qt;
  vulnixRuntimeOnly = vulnix.overrideAttrs (old: {
    doInstallCheck = false;
    postPatch = (old.postPatch or "") + ''
      substituteInPlace src/vulnix/derivation.py --replace-fail \
        'patches or envVars.get("patches", "")' \
        'patches or envVars.get("patches") or " ".join(map(str, json.loads(envVars.get("__json", "{}")).get("patches") or []))'
    '';
    postFixup = (old.postFixup or "") + ''
      rm $out/nix-support/propagated-build-inputs
    '';
  });
in
rustPlatform.buildRustPackage {
  pname = "wsctl";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  inherit src;
  cargoLock.lockFile = ../Cargo.lock;
  cargoBuildFlags = [ "--package" "wsctl" ];
  doCheck = false;
  env = {
    WORKSTATION_TOOLS = lib.makeBinPath ([ switcher ] ++ lib.optional withVulnix vulnixRuntimeOnly);
  } // lib.optionalAttrs withPinentry {
    WORKSTATION_PINENTRY_DEFAULT = lib.getExe pinentry;
  };
  meta = {
    description = "Command line for Workstation, one declarative manager for a developer's whole machine";
    license = lib.licenses.gpl3Plus;
    mainProgram = "wsctl";
  };
}
