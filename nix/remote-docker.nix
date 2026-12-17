{ buildGoModule }:
buildGoModule {
  pname = "docker-proxy";
  version = "0.2.0";
  src = ../remote-docker;
  vendorHash = null;
  meta.mainProgram = "docker-proxy";
}
