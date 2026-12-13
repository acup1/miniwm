use std::{env, path::PathBuf, process::Command};

fn pkg(flag: &str) -> String {
    let output = Command::new("pkg-config")
        .arg(flag)
        .args([
            "wlroots-0.18",
            "libdrm",
            "pixman-1",
            "wayland-server",
            "xkbcommon",
            "vterm",
            "pangocairo",
            "gdk-pixbuf-2.0",
            "gstreamer-app-1.0",
        ])
        .output()
        .expect("pkg-config");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn main() {
    println!("cargo:rerun-if-changed=src/native.h");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in pkg("--libs-only-l").split_whitespace() {
        println!("cargo:rustc-link-lib={}", &name[2..]);
    }
    for path in pkg("--libs-only-L").split_whitespace() {
        println!("cargo:rustc-link-search=native={}", &path[2..]);
    }
    let protocols = Command::new("pkg-config")
        .args(["--variable=pkgdatadir", "wayland-protocols"])
        .output()
        .unwrap();
    let xml = format!(
        "{}/stable/xdg-shell/xdg-shell.xml",
        String::from_utf8_lossy(&protocols.stdout).trim()
    );
    assert!(Command::new("wayland-scanner")
        .arg("server-header")
        .arg(xml)
        .arg(out.join("xdg-shell-protocol.h"))
        .status()
        .unwrap()
        .success());
    assert!(Command::new("bindgen").args([
        "src/native.h", "--no-layout-tests", "--no-doc-comments", "--no-prepend-enum-name",
        "--no-derive-debug", "--allowlist-type", "wlr_.*_event|wlr_output_event_request_state|wlr_keyboard_modifier|wl_seat_capability|wlr_xdg_toplevel_wm_capabilities|wlr_buffer_data_ptr_access_flag", "--allowlist-function",
        "(wlr_.*|wl_(display|event|list|client|signal)_.*|xkb_.*|vterm_.*|pango_.*|cairo_.*|gst_.*|g_(object|filename|free|error|base64|dk).*|gdk_pixbuf_.*|sigemptyset|sigprocmask|openpty|ioctl|fcntl|setsid|kill|signal|setlocale|clock_gettime|time|localtime_r)",
        "--allowlist-var", "(WLR_.*|WL_.*|VTERM_.*|XKB_.*|G(ST|DK)_.*|CAIRO_.*|PANGO_.*|PIXEL_FORMAT|KEY_.*|O_.*|F_.*|TIO.*|SIG.*|LC_.*|CLOCK_.*)",
        "--output"]).arg(out.join("ffi.rs")).arg("--").arg(format!("-I{}",out.display()))
        .args(pkg("--cflags").split_whitespace()).status().expect("bindgen").success());
}
