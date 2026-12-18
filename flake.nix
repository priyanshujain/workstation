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
          wsctl = pkgs.callPackage ./nix/package.nix {
            src = self;
            switcher =
              if pkgs.stdenv.hostPlatform.isDarwin
              then nix-darwin.packages.${pkgs.stdenv.hostPlatform.system}.darwin-rebuild
              else system-manager.packages.${pkgs.stdenv.hostPlatform.system}.default;
          };
        in
        {
          inherit wsctl;
          default = wsctl;
          clipboard = pkgs.callPackage ./nix/clipboard.nix { };
          remote-docker = pkgs.callPackage ./nix/remote-docker.nix { };
        } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isDarwin {
          workstation-app = pkgs.callPackage ./nix/app.nix { src = self; inherit wsctl; };
        } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          share-relay-image = pkgs.dockerTools.buildLayeredImage {
            name = "share-relay";
            contents = [ pkgs.cacert ];
            config.Entrypoint = [ "${wsctl.override { withPinentry = false; withVulnix = false; }}/bin/wsctl" ];
            config.Env = [ "SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt" ];
          };
        });

      systemModules.default = ./nix/modules/linux;

      darwinModules.default = ./nix/modules/darwin;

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
