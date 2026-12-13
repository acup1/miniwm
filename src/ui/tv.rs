use super::*;

#[derive(Default)]
pub struct Tv {
    pub enabled: bool,
    pub open: bool,
    pub cursor: usize,
    pub launching: Option<Instant>,
    hits: Vec<(Rect, usize)>,
    numbers: Vec<u8>,
    origins: std::collections::HashMap<usize, u32>,
}

struct Card {
    title: String,
    icon: String,
    action: Action,
}
impl App {
    // Remote labels are untrusted plain text. Opaque keys expire when the
    // configured command changes, so stale buttons cannot run its replacement.
    pub unsafe fn remote_request(&mut self, cmd: &str) -> Result<String, String> {
        use serde_json::json;
        use std::hash::BuildHasher;
        let token = |item: &(String, String)| self.remote_ids.hash_one(item).to_string();
        let window = |id: usize| self.remote_ids.hash_one(id).to_string();
        if cmd == "list" {
            let buttons = |items: &[(String, String)]| {
                items
                    .iter()
                    .map(|item| json!({"id":token(item),"title":item.0}))
                    .collect::<Vec<_>>()
            };
            let windows = self
                .views
                .iter()
                .filter(|v| v.window())
                .map(|v| {
                    json!({
                        "id":window(v.id),"title":v.title(),"active":v.id==self.focus
                    })
                })
                .collect::<Vec<_>>();
            let mut apps = buttons(&self.cfg.tv_apps);
            apps.push(json!({"id":"0","title":"Новый терминал"}));
            return Ok(
                json!({"apps":apps,"commands":buttons(&self.cfg.tv_commands),"windows":windows})
                    .to_string(),
            );
        }
        let (verb, id) = cmd.split_once(' ').ok_or("missing id")?;
        match verb {
            "launch" if id == "0" => {
                self.tv_key("home")?;
                self.ui.tv.open = false;
                self.execute(Action::parse("terminal")?)
            }
            "launch" | "run" => {
                let items = if verb == "launch" {
                    &self.cfg.tv_apps
                } else {
                    &self.cfg.tv_commands
                };
                let (_, command) = items
                    .iter()
                    .find(|t| token(t) == id)
                    .ok_or("unknown action")?;
                let action = Action::Exec(command.clone());
                if verb == "launch" {
                    self.tv_key("home")?;
                    self.ui.tv.launching = Some(Instant::now());
                }
                self.execute(action)
            }
            "focus" | "close" => {
                let id = self
                    .views
                    .iter()
                    .find(|v| v.window() && window(v.id) == id)
                    .ok_or("unknown window")?
                    .id;
                if verb == "close" {
                    self.close_view(id);
                    self.arrange();
                    Ok("ok\n".into())
                } else {
                    self.ui.tv.open = false;
                    self.execute(Action::FocusView(id))
                }
            }
            _ => Err("unknown remote action".into()),
        }
    }
    fn cards(&self) -> Vec<Card> {
        let mut cards = Vec::new();
        for (title, command) in &self.cfg.tv_apps {
            cards.push(Card {
                title: title.clone(),
                icon: "▶".into(),
                action: Action::Exec(command.clone()),
            });
        }
        cards.push(Card {
            title: "Новый терминал".into(),
            icon: ">_".into(),
            action: Action::parse("terminal").unwrap(),
        });
        for v in self.views.iter().filter(|v| v.window()) {
            cards.push(Card {
                title: v.title(),
                icon: "▣".into(),
                action: Action::FocusView(v.id),
            });
        }
        cards.push(Card {
            title: "Выйти из ТВ".into(),
            icon: "↵".into(),
            action: Action::Tv,
        });
        cards
    }
    // Desktops 1..9 belong to the desktop UI. Temporary desks above 9 have
    // one client each. On exit restore the exact slot, even in a nested split.
    pub fn isolate_tv(&mut self) {
        if !self.ui.tv.enabled {
            return;
        }
        let tv = &mut self.ui.tv;
        if tv.numbers.is_empty() {
            tv.numbers = self.desks.numbers.clone();
        }
        tv.origins
            .retain(|id, _| self.views.iter().any(|v| v.id == *id));
        let d = &mut self.desks;
        for v in self.views.iter_mut().filter(|v| v.window()) {
            let Some((m, n)) = d.locate(v.slot) else {
                continue;
            };
            if n > 9 && tv.origins.contains_key(&v.id) {
                continue;
            }
            let origin = if n <= 9 {
                v.slot
            } else {
                let desktop = tv.numbers.get(m.max(1) - 1).copied().unwrap_or(1);
                d.ensure((m, desktop)).active
            };
            let Some(num) = (10..=u8::MAX).find(|&k| !d.all.contains_key(&(m, k))) else {
                continue;
            };
            tv.origins.insert(v.id, origin);
            v.slot = d.ensure((m, num)).active;
        }
        let live: std::collections::HashSet<_> = self
            .views
            .iter()
            .filter(|v| v.window())
            .map(|v| v.slot)
            .collect();
        d.all
            .retain(|&(_, n), desk| n <= 9 || live.contains(&desk.active));
        for (i, num) in d.numbers.iter_mut().enumerate() {
            let bank = if d.mode == Mode::Shared { 0 } else { i + 1 };
            if *num > 9 && !d.all.contains_key(&(bank, *num)) {
                *num = tv.numbers.get(i).copied().unwrap_or(1);
            }
        }
        if let Some(v) = self.view(self.focus).filter(|v| v.window()) {
            self.select(v.id);
        }
    }
    pub fn exit_tv(&mut self) {
        if !self.ui.tv.enabled {
            return;
        }
        let tv = std::mem::take(&mut self.ui.tv);
        for v in &mut self.views {
            if let Some(&slot) = tv.origins.get(&v.id) {
                v.slot = slot;
            }
        }
        let d = &mut self.desks;
        d.all.retain(|&(_, n), _| n <= 9);
        for (i, n) in d.numbers.iter_mut().enumerate() {
            *n = tv.numbers.get(i).copied().unwrap_or(1);
        }
        for i in 1..=d.numbers.len() {
            d.ensure(d.shown(i));
        }
        self.full = false;
        self.select(self.focus);
    }
    fn columns(&self) -> usize {
        if self
            .host
            .outputs
            .get(self.desks.output - 1)
            .is_some_and(|o| o.rect.w < 850)
        {
            2
        } else {
            4
        }
    }
    pub unsafe fn click_tv(&mut self) {
        let cur = self.host.cursor;
        if let Some(&(_, i)) = self
            .ui
            .tv
            .hits
            .iter()
            .find(|(r, _)| r.contains((*cur).x as _, (*cur).y as _))
        {
            self.ui.tv.cursor = i;
            self.remote("ok");
        }
    }
    pub unsafe fn remote(&mut self, key: &str) {
        if let Err(e) = self.execute(Action::TvKey(key.into())) {
            eprintln!("TV: {e}");
        }
    }
    pub unsafe fn tv_key(&mut self, key: &str) -> Result<(), String> {
        self.repeat = None;
        if key == "home" || (key == "back" && self.ui.tv.enabled && !self.ui.tv.open) {
            self.ui.help = None;
            self.ui.overview = None;
            self.ui.tv.enabled = true;
            self.ui.tv.launching = None;
            self.ui.tv.open = true;
            if key == "home" {
                self.ui.tv.cursor = 0;
            }
            return Ok(());
        }
        if key == "exit" || (key == "back" && self.ui.tv.open) {
            self.exit_tv();
            return Ok(());
        }
        if !self.ui.tv.enabled || self.ui.help.is_some() {
            return Err("open TV with tv-key home".into());
        }
        if self.ui.tv.open {
            let cards = self.cards();
            let len = cards.len();
            let step = self.columns();
            let i = self.ui.tv.cursor.min(len - 1);
            self.ui.tv.cursor = match key {
                "left" => (i + len - 1) % len,
                "right" => (i + 1) % len,
                "up" => i.saturating_sub(step),
                "down" => (i + step).min(len - 1),
                "ok" | "play" => {
                    let action = cards[i].action.clone();
                    if matches!(action, Action::Tv) {
                        self.exit_tv();
                        return Ok(());
                    } else if matches!(action, Action::Exec(_)) {
                        self.ui.tv.launching = Some(Instant::now());
                    } else {
                        self.ui.tv.open = false;
                    }
                    self.execute(action)?;
                    return Ok(());
                }
                _ => i,
            };
        } else {
            let (code, sym) = match key {
                "up" => (KEY_UP, XKB_KEY_Up),
                "down" => (KEY_DOWN, XKB_KEY_Down),
                "left" => (KEY_LEFT, XKB_KEY_Left),
                "right" => (KEY_RIGHT, XKB_KEY_Right),
                "ok" => (KEY_ENTER, XKB_KEY_Return),
                "play" => (KEY_SPACE, XKB_KEY_space),
                "stop" => (KEY_ESC, XKB_KEY_Escape),
                _ => return Err("unknown key".into()),
            };
            if let Some(t) = self.view_mut(self.focus).and_then(|v| v.terminal.as_mut()) {
                t.key(sym, 0);
            } else {
                let mut ts = std::mem::zeroed();
                clock_gettime(CLOCK_MONOTONIC as _, &mut ts);
                let now = (ts.tv_sec * 1000 + ts.tv_nsec / 1000000) as u32;
                wlr_seat_keyboard_notify_key(
                    self.host.seat,
                    now,
                    code,
                    WL_KEYBOARD_KEY_STATE_PRESSED,
                );
                wlr_seat_keyboard_notify_key(
                    self.host.seat,
                    now,
                    code,
                    WL_KEYBOARD_KEY_STATE_RELEASED,
                );
            }
        }
        Ok(())
    }
    pub(super) unsafe fn draw_tv(&mut self) {
        let Some(o) = self.host.outputs.get(self.desks.output - 1) else {
            return;
        };
        let r = o.rect;
        let c = Canvas::new(r);
        let cards = self.cards();
        let columns = self.columns();
        let count = columns * 2;
        let tv = &mut self.ui.tv;
        tv.cursor = tv.cursor.min(cards.len() - 1);
        tv.hits.clear();
        let page = tv.cursor / count;
        let scale = (r.h as f64 / 720.).min(r.w as f64 / (columns * 320) as f64);
        let px = |n: i32| ((n as f64 * scale).round() as i32).max(1);
        let x = r.w / 19;
        let (w, h) = (r.w - 2 * x, r.h);
        let step = w / columns as i32;
        let line = h * 32 / 100;
        let gap = px(20);
        let gradient = cairo_pattern_create_linear(0., 0., r.w as f64, r.h as f64);
        cairo_pattern_add_color_stop_rgb(gradient, 0., 0.07, 0.15, 0.2);
        cairo_pattern_add_color_stop_rgb(gradient, 1., 0.09, 0.08, 0.16);
        cairo_set_source(c.cr, gradient);
        cairo_paint(c.cr);
        cairo_pattern_destroy(gradient);
        c.label(
            if tv.launching.is_some_and(|t| t.elapsed().as_secs() < 8) {
                "Открываю…"
            } else {
                "miniWM"
            },
            x,
            h / 8,
            w / 2,
            px(30),
            MINT,
            false,
        );
        c.label(
            &self.ui.stats.clock,
            x + w - px(120),
            h / 8,
            px(100),
            px(26),
            TEXT,
            true,
        );
        for (j, card) in cards.iter().enumerate().skip(page * count).take(count) {
            let on = j == tv.cursor;
            let left = x + step * (j % columns) as i32;
            let y = h * 22 / 100 + line * (j % count / columns) as i32;
            let (cw, ch) = (step - gap, line - gap);
            let accent = [MINT, LILAC, 0xffcb98, 0x92c9fc][j % 4];
            let base = 0x263040;
            let pad = px(20);
            let halo = if on { px(5) } else { 0 };
            c.pill(
                left - halo,
                y - halo,
                cw + 2 * halo,
                ch + 2 * halo,
                px(22),
                if on { accent } else { base },
            );

            c.label(
                &card.icon,
                left + pad,
                y + pad + px(24),
                px(68),
                px(38),
                if on { DARK } else { accent },
                false,
            );
            c.label(
                &card.title,
                left + pad,
                y + ch - px(42),
                cw - 2 * pad,
                px(23),
                if on { DARK } else { TEXT },
                false,
            );
            tv.hits.push((Rect::new(r.x + left, r.y + y, cw, ch), j));
        }
        let pages = cards.len().div_ceil(count);
        if pages > 1 {
            for k in 0..pages {
                let x = (r.w - pages as i32 * px(18)) / 2 + k as i32 * px(18);
                c.pill(
                    x,
                    h * 91 / 100,
                    px(8),
                    px(8),
                    px(4),
                    if page == k { MINT } else { 0x495567 },
                );
            }
        }
        c.show(self.ui.modal);
    }
}
