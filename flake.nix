# termquarium — development shell.
#
# This flake imports the shared devshells from ~/dotfiles/devshells so the
# same toolchain pinning convention is used across projects. Enter with:
#
#   nix develop
#
# or automatically via direnv (see .envrc):
#
#   use flake
#
# ── Inputs ──────────────────────────────────────────────────────────────────

{
  description = "termquarium — a ratatui TUI (crossterm backend) in Rust";

  inputs = {
    # Pinned so the toolchain belongs to this repository rather than to
    # whatever nixpkgs happens to be installed on the machine running it.
    # `nix flake update` moves this deliberately; the lockfile is what
    # everyone else builds.
    nixpkgs.url = "github:NixOS/nixpkgs/1d060086d60cb76a40cf37109f979d88a5bd6396";

    # Rust toolchain overlay — pins rustc/cargo/rust-analyzer/rustfmt/clippy.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    # The base Rust shell from ~/dotfiles/devshells. `follows` makes it run
    # against the pin above, so nixpkgs is still chosen here, not by the
    # shared flake. It supplies rustc, cargo, rust-src, rust-analyzer,
    # rustfmt, clippy, gcc, gnumake, pkg-config and openssl.
    devshells = {
      url = "path:/home/mark/dotfiles/devshells";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.rust-overlay.follows = "rust-overlay";
    };
  };

  # ── Outputs ──────────────────────────────────────────────────────────────

  outputs =
    { devshells, ... }:
    let
      system = "x86_64-linux";
      lib = devshells.lib.${system};
    in
    {

      # ── Development shell ────────────────────────────────────────────────
      #
      # catppuccin-style TUI crate. ratatui renders through crossterm, which
      # is pure Rust on Linux (termios via libc), so no extra native inputs
      # are needed beyond what mkRust already brings. Add them to
      # `extraPackages` here if that stops being true.
      #
      # Rust version is inherited from ~/dotfiles/devshells/lib/default.nix
      # (currently 1.99.1), which satisfies this crate's `edition = "2024"`.

      devShells.${system}.default = lib.mkRust {
        shellHook = ''
          echo "termquarium devshell — cargo $(cargo --version | cut -d' ' -f2)" >&2
        '';
      };

    };
}
