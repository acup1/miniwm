use crate::config::{Panel, Tiling};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn constrain(self, space: Rect) -> Self {
        let w = self.w.max(160).min(space.w);
        let h = self.h.max(100).min(space.h);
        Self::new(
            self.x.clamp(space.x, space.x + space.w - w),
            self.y.clamp(space.y, space.y + space.h - h),
            w,
            h,
        )
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn inset(self, pad: i32) -> Self {
        let p = pad.min((self.w.min(self.h) - 1) / 2).max(0);
        Self::new(self.x + p, self.y + p, self.w - 2 * p, self.h - 2 * p)
    }
    pub fn lerp(self, to: Self, progress: f32) -> Self {
        let t = 1.0 - (1.0 - progress.clamp(0., 1.)).powi(4);
        let f = |a: i32, b: i32| (a as f32 + (b - a) as f32 * t).round() as i32;
        let (x, y) = (f(self.x, to.x), f(self.y, to.y));
        Self::new(
            x,
            y,
            (f(self.x + self.w, to.x + to.w) - x).max(1),
            (f(self.y + self.h, to.y + to.h) - y).max(1),
        )
    }
    pub fn reserve(&mut self, p: &Panel, gap: i32) -> Option<Rect> {
        let horizontal = matches!(p.side.as_str(), "left" | "right");
        let total = if horizontal { self.w } else { self.h };
        let size = p
            .size
            .pixels(total)
            .min(total - gap - if horizontal { 320 } else { 180 });
        if size < if horizontal { 100 } else { 40 } || self.w < 100 || self.h < 40 {
            return None;
        }
        let (a, b) = if matches!(p.side.as_str(), "left" | "top") {
            self.cut(horizontal, size, gap)
        } else {
            let (rest, strip) = self.cut(horizontal, total - size - gap, gap);
            (strip, rest)
        };
        *self = b;
        Some(a)
    }
    fn cut(self, horizontal: bool, size: i32, gap: i32) -> (Self, Self) {
        let len = if horizontal { self.w } else { self.h };
        if len < 2 {
            return (self, self);
        }
        let gap = gap.min(len - 2);
        let a = size.clamp(1, len - gap - 1);
        let b = len - gap - a;
        if horizontal {
            (
                Self { w: a, ..self },
                Self {
                    x: self.x + a + gap,
                    w: b,
                    ..self
                },
            )
        } else {
            (
                Self { h: a, ..self },
                Self {
                    y: self.y + a + gap,
                    h: b,
                    ..self
                },
            )
        }
    }
    pub fn effective(self, c: &Tiling) -> &'static str {
        match c.layout.as_str() {
            "wide" => "wide",
            "tall" => "tall",
            "mono" => "mono",
            "floating" => "floating",
            _ if self.w >= c.breakpoint && self.w >= self.h => "wide",
            _ => "tall",
        }
    }
    pub fn tile(self, c: &Tiling, index: usize, n: usize) -> Self {
        if n < 2 || c.layout == "mono" {
            return self;
        }
        let wide = self.effective(c) == "wide";
        let (master, rest) = self.cut(
            wide,
            ((if wide { self.w } else { self.h }) - c.gap) * c.ratio / 100,
            c.gap,
        );
        if index == 0 {
            return master;
        }
        let count = (n - 1) as i32;
        let i = index as i32 - 1;
        let length = if wide { rest.h } else { rest.w };
        let gap = c.gap.min((length / count - 1).max(0));
        let span = length - gap * (count - 1);
        let start = span * i / count;
        let len = (span * (i + 1) / count - start).max(1);
        let pos = start + gap * i;
        if wide {
            Self {
                y: rest.y + pos,
                h: len,
                ..rest
            }
        } else {
            Self {
                x: rest.x + pos,
                w: len,
                ..rest
            }
        }
    }
}
impl std::fmt::Display for Rect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{},{},{}x{}", self.x, self.y, self.w, self.h)
    }
}

// Slots outlive their windows. Merging removes a branch and transfers only
// the removed slot's clients; the sibling can itself be a whole subtree.
#[derive(Debug)]
pub enum Tree {
    Slot(u32),
    Fork {
        across: bool,
        ratio: i32,
        a: Box<Tree>,
        b: Box<Tree>,
    },
}
impl Tree {
    pub fn split(&mut self, slot: u32, new: u32, across: bool) -> bool {
        match self {
            Self::Slot(id) if *id == slot => {
                *self = Self::Fork {
                    across,
                    ratio: 50,
                    a: Box::new(Self::Slot(slot)),
                    b: Box::new(Self::Slot(new)),
                };
                true
            }
            Self::Fork { a, b, .. } => a.split(slot, new, across) || b.split(slot, new, across),
            _ => false,
        }
    }
    fn first(&self) -> u32 {
        match self {
            Self::Slot(id) => *id,
            Self::Fork { a, .. } => a.first(),
        }
    }
    pub fn join(&mut self, slot: u32) -> Option<u32> {
        if let Self::Fork { a, b, .. } = self {
            let other = if matches!(**a, Self::Slot(id) if id==slot) {
                b
            } else if matches!(**b, Self::Slot(id) if id==slot) {
                a
            } else {
                return a.join(slot).or_else(|| b.join(slot));
            };
            *self = std::mem::replace(&mut **other, Self::Slot(0));
            return Some(self.first());
        }
        None
    }
    pub fn resize(&mut self, slot: u32, value: i32) -> bool {
        if let Self::Fork { a, b, ratio, .. } = self {
            if matches!(**a,Self::Slot(id) if id==slot) {
                *ratio = value;
                true
            } else if matches!(**b,Self::Slot(id) if id==slot) {
                *ratio = 100 - value;
                true
            } else {
                a.resize(slot, value) || b.resize(slot, value)
            }
        } else {
            false
        }
    }
    pub fn arrange(&self, r: Rect, gap: i32, out: &mut Vec<(u32, Rect)>) {
        match self {
            Self::Slot(id) => out.push((*id, r)),
            Self::Fork {
                a,
                b,
                across,
                ratio,
            } => {
                let length = if *across { r.w } else { r.h };
                let (ra, rb) = r.cut(*across, (length - gap) * ratio / 100, gap);
                a.arrange(ra, gap, out);
                b.arrange(rb, gap, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_order_and_non_overlapping_windows() {
        let config = crate::config::Config::parse(crate::config::DEFAULTS).unwrap();
        let mut cfg = config.tiling;
        let mut r = Rect::new(0, 0, 1280, 720);
        let mut p = config.panels[0].clone();
        for side in ["top", "bottom", "left", "right"] {
            p.side = side.to_owned();
            let before = r;
            let panel = r.reserve(&p, 4).unwrap();
            match side {
                "top" => assert_eq!(panel.y + panel.h + 4, r.y),
                "bottom" => assert_eq!(r.y + r.h + 4, panel.y),
                "left" => assert_eq!(panel.x + panel.w + 4, r.x),
                _ => assert_eq!(r.x + r.w + 4, panel.x),
            }
            assert!(r.w <= before.w && r.h <= before.h);
        }
        for mode in ["auto", "wide", "tall", "mono"] {
            cfg.layout = mode.into();
            for gap in [0, 4, 64] {
                cfg.gap = gap;
                for n in 1..=16 {
                    for i in 0..n {
                        let a = r.tile(&cfg, i, n);
                        assert!(a.w > 0 && a.h > 0 && a.x >= r.x && a.y >= r.y);
                        assert!(a.x + a.w <= r.x + r.w && a.y + a.h <= r.y + r.h);
                        if mode == "mono" {
                            assert_eq!(a, r);
                        } else {
                            for j in 0..i {
                                let b = r.tile(&cfg, j, n);
                                assert!(b.x + b.w <= a.x || b.y + b.h <= a.y);
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn persistent_tree() {
        let mut t = Tree::Slot(0);
        assert!(t.split(0, 1, true));
        assert!(t.split(1, 2, false));
        assert!(t.resize(2, 60));
        let mut slots = vec![];
        t.arrange(Rect::new(0, 0, 1004, 704), 4, &mut slots);
        assert_eq!(slots[2], (2, Rect::new(504, 284, 500, 420)));
        assert_eq!(t.join(0), Some(1));
        assert_eq!(t.join(1), Some(2));
        assert_eq!(t.join(2), None);
    }
    #[test]
    fn motion_keeps_gap() {
        let a = Rect::new(0, 0, 200, 600);
        let b = Rect::new(204, 0, 600, 600);
        for i in 0..=50 {
            let t = i as f32 / 50.;
            assert_eq!(
                a.lerp(Rect { w: 700, ..a }, t).w + 4,
                b.lerp(
                    Rect {
                        x: 704,
                        w: 100,
                        ..b
                    },
                    t
                )
                .x
            );
        }
    }
}
