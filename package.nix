{
  lib,
  rustPlatform,
  rust-bindgen,
  pkg-config,
  makeWrapper,
  fetchFromGitLab,
  wlroots_0_19,
  wayland,
  wayland-protocols,
  wayland-scanner,
  libxkbcommon,
  libdrm,
  pixman,
  libvterm-neovim,
  pango,
  cairo,
  gdk-pixbuf,
  librsvg,
  gst_all_1,
  glib,
  procps,
  python3,
  qrencode,
  libcec,
  runtimeShell,
  xcursor-themes,
  makeFontsConf,
  dejavu_fonts,
}:

let
  # The FFI in src/native.h targets the wlroots 0.18 ABI. Reuse the
  # packaging rules from nixpkgs, which no longer ships that version.
  wlroots = (wlroots_0_19.override { enableXWayland = false; }).overrideAttrs (final: {
    version = "0.18.3";
    src = fetchFromGitLab {
      domain = "gitlab.freedesktop.org";
      owner = "wlroots";
      repo = "wlroots";
      rev = final.version;
      hash = "sha256-D8RapSeH+5JpTtq+OU8PyVZubLhjcebbCBPuSO5Q7kU=";
    };
    # libinput 1.31 added a switch that wlroots 0.18 cannot represent.
    # Ignore it instead of reporting a spurious lid toggle.
    postPatch = ''
      # C23 strchr preserves the input qualifier on newer glibc.
      substituteInPlace xcursor/xcursor.c \
        --replace-fail 'char *colon = strchr(path,' 'const char *colon = strchr(path,'
      substituteInPlace backend/libinput/switch.c \
        --replace-fail 'case LIBINPUT_SWITCH_LID:' \
          'case LIBINPUT_SWITCH_KEYPAD_SLIDE: return;
           case LIBINPUT_SWITCH_LID:'
    '';
  });

  GST_PLUGIN_PATH_1_0 = lib.makeSearchPath "lib/gstreamer-1.0" (with gst_all_1; [
    gstreamer
    gst-plugins-base
    gst-plugins-good
    gst-libav
  ]);
  cursorPath = "${xcursor-themes}/share/icons";
  fonts = makeFontsConf { fontDirectories = [ dejavu_fonts ]; };
in
rustPlatform.buildRustPackage {
  pname = "miniwm";
  version = (lib.importTOML ./Cargo.toml).package.version;
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./build.rs
      ./src
      ./miniwm.conf
      ./miniwm-remote
      ./examples/workbench.conf
      ./examples/desktop.conf
      ./examples/media.sh
      ./examples/mcp.json
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    rust-bindgen
    wayland-scanner
    makeWrapper
  ];
  buildInputs = [
    wlroots
    wayland
    wayland-protocols
    libxkbcommon
    libdrm
    pixman
    libvterm-neovim
    pango
    cairo
    gdk-pixbuf
    gst_all_1.gstreamer
    gst_all_1.gst-plugins-base
  ];

  postPatch = ''
    substituteInPlace src/terminal.rs src/wm.rs src/config.rs src/ui/quick.rs miniwm.conf \
      --replace-fail /bin/sh ${runtimeShell}
  '';

  preCheck = ''
    export RUST_TEST_THREADS=1
    export XDG_CACHE_HOME="$TMPDIR/cache"
    mkdir -p "$XDG_CACHE_HOME"
    export FONTCONFIG_FILE=${fonts}
    export XCURSOR_PATH=${cursorPath}
  '';

  postInstall = ''
    install -Dm755 miniwm-remote "$out/bin/miniwm-remote"
    substituteInPlace "$out/bin/miniwm-remote" \
      --replace-fail '#!/usr/bin/env python3' '#!${python3}/bin/python3'
    wrapProgram "$out/bin/miniwm-remote" \
      --suffix PATH : "${lib.makeBinPath [ qrencode libcec ]}"
    wrapProgram "$out/bin/miniwm" \
      --prefix GST_PLUGIN_PATH_1_0 : "${GST_PLUGIN_PATH_1_0}" \
      --suffix PATH : "${lib.makeBinPath [ glib.bin procps librsvg python3 ]}" \
      --suffix XCURSOR_PATH : "${cursorPath}" \
      --run 'if [[ ! -r /etc/fonts/fonts.conf ]]; then export FONTCONFIG_FILE="''${FONTCONFIG_FILE:-${fonts}}"; fi'
    install -Dm644 -t "$out/share/miniwm" miniwm.conf examples/*
  '';

  doInstallCheck = true;
  installCheckPhase = ''
    runHook preInstallCheck
    for config in "$out"/share/miniwm/*.conf; do
      "$out/bin/miniwm" --check -c "$config"
    done
    "$out/bin/miniwm-remote" --help >/dev/null
    runHook postInstallCheck
  '';

  passthru = { inherit GST_PLUGIN_PATH_1_0; };
  meta = {
    description = "Wayland compositor with integrated text panels, desktop and TV modes";
    homepage = "https://github.com/acup1/miniwm";
    license = lib.licenses.gpl3Only;
    mainProgram = "miniwm";
    platforms = [ "aarch64-linux" "x86_64-linux" ];
  };
}
