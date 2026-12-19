{ lib, stdenv, autoPatchelfHook, callPackage, withPinentry ? true, withVulnix ? true, switcher }:
let
  release = callPackage ./release-file.nix { name = "wsctl"; };
  defaults = callPackage ./wsctl-defaults.nix { inherit switcher withPinentry withVulnix; };
in
stdenv.mkDerivation {
  pname = "wsctl";
  inherit (release) version;
  inherit (release) src;
  nativeBuildInputs = lib.optionals stdenv.hostPlatform.isLinux [ autoPatchelfHook ];
  buildInputs = lib.optionals stdenv.hostPlatform.isLinux [ stdenv.cc.cc.lib ];
  dontStrip = true;
  installPhase = ''
    runHook preInstall
    mkdir -p $out/bin
    cp wsctl wsctl-askpass $out/bin/
    cp ${defaults} $out/bin/wsctl-defaults
    runHook postInstall
  '';
  meta = {
    description = "Command line for Workstation, one declarative manager for a developer's whole machine";
    license = lib.licenses.gpl3Plus;
    mainProgram = "wsctl";
  };
}
