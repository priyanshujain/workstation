{
  description = "wsctl: one declarative manager for a developer's whole machine";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    system-manager = {
      url = "github:numtide/system-manager/release-26.11";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nix-darwin = {
      url = "github:nix-darwin/nix-darwin/nix-darwin-26.11";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, system-manager, nix-darwin }:
    let
      systems = [ "aarch64-darwin" "x86_64-darwin" "aarch64-linux" "x86_64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs:
        let
          switcher =
            if pkgs.stdenv.hostPlatform.isDarwin
            then nix-darwin.packages.${pkgs.stdenv.hostPlatform.system}.darwin-rebuild
            else system-manager.packages.${pkgs.stdenv.hostPlatform.system}.default;
          released = name: (pkgs.callPackage ./nix/release-file.nix { inherit name; }).available;
          wsctl-source = pkgs.callPackage ./nix/package.nix { src = self; inherit switcher; };
          clipboard-source = pkgs.callPackage ./nix/clipboard.nix { };
          usage-collector-source = pkgs.callPackage ./nix/usage-collector.nix { src = self; };
          wsctl =
            if released "wsctl"
            then pkgs.callPackage ./nix/wsctl-release.nix { inherit switcher; }
            else wsctl-source;
        in
        {
          inherit wsctl wsctl-source clipboard-source usage-collector-source;
          usage-collector =
            if released "usage-collector"
            then pkgs.callPackage ./nix/usage-collector-release.nix { }
            else usage-collector-source;
          default = wsctl;
          clipboard =
            if released "clipsync"
            then pkgs.callPackage ./nix/clipboard-release.nix { }
            else clipboard-source;
          remote-docker-source = pkgs.callPackage ./nix/remote-docker.nix { };
          remote-docker =
            if released "docker-proxy"
            then pkgs.callPackage ./nix/remote-docker-release.nix { }
            else pkgs.callPackage ./nix/remote-docker.nix { };
        } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isDarwin {
          workstation-app-source = pkgs.callPackage ./nix/app.nix { src = self; wsctl = wsctl-source; };
          workstation-app =
            if released "workstation-app"
            then pkgs.callPackage ./nix/app-release.nix { inherit wsctl; }
            else pkgs.callPackage ./nix/app.nix { src = self; inherit wsctl; };
        } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          share-relay-image = pkgs.dockerTools.buildLayeredImage {
            name = "share-relay";
            contents = [ pkgs.cacert ];
            config.Entrypoint = [ "${wsctl.override { withPinentry = false; withVulnix = false; }}/bin/wsctl" ];
            config.Env = [ "SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt" ];
          };
        });

      systemModules.default = import ./nix/modules/linux self;

      darwinModules.default = import ./nix/modules/darwin self;

      homeModules.default = import ./nix/modules/home self;

      nixosModules.share-relay = import ./nix/modules/share-relay.nix self;

      systemConfigs.arch = system-manager.lib.makeSystemConfig {
        modules = [
          self.systemModules.default
          {
            nixpkgs.hostPlatform = "x86_64-linux";
            distro = "arch";
          }
        ];
      };
    };
}
