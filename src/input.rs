use crate::{native::*, wayland::Host, wm::App};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PadMode {
    Inactive,
    Menu,
    VacuumTube,
    Pointer,
    Zen,
}

fn app_pad_mode(app_id: &str) -> PadMode {
    match app_id.to_ascii_lowercase().as_str() {
        "rocks.shy.vacuumtube" | "vacuumtube" => PadMode::VacuumTube,
        "zen" | "zen-beta" | "zen-twilight" | "app.zen_browser.zen" => PadMode::Zen,
        name if name.contains("moonlight") => PadMode::Inactive,
        _ => PadMode::Pointer,
    }
}

impl Host {
    unsafe fn keyboard_caps(&mut self) {
        let kb = self.keyboards.last().copied().unwrap_or(null_mut());
        wlr_seat_set_keyboard(self.seat, kb);
        wlr_seat_set_capabilities(
            self.seat,
            WL_SEAT_CAPABILITY_POINTER
                | if kb.is_null() {
                    0
                } else {
                    WL_SEAT_CAPABILITY_KEYBOARD
                },
        );
    }
    pub unsafe fn input_init(&mut self) {
        // A TV without a physical keyboard still needs a wl_keyboard and keymap.
        let remote = &mut *self.remote as *mut wlr_keyboard;
        wlr_keyboard_init(remote, &*self.remote_impl, c"miniWM remote".as_ptr());
        if prepare_keyboard(remote) {
            self.keyboards.push(remote);
        }
        self.keyboard_caps();
        let (backend, seat, cursor) = (self.backend, self.seat, self.cursor);
        self.watch(&raw mut (*backend).events.new_input, 0, device);
        self.watch(
            &raw mut (*seat).events.request_set_cursor,
            0,
            |app, _, p| {
                let e = &*p.cast::<wlr_seat_pointer_request_set_cursor_event>();
                if !app.ui.tv.cursor_hidden()
                    && (*app.host.seat).pointer_state.focused_client == e.seat_client
                {
                    if e.surface.is_null()
                        && app.ui.tv.pointer_view == Some(app.focus)
                        && app.pad_mode() == PadMode::Zen
                    {
                        // Page CSS can hide the browser cursor even while the stick moves.
                        wlr_cursor_set_xcursor(
                            app.host.cursor,
                            app.host.theme,
                            c"left_ptr".as_ptr(),
                        );
                    } else {
                        wlr_cursor_set_surface(app.host.cursor, e.surface, e.hotspot_x, e.hotspot_y)
                    }
                }
            },
        );
        self.watch(
            &raw mut (*seat).events.request_set_selection,
            0,
            |app, _, p| {
                let e = &*p.cast::<wlr_seat_request_set_selection_event>();
                wlr_seat_set_selection(app.host.seat, e.source, e.serial)
            },
        );
        self.watch(
            &raw mut (*seat).events.request_set_primary_selection,
            0,
            |app, _, p| {
                let e = &*p.cast::<wlr_seat_request_set_primary_selection_event>();
                wlr_seat_set_primary_selection(app.host.seat, e.source, e.serial)
            },
        );
        self.watch(&raw mut (*cursor).events.motion, 0, |app, _, p| {
            let ev = &*p.cast::<wlr_pointer_motion_event>();
            wlr_cursor_move(
                app.host.cursor,
                &mut (*ev.pointer).base,
                ev.delta_x,
                ev.delta_y,
            );
            app.pointer_moved();
            if !app.drag_motion() {
                app.pointer(ev.time_msec);
            }
        });
        self.watch(&raw mut (*cursor).events.motion_absolute, 0, |app, _, p| {
            let ev = &*p.cast::<wlr_pointer_motion_absolute_event>();
            wlr_cursor_warp_absolute(app.host.cursor, &mut (*ev.pointer).base, ev.x, ev.y);
            app.pointer_moved();
            if !app.drag_motion() {
                app.pointer(ev.time_msec);
            }
        });
        self.watch(&raw mut (*cursor).events.button, 0, |app, _, p| {
            let ev = &*p.cast::<wlr_pointer_button_event>();
            let down = ev.state == WL_POINTER_BUTTON_STATE_PRESSED;
            app.host.logo_tap = None;
            if !down {
                if let Some(d) = app.drag.take() {
                    if d.client {
                        wlr_seat_pointer_notify_button(
                            app.host.seat,
                            ev.time_msec,
                            ev.button,
                            ev.state,
                        );
                    }
                    app.arrange();
                    return;
                }
            }
            if app.ui.overview.is_some() {
                if down {
                    app.overview_click();
                }
                return;
            }
            if app.ui.help.is_some() {
                if down {
                    let _ = app.execute(crate::config::Action::Help);
                }
                return;
            }
            if app.ui.tv.open || app.ui.tv.quick.is_some() {
                if down {
                    app.click_tv();
                }
                return;
            }
            let cur = app.host.cursor;
            if let Some(action) = app.ui.hit((*cur).x as i32, (*cur).y as i32) {
                if down {
                    if let Some(i) = app
                        .host
                        .outputs
                        .iter()
                        .position(|o| o.rect.contains((*cur).x as _, (*cur).y as _))
                    {
                        if app.desks.output != i + 1 {
                            app.desks.output = i + 1;
                            app.select(0);
                        }
                    }
                    let _ = app.execute(action);
                }
                return;
            }
            let id = app.pointer(ev.time_msec);
            if down && id == 0 {
                let cur = app.host.cursor;
                app.click_background((*cur).x as i32, (*cur).y as i32);
                app.arrange();
            } else if down && app.focus != id {
                app.select(id);
                app.arrange()
            }
            let kb = wlr_seat_get_keyboard(app.host.seat);
            if down
                && !kb.is_null()
                && wlr_keyboard_get_modifiers(kb) & WLR_MODIFIER_LOGO != 0
                && matches!(ev.button, 272 | 273)
            {
                let edges = if ev.button == 272 {
                    0
                } else {
                    WLR_EDGE_RIGHT | WLR_EDGE_BOTTOM
                };
                if app.start_drag(id, edges, false) {
                    return;
                }
            }
            let button = match ev.button {
                272 => 1,
                273 => 3,
                274 => 2,
                _ => 0,
            };
            if !app.term_mouse(id, button, down) {
                wlr_seat_pointer_notify_button(app.host.seat, ev.time_msec, ev.button, ev.state);
            }
        });
        self.watch(&raw mut (*cursor).events.axis, 0, |app, _, p| {
            let ev = &*p.cast::<wlr_pointer_axis_event>();
            if app.ui.overview.is_some() {
                app.overview_key(if ev.delta < 0. {
                    XKB_KEY_Up
                } else {
                    XKB_KEY_Down
                });
                return;
            }
            if app.ui.help.is_some() {
                app.help_key(if ev.delta < 0. {
                    XKB_KEY_Up
                } else {
                    XKB_KEY_Down
                });
                return;
            }
            if app.ui.tv.open || app.ui.tv.quick.is_some() {
                app.remote(if ev.delta < 0. { "left" } else { "right" });
                return;
            }
            let id = app.pointer(ev.time_msec);
            let button = if ev.delta < 0. { 4 } else { 5 };
            if app.term_mouse(id, button, true) {
                app.term_mouse(id, button, false);
            } else {
                wlr_seat_pointer_notify_axis(
                    app.host.seat,
                    ev.time_msec,
                    ev.orientation,
                    ev.delta,
                    ev.delta_discrete,
                    ev.source,
                    ev.relative_direction,
                )
            }
        });
        self.watch(&raw mut (*cursor).events.frame, 0, |app, _, _| {
            wlr_seat_pointer_notify_frame(app.host.seat)
        });
        self.watch(&raw mut (*cursor).events.swipe_begin, 0, |app, _, p| {
            let e = &*p.cast::<wlr_pointer_swipe_begin_event>();
            app.host.swipe = (e.fingers == 3
                && app.ui.help.is_none()
                && app.ui.overview.is_none()
                && !app.ui.tv.open
                && app.ui.tv.quick.is_none())
            .then_some((0., 0.));
        });
        self.watch(&raw mut (*cursor).events.swipe_update, 0, |app, _, p| {
            let e = &*p.cast::<wlr_pointer_swipe_update_event>();
            if let Some((x, y)) = &mut app.host.swipe {
                *x += e.dx;
                *y += e.dy
            }
        });
        self.watch(&raw mut (*cursor).events.swipe_end, 0, |app, _, p| {
            let e = &*p.cast::<wlr_pointer_swipe_end_event>();
            let Some((x, y)) = app.host.swipe.take() else {
                return;
            };
            if e.cancelled {
                return;
            }
            let across = x >= 65. && x >= 1.4 * y.abs();
            let down = y >= 65. && y >= 1.4 * x.abs();
            if !across && !down {
                return;
            }
            if let Err(e) = app.execute(crate::config::Action::Split(across)) {
                eprintln!("swipe: {e}")
            }
        });
    }
}
unsafe fn prepare_keyboard(kb: *mut wlr_keyboard) -> bool {
    let ctx = xkb_context_new(0);
    if ctx.is_null() {
        return false;
    }
    let map = xkb_keymap_new_from_names(ctx, null(), 0);
    let ok = !map.is_null() && wlr_keyboard_set_keymap(kb, map);
    xkb_keymap_unref(map);
    xkb_context_unref(ctx);
    if !ok {
        return false;
    }
    wlr_keyboard_set_repeat_info(kb, 30, 400);
    true
}
unsafe fn device(app: &mut App, _: usize, p: *mut c_void) {
    let dev = p.cast::<wlr_input_device>();
    let h = &mut app.host;
    if (*dev).type_ == WLR_INPUT_DEVICE_POINTER {
        wlr_cursor_attach_input_device(h.cursor, dev);
        return;
    }
    if (*dev).type_ != WLR_INPUT_DEVICE_KEYBOARD {
        return;
    }
    let kb = wlr_keyboard_from_input_device(dev);
    if !prepare_keyboard(kb) {
        return;
    }
    let id = kb as usize;
    h.watch(&mut (*kb).events.key, id, key);
    h.watch(&mut (*kb).events.modifiers, id, |app, id, _| {
        let k = id as *mut wlr_keyboard;
        wlr_seat_set_keyboard(app.host.seat, k);
        wlr_seat_keyboard_notify_modifiers(app.host.seat, &(*k).modifiers);
    });
    h.watch(&mut (*dev).events.destroy, id, |app, id, _| {
        app.host.unwatch(id);
        let _ = app.hold_input(id, "cancel");
        app.host.keyboards.retain(|&k| k as usize != id);
        app.host.consumed.retain(|&(k, _)| k != id);
        app.repeat = None;
        app.host.keyboard_caps()
    });
    h.keyboards.push(kb);
    h.keyboard_caps()
}
unsafe fn key(app: &mut App, id: usize, p: *mut c_void) {
    let kb = id as *mut wlr_keyboard;
    let ev = &*p.cast::<wlr_keyboard_key_event>();
    let code = ev.keycode;
    let seat = app.host.seat;
    wlr_seat_set_keyboard(seat, kb);
    if ev.state == WL_KEYBOARD_KEY_STATE_RELEASED {
        if app.host.logo_tap.take() == Some((id, code))
            && (app.ui.overview.is_some()
                || (app.desks.current().tiling.layout == "floating"
                    && !app.ui.tv.enabled
                    && app.ui.help.is_none()))
        {
            if app.ui.overview.is_some() {
                app.overview_key(XKB_KEY_Escape);
            } else {
                let _ = app.execute(crate::config::Action::Overview);
            }
        }
        if app.repeat.is_some_and(|v| v.0 == code) {
            app.repeat = None
        }
        if matches!(
            code,
            KEY_OK | KEY_SELECT | KEY_ENTER | KEY_KPENTER | KEY_SPACE
        ) && app.hold_source(id)
        {
            let _ = app.hold_input(id, "up");
        }
        if app.host.consumed.remove(&(id, code)) {
            return;
        }
    } else {
        app.hide_tv_pointer();
        app.host.logo_tap = matches!(code, KEY_LEFTMETA | KEY_RIGHTMETA).then_some((id, code));
        let mods = wlr_keyboard_get_modifiers(kb)
            & (WLR_MODIFIER_LOGO | WLR_MODIFIER_CTRL | WLR_MODIFIER_SHIFT | WLR_MODIFIER_ALT);
        let mut keys = null();
        if xkb_keymap_key_get_syms_by_level((*kb).keymap, code + 8, 0, 0, &mut keys) > 0 {
            let sym = xkb_keysym_to_lower(*keys);
            let bind = app.cfg.binds.get(&(mods, sym)).cloned();
            if app.ui.overview.is_some() {
                app.host.consumed.insert((id, code));
                if let Some(
                    action @ (crate::config::Action::Overview | crate::config::Action::Workspaces),
                ) = bind
                {
                    let _ = app.execute(action);
                } else {
                    app.overview_key(xkb_state_key_get_one_sym((*kb).xkb_state, code + 8));
                }
                return;
            }
            if app.ui.help.is_some() {
                app.host.consumed.insert((id, code));
                if matches!(bind, Some(crate::config::Action::Help)) {
                    app.help_key(XKB_KEY_Escape);
                } else {
                    app.help_key(xkb_state_key_get_one_sym((*kb).xkb_state, code + 8));
                }
                return;
            }
            if app.password_key(xkb_state_key_get_one_sym((*kb).xkb_state, code + 8)) {
                app.host.consumed.insert((id, code));
                return;
            }
            if matches!(
                code,
                KEY_OK | KEY_SELECT | KEY_ENTER | KEY_KPENTER | KEY_SPACE
            ) && mods == 0
                && app.hold_target().is_some()
            {
                app.host.consumed.insert((id, code));
                let _ = app.hold_input(id, "down");
                return;
            }
            // Bluetooth HID remotes exposed as a regular libinput keyboard.
            if bind.is_none() {
                let remote = match code {
                    KEY_HOMEPAGE => Some("home"),
                    KEY_HOME if app.ui.tv.enabled => Some("home"),
                    KEY_MENU if app.ui.tv.enabled => Some("menu"),
                    KEY_BACK | KEY_ESC if app.ui.tv.enabled => Some("back"),
                    KEY_OK | KEY_SELECT if app.ui.tv.enabled => Some("ok"),
                    KEY_PLAYPAUSE | KEY_PLAY if app.ui.tv.enabled => Some("play"),
                    KEY_STOPCD if app.ui.tv.enabled => Some("stop"),
                    _ => None,
                };
                if let Some(key) = remote {
                    app.host.consumed.insert((id, code));
                    app.remote(key);
                    return;
                }
            }
            if (app.ui.tv.open || app.ui.tv.quick.is_some())
                && !matches!(
                    bind,
                    Some(
                        crate::config::Action::Tv
                            | crate::config::Action::TvKey(_)
                            | crate::config::Action::Help
                            | crate::config::Action::Exec(_)
                    )
                )
            {
                app.host.consumed.insert((id, code));
                if let Some(key) = match code {
                    KEY_UP => Some("up"),
                    KEY_DOWN => Some("down"),
                    KEY_RIGHT => Some("right"),
                    KEY_LEFT => Some("left"),
                    KEY_ENTER | KEY_KPENTER | KEY_OK | KEY_SPACE => Some("ok"),
                    KEY_ESC | KEY_BACK | KEY_BACKSPACE => Some("back"),
                    _ => None,
                } {
                    app.remote(key);
                }
                return;
            }
            if let Some(action) = bind {
                app.host.consumed.insert((id, code));
                if let Err(e) = app.execute(action) {
                    eprintln!("miniwm: {e}")
                }
                return;
            }
        }
        if let Some(term) = app.view_mut(app.focus).and_then(|v| v.terminal.as_mut()) {
            let sym = xkb_state_key_get_one_sym((*kb).xkb_state, code + 8);
            term.key(sym, mods);
            if xkb_keymap_key_repeats((*kb).keymap, code + 8) != 0 {
                app.repeat = Some((code, sym, mods, Instant::now() + Duration::from_millis(400)))
            }
            app.host.consumed.insert((id, code));
            return;
        }
    }
    wlr_seat_keyboard_notify_key(seat, ev.time_msec, code, ev.state);
}
pub struct Drag {
    pub id: usize,
    client: bool,
    edges: u32,
    x: i32,
    y: i32,
    r: crate::layout::Rect,
}
impl App {
    pub unsafe fn client_drag(&mut self, id: usize, serial: u32, edges: u32) {
        let Some(v) = self.view(id) else {
            return;
        };
        if wlr_seat_validate_pointer_grab_serial(self.host.seat, (*v.tile.xdg).surface, serial) {
            self.start_drag(id, edges, true);
        }
    }
    unsafe fn start_drag(&mut self, id: usize, edges: u32, client: bool) -> bool {
        if self.desks.current().tiling.layout != "floating" || self.full || self.focus != id {
            return false;
        }
        let p = self.host.cursor;
        let Some(v) = self.view_mut(id).filter(|v| v.window() && !v.maximized) else {
            return false;
        };
        let r = v.tile.current;
        self.drag = Some(Drag {
            id,
            client,
            edges,
            r,
            x: (*p).x as _,
            y: (*p).y as _,
        });
        true
    }
    unsafe fn drag_motion(&mut self) -> bool {
        let Some(d) = &self.drag else {
            return false;
        };
        let p = self.host.cursor;
        let (dx, dy) = ((*p).x as i32 - d.x, (*p).y as i32 - d.y);
        let mut r = d.r;
        if d.edges == 0 {
            r.x += dx;
            r.y += dy;
        } else {
            if d.edges & WLR_EDGE_LEFT != 0 {
                let a = dx.min(r.w - 160);
                r.x += a;
                r.w -= a;
            }
            if d.edges & WLR_EDGE_RIGHT != 0 {
                r.w += dx;
            }
            if d.edges & WLR_EDGE_TOP != 0 {
                let a = dy.min(r.h - 100);
                r.y += a;
                r.h -= a;
            }
            if d.edges & WLR_EDGE_BOTTOM != 0 {
                r.h += dy;
            }
        }
        let r = r.constrain(self.desks.current().work);
        if let Some(v) = self.view_mut(d.id) {
            v.floating = Some(r);
            self.arrange();
        } else {
            self.drag = None;
        }
        true
    }
    pub unsafe fn keyboard_enter(&mut self) {
        let seat = self.host.seat;
        let s = self
            .view(self.focus)
            .filter(|v| {
                !v.top.is_null()
                    && self.ui.help.is_none()
                    && self.ui.overview.is_none()
                    && !self.ui.tv.open
                    && self.ui.tv.quick.is_none()
            })
            .map(|v| (*v.tile.xdg).surface)
            .unwrap_or(null_mut());
        if s == (*seat).keyboard_state.focused_surface {
            return;
        }
        if s.is_null() {
            wlr_seat_keyboard_notify_clear_focus(seat);
            return;
        }
        let kb = wlr_seat_get_keyboard(seat);
        let mut mods = std::mem::zeroed();
        let mut pressed = vec![];
        if !kb.is_null() {
            mods = (*kb).modifiers;
            for &code in (*kb).keycodes.iter().take((*kb).num_keycodes) {
                if !self.host.consumed.contains(&(kb as usize, code)) {
                    pressed.push(code)
                }
            }
        }
        wlr_seat_keyboard_notify_enter(seat, s, pressed.as_ptr(), pressed.len(), &mods)
    }
    unsafe fn term_mouse(&mut self, id: usize, button: i32, down: bool) -> bool {
        let cur = self.host.cursor;
        if let Some(v) = self.view_mut(id) {
            if let Some(t) = &mut v.terminal {
                let r = v.tile.current.inset(v.tile.border);
                t.mouse((*cur).x as i32 - r.x, (*cur).y as i32 - r.y, button, down);
                return true;
            }
        }
        false
    }
    fn pad_mode(&self) -> PadMode {
        let tv = &self.ui.tv;
        if !tv.enabled || self.ui.help.is_some() || self.ui.overview.is_some() || self.in_tv_game()
        {
            return PadMode::Inactive;
        }
        if tv.open || tv.quick.is_some() {
            return PadMode::Menu;
        }
        self.view(self.focus)
            .filter(|v| v.window() && !v.top.is_null())
            .map(|v| app_pad_mode(&v.label()))
            .unwrap_or(PadMode::Inactive)
    }

    // Resolve focus and dispatch in one compositor event. The web remote and
    // Bluetooth keyboards never take this path.
    pub unsafe fn tv_pad(&mut self, key: &str) -> Result<String, String> {
        if self.in_tv_game() {
            // SDL and Steam receive the shared device directly, including Guide.
            // Only the separate long-press path may take the user home.
            return Ok("native\n".into());
        }
        let key = match key {
            "select" | "start" if self.ui.tv.dedicated => return Ok("inactive\n".into()),
            "select" => "exit",
            "start" => "home",
            "menu" => "menu",
            "ok" | "back" | "left" | "right" | "up" | "down" | "play" | "stop" => {
                if self.pad_mode() == PadMode::VacuumTube {
                    // VacuumTube already processes the shared controller, including
                    // both stick axes, the D-pad and A/B, via navigator.getGamepads.
                    return Ok("native\n".into());
                }
                if key == "ok" {
                    return self.hold_input(1, "down");
                }
                key
            }
            _ => return Err("unknown gamepad button".into()),
        };
        self.execute(crate::config::Action::TvKey(key.into()))
    }

    pub unsafe fn hide_tv_pointer(&mut self) {
        if self.ui.tv.dedicated {
            self.ui.tv.last_motion = None;
            self.ui.tv.pointer_view = None;
            wlr_cursor_unset_image(self.host.cursor);
        }
    }
    unsafe fn pointer_moved(&mut self) {
        if self.pad_mode() == PadMode::VacuumTube {
            self.hide_tv_pointer();
            return;
        }
        let t = &mut self.ui.tv;
        if !t.dedicated || t.open || t.quick.is_some() {
            return;
        }
        if t.last_motion.is_none() {
            wlr_cursor_set_xcursor(self.host.cursor, self.host.theme, c"left_ptr".as_ptr());
        }
        t.last_motion = Some((Instant::now(), self.focus));
    }
    pub unsafe fn expire_pointer(&mut self) {
        let Some((when, id)) = self.ui.tv.last_motion else {
            return;
        };
        if id != self.focus {
            self.hide_tv_pointer();
        } else if when.elapsed() >= Duration::from_secs(3) {
            if self.pad_mode() == PadMode::Zen {
                // Idle hides the image, but A still clicks at the saved position.
                self.ui.tv.last_motion = None;
                wlr_cursor_unset_image(self.host.cursor);
            } else {
                self.hide_tv_pointer();
            }
        }
    }
    // Local gamepad events use the compositor seat, with no global uinput
    // device and no effect on a different seat or desktop.
    pub unsafe fn tv_pointer(&mut self, command: &str) -> Result<String, String> {
        let mode = self.pad_mode();
        let active = matches!(mode, PadMode::Pointer | PadMode::Zen);
        if command.starts_with("move ")
            && ((mode == PadMode::Menu && self.ui.tv.dedicated) || mode == PadMode::VacuumTube)
        {
            // The same directional path handles stick and D-pad. Exclusive
            // readers send arrows, shared ones defer to the native client.
            return Ok("menu\n".into());
        }
        if command == "accept" && (!active || self.ui.tv.pointer_view != Some(self.focus)) {
            return self.execute(crate::config::Action::TvKey("ok".into()));
        }
        if !active {
            return Ok("inactive\n".into());
        }
        let mut ts = std::mem::zeroed();
        clock_gettime(CLOCK_MONOTONIC as _, &mut ts);
        let now = (ts.tv_sec * 1000 + ts.tv_nsec / 1000000) as u32;
        let seat = self.host.seat;
        match command {
            "accept" | "click" => {
                if mode == PadMode::Zen {
                    self.pointer_moved();
                }
                if self.pointer(now) != self.focus
                    || (*seat).pointer_state.focused_surface.is_null()
                {
                    return Ok("inactive\n".into());
                }
                for state in [
                    WL_POINTER_BUTTON_STATE_PRESSED,
                    WL_POINTER_BUTTON_STATE_RELEASED,
                ] {
                    wlr_seat_pointer_notify_button(seat, now, 272, state);
                    wlr_seat_pointer_notify_frame(seat);
                }
            }
            _ => {
                let (dx, dy) = command
                    .strip_prefix("move ")
                    .and_then(|v| v.split_once(' '))
                    .ok_or("expected move X Y")?;
                let delta = |v: &str| {
                    v.parse::<f64>()
                        .ok()
                        .filter(|n| n.is_finite() && n.abs() <= 96.)
                        .ok_or("invalid cursor delta")
                };
                let (dx, dy) = (delta(dx)?, delta(dy)?);
                let Some(output) = self.host.outputs.get(self.desks.output - 1) else {
                    return Ok("inactive\n".into());
                };
                let r = output.rect;
                if r.w <= 0 || r.h <= 0 {
                    return Ok("inactive\n".into());
                }
                let c = self.host.cursor;
                let x = ((*c).x + dx).clamp(r.x as f64, (r.x + r.w - 1) as f64);
                let y = ((*c).y + dy).clamp(r.y as f64, (r.y + r.h - 1) as f64);
                wlr_cursor_warp_closest(c, null_mut(), x, y);
                self.pointer_moved();
                self.ui.tv.pointer_view = Some(self.focus);
                self.pointer(now);
                wlr_seat_pointer_notify_frame(seat);
            }
        }
        Ok("ok\n".into())
    }
    pub unsafe fn pointer(&mut self, time: u32) -> usize {
        let h = &self.host;
        let cur = h.cursor;
        let (mut x, mut y) = (0., 0.);
        let mut node =
            wlr_scene_node_at(&mut (*h.windows).node, (*cur).x, (*cur).y, &mut x, &mut y);
        let mut surface = null_mut();
        if !node.is_null() && (*node).type_ == WLR_SCENE_NODE_BUFFER {
            let ss = wlr_scene_surface_try_from_buffer(wlr_scene_buffer_from_node(node));
            if !ss.is_null() {
                surface = (*ss).surface
            }
        }
        if self.ui.help.is_some()
            || self.ui.overview.is_some()
            || self.ui.tv.open
            || self.ui.tv.quick.is_some()
        {
            surface = null_mut();
        }
        if !surface.is_null() {
            if !self.ui.tv.cursor_hidden() && (*h.seat).pointer_state.focused_surface.is_null() {
                wlr_cursor_set_xcursor(cur, h.theme, c"left_ptr".as_ptr());
            }
            wlr_seat_pointer_notify_enter(h.seat, surface, x, y);
            if time != 0 {
                wlr_seat_pointer_notify_motion(h.seat, time, x, y)
            }
        } else {
            wlr_seat_pointer_notify_clear_focus(h.seat);
            if self.ui.tv.cursor_hidden() {
                wlr_cursor_unset_image(cur)
            } else {
                wlr_cursor_set_xcursor(cur, h.theme, c"left_ptr".as_ptr());
            }
        }
        if self.ui.tv.cursor_hidden() {
            wlr_cursor_unset_image(cur)
        }
        while !node.is_null() && !(*node).parent.is_null() && (*node).parent != h.windows {
            node = &mut (*(*node).parent).node
        }
        let id = if node.is_null() {
            0
        } else {
            (*node).data as usize
        };
        if time != 0
            && self.ui.help.is_none()
            && self.ui.overview.is_none()
            && !self.ui.tv.open
            && self.ui.tv.quick.is_none()
        {
            self.term_mouse(id, 0, false);
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::{env, fs, os::unix::fs::PermissionsExt};

    unsafe fn press(kb: *mut wlr_keyboard, code: u32, state: u32) {
        let mut ev = wlr_keyboard_key_event {
            time_msec: 1,
            keycode: code,
            update_state: true,
            state,
        };
        wlr_keyboard_notify_key(kb, &mut ev);
    }
    #[test]
    fn virtual_devices_split_click_and_type() {
        unsafe {
            let dir = env::temp_dir().join(format!("miniwm-input-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
            env::set_var("XDG_RUNTIME_DIR", &dir);
            env::set_var("WLR_BACKENDS", "headless");
            env::set_var("WLR_RENDERER", "pixman");
            env::set_var("WLR_HEADLESS_OUTPUTS", "1");
            env::set_var("XKB_DEFAULT_LAYOUT", "us,ru");
            let cfg=Config::parse("animation 0\nbind Super+slash help\nbind Super+v split right\nbind Super+s split down\nbind Super+j join\nbind Super+Return terminal read text; echo \"$text\" > \"$XDG_RUNTIME_DIR/result\"").unwrap();
            let a = Box::into_raw(Box::new(App::new(cfg)));
            (*a).host.attach(a, false);
            let backend = (*a).host.backend;
            assert!(wlr_backend_start(backend));
            let mut kb = std::mem::zeroed();
            let imp = wlr_keyboard_impl {
                name: c"test".as_ptr(),
                led_update: None,
            };
            wlr_keyboard_init(&mut kb, &imp, c"test".as_ptr());
            wl_signal_emit_mutable(
                &mut (*backend).events.new_input,
                (&mut kb.base as *mut wlr_input_device).cast(),
            );
            assert_eq!(wlr_seat_get_keyboard((*a).host.seat), &raw mut kb);
            wlr_keyboard_notify_modifiers(&mut kb, 0, 0, 0, 1);
            press(&mut kb, KEY_LEFTMETA, 1);
            for code in [KEY_V, KEY_S, KEY_J] {
                press(&mut kb, code, 1);
                press(&mut kb, code, 0);
            }
            assert_eq!((*a).active(), 1);
            assert_eq!((*a).focus, 0);
            assert!((*a).views.is_empty());
            let mut pointer = std::mem::zeroed();
            let pi = wlr_pointer_impl {
                name: c"test".as_ptr(),
            };
            wlr_pointer_init(&mut pointer, &pi, c"test".as_ptr());
            wl_signal_emit_mutable(
                &mut (*backend).events.new_input,
                (&mut pointer.base as *mut wlr_input_device).cast(),
            );
            wlr_cursor_warp((*a).host.cursor, null_mut(), 100., 100.);
            let mut button = wlr_pointer_button_event {
                pointer: &mut pointer,
                time_msec: 2,
                button: 272,
                state: WL_POINTER_BUTTON_STATE_PRESSED,
            };
            wl_signal_emit_mutable(
                &mut pointer.events.button,
                (&mut button as *mut wlr_pointer_button_event).cast(),
            );
            assert_eq!((*a).active(), 0);
            let mut begin = wlr_pointer_swipe_begin_event {
                pointer: &mut pointer,
                time_msec: 3,
                fingers: 3,
            };
            let mut motion = wlr_pointer_swipe_update_event {
                pointer: &mut pointer,
                time_msec: 4,
                fingers: 3,
                dx: 1.,
                dy: 120.,
            };
            let mut end = wlr_pointer_swipe_end_event {
                pointer: &mut pointer,
                time_msec: 5,
                cancelled: true,
            };
            for cancel in [true, false] {
                end.cancelled = cancel;
                wl_signal_emit_mutable(&mut pointer.events.swipe_begin, (&raw mut begin).cast());
                wl_signal_emit_mutable(&mut pointer.events.swipe_update, (&raw mut motion).cast());
                wl_signal_emit_mutable(&mut pointer.events.swipe_end, (&raw mut end).cast());
                assert_eq!((*a).active(), if cancel { 0 } else { 3 });
            }
            press(&mut kb, KEY_ENTER, 1);
            press(&mut kb, KEY_ENTER, 0);
            press(&mut kb, KEY_LEFTMETA, 0);
            wlr_keyboard_notify_modifiers(&mut kb, 0, 0, 0, 0);
            press(&mut kb, KEY_LEFTMETA, 1);
            press(&mut kb, KEY_SLASH, 1);
            press(&mut kb, KEY_SLASH, 0);
            press(&mut kb, KEY_LEFTMETA, 0);
            for k in [KEY_S, KEY_P, KEY_L, KEY_I, KEY_T, KEY_X, KEY_BACKSPACE] {
                press(&mut kb, k, 1);
                press(&mut kb, k, 0);
            }
            assert_eq!((*a).ui.help.as_ref().unwrap().query, "split");
            assert_eq!((*a).help_rows().len(), 2);
            press(&mut kb, KEY_ESC, 1);
            press(&mut kb, KEY_ESC, 0);
            assert!((*a).ui.help.is_none());
            for code in [KEY_O, KEY_K, KEY_ENTER] {
                press(&mut kb, code, 1);
                press(&mut kb, code, 0);
            }
            for _ in 0..100 {
                (*a).update();
                // The shell creates the file before echo writes the line.
                if fs::read_to_string(dir.join("result")).is_ok_and(|s| s.ends_with('\n')) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(fs::read_to_string(dir.join("result")).unwrap(), "ok\n");
            for k in [KEY_HOMEPAGE, KEY_RIGHT] {
                press(&mut kb, k, 1);
                press(&mut kb, k, 0);
            }
            assert!((*a).ui.tv.open);
            assert_eq!((*a).ui.tv.cursor, 1);
            press(&mut kb, KEY_BACK, 1);
            press(&mut kb, KEY_BACK, 0);
            assert!(!(*a).ui.tv.enabled);
            use crate::config::Action;
            (*a).execute(Action::Layout("floating".into())).unwrap();
            (*a).execute(Action::parse("terminal").unwrap()).unwrap();
            (*a).execute(Action::Place(50, 60, 500, 300)).unwrap();
            let rect = || (*a).view((*a).focus).unwrap().tile.current;
            wlr_cursor_warp((*a).host.cursor, null_mut(), 170., 110.);
            for code in [272, 273] {
                press(&mut kb, KEY_LEFTMETA, 1);
                button.button = code;
                button.state = WL_POINTER_BUTTON_STATE_PRESSED;
                wl_signal_emit_mutable(&mut pointer.events.button, (&raw mut button).cast());
                assert!((*a).drag.is_some());
                let mut ev = wlr_pointer_motion_event {
                    pointer: &mut pointer,
                    time_msec: 22,
                    delta_x: 50.,
                    delta_y: 30.,
                    ..std::mem::zeroed()
                };
                wl_signal_emit_mutable(&mut pointer.events.motion, (&raw mut ev).cast());
                button.state = WL_POINTER_BUTTON_STATE_RELEASED;
                wl_signal_emit_mutable(&mut pointer.events.button, (&raw mut button).cast());
                press(&mut kb, KEY_LEFTMETA, 0);
                assert!((*a).ui.overview.is_none());
            }
            assert_eq!(rect(), crate::layout::Rect::new(100, 90, 550, 330));
            for k in [KEY_LEFTMETA, KEY_T, KEY_E, KEY_R, KEY_M] {
                press(&mut kb, k, 1);
                press(&mut kb, k, 0);
            }
            assert_eq!((*a).ui.overview.as_ref().unwrap().query, "term");
            press(&mut kb, KEY_ENTER, 1);
            press(&mut kb, KEY_ENTER, 0);
            assert!((*a).ui.overview.is_none());
            (*a).execute(Action::Workspaces).unwrap();
            for k in [KEY_RIGHT, KEY_DOWN, KEY_ENTER] {
                press(&mut kb, k, 1);
                press(&mut kb, k, 0);
            }
            assert_eq!((*a).desks.key().1, 5);
            (*a).execute(Action::Workspaces).unwrap();
            wlr_cursor_warp((*a).host.cursor, null_mut(), 110., 100.);
            button.state = WL_POINTER_BUTTON_STATE_PRESSED;
            wl_signal_emit_mutable(&mut pointer.events.button, (&raw mut button).cast());
            assert_eq!((*a).desks.key().1, 1);
            wlr_keyboard_finish(&mut kb);
            wlr_pointer_finish(&mut pointer);
            (*a).running = false;
            wl_display_destroy_clients((*a).host.display);
            let mut app = Box::from_raw(a);
            app.views.clear();
            app.host.finish();
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
