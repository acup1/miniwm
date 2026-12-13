//! Physical outputs are numbered from one. Bank zero is the spanning desktop.
//! Slot IDs are unique across banks, including workspaces not currently shown.
use crate::{
    config::{Mode, Tiling},
    layout::{Rect, Tree},
};
use std::collections::BTreeMap;

pub type Key = (usize, u8);

pub struct Desk {
    pub active: u32,
    pub tree: Tree,
    pub work: Rect,
    pub slots: Vec<(u32, Rect)>,
    pub tiling: Tiling,
}
impl Desk {
    pub fn arrange(&mut self, work: Rect) {
        self.work = work;
        self.slots.clear();
        self.tree.arrange(work, self.tiling.gap, &mut self.slots);
    }
}
pub struct Desks {
    pub mode: Mode,
    pub output: usize,
    pub numbers: Vec<u8>,
    pub all: BTreeMap<Key, Desk>,
    next: u32,
    defaults: Tiling,
}
impl Desks {
    pub fn new(mode: Mode, defaults: Tiling) -> Self {
        let mut d = Self {
            mode,
            output: 1,
            numbers: vec![1],
            all: BTreeMap::new(),
            next: 0,
            defaults,
        };
        d.ensure(d.key());
        d
    }
    pub fn configure(&mut self, defaults: Tiling) {
        for desk in self.all.values_mut() {
            desk.tiling = defaults.clone();
        }
        self.defaults = defaults;
    }
    pub fn shown(&self, output: usize) -> Key {
        (
            if self.mode == Mode::Shared { 0 } else { output },
            self.numbers[output - 1],
        )
    }
    pub fn key(&self) -> Key {
        self.shown(self.output)
    }
    pub fn current(&self) -> &Desk {
        &self.all[&self.key()]
    }
    pub fn current_mut(&mut self) -> &mut Desk {
        self.all.get_mut(&self.key()).unwrap()
    }
    pub fn ensure(&mut self, key: Key) -> &mut Desk {
        self.all.entry(key).or_insert_with(|| {
            let active = self.next;
            self.next += 1;
            Desk {
                active,
                tree: Tree::Slot(active),
                work: Rect::default(),
                slots: vec![(active, Rect::default())],
                tiling: self.defaults.clone(),
            }
        })
    }
    pub fn locate(&self, slot: u32) -> Option<Key> {
        self.all
            .iter()
            .find(|(_, d)| d.slots.iter().any(|&(s, _)| s == slot))
            .map(|(&k, _)| k)
    }
    pub fn add_output(&mut self, count: usize) {
        if count > self.numbers.len() {
            let n = if self.mode == Mode::Independent {
                1
            } else {
                self.key().1
            };
            self.numbers.push(n);
            self.ensure(self.shown(count));
        }
    }
    // Merge a disconnected output's trees into the first survivor. No client
    // needs retagging, including those in the inactive layout bank.
    pub fn remove_output(&mut self, id: usize) {
        if self.numbers.len() == 1 {
            return;
        }
        self.numbers.remove(id - 1);
        self.output = if self.output == id {
            1
        } else if self.output > id {
            self.output - 1
        } else {
            self.output
        };
        let mut retired = vec![];
        for ((m, n), d) in std::mem::take(&mut self.all) {
            if m == id {
                retired.push((n, d));
            } else {
                self.all.insert((if m > id { m - 1 } else { m }, n), d);
            }
        }
        for (n, d) in retired {
            if let Some(other) = self.all.get_mut(&(1, n)) {
                let left = std::mem::replace(&mut other.tree, Tree::Slot(0));
                other.tree = Tree::Fork {
                    across: true,
                    ratio: 50,
                    a: Box::new(left),
                    b: Box::new(d.tree),
                };
                other.slots.extend(d.slots);
            } else {
                self.all.insert((1, n), d);
            }
        }
    }
    pub fn switch(&mut self, n: u8) {
        if self.mode == Mode::Independent || (n > 9 && self.mode == Mode::Linked) {
            self.numbers[self.output - 1] = n;
            self.ensure(self.key());
        } else {
            self.numbers.fill(n);
            for i in 1..=self.numbers.len() {
                self.ensure(self.shown(i));
            }
        }
    }
    pub fn change_mode(&mut self, mode: Mode) {
        let n = self.key().1;
        self.mode = mode;
        for i in 1..=self.numbers.len() {
            self.ensure(self.shown(i));
        }
        self.switch(n);
    }
    pub fn split(&mut self, across: bool) -> Result<(), String> {
        let id = self.next;
        let desk = self.current_mut();
        let r = desk
            .slots
            .iter()
            .find(|(slot, _)| *slot == desk.active)
            .ok_or("no output")?
            .1;
        if desk.slots.len() >= 64 || (if across { r.w } else { r.h }) < desk.tiling.gap + 80 {
            return Err("slot too small".into());
        }
        desk.tree.split(desk.active, id, across);
        desk.active = id;
        desk.arrange(desk.work);
        self.next += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_linked_shared_and_disconnect() {
        let mut d = Desks::new(
            Mode::Independent,
            Tiling {
                layout: "auto".into(),
                gap: 4,
                ratio: 58,
                breakpoint: 880,
            },
        );
        d.add_output(2);
        let right = d.all[&(2, 1)].active;
        d.switch(3);
        assert_eq!(d.numbers, [3, 1]);
        d.change_mode(Mode::Linked);
        assert_eq!(d.numbers, [3, 3]);
        assert_ne!(d.shown(1), d.shown(2));
        d.change_mode(Mode::Shared);
        assert_eq!(d.shown(1), d.shown(2));
        d.remove_output(1);
        d.change_mode(Mode::Independent);
        assert_eq!(d.locate(right), Some((1, 1)));
        assert_eq!(d.locate(0), Some((1, 1)));
    }
}
