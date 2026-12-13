//! Guide and Running apps share a hold threshold. Only a pinned window ID
//! can receive a close request, even if a client exits or the selection moves.
use super::*;
const TAP: Duration = Duration::from_millis(300);
const LIMIT: Duration = Duration::from_millis(1500);
#[derive(Clone, Copy)]
pub(super) enum Indicator {
    Ring {
        x: i32,
        y: i32,
        radius: f64,
        width: f64,
    },
    Bar(Rect),
}
impl Indicator {
    // Only the small changing region needs a new buffer each frame.
    unsafe fn draw(self, target: Sprite, progress: f64) {
        let canvas = match self {
            Self::Ring {
                x,
                y,
                radius,
                width,
            } => {
                let d = (radius + width / 2.).ceil() as i32;
                let c = Canvas::new(Rect::new(x - d, y - d, d * 2, d * 2));
                c.color(0xff656b, 1.);
                cairo_set_line_width(c.cr, width);
                cairo_arc(
                    c.cr,
                    d as _,
                    d as _,
                    radius,
                    -FRAC_PI_2,
                    -FRAC_PI_2 + progress * 4. * FRAC_PI_2,
                );
                cairo_stroke(c.cr);
                c
            }
            Self::Bar(r) => {
                let c = Canvas::new(r);
                c.pill(
                    0,
                    0,
                    (r.w as f64 * progress).round() as _,
                    r.h,
                    r.h / 2,
                    0xbd333e,
                );
                c
            }
        };
        canvas.show(target);
    }
}
#[derive(Clone, Copy)]
enum Target {
    Guide { game: bool },
    Window(usize),
}
pub(super) struct Hold {
    source: usize,
    target: Target,
    since: Instant,
    last: Instant,
}
impl tv::Tv {
    pub fn holding(&self) -> bool {
        self.hold.is_some()
    }
}
impl App {
    pub fn hold_target(&self) -> Option<usize> {
        let tv = &self.ui.tv;
        if !tv.dedicated || self.ui.help.is_some() || self.ui.overview.is_some() {
            return None;
        }
        if tv.quick.is_some() {
            return self.quick_window();
        }
        if tv.open && tv.tab == 2 && tv.nav.is_none() {
            return self
                .views
                .iter()
                .rev()
                .filter(|v| v.window())
                .nth(tv.cursor)
                .map(|v| v.id);
        }
        None
    }
    pub fn hold_source(&self, source: usize) -> bool {
        self.ui.tv.hold.as_ref().is_some_and(|h| h.source == source)
    }
    unsafe fn finish_hold(&mut self, activate: bool) {
        let Some(h) = self.ui.tv.hold.take() else {
            return;
        };
        let elapsed = h.since.elapsed();
        let window = match h.target {
            Target::Window(window) => window,
            Target::Guide { game } => {
                // Defer the menu until release so a long press never flashes Guide.
                if elapsed >= LIMIT {
                    self.remote("home");
                } else if !game && !self.in_tv_game() {
                    self.remote("menu");
                }
                return;
            }
        };
        if self.hold_target() != Some(window) {
            return;
        }
        if elapsed >= LIMIT {
            self.close_view(window);
            self.arrange();
        } else if activate && elapsed < TAP {
            self.remote("ok")
        }
    }
    // Source 1 is the evdev reader, 2 the web pad. Local keyboard devices
    // use their wlroots device identities and cancel on device destruction.
    pub unsafe fn hold_input(&mut self, source: usize, phase: &str) -> Result<String, String> {
        if phase == "down" || (source == 1 && phase == "guide") {
            let target = if phase == "guide" {
                // Guide supersedes an unfinished close, including its animation.
                Target::Guide {
                    game: self.in_tv_game(),
                }
            } else if let Some(window) = self.hold_target() {
                if self.ui.tv.hold.is_some() {
                    return Ok("inactive\n".into());
                }
                Target::Window(window)
            } else if source == 1 {
                return self.tv_pointer("accept");
            } else {
                return self.execute(Action::TvKey("ok".into()));
            };
            let now = Instant::now();
            self.ui.tv.hold = Some(Hold {
                source,
                target,
                since: now,
                last: now,
            });
            return Ok("held\n".into());
        }
        if !self.hold_source(source) {
            return Ok("inactive\n".into());
        }
        match phase {
            "up" => self.finish_hold(true),
            "cancel" => self.ui.tv.hold = None,
            "pulse" => {
                let h = self.ui.tv.hold.as_mut().unwrap();
                h.last = Instant::now();
                if h.since.elapsed() >= LIMIT {
                    self.finish_hold(false)
                }
            }
            _ => return Err("unknown hold event".into()),
        }
        Ok("ok\n".into())
    }
    pub unsafe fn tick_hold(&mut self) {
        if !self.ui.feedback.is_null()
            && !self
                .ui
                .tv
                .hold
                .as_ref()
                .is_some_and(|h| matches!(h.target, Target::Window(_)))
        {
            wlr_scene_node_set_enabled(&mut (*self.ui.feedback).node, false);
        }
        let Some(h) = self.ui.tv.hold.as_ref() else {
            return;
        };
        let native = h.source > 2;
        if matches!(h.target, Target::Window(id) if self.hold_target() != Some(id))
            || (!native && h.last.elapsed() > Duration::from_millis(900))
        {
            self.ui.tv.hold = None;
            if !self.ui.feedback.is_null() {
                wlr_scene_node_set_enabled(&mut (*self.ui.feedback).node, false);
            }
            return;
        }
        if matches!(h.target, Target::Guide { .. }) {
            return;
        }
        let elapsed = h.since.elapsed();
        if native && elapsed >= LIMIT {
            self.finish_hold(false);
            return;
        }
        if let Some(indicator) = self.ui.indicator.filter(|_| elapsed >= TAP) {
            let progress = (elapsed - TAP).as_secs_f64() / (LIMIT - TAP).as_secs_f64();
            if self.ui.feedback.is_null() {
                self.ui.feedback = sprite(self.host.overlay);
            }
            indicator.draw(self.ui.feedback, progress.min(1.));
        }
    }
}
