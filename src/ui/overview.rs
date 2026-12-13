use super::*;
use crate::scene::Layer;
use std::ffi::c_void;

#[derive(Default)]
pub struct Overview {
    pub query: String,
    pub desktops: bool,
    choice: usize,
    hits: Vec<(Rect, Action)>,
    apps: Vec<(String, Action)>,
}
struct Preview {
    layer: Layer,
    src: Rect,
    dst: Rect,
}
unsafe extern "C" fn copy_buffer(buf: Sprite, _: i32, _: i32, ctx: *mut c_void) {
    let p = &*ctx.cast::<Preview>();
    let b = &*buf;
    let (mut x, mut y) = (0, 0);
    if b.buffer.is_null() {
        return;
    }
    // For hidden windows wlroots returns false but still resolves coordinates.
    wlr_scene_node_coords(&mut (*buf).node, &mut x, &mut y);
    let w = if b.dst_width > 0 {
        b.dst_width
    } else {
        (*b.buffer).width
    };
    let h = if b.dst_height > 0 {
        b.dst_height
    } else {
        (*b.buffer).height
    };
    if x < p.src.x || y < p.src.y || x + w > p.src.x + p.src.w || y + h > p.src.y + p.src.h {
        return;
    }
    let dst = wlr_scene_buffer_create(p.layer, b.buffer);
    wlr_scene_buffer_set_source_box(dst, &b.src_box);
    wlr_scene_buffer_set_transform(dst, b.transform);
    let sx = |a: i32| (a - p.src.x) * p.dst.w / p.src.w;
    let sy = |a: i32| (a - p.src.y) * p.dst.h / p.src.h;
    position(
        dst,
        Rect::new(
            p.dst.x + sx(x),
            p.dst.y + sy(y),
            (sx(x + w) - sx(x)).max(1),
            (sy(y + h) - sy(y)).max(1),
        ),
    );
}

fn applications() -> Vec<(String, Action)> {
    let mut list = vec![];
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".local/share")
        });
    let dirs =
        std::env::var_os("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut seen = std::collections::HashSet::new();
    for dir in std::iter::once(home).chain(std::env::split_paths(&dirs)) {
        let Ok(entries) = fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for file in entries.flatten() {
            let path = file.path();
            if !path.is_absolute()
                || !path.extension().is_some_and(|e| e == "desktop")
                || !seen.insert(file.file_name())
            {
                continue;
            }
            if !path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() < 256 * 1024)
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let lines = text
                .lines()
                .skip_while(|l| *l != "[Desktop Entry]")
                .skip(1)
                .take_while(|l| !l.starts_with('['));
            let value = |k: &str| lines.clone().find_map(|l| l.strip_prefix(k));
            if value("Type=") != Some("Application")
                || value("Hidden=") == Some("true")
                || value("NoDisplay=") == Some("true")
            {
                continue;
            }
            if let Some(name) = value("Name[ru]=").or_else(|| value("Name=")) {
                list.push((name.to_owned(), Action::DesktopFile(path)));
            }
        }
    }
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list
}
impl App {
    pub fn toggle_overview(&mut self, desktops: bool) {
        self.repeat = None;
        self.ui.help = None;
        if self
            .ui
            .overview
            .take()
            .is_some_and(|o| o.desktops == desktops)
        {
            return;
        }
        let mut apps = vec![];
        if !desktops {
            apps.push(("Терминал".into(), Action::parse("terminal").unwrap()));
            apps.extend(
                self.cfg
                    .tv_apps
                    .iter()
                    .map(|(name, cmd)| (name.clone(), Action::Exec(cmd.clone()))),
            );
            apps.extend(applications());
        }
        let choice = if desktops {
            self.desks.key().1 as usize - 1
        } else {
            0
        };
        self.ui.overview = Some(Overview {
            apps,
            desktops,
            choice,
            ..Default::default()
        });
    }
    unsafe fn overview_run(&mut self, action: Option<Action>) {
        self.ui.overview = None;
        if let Some(a) = action {
            if let Err(e) = self.execute(a) {
                eprintln!("overview: {e}");
            }
        }
        self.arrange();
    }
    pub unsafe fn overview_click(&mut self) {
        let cur = self.host.cursor;
        let item = self
            .ui
            .overview
            .as_ref()
            .unwrap()
            .hits
            .iter()
            .find(|(r, _)| r.contains((*cur).x as _, (*cur).y as _));
        self.overview_run(item.map(|(_, a)| a.clone()));
    }
    #[allow(non_upper_case_globals)] // xkbcommon symbol names
    pub unsafe fn overview_key(&mut self, key: u32) {
        let ov = self.ui.overview.as_mut().unwrap();
        if ov.desktops {
            match key {
                XKB_KEY_Escape => {
                    self.overview_run(None);
                    return;
                }
                XKB_KEY_Return | XKB_KEY_KP_Enter => {
                    let n = ov.choice as u8 + 1;
                    self.overview_run(Some(Action::Desktop(n)));
                    return;
                }
                XKB_KEY_Right | XKB_KEY_Tab => ov.choice = (ov.choice + 1) % 9,
                XKB_KEY_Left => ov.choice = (ov.choice + 8) % 9,
                XKB_KEY_Up => ov.choice = (ov.choice + 6) % 9,
                XKB_KEY_Down => ov.choice = (ov.choice + 3) % 9,
                XKB_KEY_1..=XKB_KEY_9 => {
                    self.overview_run(Some(Action::Desktop((key - XKB_KEY_1 + 1) as u8)));
                    return;
                }
                _ => return,
            }
            self.redraw_ui();
            return;
        }
        match key {
            XKB_KEY_Escape => {
                self.overview_run(None);
                return;
            }
            XKB_KEY_Return | XKB_KEY_KP_Enter => {
                let a = ov
                    .hits
                    .first()
                    .filter(|(r, _)| r.w > 0)
                    .map(|(_, a)| a.clone());
                if a.is_none() {
                    return;
                }
                self.overview_run(a);
                return;
            }
            XKB_KEY_Right | XKB_KEY_Down | XKB_KEY_Tab => ov.choice += 1,
            XKB_KEY_Left | XKB_KEY_Up => ov.choice = ov.choice.saturating_sub(1),
            XKB_KEY_BackSpace => {
                ov.query.pop();
                ov.choice = 0;
            }
            _ => {
                if let Some(c) = char::from_u32(xkb_keysym_to_utf32(key))
                    .filter(|c| !c.is_control() && ov.query.len() < 128)
                {
                    ov.query.push(c);
                    ov.choice = 0;
                } else {
                    return;
                }
            }
        }
        self.redraw_ui();
    }
    pub(super) unsafe fn draw_overview(&mut self) {
        let Some(o) = self.host.outputs.get(self.desks.output - 1) else {
            return;
        };
        let r = o.rect;
        if self.ui.overview.as_ref().unwrap().desktops {
            self.draw_desktops(r);
            return;
        }
        let c = Canvas::new(r);
        c.color(0x101622, 0.96);
        cairo_paint(c.cr);
        let (w, h) = (r.w, r.h);
        let ov = self.ui.overview.as_mut().unwrap();
        let q = ov.query.to_lowercase();
        let search = if q.is_empty() {
            "Поиск приложений и окон"
        } else {
            &ov.query
        };
        let sw = (w - 32).min(424);
        c.pill((w - sw) / 2, 20, sw, 42, 21, CHIP);
        c.label(
            search,
            (w - sw) / 2 + 12,
            41,
            sw - 24,
            16,
            if q.is_empty() { MUTED } else { TEXT },
            true,
        );
        let mut items: Vec<_> = self
            .views
            .iter()
            .filter(|v| v.window())
            .filter_map(|v| {
                let title = v.title();
                if !title.to_lowercase().contains(&q) && !v.label().to_lowercase().contains(&q) {
                    return None;
                }
                Some((title, Action::FocusView(v.id), Some(v)))
            })
            .collect();
        items.sort_by_key(|(_, _, v)| {
            let v = v.unwrap();
            (v.id != self.focus, !v.tile.visible)
        });
        if !q.is_empty() || items.is_empty() {
            items.extend(
                ov.apps
                    .iter()
                    .filter(|(s, _)| s.to_lowercase().contains(&q))
                    .map(|(s, a)| (s.clone(), a.clone(), None)),
            );
        }
        let cols = if w < 700 { 2 } else { 3 };
        let page_size = cols * 2;
        ov.choice = ov.choice.min(items.len().saturating_sub(1));
        let page = ov.choice / page_size;
        let cw = (w - 60) / cols as i32;
        let ch = (h - 222) / 2;
        ov.hits.clear();
        let mut selected = None;
        let layer = wlr_scene_tree_create(self.host.overlay);
        self.ui.previews = layer;
        let hit =
            |x: i32, y: i32, width: i32, height: i32| Rect::new(r.x + x, r.y + y, width, height);
        if items.is_empty() {
            c.label("Ничего не найдено", 0, h / 2, w, 18, MUTED, true);
        }
        for (i, (name, action, view)) in items
            .iter()
            .enumerate()
            .skip(page * page_size)
            .take(page_size)
        {
            let on = i == ov.choice;
            let shown = (items.len() - page * page_size).min(page_size);
            let x = 40 + ((cols - shown.min(cols)) as i32 * cw) / 2 + (i % cols) as i32 * cw;
            let y =
                130 + ((i % page_size) / cols) as i32 * ch + if shown <= cols { ch / 2 } else { 0 };
            let cell = hit(x, y, cw - 20, ch - 16);
            c.pill(x, y, cell.w, cell.h, 16, if on { 0x345557 } else { CHIP });
            let box_w = (cell.w - 24).max(1);
            let box_h = (cell.h - 52).max(1);
            if let Some(v) =
                view.filter(|v| v.tile.visible && v.tile.current.w > 0 && v.tile.current.h > 0)
            {
                let src = v.tile.current;
                let scale = (box_w as f64 / src.w as f64).min(box_h as f64 / src.h as f64);
                let (pw, ph) = ((src.w as f64 * scale) as i32, (src.h as f64 * scale) as i32);
                let dx = x + (cell.w - pw) / 2;
                let dy = y + 12 + (box_h - ph) / 2;
                c.pill(dx, dy, pw, ph, 5, self.cfg.surface);
                let mut p = Preview {
                    layer,
                    src,
                    dst: hit(dx, dy, pw, ph),
                };
                wlr_scene_node_for_each_buffer(
                    &mut (*v.tile.content).node,
                    Some(copy_buffer),
                    (&raw mut p).cast(),
                );
            } else {
                let icon = name
                    .chars()
                    .next()
                    .unwrap_or('·')
                    .to_uppercase()
                    .to_string();
                c.label(&icon, x, y + box_h / 2 + 12, cell.w, 34, LILAC, true);
            }
            c.label(
                name,
                x + 8,
                y + cell.h - 21,
                cell.w - 16,
                15,
                if on { MINT } else { TEXT },
                true,
            );
            let pair = (cell, action.clone());
            if on {
                selected = Some(pair);
            } else {
                ov.hits.push(pair);
            }
        }
        let step = ((w - 24) / 9).clamp(16, 42);
        for n in 1..=9 {
            let x = (w - 9 * step) / 2 + (n - 1) * step;
            let on = self.desks.key().1 == n as u8;
            c.pill(x, 78, step - 4, 32, 12, if on { MINT } else { CHIP });
            c.label(
                &n.to_string(),
                x,
                94,
                step - 4,
                14,
                if on { DARK } else { TEXT },
                true,
            );
            ov.hits
                .push((hit(x, 78, step - 4, 32), Action::Desktop(n as u8)));
        }
        if w > 540 {
            let x = (w + 9 * step) / 2 + 8;
            c.label("▦", x, 94, 32, 23, MINT, true);
            ov.hits.push((hit(x, 78, 32, 32), Action::Workspaces));
        }
        let count = ov.apps.len().min(6).min(((w - 12) / 64).max(1) as usize);
        let left = (w - count as i32 * 64) / 2;
        c.pill(left - 4, h - 78, count as i32 * 64 + 8, 68, 24, CHIP);
        for (i, (name, action)) in ov.apps.iter().take(count).enumerate() {
            let x = left + i as i32 * 64 + 5;
            let icon = if i == 0 {
                ">_".to_owned()
            } else {
                name.chars().take(2).collect()
            };
            c.pill(
                x,
                h - 71,
                54,
                54,
                16,
                [MINT, LILAC, 0xffcb98, 0x92c9fc][i % 4],
            );
            c.label(&icon, x, h - 44, 54, 18, DARK, true);
            ov.hits.push((hit(x, h - 71, 54, 54), action.clone()));
        }
        if let Some(pair) = selected {
            ov.hits.insert(0, pair);
        } else {
            ov.hits.insert(0, (Rect::default(), Action::Overview));
        }
        c.show(self.ui.modal);
    }
}

impl App {
    unsafe fn draw_desktops(&mut self, r: Rect) {
        let c = Canvas::new(r);
        c.color(0x101622, 0.98);
        cairo_paint(c.cr);
        let layer = wlr_scene_tree_create(self.host.overlay);
        self.ui.previews = layer;
        let bank = self.desks.key().0;
        let last: std::collections::HashMap<_, _> = self
            .desks
            .all
            .values()
            .flat_map(|d| d.slots.iter().map(|(slot, _)| (*slot, self.at_slot(*slot))))
            .collect();
        let selected = self.desks.key().1;
        let ov = self.ui.overview.as_mut().unwrap();
        ov.hits.clear();
        let gap = (r.w / 54).clamp(4, 30);
        let (w, h) = ((r.w - 4 * gap) / 3, (r.h - 4 * gap) / 3);
        for n in 1..=9u8 {
            let i = n as i32 - 1;
            let x = gap + (w + gap) * (i % 3);
            let y = gap + (h + gap) * (i / 3);
            let on = ov.choice == i as usize;
            if on {
                c.pill(x - 3, y - 3, w + 6, h + 6, 17, MINT);
            }
            c.pill(x, y, w, h, 14, 0x1b2230);
            ov.hits
                .push((Rect::new(r.x + x, r.y + y, w, h), Action::Desktop(n)));
            let active = n == selected;
            let badge = if active { MINT } else { MUTED };
            c.pill(
                x + w / 2 - 14,
                y + h - 30,
                28,
                24,
                12,
                if active { MINT } else { CHIP },
            );
            c.label(
                &n.to_string(),
                x,
                y + h - 18,
                w,
                14,
                if active { DARK } else { badge },
                true,
            );
            let Some(d) = self.desks.all.get(&(bank, n)) else {
                continue;
            };
            let work = if d.work.w > 0 && d.work.h > 0 {
                d.work
            } else {
                r
            };
            let scale = ((w - 24).max(1) as f64 / work.w as f64)
                .min((h - 46).max(1) as f64 / work.h as f64);
            let left = x + (w - (work.w as f64 * scale) as i32) / 2;
            let top = y + (h - 32 - (work.h as f64 * scale) as i32) / 2;
            let mut cells = vec![];
            d.tree.arrange(work, d.tiling.gap, &mut cells);
            for (slot, area) in cells {
                let windows: Vec<_> = self
                    .views
                    .iter()
                    .filter(|v| v.window() && v.slot == slot)
                    .collect();
                for (j, v) in windows.iter().enumerate() {
                    if d.tiling.layout == "mono" && last[&slot] != Some(v.id) {
                        continue;
                    }
                    let src = v.tile.current;
                    let dest = if d.tiling.layout == "floating" {
                        if v.maximized {
                            work
                        } else {
                            v.floating.unwrap_or(work).constrain(work)
                        }
                    } else {
                        area.tile(&d.tiling, j, windows.len())
                    };
                    let dx = left + ((dest.x - work.x) as f64 * scale) as i32;
                    let dy = top + ((dest.y - work.y) as f64 * scale) as i32;
                    let pw = (dest.w as f64 * scale) as i32;
                    let ph = (dest.h as f64 * scale) as i32;
                    if pw < 1 || ph < 1 {
                        continue;
                    }
                    let outline = wlr_scene_rect_create(
                        layer,
                        pw + 2,
                        ph + 2,
                        crate::scene::rgba(0x465266).as_ptr(),
                    );
                    wlr_scene_node_set_position(&mut (*outline).node, r.x + dx - 1, r.y + dy - 1);
                    let bg = wlr_scene_rect_create(
                        layer,
                        pw,
                        ph,
                        crate::scene::rgba(self.cfg.surface).as_ptr(),
                    );
                    wlr_scene_node_set_position(&mut (*bg).node, r.x + dx, r.y + dy);
                    if src.w > 0 && src.h > 0 {
                        let mut p = Preview {
                            layer,
                            src,
                            dst: Rect::new(r.x + dx, r.y + dy, pw, ph),
                        };
                        wlr_scene_node_for_each_buffer(
                            &mut (*v.tile.content).node,
                            Some(copy_buffer),
                            (&raw mut p).cast(),
                        );
                    }
                }
            }
        }
        c.show(self.ui.modal);
    }
}
