{
  description = "wagudesk: an agent per customer (wgd-agent), custom MCP servers, workspace template";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
    in
    {
      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            # MCP servers
            cargo rustc rustfmt clippy rust-analyzer pkg-config openssl
            # sites, secrets, control plane
            hugo sops age gh git jq curl postgresql rsync openssh
            docker-compose
            # the documentation site (docs-site/, `wgd docs`)
            nodejs
          ];
        };
      });
    };
}
