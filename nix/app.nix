{ lib, rustPlatform, cargo-tauri, src, wsctl }:
rustPlatform.buildRustPackage {
  pname = "workstation-app";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  inherit src;
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = [ cargo-tauri.hook ];
  buildAndTestSubdir = "src-tauri";
  tauriBuildFlags = [ "--bundles" "app" ];
  doCheck = false;
  postInstall = ''
    cp ${wsctl}/bin/wsctl ${wsctl}/bin/wsctl-askpass ${wsctl}/bin/wsctl-defaults $out/Applications/Workstation.app/Contents/MacOS/
  '';
  meta = {
    description = "Workstation menu bar app, with the wsctl command inside";
    license = lib.licenses.gpl3Plus;
    platforms = lib.platforms.darwin;
  };
}
