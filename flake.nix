{
  description = "Candela Desktop — Rust/GPUI development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/c6d65881c5624c9cae5ea6cedef24699b0c0a4c0";
  };

  outputs = { self, nixpkgs }:
    let
      supportedSystems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" "x86_64-darwin" ];
      forEachSystem = f: nixpkgs.lib.genAttrs supportedSystems (system: f {
        pkgs = import nixpkgs { inherit system; config.allowUnfree = true; };
      });
    in {
      devShells = forEachSystem ({ pkgs }: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            # Toolchain. The exact compiler is pinned by rust-toolchain.toml.
            rustc
            cargo
            rustfmt
            clippy
            rust-analyzer

            # git hooks, and the tools the hook scripts call
            lefthook
            git

            # GPUI's Linux windowing and rendering requirements
            pkg-config
            libxkbcommon
            wayland
            wayland-protocols
            libx11
            libxcursor
            libxi
            vulkan-loader
            vulkan-headers
            fontconfig
            freetype
            openssl

            # used by tests and by scripts/fake-proxy.py
            python3
          ];

          # Headless UI tests and the fake proxy need nothing else, but a real
          # window needs these at runtime.
          shellHook = ''
            export LD_LIBRARY_PATH="${pkgs.vulkan-loader}/lib:${pkgs.libxkbcommon}/lib:${pkgs.wayland}/lib:$LD_LIBRARY_PATH"
            echo "candela-desktop dev shell"
          '';
        };
      });
    };
}
