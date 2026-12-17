{ lib, stdenv, buildGoModule, makeWrapper, wl-clipboard }:
buildGoModule {
  pname = "clipsync";
  version = "0.2.0";
  src = ../clipboard;
  vendorHash = null;
  env.CGO_ENABLED = if stdenv.isDarwin then "1" else "0";
  nativeBuildInputs = lib.optionals stdenv.isLinux [ makeWrapper ];
  postFixup = lib.optionalString stdenv.isLinux ''
    wrapProgram $out/bin/clipsync --prefix PATH : ${lib.makeBinPath [ wl-clipboard ]}
  '';
  meta.mainProgram = "clipsync";
}
