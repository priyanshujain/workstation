{ lib, stdenv, autoPatchelfHook, callPackage }:
let
  release = callPackage ./release-file.nix { name = "usage-collector"; };
in
stdenv.mkDerivation {
  pname = "usage-collector";
  inherit (release) version;
  inherit (release) src;
  nativeBuildInputs = lib.optionals stdenv.hostPlatform.isLinux [ autoPatchelfHook ];
  buildInputs = lib.optionals stdenv.hostPlatform.isLinux [ stdenv.cc.cc.lib ];
  dontStrip = true;
  installPhase = ''
    runHook preInstall
    install -D usage-collector $out/bin/usage-collector
    runHook postInstall
  '';
  meta = {
    description = "Records what each app uses each minute, run as root by launchd or systemd";
    license = lib.licenses.gpl3Plus;
    mainProgram = "usage-collector";
  };
}
