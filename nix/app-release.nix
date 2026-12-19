{ lib, stdenvNoCC, callPackage, wsctl }:
let
  release = callPackage ./release-file.nix { name = "workstation-app"; };
in
stdenvNoCC.mkDerivation {
  pname = "workstation-app";
  inherit (release) version src;
  dontFixup = true;
  installPhase = ''
    runHook preInstall
    mkdir -p $out/Applications
    cp -R Workstation.app $out/Applications/
    contents=$out/Applications/Workstation.app/Contents
    chmod -R u+w $contents
    cp ${wsctl}/bin/wsctl ${wsctl}/bin/wsctl-askpass $contents/MacOS/
    mkdir -p $contents/Resources
    cp ${wsctl}/bin/wsctl-defaults $contents/Resources/
    ln -s ../Resources/wsctl-defaults $contents/MacOS/wsctl-defaults
    runHook postInstall
  '';
  meta = {
    description = "Workstation menu bar app, with the wsctl command inside";
    license = lib.licenses.gpl3Plus;
    platforms = lib.platforms.darwin;
  };
}
