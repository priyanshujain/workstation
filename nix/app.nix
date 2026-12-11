{ lib, rustPlatform, cargo-tauri, src }:
rustPlatform.buildRustPackage {
  pname = "workstation-app";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  inherit src;
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = [ cargo-tauri.hook ];
  buildAndTestSubdir = "src-tauri";
  tauriBuildFlags = [ "--bundles" "app" ];
  doCheck = false;
  meta = {
    description = "Workstation menu bar app";
    license = lib.licenses.gpl3Plus;
    platforms = lib.platforms.darwin;
  };
}
