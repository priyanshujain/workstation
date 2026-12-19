{ lib, rustPlatform, callPackage, withPinentry ? true, withVulnix ? true, src, switcher }:
let
  defaults = callPackage ./wsctl-defaults.nix { inherit switcher withPinentry withVulnix; };
in
rustPlatform.buildRustPackage {
  pname = "wsctl";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  inherit src;
  cargoLock.lockFile = ../Cargo.lock;
  cargoBuildFlags = [ "--package" "wsctl" ];
  doCheck = false;
  postInstall = ''
    cp ${defaults} $out/bin/wsctl-defaults
  '';
  meta = {
    description = "Command line for Workstation, one declarative manager for a developer's whole machine";
    license = lib.licenses.gpl3Plus;
    mainProgram = "wsctl";
  };
}
