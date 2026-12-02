{
  description = "jaws flake";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixos-26.05";
    rust-overlay.url = "github:oxalica/rust-overlay";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      ...
    }:
    let
      pname = "jaws";
      version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
      projectRustVersion = "1.94.1";
      inherit (nixpkgs) lib;
      allSystems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      overlays = [ (import rust-overlay) ];
      forAllSystems =
        f:
        lib.genAttrs allSystems (
          system:
          f {
            pkgs = import nixpkgs {
              inherit system overlays;
              config.allowUnfreePredicate =
                pkg:
                builtins.elem (lib.getName pkg) [
                  "1password-cli"
                ];
            };
          }
        );

      # Cross-compilation target definitions
      # Maps a short name to { triple, system } for cargo-zigbuild
      crossTargets = {
        "x86_64-linux" = {
          triple = "x86_64-unknown-linux-gnu";
          system = "x86_64-linux";
        };
        "aarch64-linux" = {
          triple = "aarch64-unknown-linux-gnu";
          system = "aarch64-linux";
        };
        "x86_64-darwin" = {
          triple = "x86_64-apple-darwin";
          system = "x86_64-darwin";
        };
        "aarch64-darwin" = {
          triple = "aarch64-apple-darwin";
          system = "aarch64-darwin";
        };
      };
    in
    {
      packages = forAllSystems (
        { pkgs }:
        let
          rustVersion = pkgs.rust-bin.stable.${projectRustVersion}.default;

          # Helper to create a cross-compiled package
          mkCrossPackage =
            targetName: targetInfo:
            pkgs.callPackage ./nix/cross-build.nix {
              inherit
                pname
                pkgs
                self
                version
                ;
              rustVersion = pkgs.rust-bin.stable.${projectRustVersion}.default.override {
                targets = [ targetInfo.triple ];
              };
              targetTriple = targetInfo.triple;
              targetSystem = targetInfo.system;
            };

          # Generate cross-compiled packages for all targets
          crossPackages = lib.mapAttrs' (name: info: {
            name = "jaws-${name}";
            value = mkCrossPackage name info;
          }) crossTargets;
        in
        {
          # Native build (uses buildRustPackage, optimal for current platform)
          default = pkgs.callPackage ./default.nix {
            inherit
              pname
              pkgs
              rustVersion
              self
              version
              ;
          };
        }
        // crossPackages
      );

      # Quality gates. `nix flake check` is the authoritative gate for this
      # repo -- there is no hosted CI by design, so see nix/checks.nix.
      checks = forAllSystems (
        { pkgs }:
        # `import`, not `callPackage`: callPackage wraps the result in
        # makeOverridable, which would add `override` and `overrideDerivation`
        # to the attrset and `nix flake check` would try to build them.
        import ./nix/checks.nix {
          inherit pkgs pname self;
          rustVersion = pkgs.rust-bin.stable.${projectRustVersion}.default;
          package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
        }
      );

      # `nix fmt` -- formats Rust and Nix in one pass.
      formatter = forAllSystems (
        { pkgs }:
        import ./nix/formatter.nix {
          inherit pkgs pname;
          rustVersion = pkgs.rust-bin.stable.${projectRustVersion}.default;
        }
      );

      devShells = forAllSystems (
        { pkgs }:
        let
          # Cross-compilation targets, so `scripts/release.sh` can build every
          # published artifact from inside the dev shell.
          rustVersion = pkgs.rust-bin.stable.${projectRustVersion}.default.override {
            targets = [
              "x86_64-unknown-linux-gnu"
              "aarch64-unknown-linux-gnu"
              "x86_64-apple-darwin"
              "aarch64-apple-darwin"
            ];
          };
        in
        {
          default = pkgs.callPackage ./shell.nix {
            inherit
              pname
              pkgs
              rustVersion
              self
              version
              ;
          };
        }
      );

      overlays.default = final: prev: {
        jaws = final.callPackage ./default.nix {
          inherit pname version self;
          pkgs = final;
          rustVersion = final.rust-bin.stable.${projectRustVersion}.default;
        };
      };

      homeManagerModules.default = import ./nix/hm-module.nix;
    };
}
