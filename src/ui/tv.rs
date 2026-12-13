use super::*;

#[derive(Default)]
pub struct Tv {
    pub enabled: bool,
    pub dirty: bool,
    pub last_motion: Option<(Instant, usize)>,
    pub(super) hold: Option<super::hold::Hold>,
    backdrop: Option<(bool, String, preferences::Picture)>,
    pub dedicated: bool,
    pub pointer_view: Option<usize>,
    pub prefs: preferences::Prefs,
    pub(super) gallery: preferences::Gallery,
    pub tab: usize,
    pub(super) nav: Option<usize>,
    tabs: Vec<(Rect, usize)>,
    pub quick: Option<super::quick::Menu>,
    apps: Vec<apps::Application>,
    icons: std::collections::HashMap<String, Option<apps::Icon>>,
    pub open: bool,
    pub cursor: usize,
    pub launching: Option<Instant>,
    pub switching: Option<Handover>,
    recent: Vec<usize>,
    sibling_tick: Option<Instant>,
    hits: Vec<(Rect, usize)>,
    numbers: Vec<u8>,
    origins: std::collections::HashMap<usize, u32>,
}

// A Qt launcher can unmap before its SDL stream opens on another connection.
pub struct Handover {
    pid: i32,
    slot: u32,
    app: String,
    game: bool,
    since: Instant,
}
impl Handover {
    fn accepts(&self, pid: i32, label: &str) -> bool {
        let age = self.since.elapsed();
        (self.pid == pid && pid > 0 && age < Duration::from_secs(if self.game { 60 } else { 2 }))
            || (age < Duration::from_secs(2) && same_app(&self.app, label))
    }
}
fn same_app(a: &str, b: &str) -> bool {
    !a.is_empty() && a != "-" && a.eq_ignore_ascii_case(b)
}

impl Tv {
    pub fn remember(&mut self, id: usize) {
        if self.dedicated && id != 0 && self.recent.last() != Some(&id) {
            self.recent.retain(|&other| other != id);
            self.recent.push(id);
        }
    }

    pub fn waiting_for_window(&self) -> bool {
        self.switching.as_ref().is_some_and(|s| {
            s.since.elapsed() < Duration::from_millis(if s.game { 2000 } else { 180 })
        })
    }

    fn waiting_for_game(&self) -> bool {
        self.switching
            .as_ref()
            .is_some_and(|s| s.game && s.since.elapsed() < Duration::from_secs(2))
    }

    fn game_id(&self, id: &str) -> bool {
        let name = id.to_ascii_lowercase();
        matches!(
            name.as_str(),
            "moonlight"
                | "com.moonlight_stream.moonlight"
                | "steam"
                | "com.valvesoftware.steam"
                | "gamescope"
        ) || name.starts_with("steam_app_")
            || self.apps.iter().any(|a| a.game && a.matches(id))
    }
}

struct Card {
    title: String,
    icon: String,
    action: Action,
}
impl App {
    pub fn in_tv_game(&self) -> bool {
        let tv = &self.ui.tv;
        tv.enabled
            && !tv.open
            && tv.quick.is_none()
            && (tv.waiting_for_game() || self.view(self.focus).is_some_and(|v| v.game))
    }

    pub fn tv_parent(&self, id: usize) -> Option<usize> {
        let v = self.view(id)?;
        if v.top.is_null() {
            return None;
        }
        let parent = unsafe { (*v.top).parent };
        if parent.is_null() {
            return None;
        }
        self.views
            .iter()
            .find(|p| p.window() && p.top == parent)
            .map(|p| p.id)
    }

    fn tv_owner(&self, id: usize) -> Option<&crate::wm::View> {
        let v = self.view(id)?;
        if v.top.is_null() {
            return None;
        }
        if let Some(parent) = self.tv_parent(id) {
            return self.view(parent);
        }
        let label = v.label();
        let other = |w: &&crate::wm::View| w.id != id && w.window() && !w.top.is_null();
        self.views
            .iter()
            .filter(other)
            .find(|w| same_app(&w.tv_app, &label) || same_app(&w.label(), &label))
            .or_else(|| {
                self.views.iter().filter(other).find(|w| {
                    v.pid > 0
                        && w.pid == v.pid
                        && (label == "-"
                            || label.is_empty()
                            || unsafe { (*v.tile.xdg).client == (*w.tile.xdg).client }
                            || (w.game && label.to_ascii_lowercase().starts_with("sdl")))
                })
            })
    }

    pub fn game_window(&self, id: usize) -> bool {
        let tv = &self.ui.tv;
        let Some(v) = self.view(id) else { return false };
        tv.dedicated
            && (tv.game_id(&v.label())
                || self.tv_owner(id).is_some_and(|w| w.game)
                || tv
                    .switching
                    .as_ref()
                    .is_some_and(|s| s.game && s.accepts(v.pid, &v.label())))
    }

    pub unsafe fn map_window(&mut self, id: usize) {
        let slot = self.active();
        let v = self.view(id).unwrap();
        let label = v.label();
        let game = self.game_window(id);
        let full = (*v.top).requested.fullscreen;
        let tv = &self.ui.tv;
        let resume = tv.switching.as_ref().filter(|s| s.accepts(v.pid, &label));
        let owner = tv.dedicated.then(|| self.tv_owner(id)).flatten();
        let group = owner
            .map(|w| (w.slot, w.tv_app.clone()))
            .or_else(|| resume.map(|s| (s.slot, s.app.clone())));
        // A background app opening a dialog must not switch desktops or
        // consume a pending launch for an unrelated app.
        let background = tv.dedicated && owner.is_some_and(|w| w.slot != slot);
        let returning = resume.is_some();
        let v = self.view_mut(id).unwrap();
        v.game = game;
        v.mapped = true;
        v.slot = slot;
        v.maximized = (*v.top).requested.maximized;
        v.tv_app = label;
        if let Some((group, name)) = group {
            v.tv_app = name;
            if self.desks.locate(group).is_some_and(|(_, n)| n > 9) {
                // Only dedicated sessions group windows. This also marks
                // the new view as already isolated on the owner's desk.
                self.ui.tv.origins.insert(id, slot);
                self.view_mut(id).unwrap().slot = group;
            }
        }
        if !background {
            let tv = &mut self.ui.tv;
            let launched = tv
                .launching
                .take()
                .is_some_and(|t| t.elapsed() < Duration::from_secs(60));
            if returning || launched {
                tv.open = false;
            }
            tv.switching = None;
            self.select(id);
            self.full = full;
        }
        self.arrange();
    }

    pub fn tv_unmap(&mut self, id: usize) {
        self.ui.tv.recent.retain(|&w| w != id);
        if self.ui.tv.dedicated {
            self.ui.tv.origins.remove(&id);
        }
        if self.focus != id {
            return;
        }
        let mut next = 0;
        if let Some(v) = self.view(id).filter(|_| self.ui.tv.dedicated) {
            let slot = v.slot;
            next = self
                .tv_parent(id)
                .filter(|&w| self.view(w).is_some_and(|p| p.slot == slot))
                .or_else(|| self.tv_recent(slot))
                .unwrap_or(0);
            if next == 0 && !self.ui.tv.open {
                self.ui.tv.switching = Some(Handover {
                    pid: v.pid,
                    slot,
                    app: v.tv_app.clone(),
                    game: v.game,
                    since: Instant::now(),
                });
            }
        }
        self.select(next);
    }

    fn tv_recent(&self, slot: u32) -> Option<usize> {
        self.ui
            .tv
            .recent
            .iter()
            .rev()
            .copied()
            .find(|&id| self.view(id).is_some_and(|w| w.window() && w.slot == slot))
            .or_else(|| self.at_slot(slot))
    }

    // Child first, fullscreen ancestor last. A transient toplevel should
    // neither replace the video underneath nor inherit its fullscreen size.
    pub unsafe fn tv_stack(&self, viewport: Rect) -> Vec<(usize, Rect)> {
        let mut stack = Vec::new();
        if !self.ui.tv.dedicated || self.ui.tv.open || !self.full {
            return stack;
        }
        let mut id = self.focus;
        while let Some(parent) = self.tv_parent(id) {
            let v = self.view(id).unwrap();
            if (*v.top).requested.fullscreen
                || self.view(parent).unwrap().slot != v.slot
                || stack.len() >= self.views.len()
            {
                break;
            }
            let mut geo = std::mem::zeroed();
            wlr_xdg_surface_get_geometry(v.tile.xdg, &mut geo);
            let w = geo.width.max(1).min(viewport.w);
            let h = geo.height.max(1).min(viewport.h);
            stack.push((
                id,
                Rect::new(
                    viewport.x + (viewport.w - w) / 2,
                    viewport.y + (viewport.h - h) / 2,
                    w,
                    h,
                ),
            ));
            id = parent;
        }
        if !stack.is_empty() {
            stack.push((id, viewport));
        }
        stack
    }

    // Qt and SDL can share a render loop. A hidden sibling waiting for
    // wl_surface.frame must not stall the visible window. Only pace this
    // app's hidden surfaces, never acknowledge a failed visible frame here.
    pub unsafe fn tick_tv_siblings(&mut self, now: Instant) {
        let tv = &mut self.ui.tv;
        if !tv.dedicated
            || tv.open
            || self.focus == 0
            || tv
                .sibling_tick
                .is_some_and(|last| now.duration_since(last) < Duration::from_millis(150))
        {
            return;
        }
        tv.sibling_tick = Some(now);
        let slot = self.active();
        unsafe extern "C" fn done(
            surface: *mut wlr_surface,
            _: i32,
            _: i32,
            data: *mut std::ffi::c_void,
        ) {
            wlr_surface_send_frame_done(surface, data.cast());
        }
        let mut ts = std::mem::zeroed();
        clock_gettime(CLOCK_MONOTONIC as _, &mut ts);
        for v in &self.views {
            if v.window() && v.slot == slot && !v.tile.visible && !v.top.is_null() {
                wlr_surface_for_each_surface(
                    (*v.tile.xdg).surface,
                    Some(done),
                    std::ptr::addr_of_mut!(ts).cast(),
                );
            }
        }
    }

    pub unsafe fn start_tv_session(&mut self) -> Result<(), String> {
        self.ui.tv.dedicated = true;
        self.ui.tv.prefs = preferences::Prefs::load();
        self.ui.tv.gallery.request(&self.ui.tv.prefs.wallpaper);
        self.refresh_tv_apps();
        self.execute(Action::TvKey("home".into())).map(|_| ())
    }
    pub fn refresh_tv_apps(&mut self) {
        if self.ui.tv.dedicated {
            self.ui.tv.apps = apps::catalog(&self.cfg.tv_apps, self.ui.tv.prefs.english);
            self.ui.tv.icons.clear();
        }
    }
    fn tv_app_action(&self, app: &apps::Application) -> Action {
        self.views
            .iter()
            .rev()
            .find(|v| v.window() && (app.matches(&v.label()) || app.matches(&v.tv_app)))
            .map(|v| Action::FocusView(self.tv_recent(v.slot).unwrap_or(v.id)))
            .unwrap_or_else(|| app.action.clone())
    }
    unsafe fn open_tv_app(&mut self, action: Action) -> Result<String, String> {
        self.hide_tv_pointer();
        self.ui.tv.switching = None;
        self.ui.tv.launching = None;
        self.ui.tv.hold = None;
        self.ui.tv.quick = None;
        if matches!(action, Action::Exec(_) | Action::DesktopFile(_)) {
            self.ui.tv.launching = Some(Instant::now());
        } else {
            self.ui.tv.open = false;
        }
        self.execute(action)
    }

    // Remote labels are untrusted plain text. Opaque keys expire when the
    // configured command changes, so stale buttons cannot run its replacement.
    pub unsafe fn remote_request(&mut self, cmd: &str) -> Result<String, String> {
        use serde_json::json;
        use std::hash::BuildHasher;
        let token = |item: &(String, String)| self.remote_ids.hash_one(item).to_string();
        let window = |id: usize| self.remote_ids.hash_one(id).to_string();
        let app_id = |app: &apps::Application| {
            self.remote_ids
                .hash_one((&app.name, format!("{:?}", app.action)))
                .to_string()
        };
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
            let apps = if self.ui.tv.dedicated {
                self.ui
                    .tv
                    .apps
                    .iter()
                    .map(|app| json!({"id":app_id(app),"title":app.name}))
                    .collect()
            } else {
                let mut apps = buttons(&self.cfg.tv_apps);
                apps.push(json!({"id":"0","title":"Новый терминал"}));
                apps
            };
            return Ok(
                json!({"apps":apps,"commands":buttons(&self.cfg.tv_commands),"windows":windows})
                    .to_string(),
            );
        }
        let (verb, id) = cmd.split_once(' ').ok_or("missing id")?;
        match verb {
            "launch" if self.ui.tv.dedicated => {
                let app = self
                    .ui
                    .tv
                    .apps
                    .iter()
                    .find(|app| app_id(app) == id)
                    .ok_or("unknown action")?;
                self.open_tv_app(self.tv_app_action(app))
            }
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
                    self.open_tv_app(Action::FocusView(id))
                }
            }
            _ => Err("unknown remote action".into()),
        }
    }
    fn cards(&self) -> Vec<Card> {
        if self.ui.tv.dedicated && self.ui.tv.tab == 2 {
            return self
                .views
                .iter()
                .rev()
                .filter(|v| v.window())
                .map(|v| {
                    let icon = self
                        .ui
                        .tv
                        .apps
                        .iter()
                        .find(|a| a.matches(&v.label()))
                        .map(|a| a.icon.clone())
                        .unwrap_or_default();
                    Card {
                        title: v.title(),
                        action: Action::FocusView(v.id),
                        icon,
                    }
                })
                .collect();
        }
        if self.ui.tv.dedicated {
            return self
                .ui
                .tv
                .apps
                .iter()
                .map(|app| Card {
                    title: app.name.clone(),
                    icon: app.icon.clone(),
                    action: self.tv_app_action(app),
                })
                .collect();
        }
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
    // one app each in a dedicated TV session. Restore original slots on exit.
    pub fn isolate_tv(&mut self) {
        if !self.ui.tv.enabled {
            return;
        }
        let tv = &mut self.ui.tv;
        if tv.numbers.is_empty() {
            tv.numbers = self.desks.numbers.clone();
        }
        tv.recent
            .retain(|id| self.views.iter().any(|v| v.id == *id && v.window()));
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
        let reserved = tv
            .switching
            .as_ref()
            .filter(|_| tv.waiting_for_window())
            .map(|s| s.slot);
        d.all.retain(|&(_, n), desk| {
            n <= 9 || live.contains(&desk.active) || reserved == Some(desk.active)
        });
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
        if self.ui.tv.dedicated || !self.ui.tv.enabled {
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
        if self.ui.tv.quick.is_some() {
            self.quick_click((*cur).x as _, (*cur).y as _);
            return;
        }
        if let Some(&(_, tab)) = self
            .ui
            .tv
            .tabs
            .iter()
            .find(|(r, _)| r.contains((*cur).x as _, (*cur).y as _))
        {
            self.ui.tv.nav = Some(tab);
            self.remote("ok");
            return;
        }
        if let Some(&(_, i)) = self
            .ui
            .tv
            .hits
            .iter()
            .find(|(r, _)| r.contains((*cur).x as _, (*cur).y as _))
        {
            self.ui.tv.nav = None;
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
        self.ui.tv.switching = None;
        self.ui.tv.hold = None;
        self.hide_tv_pointer();
        self.ui.tv.pointer_view = None;
        self.repeat = None;
        if self.ui.tv.open && !matches!(key, "play" | "ok") {
            self.ui.tv.launching = None;
        }
        if matches!(key, "pair" | "settings") {
            self.ui.help = None;
            self.ui.overview = None;
            if key == "pair" {
                return self.pairing();
            }
            self.settings();
            return Ok(());
        }
        if key == "menu" && self.ui.tv.enabled {
            self.ui.help = None;
            self.toggle_quick();
            return Ok(());
        }
        let key = if key == "menu" || (key == "exit" && self.ui.tv.dedicated) {
            "home"
        } else {
            key
        };
        if key == "home" {
            self.ui.tv.quick = None;
        } else if self.ui.tv.quick.is_some() {
            return self.quick_key(key);
        }
        if key == "home"
            || (key == "back" && self.ui.tv.enabled && !self.ui.tv.open && !self.ui.tv.dedicated)
        {
            self.ui.help = None;
            self.ui.overview = None;
            self.ui.tv.enabled = true;
            self.ui.tv.launching = None;
            self.ui.tv.open = true;
            if key == "home" {
                self.ui.tv.tab = 0;
                self.ui.tv.nav = None;
                self.ui.tv.cursor = 0;
            }
            return Ok(());
        }
        if self.ui.tv.open && self.ui.tv.dedicated {
            let tv = &mut self.ui.tv;
            if key == "back" {
                tv.tab = 0;
                tv.nav = None;
                tv.cursor = 0;
                return Ok(());
            }
            if let Some(i) = tv.nav {
                match key {
                    "left" => tv.nav = Some((i + 3) % 4),
                    "right" => tv.nav = Some((i + 1) % 4),
                    "ok" | "down" if i == 3 => self.settings(),
                    "ok" | "down" => {
                        tv.nav = None;
                        tv.tab = i;
                        tv.cursor = 0
                    }
                    _ => (),
                }
                return Ok(());
            }
            if key == "up" && (tv.tab == 0 || tv.cursor < 7) {
                tv.nav = Some(tv.tab);
                return Ok(());
            }
            if key == "down" && tv.tab == 0 {
                tv.tab = 1;
                return Ok(());
            }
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
            if len == 0 {
                return Ok(());
            }
            let step = if self.ui.tv.dedicated {
                7
            } else {
                self.columns()
            };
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
                    }
                    self.open_tv_app(action)?;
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
                "stop" | "back" => (KEY_ESC, XKB_KEY_Escape),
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
        if self.ui.tv.dedicated {
            self.draw_home(&c, &cards);
            self.paint_quick(&c);
            c.show(self.ui.modal);
            return;
        }
        let columns = self.columns();
        let rows = 2;
        let count = columns * rows;
        let tv = &mut self.ui.tv;
        tv.cursor = tv.cursor.min(cards.len().saturating_sub(1));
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
            &self.ui.stats.clock,
            x + w - px(120),
            h / 8,
            px(100),
            px(26),
            TEXT,
            true,
        );
        if cards.is_empty() {
            c.label(
                "Нет установленных приложений",
                x,
                h / 2,
                w,
                px(22),
                MUTED,
                true,
            );
        }
        for (j, card) in cards.iter().enumerate().skip(page * count).take(count) {
            let on = j == tv.cursor;
            let left = x + step * (j % columns) as i32;
            let y = h * (22) / 100 + line * (j % count / columns) as i32;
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

            let label = if on { DARK } else { TEXT };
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
                label,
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
        self.paint_quick(&c);
        c.show(self.ui.modal);
    }
    unsafe fn draw_home(&mut self, c: &Canvas, cards: &[Card]) {
        let tv = &mut self.ui.tv;
        let p = &tv.prefs;
        let r = c.r;
        let (w, h) = (r.w, r.h);
        let s = (h as f64 / 720.).min(w as f64 / 1280.);
        let px = |n: i32| (n as f64 * s).round() as i32;
        let gutter = w / 17;
        let accent = preferences::ACCENTS[p.accent];
        tv.hits.clear();
        tv.tabs.clear();
        tv.cursor = tv.cursor.min(cards.len().saturating_sub(1));
        let home = tv.tab == 0;
        if let Some((_, _, pic)) = tv.backdrop.as_mut().filter(|(is_home, name, pic)| {
            *is_home == home && *name == p.wallpaper && (pic.0, pic.1) == (w, h)
        }) {
            pic.paint(c, Rect::new(0, 0, w, h), false);
        } else {
            c.color(0x0b1021, 1.);
            cairo_paint(c.cr);
            tv.gallery.paint(c, false);

            let gradient = |dx: f64, dy: f64, stops: &[(f64, f64)]| {
                let g = cairo_pattern_create_linear(0., 0., dx, dy);
                for &(pos, a) in stops {
                    cairo_pattern_add_color_stop_rgba(g, pos, 0.023, 0.037, 0.075, a)
                }
                cairo_set_source(c.cr, g);
                cairo_paint(c.cr);
                cairo_pattern_destroy(g);
            };
            gradient(w as _, 0., &[(0., 0.68), (0.54, 0.05), (1., 0.0)]);
            if home {
                gradient(
                    0.,
                    h as _,
                    &[
                        (0., 0.64),
                        (0.21, 0.),
                        (0.52, 0.06),
                        (0.73, 0.84),
                        (1., 0.99),
                    ],
                );
            } else {
                c.color(0x091121, 0.77);
                cairo_paint(c.cr)
            }

            if tv.gallery.ready() {
                cairo_surface_flush(c.surface);
                tv.backdrop = Some((
                    home,
                    p.wallpaper.clone(),
                    preferences::Picture(w, h, c.pixels.clone()),
                ));
            }
        }
        let nav_y = h / 11;
        let mut left = gutter;
        for (i, (text, width)) in [
            (p.tr("Главная", "Home"), 135),
            (p.tr("Приложения", "Apps"), 176),
            (p.tr("Открытые", "Running"), 153),
            ("⚙", 48),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 3 && tv.quick.is_some() {
                continue;
            }
            let width = px(width);
            let x = if i == 3 { w - gutter - px(192) } else { left };
            let on = tv.nav == Some(i);
            let selected = tv.tab == i;
            if on || selected || i == 3 {
                c.rounded(x, nav_y - px(22), width, px(44), px(22));
                c.color(
                    if on { accent } else { 0xffffff },
                    if on {
                        1.
                    } else if selected {
                        0.21
                    } else {
                        0.115
                    },
                );
                cairo_fill(c.cr);
            }
            c.label(
                text,
                x,
                nav_y,
                width,
                px(if i == 3 { 27 } else { 19 }),
                if on {
                    DARK
                } else if selected {
                    0xffffff
                } else {
                    TEXT
                },
                true,
            );
            tv.tabs
                .push((Rect::new(r.x + x, r.y + nav_y - px(22), width, px(44)), i));
            left += width + px(6);
        }
        if tv.quick.is_none() {
            c.label(
                &p.clock(&self.ui.stats.clock),
                w - gutter - px(138),
                nav_y,
                px(144),
                px(22),
                0xf5f8ff,
                true,
            );
        }
        if cards.is_empty() {
            c.label(
                if tv.tab == 2 {
                    p.tr("Нет открытых приложений", "No running apps")
                } else {
                    p.tr("Нет установленных приложений", "No installed apps")
                },
                gutter,
                h / 2,
                w - 2 * gutter,
                px(29),
                TEXT,
                false,
            );
            return;
        }
        if home {
            let card = &cards[tv.cursor];
            c.label(
                &card.title,
                gutter,
                h * 40 / 100,
                w * 55 / 100,
                px(58),
                0xffffff,
                false,
            );
            let top = h * 49 / 100;
            let name = if matches!(card.action, Action::FocusView(_)) {
                p.tr("Продолжить", "Resume")
            } else {
                p.tr("Открыть", "Open")
            };
            let bw = px(198);
            c.pill(
                gutter,
                top,
                bw,
                px(52),
                px(26),
                if p.light { 0xffffff } else { accent },
            );
            c.label(name, gutter, top + px(26), bw, px(19), 0x111a2b, true);
            tv.hits
                .push((Rect::new(r.x + gutter, r.y + top, bw, px(52)), tv.cursor));
            c.label(
                p.tr("Ваши приложения", "Your apps"),
                gutter,
                h * 70 / 100,
                w / 2,
                px(23),
                TEXT,
                false,
            );
        }
        let step = (w - 2 * gutter) / 7;
        let count = if home { 7 } else { 21 };
        let start = if home {
            tv.cursor
                .saturating_sub(5)
                .min(cards.len().saturating_sub(7))
        } else {
            tv.cursor / count * count
        };
        for (i, card) in cards.iter().enumerate().skip(start).take(count) {
            let on = tv.cursor == i && tv.nav.is_none();
            let cx = gutter + step / 2 + ((i - start) % 7) as i32 * step;
            let cy = if home {
                h * 83 / 100
            } else {
                h * (30 + ((i - start) / 7) as i32 * 24) / 100
            };
            let side = px(if on { 104 } else { 90 });
            let radius = side as f64 / 2.;
            if on {
                let ring_radius = radius + 5. * s;
                let width = 4. * s;
                c.color(0x0b1423, 1.);
                cairo_new_path(c.cr);
                cairo_arc(c.cr, cx as _, cy as _, ring_radius, 0., 4. * FRAC_PI_2);
                cairo_fill_preserve(c.cr);
                c.color(accent, 1.);
                cairo_set_line_width(c.cr, width);
                cairo_stroke(c.cr);
                if tv.tab == 2 && tv.quick.is_none() {
                    self.ui.indicator = Some(hold::Indicator::Ring {
                        x: r.x + cx,
                        y: r.y + cy,
                        radius: ring_radius,
                        width,
                    });
                }
            }
            let base = [
                0x243b58, 0x344055, 0x433859, 0x24474e, 0x3e3951, 0x244054, 0x31425e,
            ][i % 7];
            c.color(if p.light { 0xf6f7fc } else { base }, 1.);
            cairo_new_path(c.cr);
            cairo_arc(c.cr, cx as _, cy as _, radius, 0., 4. * FRAC_PI_2);
            cairo_fill(c.cr);
            if tv.icons.len() >= 128 && !tv.icons.contains_key(&card.icon) {
                tv.icons.clear()
            }
            let icon = tv
                .icons
                .entry(card.icon.clone())
                .or_insert_with(|| apps::Icon::find(&card.icon));
            if let Some(icon) = icon {
                icon.paint(c, cx, cy, side * 7 / 10)
            } else {
                let mark = card
                    .title
                    .chars()
                    .take(1)
                    .collect::<String>()
                    .to_uppercase();
                c.label(
                    &mark,
                    cx - side / 2,
                    cy,
                    side,
                    px(40),
                    if p.light { DARK } else { 0xffffff },
                    true,
                )
            }
            let label_y = cy + px(77);
            c.label(
                &card.title,
                cx - step / 2 + px(3),
                label_y,
                step - px(6),
                px(16),
                if on { 0xffffff } else { 0xcbd6e5 },
                true,
            );
            if matches!(card.action, Action::FocusView(_)) {
                c.pill(cx - px(12), label_y + px(16), px(24), px(4), px(2), accent)
            }
            tv.hits.push((
                Rect::new(r.x + cx - step / 2, r.y + cy - px(58), step, px(150)),
                i,
            ));
        }
        if cards.len() > count {
            let size = px(68);
            let x = w - gutter - size;
            let y = if home { h * 70 / 100 } else { h * 18 / 100 };
            c.label(
                &format!("{} / {}", tv.cursor + 1, cards.len()),
                x - px(20),
                y,
                size + px(20),
                px(16),
                MUTED,
                true,
            )
        }
    }
}
