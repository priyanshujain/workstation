{ lib, stdenv, fetchurl, name }:
let
  release = lib.importJSON ./release.json;
  triples = {
    aarch64-darwin = "aarch64-apple-darwin";
    x86_64-darwin = "x86_64-apple-darwin";
    x86_64-linux = "x86_64-unknown-linux-gnu";
    aarch64-linux = "aarch64-unknown-linux-gnu";
  };
  triple = triples.${stdenv.hostPlatform.system};
  hash = release.${name}.${triple} or null;
in
{
  inherit (release) version;
  available = hash != null;
  src = fetchurl {
    url = "https://github.com/priyanshujain/workstation/releases/download/v${release.version}/${name}-${release.version}-${triple}.tar.gz";
    inherit hash;
  };
}
