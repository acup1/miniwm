//! XDG application list shared by the desktop and dedicated TV session.
use super::*;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub(super) struct Application {
    pub name: String,
    pub icon: String,
    pub action: Action,
    pub aliases: Vec<String>,
    pub game: bool,
}
impl Application {
    pub fn matches(&self, id: &str) -> bool {
        !id.is_empty()
            && self.aliases.iter().any(|a| {
                a.eq_ignore_ascii_case(id)
                    || (a.len() >= 4
                        && id
                            .rsplit_once('.')
                            .is_some_and(|(_, part)| a.eq_ignore_ascii_case(part)))
            })
    }
}
fn executable(exec: &str) -> String {
    let name = exec.split_whitespace().find(|&s| s != "exec").unwrap_or("");
    Path::new(name.trim_matches('"'))
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

// Only pass simple literal argv to the embedded terminal. Leave complex
// quoting, desktop substitutions and DBus activation to GIO.
fn terminal(exec: &str) -> Option<Action> {
    let args: Vec<_> = exec
        .split_whitespace()
        .filter(|s| !matches!(*s, "%u" | "%U" | "%f" | "%F"))
        .collect();
    if args.is_empty()
        || args.iter().any(|s| {
            !s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/._=+-:".contains(&c))
        })
    {
        return None;
    }
    Some(Action::Terminal(format!("exec {}", args.join(" "))))
}

pub(super) fn catalog(pins: &[(String, String)], english: bool) -> Vec<Application> {
    let mut installed = localized(english);
    let mut list = Vec::new();
    for (name, cmd) in pins {
        let exe = executable(cmd);
        let mut app = if let Some(i) = installed
            .iter()
            .position(|a| a.matches(&exe) || a.matches(name))
        {
            installed.remove(i)
        } else {
            Application {
                name: name.clone(),
                icon: exe.clone(),
                aliases: vec![exe],
                game: false,
                action: Action::Exec(cmd.clone()),
            }
        };
        app.name.clone_from(name);
        app.action = Action::Exec(cmd.clone());
        list.push(app);
    }
    list.extend(installed);
    list
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".local/share")
        });
    let dirs =
        std::env::var_os("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(home)
        .chain(std::env::split_paths(&dirs))
        .filter(|d| d.is_absolute())
        .collect()
}

pub(super) fn installed() -> Vec<Application> {
    localized(false)
}
fn localized(english: bool) -> Vec<Application> {
    let mut list = vec![];
    let mut seen = std::collections::HashSet::new();
    for dir in data_dirs() {
        let Ok(entries) = fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for file in entries.flatten() {
            let path = file.path();
            if !path.is_absolute()
                || !path.extension().is_some_and(|e| e == "desktop")
                || !seen.insert(file.file_name())
            {
                continue;
            }
            if !path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() < 256 * 1024)
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let lines = text
                .lines()
                .skip_while(|l| *l != "[Desktop Entry]")
                .skip(1)
                .take_while(|l| !l.starts_with('['));
            let value = |k: &str| lines.clone().find_map(|l| l.strip_prefix(k));
            if value("Type=") != Some("Application")
                || value("Hidden=") == Some("true")
                || value("NoDisplay=") == Some("true")
            {
                continue;
            }
            if let Some(name) =
                value(if english { "Name[en]=" } else { "Name[ru]=" }).or_else(|| value("Name="))
            {
                let exec = value("Exec=").unwrap_or_default();
                if name.is_empty() || (exec.is_empty() && value("DBusActivatable=") != Some("true"))
                {
                    continue;
                }
                let icon = value("Icon=").unwrap_or_default().to_owned();
                let mut aliases = vec![
                    name.to_owned(),
                    icon.clone(),
                    executable(exec),
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ];
                if let Some(class) = value("StartupWMClass=") {
                    aliases.push(class.to_owned());
                }
                let action = if value("Terminal=") == Some("true") {
                    terminal(exec).unwrap_or_else(|| Action::DesktopFile(path))
                } else {
                    Action::DesktopFile(path)
                };
                list.push(Application {
                    name: name.into(),
                    icon,
                    action,
                    aliases,
                    game: value("Categories=").is_some_and(|s| s.split(';').any(|v| v == "Game")),
                });
            }
        }
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

pub(super) struct Icon {
    w: i32,
    h: i32,
    pixels: Vec<u32>,
}
impl Icon {
    unsafe fn load(path: &Path) -> Option<Self> {
        let file = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        let p = gdk_pixbuf_new_from_file_at_scale(file.as_ptr(), 180, 180, 1, null_mut());
        let data = if !p.is_null() {
            let frame = crate::media::image(p);
            g_object_unref(p.cast());
            frame.ok()?
        } else if path.extension().is_some_and(|e| e == "png")
            && path.metadata().ok()?.len() <= 4 * 1024 * 1024
        {
            // Some minimal sessions have no shared MIME database.
            crate::media::png(&fs::read(path).ok()?).ok()?
        } else if path.extension().is_some_and(|e| e == "svg") {
            // Nix can supply librsvg separately from the GdkPixbuf loaders.
            let output = std::process::Command::new("rsvg-convert")
                .args(["-w", "180", "-h", "180", "--keep-aspect-ratio"])
                .arg(path)
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            crate::media::png(&output.stdout).ok()?
        } else {
            return None;
        };
        Some(Self {
            w: data.0,
            h: data.1,
            pixels: data.2,
        })
    }
    pub unsafe fn find(name: &str) -> Option<Self> {
        if name.is_empty() {
            return None;
        }
        let path = Path::new(name);
        if path.is_absolute() {
            return path.is_file().then(|| Self::load(path)).flatten();
        }
        if name.contains('/') {
            return None;
        }
        let dirs = data_dirs();
        let base = name
            .strip_suffix(".png")
            .or_else(|| name.strip_suffix(".svg"))
            .unwrap_or(name);
        for size in [
            "256x256",
            "192x192",
            "128x128",
            "scalable",
            "512x512",
            "96x96",
            "64x64",
            "48x48",
            "32x32",
            "1024x1024",
            "24x24",
            "16x16",
        ] {
            let ext = if size == "scalable" { "svg" } else { "png" };
            let rel = format!("icons/hicolor/{size}/apps/{base}.{ext}");
            for dir in &dirs {
                let file = dir.join(&rel);
                if file.is_file() {
                    if let Some(icon) = Self::load(&file) {
                        return Some(icon);
                    }
                }
            }
        }
        for dir in dirs {
            for rel in [
                format!("pixmaps/{base}.png"),
                format!("pixmaps/{base}.svg"),
                format!("icons/Adwaita/scalable/devices/{base}-symbolic.svg"),
            ] {
                let file = dir.join(rel);
                if file.is_file() {
                    if let Some(icon) = Self::load(&file) {
                        return Some(icon);
                    }
                }
            }
        }
        None
    }
    pub unsafe fn paint(&mut self, canvas: &Canvas, cx: i32, cy: i32, side: i32) {
        let surface = cairo_image_surface_create_for_data(
            self.pixels.as_mut_ptr().cast(),
            CAIRO_FORMAT_ARGB32,
            self.w,
            self.h,
            self.w * 4,
        );
        let s = side as f64 / self.w.max(self.h) as f64;
        let cr = canvas.cr;
        cairo_save(cr);
        cairo_translate(
            cr,
            cx as f64 - self.w as f64 * s / 2.,
            cy as f64 - self.h as f64 * s / 2.,
        );
        cairo_scale(cr, s, s);
        cairo_set_source_surface(cr, surface, 0., 0.);
        cairo_paint(cr);
        cairo_restore(cr);
        cairo_surface_destroy(surface);
    }
}
