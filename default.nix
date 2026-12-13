# Legacy nix-build also works in SHA-256 Git checkouts where libgit2
# cannot discover a local flake. Use the same nixpkgs pin as flake.nix.
let
  pin = (builtins.fromJSON (builtins.readFile ./flake.lock)).nodes.nixpkgs.locked;
  source = builtins.fetchTarball {
    name = "source";
    url = "https://github.com/${pin.owner}/${pin.repo}/archive/${pin.rev}.tar.gz";
    sha256 = pin.narHash;
  };
in
{ system ? builtins.currentSystem }:
(import source { inherit system; }).callPackage ./package.nix { }
