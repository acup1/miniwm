//! wlroots objects and callbacks stay on the display thread. The boxed App
//! and listener addresses are stable until all signals are disconnected.
use crate::{config::Config, layout::Rect, native::*, scene::*, wm::App};
use std::{
    collections::HashSet,
    ffi::{c_void, CStr},
    ptr::null_mut,
};

type Handler = unsafe fn(&mut App, usize, *mut c_void);
#[repr(C)]
struct Link {
    listener: wl_listener,
    owner: *mut App,
    tag: usize,
    handler: Handler,
}
unsafe extern "C" fn dispatch(l: *mut wl_listener, data: *mut c_void) {
    let h = l.cast::<Link>();
    let (owner, tag, f) = ((*h).owner, (*h).tag, (*h).handler);
    f(&mut *owner, tag, data);
}
impl Drop for Link {
    fn drop(&mut self) {
        unsafe { wl_list_remove(&mut self.listener.link) }
    }
}

pub struct Output {
    pub name: String,
    output: *mut wlr_output,
    scene_output: *mut wlr_scene_output,
    pub rect: Rect,
}
pub struct Host {
    pub display: *mut wl_display,
    pub event_loop: *mut wl_event_loop,
    pub backend: *mut wlr_backend,
    renderer: *mut wlr_renderer,
    allocator: *mut wlr_allocator,
    scene: *mut wlr_scene,
    layout: *mut wlr_output_layout,
    scene_layout: *mut wlr_scene_output_layout,
    pub outputs: Vec<Output>,
    pub windows: Layer,
    pub overlay: Layer,
    pub bg: *mut wlr_scene_rect,
    pub corners: Corners,
    pub seat: *mut wlr_seat,
    pub cursor: *mut wlr_cursor,
    pub theme: *mut wlr_xcursor_manager,
    pub keyboards: Vec<*mut wlr_keyboard>,
    pub remote: Box<wlr_keyboard>,
    pub remote_impl: Box<wlr_keyboard_impl>,
    pub logo_tap: Option<(usize, u32)>,
    pub consumed: HashSet<(usize, u32)>,
    pub swipe: Option<(f64, f64)>,
    shell: *mut wlr_xdg_shell,
    owner: *mut App,
    links: Vec<Box<Link>>,
    sources: Vec<*mut wl_event_source>,
}
unsafe fn must<T>(p: *mut T, what: &str) -> *mut T {
    assert!(!p.is_null(), "cannot initialize {what}");
    p
}

impl Host {
    pub unsafe fn new(cfg: &Config) -> Self {
        wlr_log_init(WLR_ERROR, None);
        let display = must(wl_display_create(), "display");
        let event_loop = wl_display_get_event_loop(display);
        let backend = must(
            wlr_backend_autocreate(event_loop, null_mut()),
            "wlroots backend",
        );
        let renderer = must(wlr_renderer_autocreate(backend), "renderer");
        assert!(wlr_renderer_init_wl_display(renderer, display));
        let allocator = must(wlr_allocator_autocreate(backend, renderer), "allocator");
        wlr_compositor_create(display, 5, renderer);
        wlr_subcompositor_create(display);
        wlr_viewporter_create(display);
        wlr_data_device_manager_create(display);
        wlr_primary_selection_v1_device_manager_create(display);
        let layout = wlr_output_layout_create(display);
        wlr_xdg_output_manager_v1_create(display, layout);
        let scene = wlr_scene_create();
        let scene_layout = wlr_scene_attach_output_layout(scene, layout);
        let bg = wlr_scene_rect_create(&mut (*scene).tree, 1, 1, rgba(cfg.background).as_ptr());
        let windows = wlr_scene_tree_create(&mut (*scene).tree);
        let overlay = wlr_scene_tree_create(&mut (*scene).tree);
        let corners = Corners::new(&mut (*scene).tree);
        let seat = wlr_seat_create(display, c"seat0".as_ptr());
        let cursor = wlr_cursor_create();
        wlr_cursor_attach_output_layout(cursor, layout);
        let theme = wlr_xcursor_manager_create(std::ptr::null(), 24);
        wlr_xcursor_manager_load(theme, 1.);
        let shell = wlr_xdg_shell_create(display, 5);
        Self {
            display,
            event_loop,
            backend,
            renderer,
            allocator,
            scene,
            layout,
            scene_layout,
            outputs: vec![],
            windows,
            overlay,
            bg,
            corners,
            seat,
            cursor,
            theme,
            keyboards: vec![],
            remote: Box::new(std::mem::zeroed()),
            remote_impl: Box::new(wlr_keyboard_impl {
                name: c"miniWM remote".as_ptr(),
                led_update: None,
            }),
            logo_tap: None,
            consumed: HashSet::new(),
            swipe: None,
            shell,
            owner: null_mut(),
            links: vec![],
            sources: vec![],
        }
    }
    pub unsafe fn watch(&mut self, signal: *mut wl_signal, tag: usize, handler: Handler) {
        let mut link = Box::new(Link {
            listener: wl_listener {
                link: std::mem::zeroed(),
                notify: Some(dispatch),
            },
            owner: self.owner,
            tag,
            handler,
        });
        wl_list_insert((*signal).listener_list.prev, &mut link.listener.link);
        self.links.push(link);
    }
    pub fn unwatch(&mut self, tag: usize) {
        self.links.retain(|l| l.tag != tag)
    }
    pub unsafe fn attach(&mut self, owner: *mut App, capture: bool) -> String {
        self.owner = owner;
        let (backend, shell) = (self.backend, self.shell);
        if capture {
            wlr_screencopy_manager_v1_create(self.display);
        }
        self.watch(&raw mut (*backend).events.new_output, 0, new_output);
        self.watch(&raw mut (*shell).events.new_toplevel, 0, new_view);
        self.watch(&raw mut (*shell).events.new_popup, 0, new_popup);
        self.input_init();
        for sig in [SIGINT, SIGTERM, SIGHUP] {
            self.sources.push(wl_event_loop_add_signal(
                self.event_loop,
                sig as i32,
                Some(on_signal),
                owner.cast(),
            ))
        }
        let name = must(
            wl_display_add_socket_auto(self.display).cast_mut(),
            "Wayland socket",
        );
        let socket = CStr::from_ptr(name).to_str().unwrap().to_owned();
        std::env::set_var("WAYLAND_DISPLAY", &socket);
        std::env::remove_var("DISPLAY");
        std::env::set_var("XDG_SESSION_TYPE", "wayland");
        if let Ok(path) = std::env::current_exe() {
            std::env::set_var("MINIWM_BIN", path);
        }
        socket
    }
    // Wake the Wayland loop as soon as the control socket is readable.
    // The main loop drains it after dispatch, outside wlroots callbacks.
    pub unsafe fn watch_control(&mut self, fd: i32) -> Result<(), String> {
        unsafe extern "C" fn wake(_: i32, _: u32, _: *mut c_void) -> i32 {
            0
        }
        let src = wl_event_loop_add_fd(
            self.event_loop,
            fd,
            WL_EVENT_READABLE,
            Some(wake),
            null_mut(),
        );
        if src.is_null() {
            return Err("cannot watch control socket".into());
        }
        self.sources.push(src);
        Ok(())
    }
    pub unsafe fn finish(&mut self) {
        self.links.clear();
        for source in self.sources.drain(..) {
            if !source.is_null() {
                wl_event_source_remove(source);
            }
        }
        wlr_keyboard_finish(&mut *self.remote);
        wlr_backend_destroy(self.backend);
        wlr_scene_node_destroy(&mut (*self.scene).tree.node);
        wlr_cursor_destroy(self.cursor);
        wlr_xcursor_manager_destroy(self.theme);
        wlr_output_layout_destroy(self.layout);
        wlr_allocator_destroy(self.allocator);
        wlr_renderer_destroy(self.renderer);
        wl_display_destroy(self.display);
    }
}
unsafe extern "C" fn on_signal(sig: i32, p: *mut c_void) -> i32 {
    let app = &mut *p.cast::<App>();
    if sig == SIGHUP as i32 {
        app.reload = true
    } else {
        app.running = false
    }
    0
}

unsafe fn resize(app: &mut App) {
    app.screen = Rect::default();
    for o in &mut app.host.outputs {
        let r = &mut o.rect;
        r.x = app.screen.w;
        wlr_output_effective_resolution(o.output, &mut r.w, &mut r.h);
        app.screen.w += r.w;
        app.screen.h = app.screen.h.max(r.h);
        wlr_output_layout_add(app.host.layout, o.output, r.x, r.y);
    }
    wlr_scene_rect_set_size(app.host.bg, app.screen.w, app.screen.h);
    app.arrange();
}
unsafe fn new_output(app: &mut App, _: usize, p: *mut c_void) {
    let out = p.cast::<wlr_output>();
    let h = &mut app.host;
    if h.outputs.len() >= 64 || !wlr_output_init_render(out, h.allocator, h.renderer) {
        return;
    }
    let mut state = std::mem::zeroed();
    wlr_output_state_init(&mut state);
    wlr_output_state_set_enabled(&mut state, true);
    let mode = wlr_output_preferred_mode(out);
    if !mode.is_null() {
        wlr_output_state_set_mode(&mut state, mode)
    }
    let ok = wlr_output_commit_state(out, &state);
    wlr_output_state_finish(&mut state);
    if !ok {
        eprintln!("cannot enable output");
        return;
    }
    let lo = wlr_output_layout_add(h.layout, out, app.screen.w, 0);
    let scene_output = wlr_scene_output_create(h.scene, out);
    wlr_scene_output_layout_add_output(h.scene_layout, lo, scene_output);
    let name = CStr::from_ptr((*out).name).to_string_lossy().into_owned();
    h.outputs.push(Output {
        output: out,
        scene_output,
        name,
        rect: Rect::default(),
    });
    app.desks.add_output(h.outputs.len());
    let tag = p as usize;
    h.watch(&mut (*out).events.frame, tag, |app, id, _| {
        let Some(o) = app.host.outputs.iter().find(|o| o.output as usize == id) else {
            return;
        };
        let mut now = std::mem::zeroed();
        if wlr_scene_output_commit(o.scene_output, null_mut()) {
            clock_gettime(CLOCK_MONOTONIC as _, &mut now);
            wlr_scene_output_send_frame_done(o.scene_output, &mut now);
        }
    });
    h.watch(&mut (*out).events.request_state, tag, |app, _, p| {
        let e = &*p.cast::<wlr_output_event_request_state>();
        if wlr_output_commit_state(e.output, e.state) {
            resize(app)
        }
    });
    h.watch(&mut (*out).events.destroy, tag, |app, id, _| {
        app.host.unwatch(id);
        app.exit_tv();
        if let Some(i) = app
            .host
            .outputs
            .iter()
            .position(|o| o.output as usize == id)
        {
            app.host.outputs.remove(i);
            app.desks.remove_output(i + 1);
            app.select(0);
            resize(app);
        }
    });
    resize(app)
}

unsafe fn new_view(app: &mut App, _: usize, p: *mut c_void) {
    let top = p.cast::<wlr_xdg_toplevel>();
    let id = app.add(top, app.active());
    let surface = (*(*top).base).surface;
    let h = &mut app.host;
    h.watch(&mut (*surface).events.map, id, |app, id, _| {
        let slot = app.active();
        let game = app.game_window(id);
        let v = app.view_mut(id).unwrap();
        v.game = game;
        v.mapped = true;
        v.slot = slot;
        let full = (*v.top).requested.fullscreen;
        v.maximized = (*v.top).requested.maximized;
        let pid = v.pid;
        if app
            .ui
            .tv
            .switching
            .take()
            .is_some_and(|(owner, start)| owner == pid && start.elapsed().as_secs() < 60)
        {
            app.ui.tv.open = false;
        }
        if app
            .ui
            .tv
            .launching
            .take()
            .is_some_and(|t| t.elapsed().as_secs() < 60)
        {
            app.ui.tv.open = false;
        }
        app.select(id);
        app.full = full;
        app.arrange();
    });
    h.watch(&mut (*surface).events.unmap, id, |app, id, _| {
        let v = app.view_mut(id).unwrap();
        v.mapped = false;
        v.tile.hide();
        app.tv_unmap(id);
        app.arrange();
    });
    h.watch(&mut (*surface).events.commit, id, |app, id, _| {
        let v = app.view(id).unwrap();
        let top = v.top;
        if (*(*top).base).initial_commit {
            wlr_xdg_toplevel_set_wm_capabilities(top, WLR_XDG_TOPLEVEL_WM_CAPABILITIES_FULLSCREEN);
            wlr_xdg_toplevel_set_tiled(
                top,
                WLR_EDGE_TOP | WLR_EDGE_RIGHT | WLR_EDGE_LEFT | WLR_EDGE_BOTTOM,
            );
            let output = app.host.outputs.get(app.desks.output - 1);
            if let Some(output) = output.filter(|_| app.game_window(id)) {
                wlr_xdg_toplevel_set_fullscreen(top, true);
                wlr_xdg_toplevel_set_size(top, output.rect.w, output.rect.h);
            } else {
                wlr_xdg_toplevel_set_size(top, 0, 0);
            }
        } else {
            v.tile.clip()
        }
    });
    h.watch(&mut (*top).events.destroy, id, |app, id, _| {
        app.host.unwatch(id);
        app.forget(id)
    });
    h.watch(&mut (*top).events.request_move, id, |app, id, p| {
        let e = &*p.cast::<wlr_xdg_toplevel_move_event>();
        app.client_drag(id, e.serial, 0);
    });
    h.watch(&mut (*top).events.request_resize, id, |app, id, p| {
        let e = &*p.cast::<wlr_xdg_toplevel_resize_event>();
        app.client_drag(id, e.serial, e.edges);
    });
    h.watch(&mut (*top).events.request_maximize, id, |app, id, _| {
        let base = app.view(id).unwrap().tile.xdg;
        if (*base).initialized {
            if app.focus == id && app.desks.current().tiling.layout == "floating" {
                let v = app.view_mut(id).unwrap();
                v.maximized = (*v.top).requested.maximized;
                app.arrange();
            }
            wlr_xdg_surface_schedule_configure(base);
        }
    });
    h.watch(&mut (*top).events.request_fullscreen, id, |app, id, _| {
        let v = app.view(id).unwrap();
        let base = v.tile.xdg;
        if (*base).initialized {
            let full = (*v.top).requested.fullscreen;
            if v.tile.visible && (app.focus == id || full) {
                app.select(id);
                app.full = full;
                app.arrange()
            }
            wlr_xdg_surface_schedule_configure(base);
        }
    });
}
unsafe fn new_popup(app: &mut App, _: usize, p: *mut c_void) {
    let popup = p.cast::<wlr_xdg_popup>();
    if (*popup).parent.is_null() {
        wlr_xdg_popup_destroy(popup);
        return;
    }
    let parent = wlr_xdg_surface_try_from_wlr_surface((*popup).parent);
    if parent.is_null() || (*parent).data.is_null() {
        wlr_xdg_popup_destroy(popup);
        return;
    }
    let base = (*popup).base;
    (*base).data = wlr_scene_xdg_surface_create((*parent).data.cast(), base).cast();
    let tag = p as usize;
    app.host
        .watch(&mut (*popup).events.destroy, tag, |app, id, _| {
            app.host.unwatch(id)
        });
    app.host
        .watch(&mut (*(*base).surface).events.commit, tag, |app, id, _| {
            let p = id as *mut wlr_xdg_popup;
            if !(*(*p).base).initial_commit {
                return;
            }
            let mut root = wlr_xdg_surface_try_from_wlr_surface((*p).parent);
            while !root.is_null() && (*root).role == WLR_XDG_SURFACE_ROLE_POPUP {
                let popup = (*root).__bindgen_anon_1.popup;
                if popup.is_null() || (*popup).parent.is_null() {
                    break;
                }
                root = wlr_xdg_surface_try_from_wlr_surface((*popup).parent);
            }
            if !root.is_null() && !(*root).data.is_null() {
                let (mut x, mut y) = (0, 0);
                let origin = (*root).data.cast::<wlr_scene_tree>();
                if wlr_scene_node_coords(&mut (*origin).node, &mut x, &mut y) {
                    let r = app.bounds_at(x, y);
                    let bounds = wlr_box {
                        x: r.x - x,
                        y: r.y - y,
                        width: r.w,
                        height: r.h,
                    };
                    wlr_xdg_popup_unconstrain_from_box(p, &bounds);
                }
            }
            wlr_xdg_surface_schedule_configure((*p).base);
        });
}

// Sample the scene underneath a modal once. Keep the readback in memory and
// release the temporary frame without committing it to the physical output.
impl Host {
    pub unsafe fn backdrop(&self, index: usize) -> Option<(i32, i32, Vec<u32>)> {
        let out = self.outputs.get(index)?;
        let mut state = std::mem::zeroed();
        wlr_output_state_init(&mut state);
        let mut result = None;
        if wlr_scene_output_build_state(out.scene_output, &mut state, null_mut())
            && !state.buffer.is_null()
        {
            let texture = wlr_texture_from_buffer(self.renderer, state.buffer);
            if !texture.is_null() {
                let (w, h) = ((*texture).width, (*texture).height);
                if w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 4096 * 2304 {
                    let mut pixels = vec![0u32; (w * h) as usize];
                    let mut opts: wlr_texture_read_pixels_options = std::mem::zeroed();
                    opts.format = PIXEL_FORMAT;
                    opts.stride = w * 4;
                    opts.data = pixels.as_mut_ptr().cast();
                    if wlr_texture_read_pixels(texture, &opts) {
                        result = Some((w as i32, h as i32, pixels));
                    }
                }
                wlr_texture_destroy(texture);
            }
        }
        wlr_output_state_finish(&mut state);
        result
    }
}
