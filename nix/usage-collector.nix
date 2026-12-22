{ lib, rustPlatform, src }:
rustPlatform.buildRustPackage {
  pname = "usage-collector";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  inherit src;
  cargoLock.lockFile = ../Cargo.lock;
  cargoBuildFlags = [ "--package" "usage" "--bin" "usage-collector" ];
  doCheck = false;
  meta = {
    description = "Records what each app uses each minute, run as root by launchd or systemd";
    license = lib.licenses.gpl3Plus;
    mainProgram = "usage-collector";
  };
}
