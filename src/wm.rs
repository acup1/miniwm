use crate::{
    config::{Action, Config, Mode as DisplayMode, LAYOUTS},
    desks::Desks,
    font::Font,
    layout::Rect,
    native::*,
    scene::{rgba, Tile},
    terminal::Terminal,
    ui::Ui,
    wayland::Host,
};
use std::{
    collections::HashMap,
    ffi::CStr,
    fmt::Write,
    io,
    process::{Child, Command},
    ptr::null_mut,
    time::Instant,
};

pub struct View {
    pub id: usize,
    pub pid: i32,
    pub game: bool,
    pub tv_app: String,
    pub slot: u32,
    other_slot: Option<u32>,
    pub floating: Option<Rect>,
    pub maximized: bool,
    pub mapped: bool,
    pub tile: Tile,
    pub top: *mut wlr_xdg_toplevel,
    pub terminal: Option<Box<Terminal>>,
    pub panel: Option<String>,
}
impl View {
    pub fn window(&self) -> bool {
        self.mapped && self.panel.is_none()
    }
    pub fn title(&self) -> String {
        if let Some(p) = &self.panel {
            return p.clone();
        }
        if self.terminal.is_some() {
            return "Терминал".into();
        }
        unsafe {
            let title = (*self.top).title;
            if !title.is_null() {
                let s: String = CStr::from_ptr(title)
                    .to_string_lossy()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(120)
                    .collect();
                if !s.is_empty() {
                    return s;
                }
            }
        }
        self.label()
    }
    pub fn label(&self) -> String {
        if let Some(name) = &self.panel {
            return format!("miniwm.{name}");
        }
        if self.terminal.is_some() {
            return "miniwm.terminal".into();
        }
        unsafe {
            let s = (*self.top).app_id;
            if s.is_null() {
                return "-".into();
            }
            CStr::from_ptr(s)
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect()
        }
    }
}
#[derive(Default)]
struct PanelState {
    show: Option<bool>,
    exited: bool,
}
pub struct App {
    pub host: Host,
    pub ui: Ui,
    pub cfg: Config,
    pub font: Font,
    pub running: bool,
    pub screen: Rect,
    pub desks: Desks,
    pub remote_ids: std::hash::RandomState,
    pub views: Vec<View>,
    pub focus: usize,
    pub drag: Option<crate::input::Drag>,
    pub full: bool,
    pub repeat: Option<(u32, u32, u32, Instant)>,
    serial: usize,
    last: HashMap<u32, usize>,
    panels: HashMap<String, PanelState>,
    hidden: bool,
    children: Vec<Child>,
    pub reload: bool,
}
impl App {
    pub unsafe fn new(cfg: Config) -> Self {
        Self {
            ui: Ui::new(),
            host: Host::new(&cfg),
            font: Font::new(&cfg.font),
            remote_ids: std::hash::RandomState::new(),
            desks: Desks::new(cfg.mode, cfg.tiling.clone()),
            hidden: cfg.hide_panels,
            cfg,
            running: true,
            screen: Rect::default(),
            views: vec![],
            focus: 0,
            drag: None,
            full: false,
            repeat: None,
            serial: 0,
            last: HashMap::new(),
            panels: HashMap::new(),
            children: vec![],
            reload: false,
        }
    }
    pub fn active(&self) -> u32 {
        self.desks.current().active
    }
    pub fn view(&self, id: usize) -> Option<&View> {
        self.views.iter().find(|v| v.id == id)
    }
    pub fn view_mut(&mut self, id: usize) -> Option<&mut View> {
        self.views.iter_mut().find(|v| v.id == id)
    }
    fn panel_id(&self, name: &str) -> Option<usize> {
        self.views
            .iter()
            .find(|v| v.panel.as_deref() == Some(name))
            .map(|v| v.id)
    }
    pub unsafe fn add(&mut self, top: *mut wlr_xdg_toplevel, slot: u32) -> usize {
        self.serial += 1;
        let id = self.serial;
        let tile = Tile::new(
            self.host.windows,
            if top.is_null() {
                null_mut()
            } else {
                (*top).base
            },
        );
        (*tile.root).node.data = id as *mut _;
        let mut pid = 0;
        if !top.is_null() {
            let client = (*(*(*top).base).client).client;
            wl_client_get_credentials(client, &mut pid, null_mut(), null_mut());
        }
        self.views.push(View {
            id,
            pid,
            game: false,
            tv_app: String::new(),
            top,
            tile,
            slot,
            other_slot: None,
            floating: None,
            maximized: false,
            mapped: top.is_null(),
            terminal: None,
            panel: None,
        });
        id
    }
    unsafe fn terminal(
        &mut self,
        name: Option<String>,
        cmd: &str,
        hold: bool,
        r: Rect,
    ) -> io::Result<usize> {
        let id = self.add(null_mut(), self.active());
        let v = self.views.last_mut().unwrap();
        let term = match Terminal::new(
            cmd,
            hold,
            v.tile.content,
            r.inset(self.cfg.border),
            &self.font,
        ) {
            Ok(t) => t,
            Err(e) => {
                self.views.pop();
                return Err(e);
            }
        };
        v.panel = name;
        v.terminal = Some(Box::new(term));
        Ok(id)
    }
    pub fn bounds_at(&self, x: i32, y: i32) -> Rect {
        if self.desks.mode == DisplayMode::Shared {
            return self.canvas();
        }
        self.host
            .outputs
            .iter()
            .map(|o| o.rect)
            .find(|r| r.contains(x, y))
            .unwrap_or(self.screen)
    }
    fn canvas(&self) -> Rect {
        Rect {
            h: self
                .host
                .outputs
                .iter()
                .map(|o| o.rect.h)
                .min()
                .unwrap_or(self.screen.h),
            ..self.screen
        }
    }
    fn change_mode(&mut self, mode: DisplayMode) {
        if self.desks.mode == mode {
            return;
        }
        self.exit_tv();
        let shared = mode == DisplayMode::Shared;
        let swap = (self.desks.mode == DisplayMode::Shared) != shared;
        self.desks.change_mode(mode);
        if swap {
            // Keep each window's last position in both layout banks.
            for v in self.views.iter_mut().filter(|v| v.window()) {
                let Some((_, n)) = self.desks.locate(v.slot) else {
                    continue;
                };
                let fallback = (if shared { 0 } else { self.desks.output }, n);
                let slot = v
                    .other_slot
                    .filter(|&s| {
                        self.desks
                            .locate(s)
                            .is_some_and(|(m, k)| (m == 0) == shared && k == n)
                    })
                    .unwrap_or_else(|| self.desks.ensure(fallback).active);
                v.other_slot = Some(v.slot);
                v.slot = slot;
            }
        }
        self.full = false;
        self.select(self.focus);
    }
    pub fn select(&mut self, id: usize) {
        if self.focus != id {
            self.ui.tv.pointer_view = None;
        }
        if let Some(v) = self.view(id) {
            if v.panel.is_some() {
                self.desks.output = 1;
            } else {
                let slot = v.slot;
                if let Some((m, n)) = self.desks.locate(slot) {
                    if m != 0 {
                        self.desks.output = m;
                    }
                    if self.desks.key().1 != n {
                        self.desks.switch(n);
                    }
                }
                self.desks.current_mut().active = slot;
                self.last.insert(slot, id);
            }
        }
        if self.focus != id {
            self.repeat = None;
            self.full = false
        }
        self.ui.tv.remember(id);
        self.focus = id;
    }
    fn remove(&mut self, id: usize) {
        self.views.retain(|v| v.id != id);
        if self.focus == id {
            self.select(0)
        }
    }
    pub fn forget(&mut self, id: usize) {
        if let Some(v) = self.view(id) {
            if let Some(name) = v.panel.clone() {
                self.panels.entry(name).or_default().exited = true
            }
        }
        self.remove(id);
    }
    pub fn configure(&mut self, next: Config) {
        if self.cfg.font != next.font {
            self.font = Font::new(&next.font)
        }
        self.views.retain(|v| match v.panel.as_deref() {
            Some(name) => next.panels.iter().any(|n| {
                n.name == name
                    && self
                        .cfg
                        .panels
                        .iter()
                        .any(|o| o.name == name && o.command == n.command && o.hold == n.hold)
            }),
            None => true,
        });
        self.panels.clear();
        for v in &mut self.views {
            if let Some(t) = &mut v.terminal {
                t.invalidate()
            }
        }
        if self.cfg.hide_panels != next.hide_panels {
            self.hidden = next.hide_panels;
        }
        self.change_mode(next.mode);
        self.desks.configure(next.tiling.clone());
        self.cfg = next;
        self.refresh_tv_apps();
        unsafe { self.arrange() }
    }
    unsafe fn reserve_panels(
        &mut self,
        rects: &mut HashMap<usize, Rect>,
        space: &mut Rect,
        gap: i32,
        screen: Rect,
    ) {
        if self.hidden {
            return;
        }
        for p in self.cfg.panels.clone() {
            let state = self.panels.entry(p.name.clone()).or_default();
            if state.exited
                || !state
                    .show
                    .unwrap_or(screen.w >= p.min_w && screen.h >= p.min_h)
            {
                continue;
            }
            let mut work = *space;
            let Some(strip) = work.reserve(&p, gap) else {
                continue;
            };
            let id = match self.panel_id(&p.name) {
                Some(id) => id,
                None => match self.terminal(Some(p.name.clone()), &p.command, p.hold, strip) {
                    Ok(id) => id,
                    Err(e) => {
                        eprintln!("panel {}: {e}", p.name);
                        self.panels.entry(p.name).or_default().exited = true;
                        continue;
                    }
                },
            };
            rects.insert(id, strip);
            *space = work;
        }
    }
    pub fn at_slot(&self, slot: u32) -> Option<usize> {
        let mut group = self.views.iter().filter(|v| v.window() && v.slot == slot);
        let last = self.last.get(&slot);
        group
            .clone()
            .find(|v| Some(&v.id) == last)
            .or_else(|| group.next())
            .map(|v| v.id)
    }
    pub unsafe fn arrange(&mut self) {
        if !self.running || self.screen.w == 0 || self.screen.h == 0 {
            return;
        }
        self.isolate_tv();
        self.last
            .retain(|_, id| self.views.iter().any(|v| v.id == *id));
        wlr_scene_rect_set_color(self.host.bg, rgba(self.cfg.background).as_ptr());
        let mut rects = HashMap::new();
        let mut floating = std::collections::HashSet::new();
        let shared = self.desks.mode == DisplayMode::Shared;
        let count = if shared { 1 } else { self.host.outputs.len() };
        for i in 1..=count {
            let screen = if shared {
                self.canvas()
            } else {
                self.host.outputs[i - 1].rect
            };
            let key = self.desks.shown(i);
            let gap = self.desks.all[&key].tiling.gap;
            let mut work = screen.inset(gap);
            if self.cfg.bar && screen.h >= 240 {
                work.y += crate::ui::HEIGHT;
                work.h -= crate::ui::HEIGHT;
            }
            if i == 1 {
                self.reserve_panels(&mut rects, &mut work, gap, screen);
            }
            self.desks.all.get_mut(&key).unwrap().arrange(work);
            let desk = &self.desks.all[&key];
            if desk.tiling.layout == "floating" {
                for (j, v) in self
                    .views
                    .iter_mut()
                    .filter(|v| v.window() && desk.slots.iter().any(|&(s, _)| s == v.slot))
                    .enumerate()
                {
                    let r = v.floating.get_or_insert_with(|| {
                        let offset = (j as i32 % 7) * 32;
                        Rect::new(
                            work.x + work.w / 10 + offset,
                            work.y + work.h / 10 + offset,
                            work.w * 2 / 3,
                            work.h * 7 / 10,
                        )
                    });
                    let r = if v.maximized { work } else { r.constrain(work) };
                    rects.insert(v.id, r);
                    floating.insert(v.id);
                }
                continue;
            }
            for &(slot, area) in &desk.slots {
                let ids: Vec<_> = self
                    .views
                    .iter()
                    .filter(|v| v.slot == slot && v.window())
                    .map(|v| v.id)
                    .collect();
                let selected = self.at_slot(slot);
                for (j, &id) in ids.iter().enumerate() {
                    if desk.tiling.layout != "mono" || Some(id) == selected {
                        rects.insert(id, area.tile(&desk.tiling, j, ids.len()));
                    }
                }
            }
        }
        if !rects.contains_key(&self.focus) {
            self.select(self.at_slot(self.active()).unwrap_or(0))
        }
        if self.ui.tv.enabled && !self.ui.tv.open {
            if self.focus == 0 && !self.ui.tv.waiting_for_window() {
                self.ui.tv.open = true;
            } else if self.focus != 0 {
                self.full = true;
            }
        }
        let viewport = if shared {
            self.canvas()
        } else {
            self.host.outputs[self.desks.output - 1].rect
        };
        let stack = self.tv_stack(viewport);
        for v in &mut self.views {
            if !v.mapped {
                continue;
            }
            let focused = self.focus == v.id;
            let layer = stack.iter().find(|(id, _)| *id == v.id);
            let full = stack
                .last()
                .map_or(focused && self.full, |(id, _)| *id == v.id);
            let dialog = layer.is_some() && !full;
            if !v.top.is_null() {
                let free = dialog || floating.contains(&v.id);
                let mut caps = WLR_XDG_TOPLEVEL_WM_CAPABILITIES_FULLSCREEN;
                if free {
                    caps |= WLR_XDG_TOPLEVEL_WM_CAPABILITIES_MAXIMIZE;
                }
                if (*v.top).scheduled.wm_capabilities != caps {
                    wlr_xdg_toplevel_set_wm_capabilities(v.top, caps);
                }
                let edges = if free {
                    0
                } else {
                    WLR_EDGE_TOP | WLR_EDGE_BOTTOM | WLR_EDGE_LEFT | WLR_EDGE_RIGHT
                };
                if (*v.top).scheduled.tiled != edges {
                    wlr_xdg_toplevel_set_tiled(v.top, edges);
                }
                if (*v.top).scheduled.maximized != (free && v.maximized) {
                    wlr_xdg_toplevel_set_maximized(v.top, free && v.maximized);
                }
                // Native gamepad clients must also lose activation under TV overlays.
                let active = focused && !self.ui.tv.open && self.ui.tv.quick.is_none();
                if (*v.top).scheduled.activated != active {
                    wlr_xdg_toplevel_set_activated(v.top, active);
                }
                if (*v.top).scheduled.fullscreen != full {
                    wlr_xdg_toplevel_set_fullscreen(v.top, full);
                }
            }
            let target = rects.get(&v.id).copied();
            let target = if let Some((_, area)) = layer {
                Some(*area)
            } else if full {
                Some(viewport)
            } else {
                target.filter(|r| !self.full || !viewport.contains(r.x, r.y))
            };
            if let Some(r) = target {
                if self.drag.as_ref().is_some_and(|d| d.id == v.id) {
                    v.tile.snap(r);
                }
                v.tile.set(r, &self.cfg, focused, full || dialog);
                if let Some(t) = &mut v.terminal {
                    if !v.tile.delaying_resize() {
                        t.resize(r.inset(v.tile.border), &self.font, focused)
                    }
                }
                if focused {
                    wlr_scene_node_raise_to_top(&mut (*v.tile.root).node);
                }
            } else {
                v.tile.hide()
            }
        }
        for (id, _) in stack.iter().rev() {
            let root = self.view(*id).unwrap().tile.root;
            wlr_scene_node_raise_to_top(&mut (*root).node);
        }
        self.host
            .corners
            .set(self.screen.w, self.screen.h, self.cfg.radius, 0);
        self.redraw_ui();
        self.keyboard_enter();
        self.pointer(0);
    }
    pub unsafe fn update(&mut self) {
        let now = Instant::now();
        for output in &self.host.outputs {
            output.retry_frame(now);
        }
        self.tick_tv_siblings(now);
        if self.ui.tv.switching.is_some()
            && self.focus == 0
            && !self.ui.tv.open
            && !self.ui.tv.waiting_for_window()
        {
            self.arrange();
        }
        self.expire_pointer();
        if self.tick_settings() || self.ui.tv.dirty || self.ui.refresh_due() {
            self.redraw_ui();
        }
        self.tick_hold();
        self.children
            .retain_mut(|ch| ch.try_wait().ok().flatten().is_none());
        let mut gone = vec![];
        if let Some((code, sym, mods, when)) = self.repeat {
            if when <= Instant::now() {
                if let Some(t) = self.view_mut(self.focus).and_then(|v| v.terminal.as_mut()) {
                    t.key(sym, mods)
                }
                self.repeat = Some((
                    code,
                    sym,
                    mods,
                    Instant::now() + std::time::Duration::from_millis(32),
                ))
            }
        }
        for v in &mut self.views {
            let settling = v.tile.delaying_resize();
            if v.tile.moving {
                v.tile.tick(&self.cfg)
            }
            if let Some(t) = &mut v.terminal {
                if settling && !v.tile.moving {
                    t.resize(
                        v.tile.target.inset(v.tile.border),
                        &self.font,
                        v.id == self.focus,
                    )
                }
                t.update(
                    v.tile.visible.then(|| v.tile.current.inset(v.tile.border)),
                    &mut self.font,
                    &self.cfg,
                );
                if t.exited && !t.hold {
                    gone.push(v.id)
                }
            }
        }
        if !gone.is_empty() {
            for id in gone {
                self.forget(id)
            }
            self.arrange()
        }
    }
    pub fn select_slot(&mut self, slot: u32) {
        self.desks.current_mut().active = slot;
        self.select(self.at_slot(slot).unwrap_or(0));
    }
    pub fn click_background(&mut self, x: i32, y: i32) {
        let Some(i) = self.host.outputs.iter().position(|o| o.rect.contains(x, y)) else {
            return;
        };
        if self.full && (self.desks.mode == DisplayMode::Shared || i + 1 == self.desks.output) {
            return;
        }
        if self.desks.output != i + 1 {
            self.desks.output = i + 1;
            self.select(0);
        }
        if let Some(&(slot, _)) = self
            .desks
            .current()
            .slots
            .iter()
            .find(|(_, r)| r.contains(x, y))
        {
            self.select_slot(slot);
        }
    }
    fn cycle(&mut self, reverse: bool) {
        let mut targets = vec![];
        for &(slot, _) in &self.desks.current().slots {
            let start = targets.len();
            targets.extend(
                self.views
                    .iter()
                    .filter(|v| v.slot == slot && v.window())
                    .map(|v| (slot, v.id)),
            );
            if start == targets.len() {
                targets.push((slot, 0));
            }
        }
        if self.desks.output == 1 || self.desks.mode == DisplayMode::Shared {
            targets.extend(
                self.views
                    .iter()
                    .filter(|v| v.panel.is_some() && v.tile.visible)
                    .map(|v| (self.active(), v.id)),
            );
        }
        if reverse {
            targets.reverse();
        }
        if !targets.is_empty() {
            let i = targets
                .iter()
                .position(|&it| it == (self.active(), self.focus))
                .map(|i| (i + 1) % targets.len())
                .unwrap_or(0);
            let (slot, id) = targets[i];
            if id == 0 {
                self.select_slot(slot);
            } else {
                self.select(id);
            }
        }
    }
    pub unsafe fn close_view(&mut self, id: usize) {
        if let Some(v) = self.view(id) {
            if v.terminal.is_some() {
                self.forget(id)
            } else if !v.top.is_null() {
                wlr_xdg_toplevel_send_close(v.top)
            }
        }
    }
    pub unsafe fn execute(&mut self, action: Action) -> Result<String, String> {
        use Action::*;
        if matches!(
            action,
            Workspaces
                | Overview
                | Desktop(_)
                | Send(_)
                | MoveOutput(_)
                | Output(_)
                | Mode(_)
                | Select(_)
                | Split(_)
                | Join
                | Layout(_)
                | Cycle
                | Next
                | Prev
                | Panel(_)
                | Focus(_)
                | Panels
        ) {
            if self.ui.tv.dedicated {
                return Err("unavailable in a TV session".into());
            }
            self.exit_tv();
        }
        match action {
            Overview => self.toggle_overview(false),
            Workspaces => self.toggle_overview(true),
            Maximize | Place(..) => {
                if self.desks.current().tiling.layout != "floating" {
                    return Err("requires floating layout".into());
                }
                let work = self.desks.current().work;
                let v = self
                    .view_mut(self.focus)
                    .filter(|v| v.window())
                    .ok_or("no focused window")?;
                if let Place(x, y, w, h) = action {
                    v.floating = Some(Rect::new(x, y, w, h).constrain(work));
                    v.maximized = false;
                } else {
                    v.maximized = !v.maximized;
                }
                self.full = false;
            }
            Tv => {
                self.tv_key(if self.ui.tv.enabled { "exit" } else { "home" })?;
            }
            TvKey(key) => {
                let previous = (self.ui.tv.open, self.ui.tv.quick.is_some(), self.focus);
                self.tv_key(&key)?;
                let current = (self.ui.tv.open, self.ui.tv.quick.is_some(), self.focus);
                if self.ui.tv.dedicated
                    && previous == current
                    && !matches!(key.as_str(), "home" | "exit" | "menu" | "pair" | "settings")
                {
                    // A change of selection requires no window re-layout. Draw
                    // the latest state at most once per frame during repeats.
                    self.ui.tv.dirty |= current.0 || current.1;
                    return Ok("ok\n".into());
                }
            }
            Help => {
                self.ui.overview = None;
                self.repeat = None;
                self.ui.help = if self.ui.help.is_none() {
                    Some(Default::default())
                } else {
                    None
                };
            }
            Bar => self.cfg.bar = !self.cfg.bar,
            Status => return Ok(self.status()),
            State => return Ok(format!("{}\n", self.state())),
            Quit => {
                self.running = false;
                return Ok("ok\n".into());
            }
            Reload => {
                self.reload = true;
                return Ok("ok\n".into());
            }
            DesktopFile(file) => {
                use std::os::unix::process::CommandExt;
                self.children.push(
                    Command::new("gio")
                        .arg("launch")
                        .arg(file)
                        .pre_exec(crate::reset_signals)
                        .spawn()
                        .map_err(|e| e.to_string())?,
                );
            }
            Exec(cmd) => {
                use std::os::unix::process::CommandExt;
                self.children.push(
                    Command::new("/bin/sh")
                        .args(["-c", &cmd])
                        .pre_exec(crate::reset_signals)
                        .spawn()
                        .map_err(|e| e.to_string())?,
                );
                return Ok("ok\n".into());
            }
            Terminal(cmd) => {
                let r = self
                    .desks
                    .current()
                    .slots
                    .iter()
                    .find(|(slot, _)| *slot == self.active())
                    .map(|v| v.1)
                    .unwrap_or(Rect::new(0, 0, 800, 500));
                let id = self
                    .terminal(None, &cmd, false, r)
                    .map_err(|e| e.to_string())?;
                self.select(id);
            }
            Close => self.close_view(self.focus),
            Master => {
                if let Some(i) = self
                    .views
                    .iter()
                    .position(|v| v.id == self.focus && v.window())
                {
                    let v = self.views.remove(i);
                    self.views.insert(0, v);
                }
            }
            Next | Prev => self.cycle(matches!(action, Prev)),
            Fullscreen => {
                if self.focus != 0 {
                    self.full = !self.full
                }
            }
            Panels => {
                self.full = false;
                self.hidden = !self.hidden
            }
            Size(ref name, size) => {
                self.cfg
                    .panels
                    .iter_mut()
                    .find(|p| &p.name == name)
                    .ok_or("unknown panel")?
                    .size = size
            }
            Panel(ref name) | Focus(ref name) => {
                if !self.cfg.panels.iter().any(|p| &p.name == name) {
                    return Err("unknown panel".into());
                }
                let id = self.panel_id(name);
                let visible = id
                    .and_then(|id| self.view(id))
                    .is_some_and(|v| v.tile.visible);
                let focus = matches!(action, Focus(_));
                if self.hidden {
                    for p in &self.cfg.panels {
                        self.panels.entry(p.name.clone()).or_default().show = Some(false);
                    }
                }
                self.hidden = false;
                self.full = false;
                let state = self.panels.entry(name.clone()).or_default();
                if !focus || !visible {
                    state.show = Some(!visible)
                }
                state.exited = false;
                if focus {
                    if id == Some(self.focus) {
                        self.select(self.at_slot(self.active()).unwrap_or(0))
                    } else {
                        self.arrange();
                        let id = self
                            .panel_id(name)
                            .filter(|id| self.view(*id).unwrap().tile.visible)
                            .ok_or("panel does not fit")?;
                        self.select(id);
                    }
                }
            }
            Split(across) => {
                if self.desks.current().tiling.layout == "floating" {
                    return Err("select a tiling layout first".into());
                }
                self.desks.split(across)?;
                self.select(0);
            }
            Mode(m) => self.change_mode(m),
            Desktop(n) => {
                self.desks.switch(n);
                self.select(0);
            }
            Output(i) => {
                if i > self.host.outputs.len() {
                    return Err("unknown output".into());
                }
                self.desks.output = i;
                self.select(0);
            }
            Send(_) | MoveOutput(_) => {
                let key = match action {
                    MoveOutput(i) => {
                        if self.desks.mode == DisplayMode::Shared {
                            return Err("monitors form one desktop".into());
                        }
                        if i > self.host.outputs.len() {
                            return Err("unknown output".into());
                        }
                        self.desks.shown(i)
                    }
                    Send(n) => (self.desks.key().0, n),
                    _ => unreachable!(),
                };
                if !self.view(self.focus).is_some_and(View::window) {
                    return Err("no focused window".into());
                }
                if key != self.desks.key() {
                    let slot = self.desks.ensure(key).active;
                    let v = self.view_mut(self.focus).unwrap();
                    v.slot = slot;
                    v.other_slot = None;
                    self.last.insert(slot, self.focus);
                    self.select(0);
                }
            }
            FocusView(id) => {
                if !self.view(id).is_some_and(View::window) {
                    return Err("unknown window".into());
                }
                self.select(id);
            }
            Select(slot) => {
                let (m, n) = self.desks.locate(slot).ok_or("unknown slot")?;
                if (m == 0) != (self.desks.mode == DisplayMode::Shared) {
                    return Err("slot in inactive mode".into());
                }
                if m != 0 {
                    self.desks.output = m;
                }
                self.desks.switch(n);
                self.select_slot(slot)
            }
            Join => {
                let old = self.active();
                let new = self
                    .desks
                    .current_mut()
                    .tree
                    .join(old)
                    .ok_or("only one slot")?;
                for v in &mut self.views {
                    if v.slot == old {
                        v.slot = new
                    }
                }
                self.last.remove(&old);
                self.desks.current_mut().active = new;
                if self.view(self.focus).is_some_and(View::window) {
                    self.last.insert(new, self.focus);
                }
                self.full = false;
            }
            Resize(n) => {
                let slot = self.active();
                if !self.desks.current_mut().tree.resize(slot, n) {
                    return Err("only one slot".into());
                }
            }
            Ratio(n) => self.desks.current_mut().tiling.ratio = n,
            Gap(n) => self.desks.current_mut().tiling.gap = n,
            Grow => {
                self.desks.current_mut().tiling.ratio =
                    (self.desks.current().tiling.ratio + 5).min(90)
            }
            Shrink => {
                self.desks.current_mut().tiling.ratio =
                    (self.desks.current().tiling.ratio - 5).max(10)
            }
            Layout(s) => self.desks.current_mut().tiling.layout = s,
            Cycle => {
                let i = LAYOUTS
                    .iter()
                    .position(|s| *s == self.desks.current().tiling.layout)
                    .unwrap();
                self.desks.current_mut().tiling.layout = LAYOUTS[(i + 1) % LAYOUTS.len()].into()
            }
        }
        self.arrange();
        Ok("ok\n".into())
    }
    fn state(&self) -> serde_json::Value {
        use serde_json::json;
        let rect = |r: Rect| json!({"x":r.x,"y":r.y,"width":r.w,"height":r.h});
        let d = &self.desks;
        let outputs: Vec<_> = self
            .host
            .outputs
            .iter()
            .enumerate()
            .map(|(i, o)| {
                json!({
                    "number":i+1,"name":o.name,"bounds":rect(o.rect),"desktop":d.numbers[i],
                    "failedCommits":o.failed_commits,"recoveries":o.recoveries
                })
            })
            .collect();
        let mut desktops = vec![];
        for (&(m, n), desk) in &d.all {
            if (m == 0) != (d.mode == DisplayMode::Shared) {
                continue;
            }
            let visible = d.numbers[m.max(1) - 1] == n;
            let slots:Vec<_>=desk.slots.iter().map(|&(s,r)|json!({
                "id":s,"bounds":visible.then(||rect(r)),
                "windows":self.views.iter().filter(|v|v.window() && v.slot==s).map(|v|v.id).collect::<Vec<_>>()
            })).collect();
            desktops.push(json!({"output":m,"number":n,"visible":visible,"activeSlot":desk.active,
                "layout":desk.tiling.layout,"ratio":desk.tiling.ratio,"gap":desk.tiling.gap,"slots":slots}));
        }
        let windows:Vec<_>=self.views.iter().filter(|v|v.window()).map(|v|json!({
            "id":v.id,"appId":v.label(),"game":v.game,"maximized":v.maximized,"slot":v.slot,"visible":v.tile.visible,
            "bounds":v.tile.visible.then(||rect(v.tile.target)),"focused":self.focus==v.id
        })).collect();
        let panels: Vec<_> = self
            .cfg
            .panels
            .iter()
            .map(|p| {
                let v = self.panel_id(&p.name).and_then(|id| self.view(id));
                json!({"name":p.name,"side":p.side,"visible":v.is_some_and(|v|v.tile.visible),
                "focused":v.is_some_and(|v|v.id==self.focus),
                "bounds":v.filter(|v|v.tile.visible).map(|v|rect(v.tile.target))})
            })
            .collect();
        let pointer = self
            .ui
            .tv
            .pointer_view
            .filter(|&id| id == self.focus)
            .map(|_| unsafe {
                let c = &*self.host.cursor;
                json!({"x":c.x,"y":c.y})
            });
        json!({"workspaceOverview":self.ui.overview.as_ref().is_some_and(|o|o.desktops),"overview":self.ui.overview.is_some(),"tv":{"holding":self.ui.tv.holding(),"wallpaperReady":self.ui.tv.wallpaper_ready(),"cursorHidden":self.ui.tv.cursor_hidden(),"tab":self.ui.tv.tab,"panel":self.ui.tv.panel_state(),"preferences":self.ui.tv.prefs.json(),"pointer":pointer,"quick":self.ui.tv.quick.is_some(),"dedicated":self.ui.tv.dedicated,"enabled":self.ui.tv.enabled,"menu":self.ui.tv.open,"selection":self.ui.tv.cursor},"help":self.ui.help.is_some(),"bar":self.cfg.bar,"mode":d.mode.name(),"output":d.output,"desktop":d.key().1,"slot":self.active(),
            "fullscreen":self.full,"outputs":outputs,"desktops":desktops,"windows":windows,"panels":panels})
    }
    fn status(&self) -> String {
        let d = self.desks.current();
        let mut s=format!("screen={}x{} work={} layout={} effective={} ratio={} gap={} fullscreen={} slots={} active={} radius={} moving={} glyphs={}\n",
            self.screen.w,self.screen.h,d.work,d.tiling.layout,d.work.effective(&d.tiling),d.tiling.ratio,d.tiling.gap,self.full as u8,
            d.slots.len(),self.active(),self.cfg.radius,self.views.iter().any(|v|v.tile.moving) as u8,self.font.misses);
        let _ = writeln!(
            s,
            "mode={} output={} desktop={}",
            self.desks.mode.name(),
            self.desks.output,
            self.desks.key().1
        );
        for (i, o) in self.host.outputs.iter().enumerate() {
            let _ = writeln!(
                s,
                "output {} {} {} desktop={}",
                i + 1,
                o.name,
                o.rect,
                self.desks.numbers[i]
            );
        }
        for p in &self.cfg.panels {
            let v = self.panel_id(&p.name).and_then(|id| self.view(id));
            let pid = v
                .and_then(|v| v.terminal.as_ref())
                .map(|t| t.pid())
                .unwrap_or(0);
            let _ = writeln!(
                s,
                "panel {} pid={} visible={}",
                p.name,
                pid,
                v.is_some_and(|v| v.tile.visible) as u8
            );
        }
        for &(id, r) in &d.slots {
            let _ = writeln!(
                s,
                "slot {id} {r} windows={}",
                self.views
                    .iter()
                    .filter(|v| v.window() && v.slot == id)
                    .count()
            );
        }
        for v in &self.views {
            if !v.mapped {
                continue;
            }
            let _ = writeln!(
                s,
                "view {} {} visible={} focus={} slot={} current={} id={} {}",
                v.label(),
                v.tile.target,
                v.tile.visible as u8,
                (self.focus == v.id) as u8,
                v.slot,
                v.tile.current,
                v.id,
                v.terminal.as_ref().map(|t| t.status()).unwrap_or_default()
            );
        }
        s
    }
}
