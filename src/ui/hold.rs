//! Only an entry in Running apps can arm a long press. Pin the window ID so
//! a client exiting, selection change or lost remote never closes its neighbour.
use super::*;
const LIMIT: Duration = Duration::from_secs(3);
pub(super) struct Hold {
    source: usize,
    window: usize,
    since: Instant,
    last: Instant,
    painted: Instant,
}
impl Hold {
    fn progress(&self) -> f64 {
        (self.since.elapsed().as_secs_f64() / LIMIT.as_secs_f64()).min(1.)
    }
}
impl tv::Tv {
    pub fn holding(&self) -> bool {
        self.hold.is_some()
    }
    pub(super) fn progress(&self) -> Option<f64> {
        self.hold.as_ref().map(Hold::progress)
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
        self.ui.tv.dirty = true;
        if self.hold_target() != Some(h.window) {
            return;
        }
        if h.since.elapsed() >= LIMIT {
            self.close_view(h.window);
            self.arrange();
        } else if activate {
            self.remote("ok")
        }
    }
    // Source 1 is the evdev reader, 2 the web pad. Local keyboard devices
    // use their wlroots device identities and cancel on device destruction.
    pub unsafe fn hold_input(&mut self, source: usize, phase: &str) -> Result<String, String> {
        if phase == "down" {
            if let Some(window) = self.hold_target() {
                if self.ui.tv.hold.is_none() {
                    let now = Instant::now();
                    self.ui.tv.hold = Some(Hold {
                        source,
                        window,
                        since: now,
                        last: now,
                        painted: now,
                    });
                    self.ui.tv.dirty = true;
                }
                return Ok("held\n".into());
            }
            return if source == 1 {
                self.tv_pointer("accept")
            } else {
                self.execute(Action::TvKey("ok".into()))
            };
        }
        if !self.hold_source(source) {
            return Ok("inactive\n".into());
        }
        match phase {
            "up" => self.finish_hold(true),
            "cancel" => {
                self.ui.tv.hold = None;
                self.ui.tv.dirty = true
            }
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
    pub unsafe fn tick_hold(&mut self) -> bool {
        let Some(h) = self.ui.tv.hold.as_ref() else {
            return false;
        };
        let native = h.source > 2;
        if self.hold_target() != Some(h.window)
            || (!native && h.last.elapsed() > Duration::from_millis(900))
        {
            self.ui.tv.hold = None;
            return true;
        }
        if native && h.since.elapsed() >= LIMIT {
            self.finish_hold(false);
            return true;
        }
        if h.painted.elapsed() >= Duration::from_millis(80) {
            self.ui.tv.hold.as_mut().unwrap().painted = Instant::now();
            return true;
        }
        false
    }
}
