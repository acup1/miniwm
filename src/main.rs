mod config;
mod desks;
mod font;
mod input;
mod layout;
mod mcp;
mod media;
mod native;
mod scene;
mod terminal;
mod ui;
mod wayland;
mod wm;
use crate::{
    config::{Action, Config, DEFAULTS},
    native::*,
    wm::App,
};
use std::{
    env, fs, io,
    os::fd::AsRawFd,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{SocketAddr, UnixDatagram},
        },
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const USAGE:&str="miniwm [-c FILE] [--tv] [--check] [--screencopy] | --defaults
miniwm mcp [--display WAYLAND_DISPLAY]
miniwm ctl workspaces | overview | maximize | place X Y WIDTH HEIGHT
miniwm ctl tv | tv-key home|menu|settings|pair|back|left|right|up|down|ok|play|stop|exit
miniwm ctl desktop N | send N | output N | move-output N | mode independent|linked|shared
miniwm ctl select SLOT | focus-view ID | help | bar | state
miniwm ctl status|terminal|next|prev|master|cycle|grow|shrink|fullscreen|panels|close|reload|quit
miniwm ctl split right|down | join | resize PERCENT
miniwm ctl panel NAME | focus NAME | size NAME PX|N% | layout auto|wide|tall|mono|floating | ratio N | gap N";

fn endpoint(name: &str) -> io::Result<PathBuf> {
    if name.contains('/') || name.is_empty() {
        return Err(io::Error::other("expected a local WAYLAND_DISPLAY name"));
    }
    Ok(PathBuf::from(
        env::var_os("XDG_RUNTIME_DIR")
            .ok_or_else(|| io::Error::other("missing XDG_RUNTIME_DIR"))?,
    )
    .join(format!("{name}.miniwm")))
}
fn reset_signals() -> io::Result<()> {
    unsafe {
        let mut mask = std::mem::zeroed();
        sigemptyset(&mut mask);
        if sigprocmask(SIG_SETMASK as i32, &mask, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
fn ctl(cmd: &str) -> io::Result<String> {
    let path = endpoint(&env::var("WAYLAND_DISPLAY").unwrap_or_default())?;
    let addr = SocketAddr::from_abstract_name(format!("miniwm-{}", std::process::id()))?;
    let socket = UnixDatagram::bind_addr(&addr)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    socket.connect(path)?;
    socket.send(cmd.as_bytes())?;
    let mut buffer = [0; 65536];
    let n = socket.recv(&mut buffer)?;
    let reply = String::from_utf8_lossy(&buffer[..n]);
    if reply.starts_with("error:") {
        return Err(io::Error::other(reply.trim().to_owned()));
    }
    Ok(reply.into_owned())
}
fn load(path: &Path, fallback: bool) -> Result<Config, String> {
    match fs::read_to_string(path) {
        Ok(text) => Config::parse(&text),
        Err(e) if fallback && e.kind() == io::ErrorKind::NotFound => Config::parse(DEFAULTS),
        Err(e) => Err(e.to_string()),
    }
    .map_err(|e| format!("{}: {e}", path.display()))
}
fn stamp(path: &Path) -> Option<(u64, i64, i64)> {
    fs::metadata(path)
        .ok()
        .map(|m| (m.ino(), m.mtime(), m.mtime_nsec()))
}
unsafe fn request(app: &mut App, path: &Path, line: &str) -> Result<String, String> {
    if let Some(key) = line.strip_prefix("tv-pad ") {
        return app.tv_pad(key);
    }
    if let Some(cmd) = line.strip_prefix("tv-hold ") {
        let (source, phase) = cmd
            .split_once(' ')
            .ok_or("hold source and phase required")?;
        let source = match source {
            "pad" => 1,
            "web" => 2,
            _ => return Err("unknown input".into()),
        };
        return app.hold_input(source, phase);
    }
    if let Some(cmd) = line.strip_prefix("tv-pointer ") {
        return app.tv_pointer(cmd);
    }
    if let Some(cmd) = line.strip_prefix("remote ") {
        return app.remote_request(cmd);
    }
    match Action::parse(line)? {
        Action::Terminal(_) if line != "terminal" => {
            Err("custom programs require a config binding".into())
        }
        Action::Exec(_) => Err("exec is only available in config".into()),
        Action::Reload => {
            app.configure(load(path, false)?);
            Ok("ok\n".into())
        }
        a => app.execute(a),
    }
}
unsafe fn run(cfg: Config, path: PathBuf, capture: bool, tv: bool) -> Result<(), String> {
    let app = Box::into_raw(Box::new(App::new(cfg)));
    let name = (*app).host.attach(app, capture);
    let sock_path = endpoint(&name).map_err(|e| e.to_string())?;
    if fs::symlink_metadata(&sock_path).is_ok_and(|m| m.file_type().is_socket()) {
        let _ = fs::remove_file(&sock_path);
    }
    let socket = UnixDatagram::bind(&sock_path).map_err(|e| e.to_string())?;
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600))
        .map_err(|e| e.to_string())?;
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    let display = (*app).host.display;
    let event_loop = (*app).host.event_loop;
    let result = (|| -> Result<(), String> {
        (*app).host.watch_control(socket.as_raw_fd())?;
        if !wlr_backend_start((*app).host.backend) {
            return Err("cannot start backend".into());
        }
        eprintln!("miniwm: WAYLAND_DISPLAY={name}");
        if tv {
            (*app).start_tv_session()?;
        }
        if let Some(cmd) = (*app)
            .cfg
            .startup
            .clone()
            .filter(|cmd| !tv || matches!(cmd, Action::Exec(_)))
        {
            (*app).execute(cmd)?;
        }
        let mut last = stamp(&path);
        let mut poll = Instant::now();
        let mut pending = None;
        let mut frame = Instant::now();
        let mut buffer = [0; 4097];
        while (*app).running {
            wl_display_flush_clients(display);
            let delay = frame.saturating_duration_since(Instant::now()).as_millis() as i32;
            if wl_event_loop_dispatch(event_loop, delay.clamp(1, 16)) < 0 {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e.to_string());
                }
            }
            let now = Instant::now();
            let a = &mut *app;
            for _ in 0..32 {
                let Ok((n, peer)) = socket.recv_from(&mut buffer) else {
                    break;
                };
                let line = std::str::from_utf8(&buffer[..n]).unwrap_or("").trim();
                let reply = request(a, &path, line).unwrap_or_else(|e| format!("error: {e}\n"));
                let data = if reply.len() > 65536 {
                    "error: response exceeds 64 KiB\n"
                } else {
                    &reply
                };
                let _ = socket.send_to_addr(data.as_bytes(), &peer);
            }
            if now >= poll {
                let new = stamp(&path);
                if new != last {
                    last = new;
                    pending = Some(now + Duration::from_millis(100));
                }
                poll = now + Duration::from_millis(60)
            }
            if a.reload || pending.is_some_and(|deadline| now >= deadline) {
                a.reload = false;
                pending = None;
                match load(&path, false) {
                    Ok(next) => a.configure(next),
                    Err(e) => eprintln!("miniwm: {e} (kept previous config)"),
                }
            }
            if now >= frame {
                a.update();
                frame = now + Duration::from_millis(16)
            }
        }
        Ok(())
    })();
    (*app).running = false;
    wl_display_destroy_clients(display);
    let mut a = Box::from_raw(app);
    a.views.clear();
    a.host.finish();
    let _ = fs::remove_file(sock_path);
    result
}
fn start() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "mcp") {
        return mcp::serve(&args[1..]);
    }
    if args.first().is_some_and(|s| s == "ctl") {
        print!("{}", ctl(&args[1..].join(" ")).map_err(|e| e.to_string())?);
        return Ok(());
    }
    let (mut check, mut capture, mut file, mut tv) = (false, false, None, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-c" => file = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            "--tv" => tv = true,
            "--check" => check = true,
            "--screencopy" => capture = true,
            "--defaults" => {
                print!("{DEFAULTS}");
                return Ok(());
            }
            "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(USAGE.into()),
        }
    }
    let fallback = file.is_none();
    let path = file.unwrap_or_else(|| {
        env::var_os("XDG_CONFIG_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
            })
            .join("miniwm/config")
    });
    let cfg = load(&path, fallback)?;
    if check {
        println!(
            "ok: {} panels, {} bindings",
            cfg.panels.len(),
            cfg.binds.len()
        );
        return Ok(());
    }
    unsafe { run(cfg, path, capture, tv) }
}
fn main() {
    unsafe {
        setlocale(LC_CTYPE as _, c"".as_ptr());
    }
    if let Err(e) = start() {
        eprintln!("miniwm: {e}");
        std::process::exit(1)
    }
}
