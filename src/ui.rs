//! Small native surfaces above client windows. Pango handles UTF-8 and ellipsis.
use crate::{
    config::{Action, Mode},
    layout::Rect,
    native::*,
    scene::{position, sprite, upload, Sprite},
    wm::App,
};
use std::{
    f64::consts::FRAC_PI_2,
    fs,
    ptr::null_mut,
    time::{Duration, Instant},
};

mod apps;
mod audio;
mod hold;
mod overview;
mod preferences;
mod quick;
mod tv;
pub const HEIGHT: i32 = 42;
const MINT: u32 = 0x8fe6d4;
const TEXT: u32 = 0xe1e9f4;
const MUTED: u32 = 0x9caec5;
const CHIP: u32 = 0x242c38;
const LILAC: u32 = 0xc0b5ff;
const DARK: u32 = 0x102529;

struct Canvas {
    r: Rect,
    pixels: Vec<u32>,
    surface: *mut cairo_surface_t,
    cr: *mut cairo_t,
    layout: *mut PangoLayout,
    desc: *mut PangoFontDescription,
}
impl Canvas {
    unsafe fn new(r: Rect) -> Self {
        let mut pixels = vec![0; r.w as usize * r.h as usize];
        let surface = cairo_image_surface_create_for_data(
            pixels.as_mut_ptr().cast(),
            CAIRO_FORMAT_ARGB32,
            r.w,
            r.h,
            r.w * 4,
        );
        let cr = cairo_create(surface);
        let layout = pango_cairo_create_layout(cr);
        let desc = pango_font_description_from_string(c"sans".as_ptr());
        pango_layout_set_ellipsize(layout, PANGO_ELLIPSIZE_END);
        pango_layout_set_single_paragraph_mode(layout, 1);
        Self {
            r,
            pixels,
            surface,
            cr,
            layout,
            desc,
        }
    }
    unsafe fn color(&self, rgb: u32, opacity: f64) {
        let [r, g, b, _] = crate::scene::rgba(rgb);
        cairo_set_source_rgba(self.cr, r as _, g as _, b as _, opacity);
    }
    unsafe fn pill(&self, x: i32, y: i32, w: i32, h: i32, r: i32, color: u32) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.color(color, 1.);
        self.rounded(x, y, w, h, r);
        cairo_fill(self.cr);
    }
    unsafe fn rounded(&self, x: i32, y: i32, w: i32, h: i32, r: i32) {
        let r = r.min(w / 2).min(h / 2);
        cairo_new_path(self.cr);
        for (i, (a, b)) in [
            (x + w - r, y + r),
            (x + w - r, y + h - r),
            (x + r, y + h - r),
            (x + r, y + r),
        ]
        .into_iter()
        .enumerate()
        {
            cairo_arc(
                self.cr,
                a as _,
                b as _,
                r as _,
                (i as f64 - 1.) * FRAC_PI_2,
                i as f64 * FRAC_PI_2,
            );
        }
        // Fill closes paths implicitly, but the glass panel also strokes the rim.
        cairo_close_path(self.cr);
    }
    unsafe fn label(&self, s: &str, x: i32, y: i32, w: i32, px: i32, color: u32, center: bool) {
        if w <= 0 {
            return;
        }
        pango_font_description_set_absolute_size(self.desc, (px * 1024) as _);
        pango_font_description_set_weight(
            self.desc,
            if px >= 13 {
                PANGO_WEIGHT_SEMIBOLD
            } else {
                PANGO_WEIGHT_NORMAL
            },
        );
        pango_layout_set_font_description(self.layout, self.desc);
        pango_layout_set_text(self.layout, s.as_ptr().cast(), s.len() as i32);
        pango_layout_set_width(self.layout, w * 1024);
        pango_layout_set_alignment(
            self.layout,
            if center {
                PANGO_ALIGN_CENTER
            } else {
                PANGO_ALIGN_LEFT
            },
        );
        let mut h = 0;
        pango_layout_get_pixel_size(self.layout, null_mut(), &mut h);
        cairo_move_to(self.cr, x as _, (y - h / 2) as _);
        self.color(color, 1.);
        pango_cairo_show_layout(self.cr, self.layout);
    }
    unsafe fn show(mut self, s: Sprite) {
        cairo_surface_flush(self.surface);
        position(s, self.r);
        wlr_scene_node_set_enabled(&mut (*s).node, true);
        upload(s, self.r.w, self.r.h, std::mem::take(&mut self.pixels));
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            g_object_unref(self.layout.cast());
            pango_font_description_free(self.desc);
            cairo_destroy(self.cr);
            cairo_surface_destroy(self.surface);
        }
    }
}

#[derive(Default)]
struct Stats {
    cpu: Option<(u64, u64)>,
    usage: Option<u64>,
    memory: Option<u64>,
    net: Option<u64>,
    rate: String,
    battery: Option<String>,
    clock: String,
    date: String,
}
impl Stats {
    fn refresh(&mut self, elapsed: f64) {
        if let Ok(data) = fs::read_to_string("/proc/stat") {
            let v: Vec<u64> = data
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .skip(1)
                .take(8)
                .filter_map(|s| s.parse().ok())
                .collect();
            if v.len() >= 5 {
                let total: u64 = v.iter().sum();
                let idle = v[3] + v[4];
                if let Some((a, b)) = self.cpu.replace((total, idle)) {
                    let dt = total.saturating_sub(a).max(1);
                    self.usage = Some(100 * dt.saturating_sub(idle.saturating_sub(b)) / dt);
                }
            }
        }
        if let Ok(data) = fs::read_to_string("/proc/meminfo") {
            let kb = |key: &str| {
                data.lines()
                    .find(|l| l.starts_with(key))?
                    .split_whitespace()
                    .nth(1)?
                    .parse::<u64>()
                    .ok()
            };
            self.memory = kb("MemTotal:")
                .zip(kb("MemAvailable:"))
                .map(|(a, b)| 100 * a.saturating_sub(b) / a.max(1));
        }
        if let Ok(data) = fs::read_to_string("/proc/net/dev") {
            let n = data
                .lines()
                .filter_map(|s| s.split_once(':'))
                .filter(|(name, _)| name.trim() != "lo")
                .filter_map(|(_, s)| s.split_whitespace().next()?.parse::<u64>().ok())
                .sum::<u64>();
            if let Some(prev) = self.net.replace(n) {
                let speed = n.saturating_sub(prev) as f64 / elapsed.max(0.1) / 1024.;
                self.rate = if speed < 1. {
                    String::new()
                } else if speed < 1024. {
                    format!("↓  {speed:.0} KiB/s")
                } else {
                    format!("↓  {:.1} MiB/s", speed / 1024.)
                };
            }
        }
        self.battery = fs::read_dir("/sys/class/power_supply").ok().and_then(|it| {
            it.flatten().find_map(|p| {
                let read = |s: &str| fs::read_to_string(p.path().join(s)).ok();
                if read("type")?.trim() != "Battery" {
                    return None;
                }
                let n = read("capacity")?.trim().parse::<u8>().ok()?;
                Some(format!("BAT  {n}%"))
            })
        });
        self.clock_only()
    }
    fn clock_only(&mut self) {
        unsafe {
            let now = time(null_mut());
            let mut t = std::mem::zeroed();
            if !localtime_r(&now, &mut t).is_null() {
                self.clock = format!("{:02}:{:02}", t.tm_hour, t.tm_min);
                self.date = format!("{:02}.{:02}", t.tm_mday, t.tm_mon + 1);
            }
        }
    }
}

#[derive(Default)]
pub struct Help {
    pub query: String,
    offset: usize,
}
pub struct Ui {
    pub help: Option<Help>,
    pub overview: Option<overview::Overview>,
    previews: crate::scene::Layer,
    pub tv: tv::Tv,
    modal: Sprite,
    indicator: Option<hold::Indicator>,
    feedback: Sprite,
    bars: Vec<Sprite>,
    hits: Vec<(Rect, Action)>,
    stats: Stats,
    last: Instant,
}
impl Ui {
    pub fn new() -> Self {
        Self {
            overview: None,
            previews: null_mut(),
            tv: Default::default(),
            help: None,
            modal: null_mut(),
            indicator: None,
            feedback: null_mut(),
            bars: vec![],
            hits: vec![],
            stats: Stats::default(),
            last: Instant::now() - Duration::from_secs(2),
        }
    }
    pub fn due(&self) -> bool {
        self.last.elapsed() >= Duration::from_secs(1)
    }
    pub fn refresh_due(&mut self) -> bool {
        if !self.due() {
            return false;
        }
        if !self.tv.dedicated {
            return true;
        }
        self.last = Instant::now();
        let clock = self.stats.clock.clone();
        self.stats.clock_only();
        (self.tv.open || self.tv.quick.is_some()) && self.stats.clock != clock
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        self.hits
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, a)| a.clone())
    }
}
impl App {
    pub unsafe fn redraw_ui(&mut self) {
        self.ui.tv.dirty = false;
        if self.ui.due() {
            if self.cfg.bar || self.ui.tv.open || self.ui.tv.quick.is_some() {
                self.ui.stats.refresh(self.ui.last.elapsed().as_secs_f64());
            }
            self.ui.last = Instant::now();
        }
        self.ui.hits.clear();
        while self.ui.bars.len() < self.host.outputs.len() {
            self.ui.bars.push(sprite(self.host.overlay));
        }
        for (i, &node) in self.ui.bars.iter().enumerate() {
            let Some(o) = self.host.outputs.get(i).filter(|o| {
                self.cfg.bar
                    && !self.ui.tv.enabled
                    && o.rect.h >= 240
                    && !(self.full
                        && (self.desks.output == i + 1 || self.desks.mode == Mode::Shared))
            }) else {
                wlr_scene_node_set_enabled(&mut (*node).node, false);
                continue;
            };
            let c = Canvas::new(Rect {
                h: HEIGHT,
                ..o.rect
            });
            let w = o.rect.w;
            let (m, n) = self.desks.shown(i + 1);
            let d = &self.desks.all[&(m, n)];
            let active = self.desks.output == i + 1;
            let mut occupied = [false; 10];
            for v in self.views.iter().filter(|v| v.window()) {
                if let Some((mon, desk)) = self.desks.locate(v.slot) {
                    if mon == m {
                        occupied[desk as usize] = true;
                    }
                }
            }
            let mut x = 10;
            if w >= 660 {
                for j in 0..4 {
                    c.pill(
                        x + j % 2 * 10,
                        12 + j / 2 * 10,
                        8,
                        8,
                        3,
                        if j == 1 {
                            LILAC
                        } else if active {
                            MINT
                        } else {
                            MUTED
                        },
                    );
                }
                self.ui
                    .hits
                    .push((Rect::new(o.rect.x + x - 4, 4, 26, 34), Action::Overview));
                x += 30;
            }
            let step = if w >= 850 { 24 } else { 22 };
            let count = ((w - 90) / step).clamp(1, 9);
            let first = (n as i32 - count / 2).clamp(1, 10 - count);
            c.pill(x, 6, count * step + 6, 30, 15, CHIP);
            x += 3;
            for k in first..first + count {
                let on = k == n as i32;
                if on {
                    c.pill(x, 9, step, 24, 12, if active { MINT } else { LILAC });
                }
                let busy = occupied[k as usize];
                if on || busy {
                    c.label(
                        &k.to_string(),
                        x,
                        21,
                        step,
                        13,
                        if on { DARK } else { TEXT },
                        true,
                    );
                    if busy {
                        c.pill(x + step / 2 - 2, 29, 4, 3, 2, if on { DARK } else { MINT });
                    }
                } else {
                    c.pill(x + step / 2 - 2, 19, 5, 5, 3, 0x69798a);
                }
                self.ui.hits.push((
                    Rect::new(o.rect.x + x, 4, step, 34),
                    Action::Desktop(k as u8),
                ));
                x += step;
            }
            x += 13;
            let st = &self.ui.stats;
            let clock = if w >= 1000 {
                format!("{}   ·   {}", st.date, st.clock)
            } else {
                st.clock.clone()
            };
            let clock_w = if w >= 1000 { 134 } else { 63 };
            let cx = if w >= 1000 {
                (w - clock_w) / 2
            } else {
                w - clock_w - 8
            };
            c.pill(cx, 6, clock_w, 30, 15, CHIP);
            c.label(&clock, cx, 21, clock_w, 14, TEXT, true);
            let mut end = if w >= 1000 { w - 8 } else { cx - 6 };
            for (name, pct, color) in [("RAM", st.memory, LILAC), ("CPU", st.usage, MINT)] {
                if end - 98
                    < (if w >= 1000 {
                        cx + clock_w + 12
                    } else {
                        x + 100
                    })
                {
                    break;
                }
                end -= 94;
                c.pill(end, 6, 90, 30, 15, CHIP);
                c.label(name, end + 9, 21, 30, 11, MUTED, true);
                let value = pct.map(|p| format!("{p}%")).unwrap_or_else(|| "–".into());
                c.label(&value, end + 37, 21, 49, 13, color, true);
            }
            for extra in [st.battery.as_deref(), Some(st.rate.as_str())]
                .into_iter()
                .flatten()
            {
                if w >= 1000 && end - 111 > cx + clock_w && !extra.is_empty() {
                    end -= 108;
                    c.label(extra, end, 21, 106, 13, TEXT, true);
                }
            }
            let edge = if w >= 1000 { cx - 8 } else { end - 4 };
            if edge - x >= 70 {
                let color = if active { MINT } else { MUTED };
                match d.work.effective(&d.tiling) {
                    "floating" => {
                        c.pill(x, 14, 12, 10, 2, color);
                        c.pill(x + 4, 17, 14, 12, 2, self.cfg.background);
                        c.pill(x + 6, 19, 12, 10, 2, color);
                    }
                    "wide" => {
                        c.pill(x, 14, 9, 14, 2, color);
                        c.pill(x + 11, 14, 6, 14, 2, color);
                    }
                    "tall" => {
                        c.pill(x, 14, 17, 7, 2, color);
                        c.pill(x, 23, 17, 5, 2, color);
                    }
                    _ => c.pill(x, 14, 17, 14, 3, color),
                }
                self.ui
                    .hits
                    .push((Rect::new(o.rect.x + x, 4, 24, 34), Action::Cycle));
                x += 29;
            }
            if edge > x + 45 {
                let window = self
                    .view(self.focus)
                    .filter(|_| active)
                    .or_else(|| self.view(self.at_slot(d.active).unwrap_or(0)));
                let title = window.map(|v| v.title()).unwrap_or_default();
                c.label(&title, x, 21, edge - x, 13, TEXT, false);
            }
            c.show(node);
        }
        if self.ui.modal.is_null() {
            self.ui.modal = sprite(self.host.overlay);
        }
        self.ui.indicator = None;
        if !self.ui.feedback.is_null() {
            wlr_scene_node_set_enabled(&mut (*self.ui.feedback).node, false);
        }
        wlr_scene_node_set_enabled(&mut (*self.ui.modal).node, false);
        if !self.ui.previews.is_null() {
            wlr_scene_node_destroy(&mut (*self.ui.previews).node);
            self.ui.previews = null_mut();
        }
        if self.ui.overview.is_some() {
            self.draw_overview();
        } else if self.ui.help.is_some() {
            self.draw_help();
        } else if self.ui.tv.open {
            self.draw_tv();
        } else if self.ui.tv.quick.is_some()
            || (self.ui.tv.enabled && (self.ui.tv.prefs.night || self.ui.tv.prefs.brightness < 100))
        {
            if let Some(o) = self.host.outputs.get(self.desks.output - 1) {
                let c = Canvas::new(o.rect);
                self.paint_quick(&c);
                c.show(self.ui.modal);
            }
        }
    }
}

fn description(cmd: &str) -> &'static str {
    match cmd.split_whitespace().next().unwrap_or("") {
        "workspaces" => "Обзор столов",
        "overview" => "Обзор окон",
        "layout" => "Раскладка",
        "maximize" => "Развернуть окно",
        "terminal" => "Открыть терминал",
        "exec" => "Запустить программу",
        "next" => "Следующее окно",
        "prev" => "Предыдущее окно",
        "desktop" => "Перейти на стол",
        "send" => "Перенести на стол",
        "output" => "Выбрать монитор",
        "move-output" => "Перенести на монитор",
        "split" => {
            if cmd.ends_with("right") {
                "Разделить вправо"
            } else {
                "Разделить вниз"
            }
        }
        "join" => "Объединить области",
        "close" => "Закрыть окно",
        "master" => "Сделать главным",
        "cycle" => "Сменить раскладку",
        "fullscreen" => "Полный экран",
        "focus" => "Фокус панели",
        "panel" => "Скрыть или вернуть панель",
        "panels" => "Скрыть или вернуть панели",
        "bar" => "Строка состояния",
        "help" => "Справочник клавиш",
        "reload" => "Применить конфиг",
        "quit" => "Выйти из сеанса",
        "shrink" => "Уменьшить главное окно",
        "grow" => "Увеличить главное окно",
        "tv" => "Меню ТВ",
        _ => "Команда",
    }
}
impl App {
    pub fn help_rows(&self) -> Vec<&(String, String)> {
        let q = self.ui.help.as_ref().unwrap().query.to_lowercase();
        self.cfg
            .shortcuts
            .iter()
            .filter(|(k, cmd)| {
                let line = format!("{k} {cmd} {}", description(cmd)).to_lowercase();
                q.split_whitespace().all(|word| line.contains(word))
            })
            .collect()
    }
    #[allow(non_upper_case_globals)] // xkbcommon symbol names
    pub unsafe fn help_key(&mut self, sym: u32) {
        let Some(h) = &mut self.ui.help else {
            return;
        };
        match sym {
            XKB_KEY_Escape => {
                let _ = self.execute(Action::Help);
                return;
            }
            XKB_KEY_Up => h.offset = h.offset.saturating_sub(1),
            XKB_KEY_Down => h.offset += 1,
            XKB_KEY_Page_Up => h.offset = h.offset.saturating_sub(8),
            XKB_KEY_Page_Down => h.offset += 8,
            XKB_KEY_BackSpace => {
                h.query.pop();
                h.offset = 0;
            }
            _ => {
                if let Some(c) = char::from_u32(xkb_keysym_to_utf32(sym))
                    .filter(|c| !c.is_control() && h.query.len() < 128)
                {
                    h.query.push(c);
                    h.offset = 0;
                } else {
                    return;
                }
            }
        }
        self.draw_help();
    }
    unsafe fn draw_help(&mut self) {
        let Some(o) = self.host.outputs.get(self.desks.output - 1) else {
            return;
        };
        let r = o.rect;
        let c = Canvas::new(r);
        c.color(0x060a12, 0.68);
        cairo_paint(c.cr);
        let w = (r.w - 36).clamp(1, 790);
        let h = (r.h - 50).clamp(1, 630);
        let x = (r.w - w) / 2;
        let y = (r.h - h) / 2;
        let visible = ((h - 157) / 38).max(1) as usize;
        let rows = self.help_rows();
        let help = self.ui.help.as_ref().unwrap();
        let offset = help.offset.min(rows.len().saturating_sub(visible));
        c.pill(x, y, w, h, 22, 0x191f2a);
        c.label("Сочетания клавиш", x + 24, y + 34, w - 145, 22, TEXT, false);
        c.label(
            &format!("{} / {}", rows.len(), self.cfg.shortcuts.len()),
            x + w - 115,
            y + 34,
            99,
            15,
            MINT,
            true,
        );
        c.pill(x + 20, y + 65, w - 40, 41, 12, 0x2a3444);
        let text = if help.query.is_empty() {
            "Поиск по клавишам и командам".into()
        } else {
            format!("{}│", help.query)
        };
        c.label(
            &text,
            x + 35,
            y + 85,
            w - 70,
            15,
            if help.query.is_empty() { MUTED } else { MINT },
            false,
        );
        if rows.is_empty() {
            c.label("Ничего не найдено", x, y + h / 2, w, 16, MUTED, true);
        }
        for (i, (chord, cmd)) in rows.iter().skip(offset).take(visible).enumerate() {
            let row = y + 134 + i as i32 * 38;
            let col = (w / 3).clamp(90, 212);
            c.pill(x + 21, row - 15, col - 8, 30, 9, CHIP);
            c.label(
                &chord.replace("slash", "/"),
                x + 30,
                row,
                col - 22,
                13,
                MINT,
                false,
            );
            if w >= 620 {
                c.label(
                    description(cmd),
                    x + col + 30,
                    row,
                    w - col - 277,
                    14,
                    TEXT,
                    false,
                );
                c.label(cmd, x + w - 238, row, 208, 13, MUTED, false);
            } else {
                c.label(cmd, x + col + 28, row, w - col - 50, 13, TEXT, false);
            }
        }
        c.label(
            "↑ ↓   Прокрутка      ·      PgUp / PgDn   Страница      ·      Esc   Закрыть",
            x + 20,
            y + h - 24,
            w - 40,
            12,
            MUTED,
            true,
        );
        if rows.len() > visible {
            let span = h - 159;
            let height = (span * visible as i32 / rows.len() as i32).max(8);
            c.pill(
                x + w - 13,
                y + 116 + (span - height) * offset as i32 / (rows.len() - visible) as i32,
                4,
                height,
                2,
                MINT,
            );
        }
        c.show(self.ui.modal);
        self.ui.help.as_mut().unwrap().offset = offset;
    }
}
