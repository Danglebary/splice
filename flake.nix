{
  description = "splice: its development shell, a shell for profiling, and its binary as a package.";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    tally.url = "github:Danglebary/tally";
  };

  outputs =
    {
      nixpkgs,
      rust-overlay,
      tally,
      ...
    }:
    let
      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      tool = (builtins.fromJSON (builtins.readFile ./.claude-plugin/marketplace.json)).name;
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
      toolchainFor = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      shellFor =
        system: extraPackages:
        let
          pkgs = pkgsFor system;
        in
        pkgs.mkShell {
          TOOL_SHELL = tool;
          packages = [
            (toolchainFor pkgs)
            pkgs.just
          ]
          ++ extraPackages;
        };
      packageFor =
        system:
        let
          pkgs = pkgsFor system;
          toolchain = toolchainFor pkgs;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = toolchain;
            rustc = toolchain;
          };
          fileset = pkgs.lib.fileset;
          manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
        in
        rustPlatform.buildRustPackage {
          pname = tool;
          version = manifest.workspace.package.version;
          src = fileset.toSource {
            root = ./.;
            fileset = fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          doCheck = false;
          meta.mainProgram = tool;
        };
    in
    {
      devShells = nixpkgs.lib.genAttrs systems (system: {
        default = shellFor system [ ];
        profile = shellFor system [
          (pkgsFor system).samply
          tally.packages.${system}.default
        ];
      });
      packages = nixpkgs.lib.genAttrs systems (system: {
        default = packageFor system;
      });
    };
}
