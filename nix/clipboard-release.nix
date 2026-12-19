{ lib, stdenv, callPackage, makeWrapper, wl-clipboard }:
let
  release = callPackage ./release-file.nix { name = "clipsync"; };
in
stdenv.mkDerivation {
  pname = "clipsync";
  inherit (release) version;
  inherit (release) src;
  nativeBuildInputs = lib.optionals stdenv.hostPlatform.isLinux [ makeWrapper ];
  dontStrip = true;
  installPhase = ''
    runHook preInstall
    mkdir -p $out/bin
    cp clipsync $out/bin/
    runHook postInstall
  '';
  postFixup = lib.optionalString stdenv.hostPlatform.isLinux ''
    wrapProgram $out/bin/clipsync --prefix PATH : ${lib.makeBinPath [ wl-clipboard ]}
  '';
  meta.mainProgram = "clipsync";
}
