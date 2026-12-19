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
    contents=$out/Applications/Workstation.app/Contents
    cp ${wsctl}/bin/wsctl ${wsctl}/bin/wsctl-askpass $contents/MacOS/
    mkdir -p $contents/Resources
    cp ${wsctl}/bin/wsctl-defaults $contents/Resources/
    ln -s ../Resources/wsctl-defaults $contents/MacOS/wsctl-defaults
  '';
  meta = {
    description = "Workstation menu bar app, with the wsctl command inside";
    license = lib.licenses.gpl3Plus;
    platforms = lib.platforms.darwin;
  };
}
