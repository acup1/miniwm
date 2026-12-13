{
  description = "miniWM Wayland compositor and TV remote";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

  outputs =
    { self, nixpkgs }:
    let
      eachLinux = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ];
      forSystems = f: eachLinux (system: f nixpkgs.legacyPackages.${system} self.packages.${system}.miniwm);
      testTools = pkgs: [
        pkgs.stdenv.cc
        pkgs.grim
        pkgs.qrencode
        pkgs.zbar
        pkgs.weston
        pkgs.procps
        pkgs.gst_all_1.gstreamer
        (pkgs.python3.withPackages (ps: [ ps.pillow ]))
      ];
    in
    {
      packages = eachLinux (system: rec {
        miniwm = nixpkgs.legacyPackages.${system}.callPackage ./package.nix { };
        default = miniwm;
      });

      apps = forSystems (_: wm: {
        default = {
          type = "app";
          program = "${wm}/bin/miniwm";
          meta.description = wm.meta.description;
        };
        remote = {
          type = "app";
          program = "${wm}/bin/miniwm-remote";
          meta.description = "miniWM TV remote for web, gamepad and HDMI-CEC";
        };
      });

      devShells = forSystems (pkgs: wm: {
        default = pkgs.mkShell {
          inputsFrom = [ wm ];
          packages = testTools pkgs ++ [ pkgs.rustfmt pkgs.clippy ];
          inherit (wm.passthru) GST_PLUGIN_PATH_1_0;
        };
      });

      checks = forSystems (pkgs: wm: {
        package = wm;
        smoke = pkgs.runCommand "miniwm-smoke" {
          nativeBuildInputs = testTools pkgs;
          inherit (wm.passthru) GST_PLUGIN_PATH_1_0;
        } ''
          ln -s ${wm}/bin/{miniwm,miniwm-remote} .
          cp -r ${./tests} tests
          sh tests/smoke.sh
          for test in runtime floating desktops mcp_stdio tv guide output tv_windows settings web remotes games; do
            python3 tests/$test.py
          done
          touch "$out"
        '';
      });
    };
}
