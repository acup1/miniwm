use crate::{config::Config, font::Font, layout::Rect, media::Media, native::*, scene::*};
use std::{
    ffi::c_void,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::{Child, Command},
    ptr::{null, null_mut},
    slice,
};

const MAX_OSC: usize = 4 * 1024 * 1024;
#[derive(Default)]
struct Damage {
    rows: Vec<bool>,
    cursor: (i32, i32),
    show: bool,
    packet: Vec<u8>,
    rejected: bool,
    commands: Vec<String>,
}
impl Damage {
    fn mark(&mut self, row: i32) {
        if let Some(v) = self.rows.get_mut(row as usize) {
            *v = true
        }
    }
}
unsafe extern "C" fn damage(rect: VTermRect, p: *mut c_void) -> i32 {
    let d = &mut *p.cast::<Damage>();
    for y in rect.start_row..rect.end_row {
        d.mark(y)
    }
    1
}
unsafe extern "C" fn cursor(pos: VTermPos, old: VTermPos, visible: i32, p: *mut c_void) -> i32 {
    let d = &mut *p.cast::<Damage>();
    d.mark(old.row);
    d.mark(pos.row);
    d.cursor = (pos.row, pos.col);
    d.show = visible != 0;
    1
}
unsafe extern "C" fn property(prop: VTermProp, v: *mut VTermValue, p: *mut c_void) -> i32 {
    if prop == VTERM_PROP_CURSORVISIBLE {
        let d = &mut *p.cast::<Damage>();
        d.show = (*v).boolean != 0;
        d.mark(d.cursor.0);
    }
    1
}
unsafe extern "C" fn osc(code: i32, frag: VTermStringFragment, p: *mut c_void) -> i32 {
    if code != 777 {
        return 0;
    }
    let d = &mut *p.cast::<Damage>();
    if frag.initial() {
        d.packet.clear();
        d.rejected = false
    }
    if d.packet.len() + frag.len() > MAX_OSC {
        d.rejected = true
    }
    if !d.rejected && frag.len() > 0 {
        d.packet
            .extend_from_slice(slice::from_raw_parts(frag.str_.cast(), frag.len()));
    }
    if frag.final_() && !d.rejected && d.commands.len() < 64 {
        if let Ok(cmd) = String::from_utf8(std::mem::take(&mut d.packet)) {
            d.commands.push(cmd)
        }
    }
    1
}

// libvterm retains both callback tables and their context, so each has a
// stable allocation even when the owning terminal moves between slots.
struct Emulator {
    vt: *mut VTerm,
    screen: *mut VTermScreen,
    dirty: Box<Damage>,
    _callbacks: Box<VTermScreenCallbacks>,
    _fallback: Box<VTermStateFallbacks>,
}
impl Emulator {
    unsafe fn new(rows: i32, cols: i32) -> Self {
        let vt = vterm_new(rows, cols);
        vterm_set_utf8(vt, 1);
        let screen = vterm_obtain_screen(vt);
        let mut dirty = Box::new(Damage {
            rows: vec![true; rows as usize],
            show: true,
            ..Default::default()
        });
        let p = (&mut *dirty as *mut Damage).cast();
        let cb = Box::new(VTermScreenCallbacks {
            damage: Some(damage),
            movecursor: Some(cursor),
            settermprop: Some(property),
            ..std::mem::zeroed()
        });
        let fallback = Box::new(VTermStateFallbacks {
            osc: Some(osc),
            ..std::mem::zeroed()
        });
        vterm_screen_set_callbacks(screen, &*cb, p);
        vterm_screen_set_unrecognised_fallbacks(screen, &*fallback, p);
        vterm_screen_set_damage_merge(screen, VTERM_DAMAGE_ROW);
        vterm_screen_enable_altscreen(screen, 1);
        vterm_screen_enable_reflow(screen, true);
        vterm_screen_reset(screen, 1);
        let palette: [u32; 16] = [
            0x1b2029, 0xe68891, 0x88cfa8, 0xe9c281, 0x86aceb, 0xc0a1e8, 0x75cfca, 0xd7e1eb,
            0x8292a8, 0xffa4aa, 0xa0e7bb, 0xffdc9e, 0xa6c8ff, 0xd9b7ff, 0x99e2dd, 0xf5f8fc,
        ];
        for (i, rgb) in palette.into_iter().enumerate() {
            let [_, red, green, blue] = rgb.to_be_bytes();
            let color = VTermColor {
                rgb: VTermColor__bindgen_ty_1 {
                    type_: 0,
                    red,
                    green,
                    blue,
                },
            };
            vterm_state_set_palette_color(vterm_obtain_state(vt), i as i32, &color);
        }
        Self {
            vt,
            screen,
            dirty,
            _callbacks: cb,
            _fallback: fallback,
        }
    }
    unsafe fn feed(&mut self, bytes: &[u8]) {
        vterm_input_write(self.vt, bytes.as_ptr().cast(), bytes.len());
    }
}
impl Drop for Emulator {
    fn drop(&mut self) {
        unsafe { vterm_free(self.vt) }
    }
}

pub struct Terminal {
    master: File,
    child: Child,
    pub hold: bool,
    pub exited: bool,
    pending: Vec<u8>,
    em: Emulator,
    lines: Vec<Sprite>,
    text: Layer,
    media: Media,
    focused: bool,
    rows: i32,
    cols: i32,
    cell: (i32, i32),
    pub painted: u64,
    pub bytes: u64,
}
fn grid(r: Rect, font: &Font) -> (i32, i32, winsize) {
    let cols = ((r.w - 20) / font.width).clamp(1, 1024);
    let rows = ((r.h - 16) / font.height).clamp(1, 512);
    (
        rows,
        cols,
        winsize {
            ws_row: rows as u16,
            ws_col: cols as u16,
            ws_xpixel: (cols * font.width) as u16,
            ws_ypixel: (rows * font.height) as u16,
        },
    )
}
impl Terminal {
    pub unsafe fn new(
        cmd: &str,
        hold: bool,
        parent: Layer,
        r: Rect,
        font: &Font,
    ) -> io::Result<Self> {
        let (rows, cols, ws) = grid(r, font);
        let (mut master, mut slave) = (0, 0);
        if openpty(&mut master, &mut slave, null_mut(), null(), &ws) != 0 {
            return Err(io::Error::last_os_error());
        }
        let master = File::from_raw_fd(master);
        let slave = File::from_raw_fd(slave);
        if fcntl(master.as_raw_fd(), F_SETFL as i32, O_NONBLOCK as i32) < 0
            || fcntl(master.as_raw_fd(), F_SETFD as i32, 1) < 0
            || fcntl(slave.as_raw_fd(), F_SETFD as i32, 1) < 0
        {
            return Err(io::Error::last_os_error());
        }
        let child = Command::new("/bin/sh")
            .args(["-c", cmd])
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "miniWM")
            .stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave)
            .pre_exec(|| {
                crate::reset_signals()?;
                if setsid() < 0 || ioctl(0, TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            })
            .spawn()?;
        let text = wlr_scene_tree_create(parent);
        let lines = (0..rows).map(|_| sprite(text)).collect();
        Ok(Self {
            master,
            child,
            hold,
            exited: false,
            pending: vec![],
            em: Emulator::new(rows, cols),
            lines,
            text,
            media: Media::new(parent),
            focused: false,
            rows,
            cols,
            cell: (font.width, font.height),
            painted: 0,
            bytes: 0,
        })
    }
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
    pub fn status(&self) -> String {
        format!(
            "grid={}x{} bytes={} rows={}{}",
            self.cols,
            self.rows,
            self.bytes,
            self.painted,
            self.media.status()
        )
    }
    pub fn invalidate(&mut self) {
        self.em.dirty.rows.fill(true)
    }
    pub unsafe fn resize(&mut self, r: Rect, font: &Font, focused: bool) {
        if self.focused != focused {
            self.focused = focused;
            self.em.dirty.mark(self.em.dirty.cursor.0);
        }
        let (rows, cols, ws) = grid(r, font);
        if (rows, cols) == (self.rows, self.cols) && self.cell == (font.width, font.height) {
            return;
        }
        self.rows = rows;
        self.cols = cols;
        self.cell = (font.width, font.height);
        while self.lines.len() > rows as usize {
            let l = self.lines.pop().unwrap();
            wlr_scene_node_destroy(&mut (*l).node)
        }
        self.lines.resize_with(rows as usize, || sprite(self.text));
        self.em.dirty.rows = vec![true; rows as usize];
        vterm_set_size(self.em.vt, rows, cols);
        ioctl(self.master.as_raw_fd(), TIOCSWINSZ as _, &ws);
    }
    unsafe fn flush(&mut self) {
        let mut b = [0u8; 4096];
        loop {
            let count = vterm_output_read(self.em.vt, b.as_mut_ptr().cast(), b.len());
            if count == 0 {
                break;
            }
            if self.pending.len() < 65536 {
                self.pending.extend_from_slice(&b[..count])
            }
        }
        if !self.pending.is_empty() {
            if let Ok(n) = self.master.write(&self.pending) {
                self.pending.drain(..n);
            }
        }
    }
    pub unsafe fn update(&mut self, r: Option<Rect>, font: &mut Font, cfg: &Config) {
        if !self.exited {
            let mut buf = [0u8; 32768];
            // Bound PTY work so a busy log cannot starve Wayland events.
            let mut left = 512 * 1024;
            let mut closed = false;
            while left > 0 {
                match self.master.read(&mut buf) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(n) => {
                        self.bytes += n as u64;
                        self.em.feed(&buf[..n]);
                        left -= n as i32;
                    }
                    Err(e) => {
                        closed = e.kind() != io::ErrorKind::WouldBlock
                            && e.kind() != io::ErrorKind::Interrupted;
                        break;
                    }
                }
            }
            if closed && self.child.try_wait().ok().flatten().is_some() {
                self.exited = true
            }
            self.flush();
            vterm_screen_flush_damage(self.em.screen);
            for command in self.em.dirty.commands.drain(..) {
                if let Err(e) = self.media.command(cfg.media_root.as_deref(), &command) {
                    eprintln!("OSC 777: {e}")
                }
            }
        }
        let Some(r) = r else {
            self.media.update(1, 1);
            return;
        };
        let w = (r.w - 20).clamp(1, self.cols * font.width);
        let h = (r.h - 16).clamp(1, self.rows * font.height);
        let (x, y) = (10.min((r.w - w) / 2), 8.min((r.h - h) / 2));
        for row in 0..self.rows {
            let strip = self.lines[row as usize];
            if std::mem::take(&mut self.em.dirty.rows[row as usize]) {
                let caret = (self.focused && self.em.dirty.show && row == self.em.dirty.cursor.0)
                    .then_some(self.em.dirty.cursor.1);
                let px = font.row(self.em.screen, row, self.cols, cfg.surface, caret);
                upload(strip, self.cols * font.width, font.height, px);
                self.painted += 1;
            }
            let top = h * row / self.rows;
            let bottom = h * (row + 1) / self.rows;
            wlr_scene_node_set_enabled(&mut (*strip).node, bottom > top);
            if bottom > top {
                position(strip, Rect::new(x, y + top, w, bottom - top))
            }
        }
        self.media.update(r.w, r.h);
    }
    #[allow(non_upper_case_globals)]
    pub unsafe fn key(&mut self, sym: u32, mods: u32) {
        let mut m = 0;
        if mods & WLR_MODIFIER_ALT != 0 {
            m |= VTERM_MOD_ALT
        }
        if mods & WLR_MODIFIER_CTRL != 0 {
            m |= VTERM_MOD_CTRL
        }
        if mods & WLR_MODIFIER_SHIFT != 0 {
            m |= VTERM_MOD_SHIFT
        }
        let k = match sym {
            XKB_KEY_Return | XKB_KEY_KP_Enter => VTERM_KEY_ENTER,
            XKB_KEY_Tab | XKB_KEY_ISO_Left_Tab => VTERM_KEY_TAB,
            XKB_KEY_BackSpace => VTERM_KEY_BACKSPACE,
            XKB_KEY_Escape => VTERM_KEY_ESCAPE,
            XKB_KEY_Up => VTERM_KEY_UP,
            XKB_KEY_Down => VTERM_KEY_DOWN,
            XKB_KEY_Left => VTERM_KEY_LEFT,
            XKB_KEY_Right => VTERM_KEY_RIGHT,
            XKB_KEY_Insert => VTERM_KEY_INS,
            XKB_KEY_Delete => VTERM_KEY_DEL,
            XKB_KEY_Home => VTERM_KEY_HOME,
            XKB_KEY_End => VTERM_KEY_END,
            XKB_KEY_Page_Up => VTERM_KEY_PAGEUP,
            XKB_KEY_Page_Down => VTERM_KEY_PAGEDOWN,
            XKB_KEY_F1..=XKB_KEY_F35 => VTERM_KEY_FUNCTION_0 + sym - XKB_KEY_F1,
            _ => 0,
        };
        if k != 0 {
            vterm_keyboard_key(self.em.vt, k, m)
        } else {
            let unicode = xkb_keysym_to_utf32(sym);
            if unicode > 0 {
                vterm_keyboard_unichar(self.em.vt, unicode, m & !VTERM_MOD_SHIFT)
            }
        }
        self.flush()
    }
    pub unsafe fn mouse(&mut self, x: i32, y: i32, button: i32, pressed: bool) {
        vterm_mouse_move(
            self.em.vt,
            ((y - 8) / self.cell.1).clamp(0, self.rows - 1),
            ((x - 10) / self.cell.0).clamp(0, self.cols - 1),
            0,
        );
        if button > 0 {
            vterm_mouse_button(self.em.vt, button, pressed, 0)
        }
        self.flush()
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if !self.exited {
            unsafe {
                kill(-(self.pid() as i32), SIGHUP as i32);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_osc_and_utf8() {
        unsafe {
            let mut em = Emulator::new(4, 40);
            for b in "Привет\x1b]777;3;volu".as_bytes() {
                em.feed(&[*b])
            }
            em.feed(b"me;25\x1b\\\x1b]777;2;pause\x07");
            assert_eq!(em.dirty.commands, ["3;volume;25", "2;pause"]);
            let mut cell = std::mem::zeroed();
            vterm_screen_get_cell(em.screen, VTermPos { row: 0, col: 0 }, &mut cell);
            assert_eq!(cell.chars[0], 'П' as u32);
        }
    }
}
