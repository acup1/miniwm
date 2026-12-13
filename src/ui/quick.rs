//! Guide and Settings are native overlays. They never own or close a client.
use super::{preferences::*, *};
use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
};

const PANEL_RADIUS: i32 = 34;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Guide,
    Settings,
    Appearance,
    Language,
    Wallpapers,
    Display,
    Network,
    Bluetooth,
    Sound,
    Media,
    Windows,
    Power,
    Confirm,
    Password,
    Qr,
}
use Page::*;

// The two columns share an index for full-width controls (volume, brightness,
// media). Navigation and hit testing use the same positions as painting.
const GUIDE_GRID: [[usize; 2]; 7] = [[0, 0], [1, 1], [2, 3], [4, 5], [6, 6], [7, 8], [9, 10]];
fn guide_cell(item: usize) -> (usize, usize) {
    let line = GUIDE_GRID
        .iter()
        .position(|row| row.contains(&item))
        .unwrap();
    (line, usize::from(GUIDE_GRID[line][0] != item))
}

#[derive(Clone, PartialEq)]
enum Item {
    Go(Page),
    Volume,
    Brightness,
    Night,
    Light,
    Accent,
    Glass,
    Blur,
    Clock,
    English(bool),
    Wall(String),
    Window(usize),
    Device(&'static str, String),
    Join(String, bool),
    PowerAction(&'static str),
    Cancel,
    ConfirmPower,
    Empty,
}
use Item::*;
struct Row {
    item: Item,
    name: String,
    value: String,
}
impl Row {
    fn new(item: Item, name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            item,
            name: name.into(),
            value: value.into(),
        }
    }
}
struct Work {
    rx: Receiver<Value>,
    page: Page,
    action: bool,
}
#[derive(Default)]
pub struct Menu {
    page: Page,
    row: usize,
    history: Vec<(Page, usize)>,
    hits: Vec<(Rect, usize)>,
    status: Value,
    work: Option<Work>,
    audio: Option<super::audio::Mixer>,
    audio_until: Option<Instant>,
    last: Option<Instant>,
    pending: std::collections::VecDeque<Value>,
    error: bool,
    walls: Vec<String>,
    apply_when_ready: bool,
    power: &'static str,
    password: String,
    bssid: String,
    upper: bool,
    qr: Option<Picture>,
    qr_rx: Option<Receiver<Option<Picture>>>,
    expiry: Option<Instant>,
    blurred: Option<Picture>,
    glass: Option<(Rect, bool, Picture)>,
    size: (i32, i32),
}

impl tv::Tv {
    pub fn wallpaper_ready(&self) -> bool {
        self.gallery.ready()
    }
    pub fn cursor_hidden(&self) -> bool {
        self.dedicated && (self.open || self.quick.is_some() || self.last_motion.is_none())
    }
    pub fn panel_state(&self) -> Value {
        self.quick
            .as_ref()
            .map(|m| {
                json!({"page":format!("{:?}",m.page),"row":m.row,
            "busy":m.work.is_some()||m.qr_rx.is_some()||m.audio.as_ref().is_some_and(|a|a.busy()),"qrReady":m.qr.is_some(),"error":m.error,
            "wallpapers":m.walls.len(),"preview":self.gallery.name})
            })
            .unwrap_or(Value::Null)
    }
}
impl Menu {
    unsafe fn paint_panel(&mut self, c: &Canvas, p: &Prefs, panel: Rect, s: f64, live: bool) {
        let Rect { x, y, w: pw, h: ph } = panel;
        let px = |n: i32| (n as f64 * s).round() as i32;
        let radius = px(PANEL_RADIUS);
        let preview = self.page == Wallpapers;
        let glass = p.glass && pw >= 2 && ph >= 2;
        // A client is already composited by wlroots below the overlay. Only
        // cache backgrounds drawn by miniWM itself (Home and wallpaper preview).
        if !live {
            if self.blurred.is_none() {
                self.glass = None;
                self.blurred = Some(Picture::blur(c, p.blur));
            }
            if glass
                && !self
                    .glass
                    .as_ref()
                    .is_some_and(|(r, light, _)| *r == panel && *light == p.light)
            {
                let sample = self.blurred.as_mut().unwrap();
                self.glass = Some((panel, p.light, sample.glass(c, panel, radius, p.light)));
            }
        }
        c.color(
            0x030713,
            if preview {
                0.12
            } else if glass {
                0.24
            } else {
                0.38
            },
        );
        cairo_paint(c.cr);
        if glass {
            // A soft shadow separates the transparent rim from bright content.
            for n in (1..=8).rev() {
                let d = px(2 * n);
                c.rounded(x - d, y + px(6) - d, pw + 2 * d, ph + 2 * d, radius + d);
                c.color(0x020714, 0.04);
                cairo_fill(c.cr);
            }
        }
        c.rounded(x, y, pw, ph, radius);
        cairo_save(c.cr);
        cairo_clip(c.cr);
        if glass {
            if live {
                // A translucent tint and the same sheen and rim keep the panel
                // legible without reading back or uploading video frames.
                let tint = if p.light { 0xf0f6ff } else { 0x0d1421 };
                let base = if p.light { 0.70 } else { 0.54 };
                c.color(tint, base + 0.0015 * f64::from(p.blur));
                cairo_paint(c.cr);
            } else {
                self.glass.as_mut().unwrap().2.paint(c, panel, false);
            }
            let sheen = cairo_pattern_create_linear(x as _, y as _, (x + pw) as _, (y + ph) as _);
            for (at, a) in [(0., 0.13), (0.36, 0.025), (0.73, 0.0), (1., 0.075)] {
                cairo_pattern_add_color_stop_rgba(sheen, at, 1., 1., 1., a);
            }
            cairo_set_source(c.cr, sheen);
            cairo_paint(c.cr);
            cairo_pattern_destroy(sheen);
        } else {
            if !live {
                self.blurred
                    .as_mut()
                    .unwrap()
                    .paint(c, Rect::new(0, 0, c.r.w, c.r.h), false);
            }
            let bg = if p.light { 0xf3f6ff } else { 0x111726 };
            c.color(bg, 0.87);
            cairo_paint(c.cr);
        }
        cairo_restore(c.cr);
        c.rounded(x, y, pw, ph, radius);
        if glass {
            let rim = cairo_pattern_create_linear(x as _, y as _, (x + pw) as _, (y + ph) as _);
            for (at, a) in [(0., 0.88), (0.36, 0.25), (0.62, 0.10), (1., 0.66)] {
                cairo_pattern_add_color_stop_rgba(rim, at, 1., 1., 1., a);
            }
            cairo_set_source(c.cr, rim);
            cairo_pattern_destroy(rim);
        } else {
            c.color(0xffffff, 0.14);
        }
        cairo_set_line_width(c.cr, s.max(1.) * if glass { 1.25 } else { 1. });
        cairo_stroke(c.cr);
    }
    fn send(&mut self, op: &str, value: &str, secret: String) {
        if self.pending.len() >= 12 {
            return;
        }
        // A slow status refresh must not delay an explicit action.
        if self.work.as_ref().is_some_and(|job| !job.action) {
            self.work = None;
        }
        self.pending.push_back(
            json!({"page":format!("{:?}",self.page),"op":op,"value":value,"secret":secret}),
        );
        self.start();
    }
    fn start(&mut self) {
        if self.work.is_some() {
            return;
        }
        let page = self.page;
        let msg = if let Some(action) = self.pending.pop_front() {
            action
        } else {
            if !matches!(page, Guide | Settings | Network | Bluetooth | Sound)
                || self
                    .last
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(8))
            {
                return;
            }
            json!({"page":format!("{page:?}")})
        };
        let action = msg.get("op").is_some();
        let (tx, rx) = mpsc::channel();
        self.work = Some(Work { rx, page, action });
        self.last = Some(Instant::now());
        std::thread::spawn(move || {
            let run = || -> Option<Value> {
                let mut child = Command::new("python3")
                    .args(["-I", "-c", include_str!("devices.py")])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                if let Some(mut input) = child.stdin.take() {
                    let _ = input.write_all(msg.to_string().as_bytes());
                }
                let out = child.wait_with_output().ok()?;
                serde_json::from_slice(&out.stdout).ok()
            };
            let _ = tx.send(run().unwrap_or_else(|| json!({"ok":false})));
        });
    }
    fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(audio) = self.audio.as_mut() {
            if audio.failed() {
                self.error = true;
                changed = true
            }
            if !audio.busy() && self.audio_until.is_some_and(|t| t <= Instant::now()) {
                self.audio_until = None;
                self.last = None;
            }
        }
        if let Some(image) = self.qr_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.qr_rx = None;
            self.error = image.is_none();
            self.qr = image;
            changed = true;
        }
        if let Some(v) = self.work.as_ref().and_then(|w| w.rx.try_recv().ok()) {
            let w = self.work.take().unwrap();
            if w.page != self.page {
                self.last = None
            }
            if w.page == self.page && (w.action || v["ok"] == false) {
                self.error = v["ok"] != true
            }
            if let Some(data) = v.as_object() {
                if !self.status.is_object() {
                    self.status = json!({})
                }
                for (key, value) in data {
                    if self.audio_until.is_some()
                        && matches!(key.as_str(), "volume" | "muted")
                        && self.status.get(key).is_some()
                    {
                        continue;
                    }
                    self.status[key] = value.clone();
                }
            }
            changed = true
        }
        self.start();
        changed
    }
    fn go(&mut self, page: Page, p: &Prefs) {
        self.history.push((self.page, self.row));
        self.reset(page, 0);
        if page == Language {
            self.row = p.english as usize
        }
        if page == Wallpapers {
            self.walls = choices();
            self.row = self
                .walls
                .iter()
                .position(|v| *v == p.wallpaper)
                .unwrap_or(0);
        }
    }
    fn reset(&mut self, page: Page, row: usize) {
        if matches!(page, Wallpapers | Qr) || matches!(self.page, Wallpapers | Qr) {
            self.blurred = None;
        }
        self.apply_when_ready = false;
        self.password.clear();
        self.upper = false;
        self.qr = None;
        self.qr_rx = None;
        self.expiry = None;
        self.page = page;
        self.row = row;
        self.error = false;
        self.last = None;
        self.hits.clear();
        self.start();
    }
    fn back(&mut self) -> bool {
        if let Some((page, row)) = self.history.pop() {
            self.reset(page, row);
            true
        } else {
            false
        }
    }
    fn title<'a>(&'a self, p: &'a Prefs) -> &'a str {
        match self.page {
            Guide => p.tr("Быстрые настройки", "Quick settings"),
            Settings => p.tr("Настройки", "Settings"),
            Network => p.tr("Сеть и Wi-Fi", "Network & Wi-Fi"),
            Bluetooth => "Bluetooth",
            Display => p.tr("Экран", "Display"),
            Appearance => p.tr("Оформление", "Appearance"),
            Language => p.tr("Язык интерфейса", "Interface language"),
            Wallpapers => p.tr("Обои", "Wallpaper"),
            Sound => p.tr("Звук", "Sound"),
            Windows => p.tr("Открытые", "Running apps"),
            Media => p.tr("Воспроизведение", "Playback"),
            Power => p.tr("Питание", "Power"),
            Password => p.tr("Пароль Wi-Fi", "Wi-Fi password"),
            Confirm => match self.power {
                "suspend" => p.tr("Перейти в сон?", "Suspend?"),
                "reboot" => p.tr("Перезагрузить?", "Restart?"),
                _ => p.tr("Выключить?", "Power off?"),
            },
            Qr => p.tr("Пульт недоступен", "Remote unavailable"),
        }
    }
    fn keyboard(&self) -> Vec<String> {
        let chars = if self.upper {
            "1234567890QWERTYUIOPASDFGHJKL:ZXCVBNM_+?~!@#$%^&*(){}|<>\"\x60;\\"
        } else {
            "1234567890qwertyuiopasdfghjkl:zxcvbnm-.,~!@#$%^&*()[]/=?'\x60;\\"
        };
        chars
            .chars()
            .take(60)
            .map(|c| c.to_string())
            .chain(["⇧", "␣", "⌫", "OK"].map(String::from))
            .collect()
    }
}
impl App {
    pub(super) fn toggle_quick(&mut self) {
        if self.ui.tv.quick.take().is_none() {
            let mut m = Menu::default();
            m.start();
            self.ui.tv.quick = Some(m)
        }
    }
    pub(super) fn settings(&mut self) {
        let mut m = Menu::default();
        m.reset(Settings, 0);
        self.ui.tv.quick = Some(m);
    }
    pub(super) fn pairing(&mut self) -> Result<(), String> {
        let command = self.cfg.tv_pair.clone().ok_or("pairing unavailable")?;
        let m = self.ui.tv.quick.get_or_insert_with(Default::default);
        if m.page == Qr {
            return Ok(());
        }
        if m.hits.is_empty() {
            m.reset(Qr, 0)
        } else {
            m.go(Qr, &self.ui.tv.prefs)
        }
        m.blurred = None;
        let (tx, rx) = mpsc::channel();
        m.qr_rx = Some(rx);
        m.expiry = Some(Instant::now() + Duration::from_secs(60));
        std::thread::spawn(move || {
            let code = Command::new("/bin/sh")
                .args(["-c", &command])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success() && o.stdout.len() <= 1024 * 1024)
                .and_then(|o| unsafe { crate::media::png(&o.stdout).ok() })
                .filter(|(w, h, _)| w == h && *w <= 2048)
                .map(Picture::frame);
            let _ = tx.send(code);
        });
        Ok(())
    }
    pub unsafe fn tick_settings(&mut self) -> bool {
        let tv = &mut self.ui.tv;
        if tv.dedicated && !tv.quick.as_ref().is_some_and(|m| m.page == Wallpapers) {
            tv.gallery.cancel_preview(&tv.prefs.wallpaper);
        }
        let changed = tv.gallery.poll(&mut tv.prefs);
        if let Some(m) = tv.quick.as_mut() {
            if changed {
                m.blurred = None;
                if m.page == Wallpapers && m.apply_when_ready {
                    m.apply_when_ready = false;
                    if tv.gallery.apply(&m.walls[m.row], &mut tv.prefs) {
                        m.back();
                        m.error = tv.prefs.save().is_err();
                    }
                }
            }
            if m.expiry.is_some_and(|end| Instant::now() >= end) {
                tv.quick = None;
                self.keyboard_enter();
                self.pointer(0);
                return true;
            }
            return m.poll() || changed;
        }
        changed
    }

    pub(super) fn quick_window(&self) -> Option<usize> {
        let m = self.ui.tv.quick.as_ref().filter(|m| m.page == Windows)?;
        self.views
            .iter()
            .filter(|v| v.window())
            .nth(m.row)
            .map(|v| v.id)
    }
    fn quick_items(&self) -> Vec<Row> {
        let tv = &self.ui.tv;
        let Some(m) = tv.quick.as_ref() else {
            return vec![];
        };
        let p = &tv.prefs;
        let s = &m.status;
        let tr = |ru: &'static str, en: &'static str| p.tr(ru, en);
        let yes = tr("Вкл", "On");
        let no = tr("Выкл", "Off");
        let flag = |b: bool| if b { yes } else { no };
        let state = |key: &str| s[key].as_bool().map(flag).unwrap_or("—");
        let flip = |key: &str| {
            if s[key] == true {
                "off".into()
            } else {
                "on".into()
            }
        };
        let check = |b: bool| if b { "✓" } else { "" };
        let row = |page, title: &str| Row::new(Go(page), title, "›");
        let dev = |op, title: &str| Row::new(Device(op, String::new()), title, "");
        let volume = || {
            Row::new(
                Volume,
                if s["muted"] == true {
                    tr("Без звука", "Muted")
                } else {
                    tr("Громкость", "Volume")
                },
                s["volume"]
                    .as_u64()
                    .map(|n| format!("{n}%"))
                    .unwrap_or("—".into()),
            )
        };
        let brightness = || {
            Row::new(
                Brightness,
                tr("Яркость", "Brightness"),
                format!("{}%", p.brightness),
            )
        };
        let night = || Row::new(Night, tr("Ночной свет", "Night light"), flag(p.night));
        let mic = || {
            Row::new(
                Device("mic", String::new()),
                tr("Микрофон", "Microphone"),
                state("mic"),
            )
        };
        let network = || {
            Row::new(
                Go(Network),
                tr("Сеть", "Network"),
                s["network"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .unwrap_or(state("wifi")),
            )
        };
        let bt = || Row::new(Go(Bluetooth), "Bluetooth", state("bluetooth"));
        let sound = tr("Звук", "Sound");
        let settings = tr("Настройки", "Settings");
        let power = tr("Питание", "Power");
        let language = tr("Язык", "Language");
        let mut rows = match m.page {
            Guide => vec![
                volume(),
                brightness(),
                network(),
                bt(),
                mic(),
                night(),
                row(Media, tr("Медиа", "Media")),
                row(Windows, tr("Открытые", "Running")),
                row(Settings, settings),
                if self.cfg.tv_pair.is_some() {
                    row(Qr, tr("QR пульта", "Remote QR"))
                } else {
                    row(Sound, sound)
                },
                row(Power, power),
            ],
            Settings => vec![
                network(),
                bt(),
                row(Sound, sound),
                row(Display, tr("Экран", "Display")),
                row(Appearance, tr("Оформление", "Appearance")),
                Row::new(Go(Language), language, tr("Русский", "English")),
                row(Power, power),
            ],
            Appearance => vec![
                row(Wallpapers, tr("Обои", "Wallpaper")),
                Row::new(
                    Light,
                    tr("Тема", "Theme"),
                    if p.light {
                        tr("Светлая", "Light")
                    } else {
                        tr("Тёмная", "Dark")
                    },
                ),
                Row::new(Accent, tr("Акцент", "Accent"), ""),
                Row::new(
                    Glass,
                    tr("Эффект", "Effect"),
                    if p.glass {
                        "Liquid Glass"
                    } else {
                        tr("Размытие", "Blur")
                    },
                ),
                Row::new(
                    Blur,
                    tr("Размытие", "Blur strength"),
                    format!("{}%", p.blur),
                ),
            ],
            Language => vec![
                Row::new(English(false), "Русский", check(!p.english)),
                Row::new(English(true), "English", check(p.english)),
            ],
            Display => vec![
                brightness(),
                night(),
                Row::new(
                    Clock,
                    tr("Формат часов", "Time format"),
                    if p.twelve { "12 h" } else { "24 h" },
                ),
            ],
            Wallpapers => m
                .walls
                .iter()
                .map(|name| {
                    Row::new(
                        Wall(name.clone()),
                        match name.as_str() {
                            HORIZON => tr("Горизонт", "Horizon"),
                            AURORA => tr("Северное сияние", "Aurora"),
                            _ => name.rsplit('/').next().unwrap_or(name),
                        },
                        check(p.wallpaper == *name),
                    )
                })
                .collect(),
            Network => vec![
                Row::new(Device("wifi", flip("wifi")), "Wi-Fi", state("wifi")),
                dev("scan", tr("Обновить сети", "Scan networks")),
            ],
            Bluetooth => vec![
                Row::new(
                    Device("bluetooth", flip("bluetooth")),
                    "Bluetooth",
                    state("bluetooth"),
                ),
                dev("discover", tr("Найти устройства", "Find devices")),
            ],
            Sound => vec![volume(), mic()],
            Media => vec![
                dev("PlayPause", tr("Воспроизведение / пауза", "Play / pause")),
                dev("Previous", tr("Предыдущий", "Previous")),
                dev("Next", tr("Следующий", "Next")),
            ],
            Windows => self
                .views
                .iter()
                .filter(|v| v.window())
                .map(|v| Row::new(Window(v.id), v.title(), check(v.id == self.focus)))
                .collect(),
            Power => vec![
                Row::new(PowerAction("suspend"), tr("Сон", "Suspend"), "›"),
                Row::new(PowerAction("reboot"), tr("Перезагрузка", "Restart"), "›"),
                Row::new(PowerAction("poweroff"), tr("Выключение", "Power off"), "›"),
            ],
            Confirm => vec![
                Row::new(Cancel, tr("Отмена", "Cancel"), ""),
                Row::new(ConfirmPower, tr("Подтвердить", "Confirm"), ""),
            ],
            Qr | Password => vec![],
        };
        let list = match m.page {
            Network => "networks",
            Bluetooth => "devices",
            Sound => "outputs",
            _ => "",
        };
        if let Some(entries) = s[list].as_array() {
            for e in entries {
                let id = e["id"].as_str().unwrap_or("").to_owned();
                let active = e["active"] == true;
                let (item, label) = match m.page {
                    Network if !active => (
                        Join(id, e["secure"] == true),
                        format!("{}%", e["signal"].as_str().unwrap_or("")),
                    ),
                    Bluetooth => {
                        let (op, text) = if active {
                            ("disconnect", tr("Отключить", "Disconnect"))
                        } else if e["paired"] == true {
                            ("connect", tr("Подключить", "Connect"))
                        } else {
                            ("pair", tr("Связать", "Pair"))
                        };
                        (Device(op, id), text.to_string())
                    }
                    Sound => (Device("output", id), check(active).into()),
                    _ => (Empty, "✓".into()),
                };
                rows.push(Row::new(item, e["name"].as_str().unwrap_or(""), label));
            }
        }
        if rows.is_empty() {
            rows.push(Row::new(
                Empty,
                tr("Нет открытых приложений", "No running apps"),
                "",
            ))
        }
        rows
    }
    #[allow(non_upper_case_globals)]
    pub unsafe fn password_key(&mut self, sym: u32) -> bool {
        let Some(m) = self.ui.tv.quick.as_mut().filter(|m| m.page == Password) else {
            return false;
        };
        match sym {
            XKB_KEY_BackSpace => {
                m.password.pop();
            }
            XKB_KEY_Return | XKB_KEY_KP_Enter => {
                m.row = 63;
                self.remote("ok");
                return true;
            }
            _ => {
                if let Some(ch) =
                    char::from_u32(xkb_keysym_to_utf32(sym)).filter(|c| !c.is_control())
                {
                    if m.password.len() + ch.len_utf8() <= 64 {
                        m.password.push(ch)
                    }
                } else {
                    return false;
                }
            }
        }
        self.redraw_ui();
        true
    }
    pub(super) unsafe fn quick_click(&mut self, x: i32, y: i32) {
        let m = self.ui.tv.quick.as_mut().unwrap();
        if let Some(&(_, row)) = m.hits.iter().find(|(r, _)| r.contains(x, y)) {
            m.row = row;
            self.remote("ok")
        } else {
            self.remote("back")
        }
    }
    pub(super) unsafe fn quick_key(&mut self, key: &str) -> Result<(), String> {
        let rows = self.quick_items();
        let tv = &mut self.ui.tv;
        let m = tv.quick.as_mut().unwrap();
        if key == "back" || key == "exit" || (m.page == Qr && key == "ok") {
            if !m.back() {
                tv.quick = None
            }
            return Ok(());
        }
        if m.page == Qr {
            return Ok(());
        }
        if m.page == Password {
            let k = m.keyboard();
            match key {
                "up" => m.row = (m.row + 56) % 64,
                "down" => m.row = (m.row + 8) % 64,
                "left" => m.row = (m.row + 63) % 64,
                "right" => m.row = (m.row + 1) % 64,
                "ok" => match m.row {
                    60 => m.upper = !m.upper,
                    62 => {
                        m.password.pop();
                    }
                    63 => {
                        let secret = std::mem::take(&mut m.password);
                        m.back();
                        m.send("join", &m.bssid.clone(), secret)
                    }
                    i if m.password.len() < 64 => {
                        m.password.push_str(if i == 61 { " " } else { &k[i] })
                    }
                    _ => (),
                },
                _ => (),
            }
            return Ok(());
        }
        let n = rows.len();
        m.row = m.row.min(n - 1);
        let item = rows[m.row].item.clone();
        let delta = if key == "left" { -1 } else { 1 };
        if matches!(key, "up" | "down")
            || (m.page == Guide && m.row >= 2 && matches!(key, "left" | "right"))
        {
            let i = m.row;
            m.row = match (key, m.page) {
                (_, Guide) => {
                    let (line, col) = guide_cell(i);
                    let height = GUIDE_GRID.len();
                    match key {
                        "up" => GUIDE_GRID[(line + height - 1) % height][col],
                        "down" => GUIDE_GRID[(line + 1) % height][col],
                        _ => GUIDE_GRID[line][1 - col],
                    }
                }
                ("up", _) => (i + n - 1) % n,
                _ => (i + 1) % n,
            };
            m.error = false;
            if m.page == Wallpapers {
                m.apply_when_ready = false;
                tv.gallery.request(&m.walls[m.row])
            }
            return Ok(());
        }
        if !matches!(key, "ok" | "left" | "right") {
            return Ok(());
        }
        let p = &mut tv.prefs;
        let mut changed = false;
        match item {
            Volume => {
                let step = if key == "ok" { 0 } else { delta * 5 };
                let mixer = m.audio.get_or_insert_with(super::audio::Mixer::new);
                if mixer.send(step) {
                    if !m.status.is_object() {
                        m.status = json!({})
                    }
                    if step == 0 {
                        m.status["muted"] = json!(m.status["muted"] != true)
                    } else if let Some(level) = m.status["volume"].as_i64() {
                        m.status["volume"] = json!((level + step as i64).clamp(0, 100));
                    }
                    m.audio_until = Some(Instant::now() + Duration::from_millis(650));
                }
            }
            Brightness => {
                p.brightness = if key == "ok" && p.brightness == 100 {
                    50
                } else {
                    (p.brightness + delta * 5).clamp(25, 100)
                };
                changed = true
            }
            Blur => {
                p.blur = if key == "ok" && p.blur == 100 {
                    10
                } else {
                    (p.blur + delta * 10).clamp(10, 100)
                };
                m.blurred = None;
                changed = true
            }
            Night => {
                p.night = !p.night;
                changed = true
            }
            Light => {
                p.light = !p.light;
                changed = true
            }
            Clock => {
                p.twelve = !p.twelve;
                changed = true
            }
            Accent => {
                p.accent = (p.accent as i32 + delta).rem_euclid(5) as usize;
                changed = true
            }
            Glass => {
                p.glass = !p.glass;
                changed = true
            }
            _ if key == "left" => return self.quick_key("back"),
            Go(Qr) => return self.pairing(),
            Go(page) => {
                m.go(page, p);
                if page == Wallpapers {
                    tv.gallery.request(&m.walls[m.row])
                }
            }
            _ if key != "ok" => (),
            English(en) => {
                p.english = en;
                changed = true
            }
            Wall(name) => {
                if tv.gallery.apply(&name, p) {
                    changed = true;
                    m.blurred = None;
                    m.back();
                } else {
                    m.apply_when_ready = true;
                    tv.gallery.request(&name)
                }
            }
            Window(id) => {
                tv.quick = None;
                tv.open = false;
                self.execute(Action::FocusView(id))?;
                return Ok(());
            }
            Device(op, id) => m.send(op, &id, String::new()),
            Join(id, true) => {
                m.bssid = id;
                m.go(Password, p)
            }
            Join(id, false) => m.send("join", &id, String::new()),
            PowerAction(op) => {
                m.power = op;
                m.go(Confirm, p)
            }
            Cancel => {
                m.back();
            }
            ConfirmPower => {
                m.back();
                m.send(m.power, "", String::new())
            }
            Empty => (),
        }
        if changed {
            m.error = p.save().is_err();
            if m.page == Language {
                self.refresh_tv_apps()
            }
        }
        Ok(())
    }

    pub(super) unsafe fn paint_quick(&mut self, c: &Canvas) {
        let rows = self.quick_items();
        let tv = &mut self.ui.tv;
        let p = &tv.prefs;
        let Some(m) = tv.quick.as_mut() else {
            p.tint(c);
            return;
        };
        m.hits.clear();
        let (w, h) = (c.r.w, c.r.h);
        let full = Rect::new(0, 0, w, h);
        let s = (w as f64 / 1040.).min(h as f64 / 720.);
        let px = |n: i32| (n as f64 * s).round() as i32;
        if m.size != (w, h) {
            m.blurred = None;
            m.size = (w, h)
        }
        let live = !tv.open && m.page != Wallpapers;
        if m.page == Wallpapers {
            tv.gallery.paint(c, true)
        }
        if m.page == Qr {
            let size = px(432).min(w.min(h) * 3 / 4);
            let side = size + 2 * px(28);
            if p.glass {
                let panel = Rect::new((w - side) / 2, (h - side) / 2, side, side);
                m.paint_panel(c, p, panel, s, live);
            } else {
                if !live {
                    let blur = m
                        .blurred
                        .get_or_insert_with(|| Picture::blur(c, p.blur.max(70)));
                    blur.paint(c, full, false);
                }
                c.color(0x040917, 0.42);
                cairo_paint(c.cr);
            }
            // Match the glass panel's proportions. Clip only the corners of
            // the white margin and keep the modules sharp and undistorted.
            if let Some(code) = m.qr.as_mut() {
                let area = Rect::new((w - size) / 2, (h - size) / 2, size, size);
                let radius = px(PANEL_RADIUS) * size / side.max(1);
                cairo_save(c.cr);
                c.rounded(area.x, area.y, size, size, radius);
                cairo_clip(c.cr);
                code.paint(c, area, true);
                cairo_restore(c.cr);
            } else if m.error {
                c.label(m.title(p), 0, h / 2, w, px(23), TEXT, true);
            }
            return;
        }
        let keyboard = m.page == Password;
        let guide = m.page == Guide;
        let count = rows.len().min(8);
        if !keyboard {
            m.row = m.row.min(rows.len() - 1)
        }
        let pw = px(if keyboard { 618 } else { 500 });
        let ph = px(if keyboard {
            624
        } else if guide {
            602
        } else {
            94 + count as i32 * 68
        });
        let x = if keyboard {
            (w - pw) / 2
        } else {
            w - pw - px(44)
        };
        let y = (h - ph) / 2;
        let accent = ACCENTS[p.accent];
        let fg = if p.light { 0x151f31 } else { 0xf6f8ff };
        let secondary = if p.light { 0x384459 } else { 0xcad3e6 };
        let preview = m.page == Wallpapers;
        let panel = Rect::new(x, y, pw, ph);
        m.paint_panel(c, p, panel, s, live);
        let inset = px(20);
        c.label(
            m.title(p),
            x + px(30),
            y + px(46),
            pw - px(164),
            px(24),
            fg,
            false,
        );
        let status = if m.error || (preview && tv.gallery.failed) {
            p.tr("Ошибка", "Error").into()
        } else if m.work.as_ref().is_some_and(|w| w.action) {
            p.tr("Подождите", "Working").into()
        } else if preview {
            format!("{} / {}", m.row + 1, rows.len())
        } else {
            p.clock(&self.ui.stats.clock)
        };
        c.label(
            &status,
            x + pw - px(145),
            y + px(46),
            px(128),
            px(17),
            secondary,
            true,
        );
        if keyboard {
            c.label(
                &"•".repeat(m.password.chars().count()),
                x + inset,
                y + px(95),
                pw - 2 * inset,
                px(22),
                fg,
                true,
            );
            for (i, key) in m.keyboard().iter().enumerate() {
                let left = x + px(24 + (i % 8) as i32 * 72);
                let top = y + px(131 + (i / 8) as i32 * 59);
                let on = i == m.row;
                c.pill(
                    left,
                    top,
                    px(66),
                    px(52),
                    px(14),
                    if on {
                        accent
                    } else if p.light {
                        0xdde4ef
                    } else {
                        0x303e55
                    },
                );
                c.label(
                    key,
                    left,
                    top + px(26),
                    px(66),
                    px(20),
                    if on { DARK } else { fg },
                    true,
                );
                m.hits
                    .push((Rect::new(c.r.x + left, c.r.y + top, px(66), px(52)), i));
            }
        } else {
            let start = if guide {
                0
            } else {
                m.row.saturating_sub(count - 1)
            };
            for (i, row) in
                rows.iter()
                    .enumerate()
                    .skip(start)
                    .take(if guide { rows.len() } else { count })
            {
                let on = i == m.row;
                let (line, col) = if guide { guide_cell(i) } else { (i - start, 0) };
                let small = guide && GUIDE_GRID[line][0] != GUIDE_GRID[line][1];
                let width = if small {
                    (pw - 2 * inset - px(10)) / 2
                } else {
                    pw - 2 * inset
                };
                let left = x + inset + col as i32 * (width + px(10));
                let top = y + px(if guide && line >= 2 {
                    226 + (line as i32 - 2) * 73
                } else {
                    82 + line as i32 * if guide { 72 } else { 68 }
                });
                let height = px(if guide { 64 } else { 60 });
                m.hits
                    .push((Rect::new(c.r.x + left, c.r.y + top, width, height), i));
                c.rounded(left, top, width, height, px(19));
                if on {
                    c.color(accent, 1.)
                } else {
                    c.color(fg, if p.light { 0.065 } else { 0.095 })
                }
                cairo_fill(c.cr);
                if on && m.page == Windows {
                    self.ui.indicator = Some(hold::Indicator::Bar(Rect::new(
                        c.r.x + left + px(13),
                        c.r.y + top + height - px(8),
                        width - px(26),
                        px(5).max(1),
                    )));
                }
                let ink = if on { 0x101b2a } else { fg };
                let sub = if on { ink } else { secondary };
                let slider = match row.item {
                    Volume => Some(m.status["volume"].as_i64().unwrap_or(0) as i32),
                    Brightness => Some(p.brightness),
                    Blur => Some(p.blur),
                    _ => None,
                };
                let stacked = small && !row.value.is_empty() && row.value != "›";
                let cy = if stacked || slider.is_some() {
                    top + px(21)
                } else {
                    top + height / 2
                };
                let label_w = if stacked || row.value.is_empty() {
                    width - px(36)
                } else if row.value == "›" {
                    width - px(54)
                } else {
                    width - px(191)
                };
                c.label(&row.name, left + px(18), cy, label_w, px(18), ink, false);
                if row.item == Accent {
                    for (n, color) in ACCENTS.iter().enumerate() {
                        let cx = left + width - px(162 - n as i32 * 32);
                        if n == p.accent {
                            c.pill(cx - px(13), cy - px(13), px(26), px(26), px(13), ink)
                        }
                        c.pill(cx - px(9), cy - px(9), px(18), px(18), px(9), *color)
                    }
                } else if stacked {
                    c.label(
                        &row.value,
                        left + px(18),
                        top + px(44),
                        width - px(36),
                        px(15),
                        sub,
                        false,
                    )
                } else {
                    let vw = if row.value == "›" { px(46) } else { px(170) };
                    c.label(
                        &row.value,
                        left + width - vw,
                        cy,
                        vw,
                        px(if row.value == "›" { 24 } else { 17 }),
                        sub,
                        true,
                    )
                }
                if let Some(value) = slider {
                    let span = width - px(36);
                    c.rounded(left + px(18), top + px(44), span, px(6), px(3));
                    c.color(ink, 0.23);
                    cairo_fill(c.cr);
                    c.pill(
                        left + px(18),
                        top + px(44),
                        span * value.clamp(0, 100) / 100,
                        px(6),
                        px(3),
                        if on || p.light { ink } else { accent },
                    );
                }
            }
        }
        p.tint(c);
    }
}
