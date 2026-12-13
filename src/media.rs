//! Terminal-local OSC 777 channels. GStreamer decodes on its streaming
//! threads; only the newest available frame is uploaded by the scene thread.
use crate::{layout::Rect, native::*, scene::*};
use std::{
    ffi::{CStr, CString},
    path::Path,
    ptr::{null, null_mut},
    slice,
};
const CHANNELS: usize = 8;
const LIMIT: usize = 4096 * 2160;
type Frame = (i32, i32, Vec<u32>);

fn dimensions(w: i32, h: i32) -> bool {
    w > 0 && h > 0 && (w as usize).saturating_mul(h as usize) <= LIMIT && w <= 8192 && h <= 8192
}
fn local(root: Option<&Path>, arg: &str) -> Result<CString, String> {
    let root = root.ok_or("local media disabled: set media-root")?;
    let file = root.join(arg).canonicalize().map_err(|e| e.to_string())?;
    if !file.starts_with(root) || !file.is_file() {
        return Err("media outside media-root".into());
    }
    CString::new(file.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())
}
unsafe fn image(p: *mut GdkPixbuf) -> Result<Frame, String> {
    if p.is_null() {
        return Err("cannot decode image".into());
    }
    let (w, h) = (gdk_pixbuf_get_width(p), gdk_pixbuf_get_height(p));
    if !dimensions(w, h) {
        return Err("image too large".into());
    }
    let (n, stride) = (
        gdk_pixbuf_get_n_channels(p) as usize,
        gdk_pixbuf_get_rowstride(p) as usize,
    );
    let data = gdk_pixbuf_get_pixels(p);
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for rgb in slice::from_raw_parts(data.add(y * stride), w as usize * n).chunks_exact(n) {
            let color = u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]);
            pixels.push(premul(color, rgb.get(3).copied().unwrap_or(255) as u32));
        }
    }
    Ok((w, h, pixels))
}
unsafe fn file_image(path: CString) -> Result<Frame, String> {
    let (mut w, mut h) = (0, 0);
    gdk_pixbuf_get_file_info(path.as_ptr(), &mut w, &mut h);
    if !dimensions(w, h) {
        return Err("invalid or oversized image".into());
    }
    let p = gdk_pixbuf_new_from_file(path.as_ptr(), null_mut());
    let result = image(p);
    if !p.is_null() {
        g_object_unref(p.cast())
    }
    result
}
unsafe fn inline_png(data: &str) -> Result<Frame, String> {
    let txt = CString::new(data).map_err(|e| e.to_string())?;
    let mut len = 0;
    let bytes = g_base64_decode(txt.as_ptr(), &mut len);
    if bytes.is_null() {
        return Err("invalid base64".into());
    }
    let result = (|| {
        let d = slice::from_raw_parts(bytes, len as usize);
        if d.len() < 24
            || !d.starts_with(b"\x89PNG\r\n\x1a\n")
            || !dimensions(
                i32::from_be_bytes(d[16..20].try_into().unwrap()),
                i32::from_be_bytes(d[20..24].try_into().unwrap()),
            )
        {
            return Err("invalid or oversized PNG".into());
        }
        let loader = gdk_pixbuf_loader_new_with_type(c"png".as_ptr(), null_mut());
        if loader.is_null() {
            return Err("missing PNG loader".into());
        }
        let wrote = gdk_pixbuf_loader_write(loader, bytes, len, null_mut());
        let closed = gdk_pixbuf_loader_close(loader, null_mut());
        let result = if wrote != 0 && closed != 0 {
            image(gdk_pixbuf_loader_get_pixbuf(loader))
        } else {
            Err("PNG decode failed".into())
        };
        g_object_unref(loader.cast());
        result
    })();
    g_free(bytes.cast());
    result
}

struct Player {
    pipe: *mut GstElement,
    video: *mut GstAppSink,
    bus: *mut GstBus,
    probe: *mut GstAppSink,
    audio_bytes: u64,
    volume: f64,
    state: &'static str,
    looping: bool,
}
impl Player {
    unsafe fn open(path: CString) -> Result<Self, String> {
        gst_init(null_mut(), null_mut());
        let pipe = gst_element_factory_make(c"playbin".as_ptr(), null());
        if pipe.is_null() {
            return Err("playbin unavailable".into());
        }
        gst_object_ref_sink(pipe.cast());
        let mut p = Self {
            pipe,
            bus: gst_element_get_bus(pipe),
            video: null_mut(),
            probe: null_mut(),
            audio_bytes: 0,
            volume: 1.,
            state: "playing",
            looping: false,
        };
        p.video = Self::sink()?;
        let caps=gst_caps_from_string(c"video/x-raw,format=BGRA,width=(int)[1,4096],height=(int)[1,2160],pixel-aspect-ratio=1/1".as_ptr());
        gst_app_sink_set_caps(p.video, caps);
        gst_mini_object_unref(caps.cast());
        // Explicit headless test mode counts decoded PCM instead of opening a sound device.
        if std::env::var_os("MINIWM_AUDIO_PROBE").is_some() {
            p.probe = Self::sink()?;
            g_object_set(pipe.cast(), c"audio-sink".as_ptr(), p.probe, null::<i8>());
        }
        let uri = g_filename_to_uri(path.as_ptr(), null(), null_mut());
        if uri.is_null() {
            return Err("invalid file name".into());
        }
        g_object_set(
            pipe.cast(),
            c"uri".as_ptr(),
            uri,
            c"video-sink".as_ptr(),
            p.video,
            null::<i8>(),
        );
        g_free(uri.cast());
        p.change(GST_STATE_PLAYING, "playing")?;
        Ok(p)
    }
    unsafe fn sink() -> Result<*mut GstAppSink, String> {
        let sink = gst_element_factory_make(c"appsink".as_ptr(), null()).cast::<GstAppSink>();
        if sink.is_null() {
            return Err("appsink unavailable".into());
        }
        gst_object_ref_sink(sink.cast());
        gst_app_sink_set_max_buffers(sink, 2);
        gst_app_sink_set_drop(sink, 1);
        gst_app_sink_set_wait_on_eos(sink, 0);
        Ok(sink)
    }
    unsafe fn change(&mut self, state: GstState, name: &'static str) -> Result<(), String> {
        if gst_element_set_state(self.pipe, state) == GST_STATE_CHANGE_FAILURE {
            return Err("media state change failed".into());
        }
        self.state = name;
        Ok(())
    }
    unsafe fn seek(&self, ms: i64) -> Result<(), String> {
        if !(0..=86_400_000).contains(&ms)
            || gst_element_seek_simple(
                self.pipe,
                GST_FORMAT_TIME,
                GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                ms * 1_000_000,
            ) == 0
        {
            Err("seek failed".into())
        } else {
            Ok(())
        }
    }
    unsafe fn poll(&mut self) -> Option<Frame> {
        let msg = gst_bus_pop_filtered(self.bus, GST_MESSAGE_ERROR | GST_MESSAGE_EOS);
        if !msg.is_null() {
            if (*msg).type_ == GST_MESSAGE_ERROR {
                let mut err = null_mut();
                gst_message_parse_error(msg, &mut err, null_mut());
                if !err.is_null() {
                    eprintln!(
                        "media: {}",
                        CStr::from_ptr((*err).message).to_string_lossy()
                    );
                    g_error_free(err)
                }
                self.state = "error";
            } else if !self.looping || self.seek(0).is_err() {
                self.state = "ended"
            }
            gst_mini_object_unref(msg.cast());
        }
        if !self.probe.is_null() {
            let sample = gst_app_sink_try_pull_sample(self.probe, 0);
            if !sample.is_null() {
                self.audio_bytes += gst_buffer_get_size(gst_sample_get_buffer(sample));
                gst_mini_object_unref(sample.cast())
            }
        }
        let s = if self.state == "paused" {
            gst_app_sink_try_pull_preroll(self.video, 0)
        } else {
            gst_app_sink_try_pull_sample(self.video, 0)
        };
        if s.is_null() {
            return None;
        }
        let caps = gst_caps_get_structure(gst_sample_get_caps(s), 0);
        let (mut w, mut h) = (0, 0);
        gst_structure_get_int(caps, c"width".as_ptr(), &mut w);
        gst_structure_get_int(caps, c"height".as_ptr(), &mut h);
        let buf = gst_sample_get_buffer(s);
        let result = if dimensions(w, h) && gst_buffer_get_size(buf) == (w * h * 4) as u64 {
            let mut px = vec![0u32; (w * h) as usize];
            gst_buffer_extract(buf, 0, px.as_mut_ptr().cast(), (w * h * 4) as u64);
            Some((w, h, px))
        } else {
            None
        };
        gst_mini_object_unref(s.cast());
        result
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            gst_element_set_state(self.pipe, GST_STATE_NULL);
            gst_object_unref(self.bus.cast());
            gst_object_unref(self.pipe.cast());
            for sink in [self.video, self.probe] {
                if !sink.is_null() {
                    gst_object_unref(sink.cast())
                }
            }
        }
    }
}

struct Channel {
    view: Sprite,
    player: Option<Player>,
    area: Rect,
    frame: (i32, i32),
    frames: u64,
}
impl Channel {
    unsafe fn show(&mut self, (w, h, px): Frame) {
        self.frame = (w, h);
        self.frames += 1;
        upload(self.view, w, h, px);
    }
    unsafe fn clear(&mut self) {
        self.frame = (0, 0);
        self.frames = 0;
        self.player = None;
        wlr_scene_buffer_set_buffer(self.view, null_mut());
    }
    unsafe fn place(&self, w: i32, h: i32) {
        let (fw, fh) = self.frame;
        if fw == 0 {
            return;
        }
        let a = self.area;
        let (x, y, width, height) = (a.x * w / 100, a.y * h / 100, a.w * w / 100, a.h * h / 100);
        let zoom = (width as f64 / fw as f64).min(height as f64 / fh as f64);
        let (dw, dh) = (
            ((fw as f64 * zoom) as i32).max(1),
            ((fh as f64 * zoom) as i32).max(1),
        );
        position(
            self.view,
            Rect::new(x + (width - dw) / 2, y + (height - dh) / 2, dw, dh),
        )
    }
}
pub struct Media([Channel; CHANNELS]);
impl Media {
    pub unsafe fn new(parent: Layer) -> Self {
        Self(std::array::from_fn(|_| Channel {
            view: sprite(parent),
            area: Rect::new(0, 0, 100, 100),
            player: None,
            frame: (0, 0),
            frames: 0,
        }))
    }
    pub unsafe fn command(&mut self, root: Option<&Path>, cmd: &str) -> Result<(), String> {
        let mut fields = cmd.splitn(3, ';');
        let id = fields
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or("missing channel")?;
        let ch = self.0.get_mut(id).ok_or("invalid channel")?;
        let op = fields.next().ok_or("missing operation")?;
        let arg = fields.next().unwrap_or("");
        match op {
            "stop" => ch.clear(),
            "image" | "png" => {
                let frame = if op == "png" {
                    inline_png(arg)?
                } else {
                    file_image(local(root, arg)?)?
                };
                ch.clear();
                ch.show(frame);
            }
            "play" => {
                let p = Player::open(local(root, arg)?)?;
                ch.clear();
                ch.player = Some(p);
            }
            "place" => {
                let values = arg
                    .split(';')
                    .map(str::parse::<i32>)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| "invalid rectangle")?;
                let [x, y, w, h] = values[..] else {
                    return Err("expected x;y;width;height".into());
                };
                if x < 0
                    || y < 0
                    || !(1..=100).contains(&w)
                    || !(1..=100).contains(&h)
                    || x > 100 - w
                    || y > 100 - h
                {
                    return Err("rectangle outside terminal".into());
                }
                ch.area = Rect::new(x, y, w, h)
            }
            _ => {
                let p = ch.player.as_mut().ok_or("inactive channel")?;
                match op {
                    "pause" => p.change(GST_STATE_PAUSED, "paused")?,
                    "resume" => p.change(GST_STATE_PLAYING, "playing")?,
                    "seek" => p.seek(arg.parse().map_err(|_| "expected milliseconds")?)?,
                    "volume" => {
                        let v = arg
                            .parse::<u8>()
                            .ok()
                            .filter(|v| *v <= 100)
                            .ok_or("expected volume 0..100")?;
                        p.volume = v as f64 / 100.;
                        g_object_set(p.pipe.cast(), c"volume".as_ptr(), p.volume, null::<i8>());
                    }
                    "loop" => {
                        p.looping = match arg {
                            "1" => true,
                            "0" => false,
                            _ => return Err("expected loop 0 or 1".into()),
                        }
                    }
                    _ => return Err("unknown OSC 777 operation".into()),
                }
            }
        }
        Ok(())
    }
    pub unsafe fn update(&mut self, w: i32, h: i32) {
        for c in &mut self.0 {
            if let Some(frame) = c.player.as_mut().and_then(|p| p.poll()) {
                c.show(frame)
            }
            c.place(w, h)
        }
    }
    pub fn status(&self) -> String {
        let mut s = String::new();
        for (i, c) in self.0.iter().enumerate() {
            if let Some(p) = &c.player {
                let mut pos = 0;
                unsafe {
                    gst_element_query_position(p.pipe, GST_FORMAT_TIME, &mut pos);
                }
                s += &format!(
                    " ch{i}={} volume={:.0} ms={} video={} pcm={} loop={}",
                    p.state,
                    p.volume * 100.,
                    pos / 1_000_000,
                    c.frames,
                    p.audio_bytes,
                    p.looping
                );
            } else if c.frame.0 > 0 {
                s += &format!(" ch{i}=image")
            }
        }
        s
    }
}
