//! Rasterize once per grapheme/style. Colour and cursor changes reuse masks.
use crate::native::*;
use std::{collections::HashMap, ffi::CString};

struct Glyph {
    mask: Vec<u8>,
    stride: usize,
}
type Key = ([u32; 6], i32, u32, u32);
pub struct Font {
    pub width: i32,
    pub height: i32,
    desc: *mut PangoFontDescription,
    layout: *mut PangoLayout,
    cache: HashMap<Key, Glyph>,
    pub misses: u64,
}
impl Font {
    pub fn new(name: &str) -> Self {
        unsafe {
            let desc = pango_font_description_from_string(CString::new(name).unwrap().as_ptr());
            let surface = cairo_image_surface_create(CAIRO_FORMAT_A8, 1, 1);
            let cr = cairo_create(surface);
            let layout = pango_cairo_create_layout(cr);
            pango_layout_set_font_description(layout, desc);
            pango_layout_set_text(layout, c"M".as_ptr(), 1);
            let (mut width, mut height) = (0, 0);
            pango_layout_get_pixel_size(layout, &mut width, &mut height);
            cairo_destroy(cr);
            cairo_surface_destroy(surface);
            Self {
                width: width.clamp(4, 96),
                height: height.clamp(8, 160),
                desc,
                layout,
                cache: HashMap::new(),
                misses: 0,
            }
        }
    }
    unsafe fn rasterize(&mut self, (chars, width, bold, italic): Key) -> Glyph {
        self.misses += 1;
        pango_font_description_set_weight(
            self.desc,
            if bold != 0 {
                PANGO_WEIGHT_BOLD
            } else {
                PANGO_WEIGHT_NORMAL
            },
        );
        pango_font_description_set_style(
            self.desc,
            if italic != 0 {
                PANGO_STYLE_ITALIC
            } else {
                PANGO_STYLE_NORMAL
            },
        );
        pango_layout_set_font_description(self.layout, self.desc);
        let text: String = chars
            .into_iter()
            .take_while(|c| *c != 0)
            .filter_map(char::from_u32)
            .collect();
        pango_layout_set_text(self.layout, text.as_ptr().cast(), text.len() as i32);
        let stride = cairo_format_stride_for_width(CAIRO_FORMAT_A8, width);
        let mut mask = vec![0; (stride * self.height) as usize];
        let surface = cairo_image_surface_create_for_data(
            mask.as_mut_ptr(),
            CAIRO_FORMAT_A8,
            width,
            self.height,
            stride,
        );
        let cr = cairo_create(surface);
        cairo_set_source_rgba(cr, 1., 1., 1., 1.);
        pango_cairo_show_layout(cr, self.layout);
        cairo_surface_flush(surface);
        cairo_destroy(cr);
        cairo_surface_destroy(surface);
        Glyph {
            mask,
            stride: stride as usize,
        }
    }

    pub unsafe fn row(
        &mut self,
        screen: *mut VTermScreen,
        row: i32,
        cols: i32,
        bg_color: u32,
        cursor: Option<i32>,
    ) -> Vec<u32> {
        let pitch = (self.width * cols) as usize;
        let mut pixels = vec![0xff000000 | bg_color; pitch * self.height as usize];
        let mut col = 0;
        while col < cols {
            let mut cell: VTermScreenCell = std::mem::zeroed();
            if vterm_screen_get_cell(screen, VTermPos { row, col }, &mut cell) == 0 {
                col += 1;
                continue;
            }
            let cells = (cell.width as i32).clamp(1, 2).min(cols - col);
            let mut fg = rgb(screen, cell.fg, 0xd7e1eb, bg_color);
            let mut bg = rgb(screen, cell.bg, 0xd7e1eb, bg_color);
            if cell.attrs.reverse() != 0 {
                std::mem::swap(&mut fg, &mut bg)
            }
            if cursor == Some(col) {
                fg = bg;
                bg = 0x94d8c6;
            }
            let key = (
                cell.chars,
                self.width * cells,
                cell.attrs.bold(),
                cell.attrs.italic(),
            );
            let draw = !matches!(cell.chars[0], 0 | 32 | 0xffffffff);
            if draw && !self.cache.contains_key(&key) {
                if self.cache.len() >= 4096 {
                    self.cache.clear()
                }
                let glyph = self.rasterize(key);
                self.cache.insert(key, glyph);
            }
            let glyph = if draw { self.cache.get(&key) } else { None };
            if draw || bg != bg_color || cell.attrs.underline() != 0 || cell.attrs.strike() != 0 {
                for y in 0..self.height as usize {
                    let offset = y * pitch + (col * self.width) as usize;
                    let dest = &mut pixels[offset..offset + key.1 as usize];
                    if (cell.attrs.underline() != 0 && y == self.height as usize - 2)
                        || (cell.attrs.strike() != 0 && y == self.height as usize / 2)
                    {
                        dest.fill(0xff000000 | fg)
                    } else if let Some(g) = glyph {
                        for (pixel, &alpha) in dest.iter_mut().zip(&g.mask[y * g.stride..]) {
                            *pixel = blend(fg, bg, alpha as u32)
                        }
                    } else {
                        dest.fill(0xff000000 | bg)
                    }
                }
            }
            col += cells;
        }
        pixels
    }
}
unsafe fn rgb(screen: *mut VTermScreen, mut color: VTermColor, fg: u32, bg: u32) -> u32 {
    // libvterm's DEFAULT_FG / DEFAULT_BG bit flags precede palette conversion.
    if color.type_ & 2 != 0 {
        return fg;
    }
    if color.type_ & 4 != 0 {
        return bg;
    }
    vterm_screen_convert_color_to_rgb(screen, &mut color);
    u32::from_be_bytes([0, color.rgb.red, color.rgb.green, color.rgb.blue])
}
fn blend(fg: u32, bg: u32, a: u32) -> u32 {
    if a == 0 {
        return 0xff000000 | bg;
    }
    if a == 255 {
        return 0xff000000 | fg;
    }
    let ch = |s: u32| (((fg >> s) & 255) * a + ((bg >> s) & 255) * (255 - a) + 127) / 255;
    0xff000000 | (ch(16) << 16) | (ch(8) << 8) | ch(0)
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            g_object_unref(self.layout.cast());
            pango_font_description_free(self.desc);
        }
    }
}
