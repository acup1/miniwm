//! Scene resources live on the Wayland thread. Uploaded pixel strips stay
//! immutable until wlroots releases its last reference (also with pixman).
use crate::{config::Config, layout::Rect, native::*};
use std::{ffi::c_void, ptr::null_mut, time::Instant};

#[repr(C)]
struct Pixels {
    base: wlr_buffer,
    pixels: Vec<u32>,
}
unsafe extern "C" fn destroy(buffer: *mut wlr_buffer) {
    drop(Box::from_raw(buffer.cast::<Pixels>()));
}
unsafe extern "C" fn access(
    buffer: *mut wlr_buffer,
    flags: u32,
    data: *mut *mut c_void,
    fmt: *mut u32,
    stride: *mut usize,
) -> bool {
    if flags & WLR_BUFFER_DATA_PTR_ACCESS_WRITE != 0 {
        return false;
    }
    *fmt = PIXEL_FORMAT;
    *stride = (*buffer).width as usize * 4;
    *data = (*buffer.cast::<Pixels>()).pixels.as_mut_ptr().cast();
    true
}
unsafe extern "C" fn end(_: *mut wlr_buffer) {}
static BUFFER: wlr_buffer_impl = wlr_buffer_impl {
    destroy: Some(destroy),
    get_dmabuf: None,
    get_shm: None,
    begin_data_ptr_access: Some(access),
    end_data_ptr_access: Some(end),
};

pub type Layer = *mut wlr_scene_tree;
pub type Sprite = *mut wlr_scene_buffer;
pub unsafe fn sprite(parent: Layer) -> Sprite {
    wlr_scene_buffer_create(parent, null_mut())
}
pub unsafe fn upload(s: Sprite, w: i32, h: i32, pixels: Vec<u32>) {
    assert!(w > 0 && h > 0 && pixels.len() == w as usize * h as usize);
    let b = Box::into_raw(Box::new(Pixels {
        base: std::mem::zeroed(),
        pixels,
    }))
    .cast();
    wlr_buffer_init(b, &BUFFER, w, h);
    wlr_scene_buffer_set_buffer(s, b);
    wlr_buffer_drop(b);
}
pub unsafe fn position(s: Sprite, r: Rect) {
    wlr_scene_node_set_position(&mut (*s).node, r.x, r.y);
    wlr_scene_buffer_set_dest_size(s, r.w, r.h);
}
pub fn rgba(rgb: u32) -> [f32; 4] {
    [
        ((rgb >> 16) & 255) as f32 / 255.,
        ((rgb >> 8) & 255) as f32 / 255.,
        (rgb & 255) as f32 / 255.,
        1.,
    ]
}
pub fn premul(rgb: u32, a: u32) -> u32 {
    let channel = |s: u32| (((rgb >> s) & 255) * a + 127) / 255;
    (a << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

pub struct Corners {
    nodes: [Sprite; 4],
    key: Option<(i32, u32)>,
}
impl Corners {
    pub unsafe fn new(parent: Layer) -> Self {
        Self {
            nodes: std::array::from_fn(|_| sprite(parent)),
            key: None,
        }
    }
    pub unsafe fn set(&mut self, w: i32, h: i32, r: i32, color: u32) {
        let r = r.min(w / 2).min(h / 2).max(0);
        let key = Some((r, color));
        for (i, &node) in self.nodes.iter().enumerate() {
            let right = i & 1 != 0;
            let bottom = i & 2 != 0;
            wlr_scene_node_set_enabled(&mut (*node).node, r > 0);
            if r == 0 {
                continue;
            }
            if self.key != key {
                let mut pixels = Vec::with_capacity((r * r) as usize);
                for y in 0..r {
                    for x in 0..r {
                        let dx = (if right { x } else { r - 1 - x }) as f32 + 0.5;
                        let dy = (if bottom { y } else { r - 1 - y }) as f32 + 0.5;
                        let alpha = (dx.hypot(dy) - r as f32 + 0.5).clamp(0., 1.);
                        pixels.push(premul(color, (alpha * 255.).round() as u32));
                    }
                }
                upload(node, r, r, pixels);
            }
            position(
                node,
                Rect::new(
                    if right { w - r } else { 0 },
                    if bottom { h - r } else { 0 },
                    r,
                    r,
                ),
            );
        }
        self.key = key;
    }
}

unsafe extern "C" fn opacity(b: Sprite, _: i32, _: i32, p: *mut c_void) {
    wlr_scene_buffer_set_opacity(b, *p.cast::<f32>());
}
pub struct Tile {
    pub root: Layer,
    pub origin: Layer,
    pub content: Layer,
    pub xdg: *mut wlr_xdg_surface,
    frame: *mut wlr_scene_rect,
    backdrop: *mut wlr_scene_rect,
    corners: Corners,
    pub target: Rect,
    pub current: Rect,
    pub visible: bool,
    from: Rect,
    start: Instant,
    pub moving: bool,
    fade: bool,
    pub border: i32,
}
impl Tile {
    pub unsafe fn new(parent: Layer, xdg: *mut wlr_xdg_surface) -> Self {
        let root = wlr_scene_tree_create(parent);
        wlr_scene_node_set_enabled(&mut (*root).node, false);
        let frame = wlr_scene_rect_create(root, 1, 1, rgba(0).as_ptr());
        let backdrop = wlr_scene_rect_create(root, 1, 1, rgba(0).as_ptr());
        let origin = wlr_scene_tree_create(root);
        let content = if xdg.is_null() {
            wlr_scene_tree_create(origin)
        } else {
            (*xdg).data = origin.cast();
            wlr_scene_xdg_surface_create(origin, xdg)
        };
        let corners = Corners::new(root);
        Self {
            root,
            origin,
            content,
            xdg,
            frame,
            backdrop,
            corners,
            target: Rect::default(),
            current: Rect::default(),
            from: Rect::default(),
            start: Instant::now(),
            moving: false,
            visible: false,
            fade: false,
            border: 0,
        }
    }
    pub unsafe fn hide(&mut self) {
        self.visible = false;
        self.moving = false;
        wlr_scene_node_set_enabled(&mut (*self.root).node, false);
    }
    pub unsafe fn set(&mut self, r: Rect, c: &Config, focused: bool, full: bool) {
        if !self.visible || self.target != r {
            self.start = Instant::now();
            self.fade = !self.visible;
            self.from = if self.visible {
                self.current
            } else {
                let mut from = r.inset((r.w.min(r.h) / 32).min(18));
                from.y += 6;
                from
            };
            self.target = r;
            self.moving = true;
        }
        self.visible = true;
        self.border = if full { 0 } else { c.border };
        wlr_scene_rect_set_color(
            self.frame,
            rgba(if focused { c.active } else { c.inactive }).as_ptr(),
        );
        wlr_scene_rect_set_color(self.backdrop, rgba(c.surface).as_ptr());
        wlr_scene_node_set_enabled(&mut (*self.root).node, true);
        self.tick(c);
    }
    pub unsafe fn snap(&mut self, r: Rect) {
        self.target = r;
        self.from = r;
        self.current = r;
        self.visible = true;
        self.fade = false;
        self.moving = false;
        self.start = Instant::now() - std::time::Duration::from_secs(2);
    }
    pub fn delaying_resize(&self) -> bool {
        self.moving && (self.target.w < self.from.w || self.target.h < self.from.h)
    }
    unsafe fn configure(&self) {
        // Keep the old client buffer while cropping inwards. Configure once
        // on settle, so application text doesn't reflow on every frame.
        if !self.xdg.is_null() && !self.delaying_resize() {
            let top = (*self.xdg).__bindgen_anon_1.toplevel;
            let inner = self.target.inset(self.border);
            if (*top).scheduled.width != inner.w || (*top).scheduled.height != inner.h {
                wlr_xdg_toplevel_set_size(top, inner.w, inner.h);
            }
        }
    }
    pub unsafe fn clip(&self) {
        if self.xdg.is_null() || !self.visible {
            return;
        }
        let mut geo = std::mem::zeroed();
        wlr_xdg_surface_get_geometry(self.xdg, &mut geo);
        let inner = self.current.inset(self.border);
        geo.width = inner.w;
        geo.height = inner.h;
        wlr_scene_subsurface_tree_set_clip(&mut (*self.content).node, &geo);
    }
    pub unsafe fn tick(&mut self, c: &Config) {
        if !self.visible {
            return;
        }
        let t = if c.duration == 0 {
            1.
        } else {
            (self.start.elapsed().as_secs_f32() * 1000. / c.duration as f32).min(1.)
        };
        let r = self.from.lerp(self.target, t);
        self.current = r;
        self.moving = t < 1.;
        self.configure();
        let inner = r.inset(self.border);
        let pad = inner.x - r.x;
        wlr_scene_node_set_position(&mut (*self.root).node, r.x, r.y);
        wlr_scene_rect_set_size(self.frame, r.w, r.h);
        wlr_scene_node_set_position(&mut (*self.backdrop).node, pad, pad);
        wlr_scene_rect_set_size(self.backdrop, inner.w, inner.h);
        wlr_scene_node_set_position(&mut (*self.origin).node, pad, pad);
        self.corners.set(r.w, r.h, c.radius, c.background);
        self.clip();
        let mut alpha = if self.fade { 1. - (1. - t).powi(3) } else { 1. };
        wlr_scene_node_for_each_buffer(
            &mut (*self.content).node,
            Some(opacity),
            (&mut alpha as *mut f32).cast(),
        );
        if !self.moving {
            self.fade = false
        }
    }
}
impl Drop for Tile {
    fn drop(&mut self) {
        unsafe { wlr_scene_node_destroy(&mut (*self.root).node) }
    }
}
