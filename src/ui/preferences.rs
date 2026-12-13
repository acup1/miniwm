//! TV preferences and background images. No system credentials belong here.
use super::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

pub(super) const HORIZON: &str = "miniwm-horizon.png";
pub(super) const AURORA: &str = "miniwm-aurora.png";
pub(super) const ACCENTS: [u32; 5] = [0xafd6ff, 0x95ead3, 0xd1bbff, 0xffcf98, 0xffb3c2];

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}
fn config() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
}
fn wallpapers() -> PathBuf {
    let pictures = std::env::var_os("XDG_PICTURES_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            fs::read_to_string(config().join("user-dirs.dirs"))
                .ok()?
                .lines()
                .find_map(|line| {
                    let path = line.strip_prefix("XDG_PICTURES_DIR=")?.trim_matches('"');
                    Some(match path.strip_prefix("$HOME/") {
                        Some(s) => home().join(s),
                        None => PathBuf::from(path),
                    })
                })
        })
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join("Pictures"));
    pictures.join("Wallpapers")
}
pub(super) fn choices() -> Vec<String> {
    fn walk(base: &Path, path: &Path, depth: usize, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            if out.len() >= 1024 {
                break;
            }
            let file = entry.path();
            let Ok(t) = entry.file_type() else { continue };
            if t.is_dir() && depth < 6 {
                walk(base, &file, depth + 1, out)
            }
            if t.is_file()
                && file.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "png" | "jpg" | "jpeg" | "webp" | "bmp"
                    )
                })
            {
                if let Some(name) = file.strip_prefix(base).ok().and_then(Path::to_str) {
                    if name != HORIZON && name != AURORA {
                        out.push(name.to_owned())
                    }
                }
            }
        }
    }
    let dir = wallpapers();
    let mut list = vec![HORIZON.into(), AURORA.into()];
    walk(&dir, &dir, 0, &mut list);
    list[2..].sort();
    list
}
#[derive(Clone)]
pub struct Prefs {
    pub english: bool,
    pub light: bool,
    pub glass: bool,
    pub night: bool,
    pub twelve: bool,
    pub accent: usize,
    pub brightness: i32,
    pub blur: i32,
    pub wallpaper: String,
}
impl Default for Prefs {
    fn default() -> Self {
        Self::parse(Value::Null)
    }
}
impl Prefs {
    fn parse(v: Value) -> Self {
        let name = v["wallpaper"]
            .as_str()
            .filter(|n| {
                !n.is_empty()
                    && Path::new(n)
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
            })
            .unwrap_or(HORIZON);
        Self {
            english: v["language"] == "en",
            light: v["light"] == true,
            glass: v["glass"] == true,
            night: v["night"] == true,
            twelve: v["twelve"] == true,
            accent: v["accent"].as_u64().unwrap_or(0).min(4) as usize,
            brightness: v["brightness"].as_i64().unwrap_or(100).clamp(25, 100) as i32,
            blur: v["blur"].as_i64().unwrap_or(60).clamp(10, 100) as i32,
            wallpaper: name.to_string(),
        }
    }
    pub fn load() -> Self {
        fs::read(config().join("miniwm/tv.json"))
            .ok()
            .and_then(|s| serde_json::from_slice(&s).ok())
            .map(Self::parse)
            .unwrap_or_default()
    }
    pub fn json(&self) -> Value {
        json!({"language":if self.english{"en"}else{"ru"},"light":self.light,"glass":self.glass,
          "night":self.night,"twelve":self.twelve,"accent":self.accent,"brightness":self.brightness,
          "blur":self.blur,"wallpaper":self.wallpaper})
    }
    pub fn save(&self) -> std::io::Result<()> {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let dir = config().join("miniwm");
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".tv.{}.tmp", std::process::id()));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = f
            .write_all(serde_json::to_string_pretty(&self.json())?.as_bytes())
            .and_then(|_| fs::rename(&tmp, dir.join("tv.json")));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    pub fn tr<'a>(&self, ru: &'a str, en: &'a str) -> &'a str {
        if self.english {
            en
        } else {
            ru
        }
    }
    pub fn clock(&self, time: &str) -> String {
        if self.twelve {
            if let Some((hour, min)) = time.split_once(':') {
                let h = hour.parse::<u32>().unwrap_or_default();
                return format!(
                    "{}:{min} {}",
                    (h + 11) % 12 + 1,
                    if h < 12 { "AM" } else { "PM" }
                );
            }
        }
        time.to_owned()
    }
    pub(super) unsafe fn tint(&self, c: &Canvas) {
        if self.night {
            c.color(0xff841b, 0.135);
            cairo_paint(c.cr)
        }
        if self.brightness < 100 {
            c.color(0x000000, 1. - self.brightness as f64 / 100.);
            cairo_paint(c.cr)
        }
    }
}

pub(super) struct Picture(pub i32, pub i32, pub Vec<u32>);
impl Picture {
    pub fn frame((w, h, pixels): (i32, i32, Vec<u32>)) -> Self {
        Self(w, h, pixels)
    }
    unsafe fn load(name: &str) -> Option<Self> {
        let path = wallpapers().join(name);
        if path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() < 96 * 1024 * 1024)
        {
            let file = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
            let pix = gdk_pixbuf_new_from_file_at_scale(file.as_ptr(), 2560, 1440, 1, null_mut());
            if !pix.is_null() {
                let frame = crate::media::image(pix);
                g_object_unref(pix.cast());
                if let Ok(frame) = frame {
                    return Some(Self::frame(frame));
                }
            }
            if path.extension().is_some_and(|e| e == "png") {
                if let Ok(frame) = crate::media::png(&fs::read(path).ok()?) {
                    return Some(Self::frame(frame));
                }
            }
        }
        let bytes: &[u8] = match name {
            HORIZON => include_bytes!("horizon.png"),
            AURORA => include_bytes!("aurora.png"),
            _ => return None,
        };
        crate::media::png(bytes).ok().map(Self::frame)
    }
    pub unsafe fn paint(&mut self, c: &Canvas, rect: Rect, sharp: bool) {
        let Rect { x, y, w, h } = rect;
        let s = (w as f64 / self.0 as f64).max(h as f64 / self.1 as f64);
        let surface = cairo_image_surface_create_for_data(
            self.2.as_mut_ptr().cast(),
            CAIRO_FORMAT_ARGB32,
            self.0,
            self.1,
            self.0 * 4,
        );
        cairo_save(c.cr);
        cairo_rectangle(c.cr, x as _, y as _, w as _, h as _);
        cairo_clip(c.cr);
        cairo_translate(
            c.cr,
            x as f64 + (w as f64 - self.0 as f64 * s) / 2.,
            y as f64 + (h as f64 - self.1 as f64 * s) / 2.,
        );
        cairo_scale(c.cr, s, s);
        cairo_set_source_surface(c.cr, surface, 0., 0.);
        cairo_pattern_set_extend(cairo_get_source(c.cr), CAIRO_EXTEND_PAD);
        cairo_pattern_set_filter(
            cairo_get_source(c.cr),
            if sharp {
                CAIRO_FILTER_NEAREST
            } else {
                CAIRO_FILTER_BILINEAR
            },
        );
        cairo_paint(c.cr);
        cairo_restore(c.cr);
        cairo_surface_destroy(surface);
    }
    // Keep the centre registered with the scene. Only the curved perimeter
    // bends sharper samples towards the inside of the panel.
    pub unsafe fn glass(&mut self, c: &Canvas, panel: Rect, radius: i32, light: bool) -> Self {
        let Rect { x, y, w, h } = panel;
        let mut crop = Canvas::new(panel);
        self.paint(&crop, Rect::new(-x, -y, c.r.w, c.r.h), false);
        cairo_surface_flush(c.surface);
        cairo_surface_flush(crop.surface);
        let r = radius.min(w / 2).min(h / 2).max(1) as f32;
        let tint = if light {
            [240., 246., 255.]
        } else {
            [13., 20., 33.]
        };
        for j in 0..h {
            let v = j as f32 + 0.5;
            let dy = v - v.clamp(r, h as f32 - r);
            for i in 0..w {
                let u = i as f32 + 0.5;
                let dx = u - u.clamp(r, w as f32 - r);
                let distance = (dx * dx + dy * dy).sqrt();
                let edge = ((distance / r - 0.4) / 0.6).clamp(0., 1.);
                let pixel = &mut crop.pixels[(j * w + i) as usize];
                let mut sharp = *pixel;
                let mut gleam = 0.;
                if edge > 0. {
                    let bend = 0.55 * edge * edge;
                    let sx = (x + i - (dx * bend).round() as i32).clamp(0, c.r.w - 1);
                    let sy = (y + j - (dy * bend).round() as i32).clamp(0, c.r.h - 1);
                    sharp = c.pixels[(sy * c.r.w + sx) as usize];
                    let normal = -(dx * 0.56 + dy * 0.83) / distance;
                    gleam = (0.32 * normal.max(0.) + 0.16 * (-normal).max(0.)) * edge.powi(5);
                }
                let channels = |p: u32| {
                    [
                        (p >> 16 & 255) as f32,
                        (p >> 8 & 255) as f32,
                        (p & 255) as f32,
                    ]
                };
                let soft = channels(*pixel);
                let detail = channels(sharp);
                let luma = (soft[0] + 2. * soft[1] + soft[2]) / (4. * 255.);
                let opacity = if light {
                    0.7 - 0.35 * luma
                } else {
                    0.22 + 0.5 * luma
                };
                let mut out = 0xffu32;
                for k in 0..3 {
                    let sample = soft[k] + (detail[k] - soft[k]) * edge * 0.72;
                    let colour = sample + (tint[k] - sample) * opacity * (1. - edge * 0.6);
                    out = (out << 8) | (colour + (255. - colour) * gleam).round() as u32;
                }
                *pixel = out;
            }
        }
        Self(w, h, std::mem::take(&mut crop.pixels))
    }

    // Downsample once and blur on a small surface. This buffer lives only while
    // the overlay is visible and contains no QR or password entry pixels.
    pub unsafe fn blur(c: &Canvas, strength: i32) -> Self {
        let scale = (c.r.w / 192).max(1);
        let (w, h) = ((c.r.w / scale).max(1), (c.r.h / scale).max(1));
        let mut pixels = vec![0u32; (w * h) as usize];
        let surface = cairo_image_surface_create_for_data(
            pixels.as_mut_ptr().cast(),
            CAIRO_FORMAT_ARGB32,
            w,
            h,
            w * 4,
        );
        let cr = cairo_create(surface);
        cairo_scale(cr, w as f64 / c.r.w as f64, h as f64 / c.r.h as f64);
        cairo_set_source_surface(cr, c.surface, 0., 0.);
        cairo_pattern_set_filter(cairo_get_source(cr), CAIRO_FILTER_GOOD);
        cairo_paint(cr);
        cairo_destroy(cr);
        cairo_surface_flush(surface);
        cairo_surface_destroy(surface);
        let mut tmp = pixels.clone();
        let rad = 1 + strength / 20;
        for horizontal in [true, false, true, false] {
            for y in 0..h {
                for x in 0..w {
                    let (mut r, mut g, mut b) = (0, 0, 0);
                    for i in -rad..=rad {
                        let k = if horizontal {
                            y * w + (x + i).clamp(0, w - 1)
                        } else {
                            (y + i).clamp(0, h - 1) * w + x
                        };
                        let p = pixels[k as usize];
                        r += (p >> 16) & 255;
                        g += (p >> 8) & 255;
                        b += p & 255;
                    }
                    let n = (2 * rad + 1) as u32;
                    tmp[(y * w + x) as usize] =
                        0xff000000 | ((r / n) << 16) | ((g / n) << 8) | (b / n);
                }
            }
            std::mem::swap(&mut tmp, &mut pixels);
        }
        Self(w, h, pixels)
    }
}

// One decode at a time even when the user holds the D-pad down over a large
// folder. A stale decode is dropped, then only the latest request is loaded.
#[derive(Default)]
pub(super) struct Gallery {
    current: Option<Picture>,
    preview: Option<Picture>,
    pub name: String,
    target: String,
    job: Option<Receiver<(String, Option<Picture>)>>,
    pub failed: bool,
}
impl Gallery {
    pub fn request(&mut self, name: &str) {
        self.target = name.to_owned();
        self.failed = false;
        if self.job.is_none() && name != self.name {
            let (send, recv) = mpsc::channel();
            let name = name.to_owned();
            std::thread::spawn(move || {
                let image = unsafe { Picture::load(&name) };
                let _ = send.send((name, image));
            });
            self.job = Some(recv);
        }
    }
    pub fn cancel_preview(&mut self, active: &str) {
        if self.target != active {
            self.target = active.to_owned();
            self.failed = false;
            self.preview = None;
            if self.current.is_some() {
                self.name = active.to_owned()
            } else {
                self.request(active)
            }
        }
    }
    pub fn ready(&self) -> bool {
        self.current.is_some()
    }
    pub fn poll(&mut self, p: &mut Prefs) -> bool {
        let Some((name, img)) = self.job.as_ref().and_then(|r| r.try_recv().ok()) else {
            return false;
        };
        self.job = None;
        if name != self.target {
            self.request(&self.target.clone());
            return false;
        }
        self.failed = img.is_none();
        if self.failed && self.current.is_none() && name == p.wallpaper && name != HORIZON {
            p.wallpaper = HORIZON.into();
            self.request(HORIZON);
        } else if img.is_some() {
            self.name = name.clone();
            if name == p.wallpaper {
                self.current = img;
                self.preview = None
            } else {
                self.preview = img
            }
        }
        true
    }
    pub fn apply(&mut self, name: &str, p: &mut Prefs) -> bool {
        if self.name != name || self.failed {
            return false;
        }
        if let Some(image) = self.preview.take() {
            self.current = Some(image);
            p.wallpaper = name.to_owned()
        }
        true
    }
    pub unsafe fn paint(&mut self, c: &Canvas, preview: bool) {
        if let Some(pic) = self
            .preview
            .as_mut()
            .filter(|_| preview)
            .or(self.current.as_mut())
        {
            pic.paint(c, Rect::new(0, 0, c.r.w, c.r.h), false)
        }
    }
}
