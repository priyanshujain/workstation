{ stdenvNoCC, callPackage }:
let
  release = callPackage ./release-file.nix { name = "docker-proxy"; };
in
stdenvNoCC.mkDerivation {
  pname = "docker-proxy";
  inherit (release) version src;
  dontFixup = true;
  installPhase = ''
    runHook preInstall
    mkdir -p $out/bin
    cp docker-proxy $out/bin/
    runHook postInstall
  '';
  meta.mainProgram = "docker-proxy";
}
