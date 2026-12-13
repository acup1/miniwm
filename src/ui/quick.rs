//! Keyboard, gamepad and pointer share one selection for the TV popover.
use super::*;
use std::process::Command;

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Sound,
    Home,
    Pair,
    Window(usize),
}

#[derive(Default)]
pub struct Menu {
    row: usize,
    close: bool,
    confirm: Option<usize>,
    hits: Vec<(Rect, usize, bool)>,
    volume: Option<(u32, bool)>,
}
impl Menu {
    fn volume(&mut self, command: &[&str]) {
        // Do not block the Wayland event loop if the audio server is down.
        let mut child = Command::new("wpctl");
        if !command.is_empty() {
            if let Ok(mut process) = child.args(command).spawn() {
                std::thread::spawn(move || {
                    let _ = process.wait();
                });
            }
        }
        self.volume = match (self.volume, command.last().copied()) {
            (Some((v, m)), Some("toggle")) => Some((v, !m)),
            (Some((v, m)), Some("5%+")) => Some(((v + 5).min(100), m)),
            (Some((v, m)), Some("5%-")) => Some((v.saturating_sub(5), m)),
            (old, _) => old,
        };
    }
}

impl App {
    fn quick_items(&self) -> Vec<(Item, String)> {
        let mut items = vec![
            (Item::Sound, "Звук".into()),
            (Item::Home, "Приложения".into()),
        ];
        if self.cfg.tv_pair.is_some() {
            items.push((Item::Pair, "QR-код пульта".into()));
        }
        items.extend(
            self.views
                .iter()
                .filter(|v| v.window())
                .map(|v| (Item::Window(v.id), v.title())),
        );
        items
    }
    pub(super) fn toggle_quick(&mut self) {
        if self.ui.tv.quick.take().is_none() {
            self.ui.tv.quick = Some(Menu::default());
            self.refresh_volume();
        }
    }
    pub fn refresh_volume(&mut self) {
        if self.ui.tv.quick.is_none() || self.ui.tv.audio.is_some() {
            return;
        }
        self.ui.tv.audio = Command::new("wpctl")
            .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok();
    }
    pub fn read_volume(&mut self) -> bool {
        if !self
            .ui
            .tv
            .audio
            .as_mut()
            .is_some_and(|p| p.try_wait().ok().flatten().is_some())
        {
            return false;
        }
        let Some(child) = self.ui.tv.audio.take() else {
            return false;
        };
        let Ok(out) = child.wait_with_output() else {
            return false;
        };
        let Some(menu) = &mut self.ui.tv.quick else {
            return false;
        };
        let line = String::from_utf8_lossy(&out.stdout);
        let Some(v) = line
            .split_whitespace()
            .nth(1)
            .and_then(|n| n.parse::<f32>().ok())
        else {
            return false;
        };
        let volume = Some(((v * 100.).round() as u32, line.contains("MUTED")));
        let changed = menu.volume != volume;
        menu.volume = volume;
        changed
    }
    pub(super) unsafe fn quick_click(&mut self, x: i32, y: i32) {
        let q = self.ui.tv.quick.as_mut().unwrap();
        if let Some(&(_, row, close)) = q.hits.iter().find(|(r, ..)| r.contains(x, y)) {
            if q.row != row || !close {
                q.confirm = None;
            }
            q.row = row;
            q.close = close;
            self.remote("ok");
        } else {
            self.remote("back");
        }
    }
    pub(super) unsafe fn quick_key(&mut self, key: &str) -> Result<(), String> {
        let items = self.quick_items();
        let q = self.ui.tv.quick.as_mut().unwrap();
        q.row = q.row.min(items.len() - 1);
        let item = items[q.row].0;
        if key != "ok" {
            q.confirm = None;
        }
        match key {
            "back" | "exit" => self.ui.tv.quick = None,
            "up" | "down" => {
                q.row = if key == "up" {
                    (q.row + items.len() - 1) % items.len()
                } else {
                    (q.row + 1) % items.len()
                };
                q.close = false;
            }
            "left" | "right" if item == Item::Sound => {
                let sink = "@DEFAULT_AUDIO_SINK@";
                if key == "left" {
                    q.volume(&["set-volume", sink, "5%-"])
                } else {
                    q.volume(&["set-volume", "-l", "1", sink, "5%+"])
                }
            }
            "left" | "right" if matches!(item, Item::Window(_)) => q.close = key == "right",
            "ok" => match item {
                Item::Sound => q.volume(&["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]),
                Item::Home => self.tv_key("home")?,
                Item::Pair => self.tv_key("pair")?,
                Item::Window(id) if q.close => {
                    if q.confirm != Some(id) {
                        q.confirm = Some(id);
                    } else {
                        q.confirm = None;
                        q.close = false;
                        self.close_view(id);
                    }
                }
                Item::Window(id) => {
                    self.ui.tv.quick = None;
                    self.ui.tv.open = false;
                    self.execute(Action::FocusView(id))?;
                }
            },
            _ => (),
        }
        Ok(())
    }
    pub(super) unsafe fn paint_quick(&mut self, c: &Canvas) {
        if self.ui.tv.quick.is_none() {
            return;
        }
        let items = self.quick_items();
        let q = self.ui.tv.quick.as_mut().unwrap();
        q.hits.clear();
        q.row = q.row.min(items.len() - 1);
        let s = (c.r.w as f64 / 1040.).min(c.r.h as f64 / 720.);
        let px = |n: i32| ((n as f64 * s).round() as i32).max(1);
        let w = px(402);
        let x = c.r.w - w - px(32);
        let y = px(36);
        let count = items.len().min(7);
        let offset = q.row.saturating_sub(count - 1);
        c.color(0x040810, 0.52);
        cairo_paint(c.cr);
        c.pill(x, y, w, px(102 + count as i32 * 76), px(30), 0x172232);
        c.label(
            &self.ui.stats.clock,
            x + px(26),
            y + px(42),
            px(180),
            px(27),
            TEXT,
            false,
        );
        c.label(
            &self.ui.stats.date,
            x + w - px(122),
            y + px(42),
            px(100),
            px(20),
            MUTED,
            true,
        );
        for (i, (kind, title)) in items.iter().enumerate().skip(offset).take(count) {
            let on = i == q.row;
            let x = x + px(16);
            let y = y + px(80 + 76 * (i - offset) as i32);
            let w = w - px(32);
            let h = px(66);
            let window = matches!(kind, Item::Window(_));
            let left = if window { w - px(74) } else { w };
            let active = on && !q.close;
            let fg = if active { DARK } else { TEXT };
            c.pill(x, y, left, h, px(20), if active { MINT } else { 0x2b384a });
            q.hits
                .push((Rect::new(c.r.x + x, c.r.y + y, left, h), i, false));
            if *kind == Item::Sound {
                let (v, m) = q.volume.unwrap_or((0, false));
                let label = if m {
                    "Без звука"
                } else {
                    "Громкость"
                };
                c.label(label, x + px(20), y + px(22), px(194), px(17), fg, false);
                let vol = if q.volume.is_some() {
                    format!("‹   {v}%   ›")
                } else {
                    "‹    ›".into()
                };
                c.label(&vol, x + w - px(136), y + px(22), px(124), px(18), fg, true);
                c.pill(x + px(20), y + px(45), w - px(40), px(6), px(3), 0x527278);
                c.pill(
                    x + px(20),
                    y + px(45),
                    (w - px(40)) * v.min(100) as i32 / 100,
                    px(6),
                    px(3),
                    if m { MUTED } else { fg },
                );
            } else {
                let confirm = matches!(kind,Item::Window(id) if q.confirm==Some(*id));
                c.label(
                    if confirm {
                        "Закрыть окно?"
                    } else {
                        title
                    },
                    x + px(20),
                    y + h / 2,
                    left - px(36),
                    px(19),
                    fg,
                    false,
                );
                if window {
                    let close = on && q.close;
                    c.pill(
                        x + left + px(8),
                        y,
                        h,
                        h,
                        px(20),
                        if close { 0xff9b96 } else { 0x344256 },
                    );
                    c.label(
                        if confirm { "✓" } else { "×" },
                        x + left + px(8),
                        y + h / 2,
                        h,
                        px(28),
                        if close { DARK } else { TEXT },
                        true,
                    );
                    q.hits.push((
                        Rect::new(c.r.x + x + left + px(8), c.r.y + y, h, h),
                        i,
                        true,
                    ));
                }
            }
        }
    }
}
