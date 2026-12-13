use crate::native::*;
use std::{collections::HashMap, ffi::CString, path::PathBuf};
pub const DEFAULTS: &str = include_str!("../miniwm.conf");
pub const TV_KEYS: [&str; 13] = [
    "home", "back", "left", "right", "up", "down", "ok", "play", "stop", "exit", "menu", "pair",
    "settings",
];
pub const LAYOUTS: [&str; 5] = ["auto", "wide", "tall", "mono", "floating"];
#[derive(Clone, Copy, Debug)]
pub enum Size {
    Px(i32),
    Percent(i32),
}
impl Size {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.strip_suffix('%') {
            Some(v) => Ok(Self::Percent(number(v, 1, 100)?)),
            None => Ok(Self::Px(number(s, 1, 65535)?)),
        }
    }
    pub fn pixels(self, total: i32) -> i32 {
        match self {
            Self::Px(n) => n,
            Self::Percent(n) => n * total / 100,
        }
    }
}
#[derive(Clone)]
pub struct Panel {
    pub name: String,
    pub side: String,
    pub size: Size,
    pub min_w: i32,
    pub min_h: i32,
    pub command: String,
    pub hold: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Independent,
    Linked,
    Shared,
}
impl Mode {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "independent" => Ok(Self::Independent),
            "linked" => Ok(Self::Linked),
            "shared" => Ok(Self::Shared),
            _ => Err("expected independent, linked or shared".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Independent => "independent",
            Self::Linked => "linked",
            Self::Shared => "shared",
        }
    }
}
#[derive(Clone, Debug)]
pub enum Action {
    Next,
    Prev,
    Master,
    Cycle,
    Shrink,
    Grow,
    Fullscreen,
    Panels,
    Close,
    Reload,
    Quit,
    Exec(String),
    DesktopFile(PathBuf),
    Terminal(String),
    Layout(String),
    Ratio(i32),
    Gap(i32),
    Size(String, Size),
    Panel(String),
    Focus(String),
    Split(bool),
    Join,
    Resize(i32),
    Overview,
    Workspaces,
    Maximize,
    Place(i32, i32, i32, i32),
    Status,
    State,
    Help,
    Bar,
    Tv,
    TvKey(String),
    Desktop(u8),
    Send(u8),
    Output(usize),
    MoveOutput(usize),
    Mode(Mode),
    Select(u32),
    FocusView(usize),
}
fn number(s: &str, min: i32, max: i32) -> Result<i32, String> {
    s.parse()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("expected {min}..{max}, got {s}"))
}
fn word(s: &str) -> (&str, &str) {
    s.split_once(char::is_whitespace)
        .map(|(a, b)| (a, b.trim_start()))
        .unwrap_or((s, ""))
}
fn layout(s: &str) -> Result<String, String> {
    LAYOUTS
        .contains(&s)
        .then(|| s.to_owned())
        .ok_or_else(|| format!("invalid layout: {s}"))
}
impl Action {
    pub fn parse(s: &str) -> Result<Self, String> {
        use Action::*;
        let (cmd, arg) = word(s.trim());
        Ok(match (cmd, arg) {
            ("next", "") => Next,
            ("prev", "") => Prev,
            ("master", "") => Master,
            ("cycle", "") => Cycle,
            ("shrink", "") => Shrink,
            ("grow", "") => Grow,
            ("fullscreen", "") => Fullscreen,
            ("panels", "") => Panels,
            ("close", "") => Close,
            ("reload", "") => Reload,
            ("quit", "") => Quit,
            ("overview", "") => Overview,
            ("workspaces", "") => Workspaces,
            ("maximize", "") => Maximize,
            ("place", s) => {
                let parts: Vec<_> = s.split_whitespace().collect();
                let [x, y, w, h] = parts.as_slice() else {
                    return Err("expected X Y WIDTH HEIGHT".into());
                };
                Place(
                    number(x, 0, 1000000)?,
                    number(y, 0, 1000000)?,
                    number(w, 1, 65535)?,
                    number(h, 1, 65535)?,
                )
            }
            ("status", "") => Status,
            ("state", "") => State,
            ("help", "") => Help,
            ("bar", "") => Bar,
            ("tv", "") => Tv,
            ("tv-key", k) if TV_KEYS.contains(&k) => TvKey(k.into()),
            ("desktop", s) => Desktop(number(s, 1, 9)? as u8),
            ("send", s) => Send(number(s, 1, 9)? as u8),
            ("output", s) => Output(number(s, 1, 64)? as usize),
            ("move-output", s) => MoveOutput(number(s, 1, 64)? as usize),
            ("mode", s) => Mode(crate::config::Mode::parse(s)?),
            ("select", s) => Select(number(s, 0, i32::MAX)? as u32),
            ("focus-view", s) => FocusView(number(s, 1, i32::MAX)? as usize),
            ("exec", s) if !s.is_empty() => Exec(s.into()),
            ("terminal", s) => Terminal(if s.is_empty() {
                r#"exec "${SHELL:-/bin/sh}" -i"#.into()
            } else {
                s.into()
            }),
            ("layout", s) => Layout(layout(s)?),
            ("ratio", s) => Ratio(number(s, 10, 90)?),
            ("gap", s) => Gap(number(s, 0, 64)?),
            ("split", "right") => Split(true),
            ("split", "down") => Split(false),
            ("resize", s) => Resize(number(s, 10, 90)?),
            ("join", "") => Join,
            ("size", s) => {
                let (name, v) = word(s);
                Size(name.into(), crate::config::Size::parse(v)?)
            }
            ("panel", s) if !s.is_empty() => Panel(s.into()),
            ("focus", s) if !s.is_empty() => Focus(s.into()),
            _ => return Err(format!("invalid action: {s}")),
        })
    }
}
#[derive(Clone)]
pub struct Tiling {
    pub layout: String,
    pub gap: i32,
    pub ratio: i32,
    pub breakpoint: i32,
}
pub struct Config {
    pub mode: Mode,
    pub bar: bool,
    pub hide_panels: bool,
    pub tv_commands: Vec<(String, String)>,
    pub tv_pair: Option<String>,
    pub tv_apps: Vec<(String, String)>,
    pub shortcuts: Vec<(String, String)>,
    pub panels: Vec<Panel>,
    pub binds: HashMap<(u32, u32), Action>,
    pub border: i32,
    pub radius: i32,
    pub duration: u64,
    pub background: u32,
    pub active: u32,
    pub inactive: u32,
    pub surface: u32,
    pub font: String,
    pub tiling: Tiling,
    pub startup: Option<Action>,
    pub media_root: Option<PathBuf>,
}
fn color(v: &str) -> Result<u32, String> {
    if v.len() != 6 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("expected RRGGBB: {v}"));
    }
    Ok(u32::from_str_radix(v, 16).unwrap())
}
fn chord(s: &str) -> Result<(u32, u32), String> {
    let mut keys = s.rsplit('+');
    let key = CString::new(keys.next().unwrap()).map_err(|e| e.to_string())?;
    let sym = unsafe {
        xkb_keysym_to_lower(xkb_keysym_from_name(
            key.as_ptr(),
            XKB_KEYSYM_CASE_INSENSITIVE,
        ))
    };
    if sym == 0 {
        return Err(format!("invalid key: {s}"));
    }
    let mut mods = 0;
    for m in keys {
        mods |= match m.to_ascii_lowercase().as_str() {
            "super" => WLR_MODIFIER_LOGO,
            "alt" => WLR_MODIFIER_ALT,
            "ctrl" => WLR_MODIFIER_CTRL,
            "shift" => WLR_MODIFIER_SHIFT,
            _ => return Err(format!("invalid modifier: {m}")),
        }
    }
    Ok((mods, sym))
}
impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c = Self {
            panels: vec![],
            binds: HashMap::new(),
            bar: false,
            hide_panels: false,
            tv_commands: vec![],
            tv_pair: None,
            tv_apps: vec![],
            mode: Mode::Independent,
            shortcuts: vec![],
            tiling: Tiling {
                layout: "auto".into(),
                gap: 4,
                ratio: 58,
                breakpoint: 880,
            },
            border: 0,
            radius: 14,
            duration: 210,
            background: 0x151920,
            active: 0x384353,
            inactive: 0x222931,
            surface: 0x1b2029,
            font: "monospace 11".into(),
            startup: None,
            media_root: None,
        };
        let mut refs = vec![];
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, v) = word(line);
            let mut parse = || -> Result<(), String> {
                if v.is_empty() || line.len() > 4096 || line.contains('\0') {
                    return Err("missing or invalid value".into());
                }
                match key {
                    "mode" => c.mode = Mode::parse(v)?,
                    "panels" => {
                        c.hide_panels = match v {
                            "hidden" => true,
                            "auto" => false,
                            _ => return Err("expected hidden or auto".into()),
                        }
                    }
                    "bar" => {
                        c.bar = match v {
                            "on" => true,
                            "off" => false,
                            _ => return Err("expected on or off".into()),
                        }
                    }
                    "gap" => c.tiling.gap = number(v, 0, 64)?,
                    "border" => c.border = number(v, 0, 12)?,
                    "radius" => c.radius = number(v, 0, 64)?,
                    "animation" => c.duration = number(v, 0, 1200)? as u64,
                    "ratio" => c.tiling.ratio = number(v, 10, 90)?,
                    "breakpoint" => c.tiling.breakpoint = number(v, 0, 65535)?,
                    "layout" => c.tiling.layout = layout(v)?,
                    "font" => c.font = v.replace(":size=", " "),
                    "active" => c.active = color(v)?,
                    "inactive" => c.inactive = color(v)?,
                    "surface" => c.surface = color(v)?,
                    "background" => c.background = color(v)?,
                    "media-root" => {
                        let path = PathBuf::from(v).canonicalize().map_err(|e| e.to_string())?;
                        if !path.is_dir() {
                            return Err("expected media directory".into());
                        }
                        c.media_root = Some(path);
                    }
                    "tv-pair" if !v.is_empty() => c.tv_pair = Some(v.to_owned()),
                    "tv-app" | "tv-command" => {
                        let items = if key == "tv-app" {
                            &mut c.tv_apps
                        } else {
                            &mut c.tv_commands
                        };
                        let (name, cmd) = v.split_once('|').ok_or("expected title | command")?;
                        if name.trim().is_empty() || cmd.trim().is_empty() || items.len() >= 32 {
                            return Err("invalid TV application".into());
                        }
                        items.push((name.trim().into(), cmd.trim().into()));
                    }
                    "startup" => {
                        c.startup = Some(if v == "tv" || word(v).0 == "terminal" {
                            Action::parse(v)?
                        } else {
                            Action::Exec(v.into())
                        })
                    }
                    "panel" | "panel-hold" => {
                        let (name, v) = word(v);
                        let (side, v) = word(v);
                        let (size, v) = word(v);
                        let (min, cmd) = word(v);
                        if !name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                            || name.len() > 48
                            || c.panels.iter().any(|p| p.name == name)
                            || !matches!(side, "left" | "right" | "top" | "bottom")
                            || cmd.is_empty()
                            || c.panels.len() >= 16
                        {
                            return Err("invalid or duplicate panel".into());
                        }
                        let (w, h) = min.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
                        c.panels.push(Panel {
                            name: name.into(),
                            side: side.into(),
                            size: Size::parse(size)?,
                            min_w: number(w, 0, 65535)?,
                            min_h: number(h, 0, 65535)?,
                            command: cmd.into(),
                            hold: key == "panel-hold",
                        });
                    }
                    "bind" => {
                        let (k, v) = word(v);
                        let action = Action::parse(v)?;
                        if let Action::Focus(s) | Action::Panel(s) | Action::Size(s, _) = &action {
                            refs.push((i + 1, s.clone()))
                        }
                        c.shortcuts.push((k.into(), v.into()));
                        if matches!(action, Action::Status | Action::State)
                            || c.binds.insert(chord(k)?, action).is_some()
                        {
                            return Err("invalid or duplicate binding".into());
                        }
                    }
                    _ => return Err(format!("unknown setting {key}")),
                }
                Ok(())
            };
            parse().map_err(|e| format!("line {}: {e}", i + 1))?;
        }
        for (i, name) in refs {
            if !c.panels.iter().any(|p| p.name == name) {
                return Err(format!("line {i}: unknown panel '{name}'"));
            }
        }
        if c.binds.is_empty() && c.panels.is_empty() && c.startup.is_none() && c.tv_apps.is_empty()
        {
            return Err("empty config".into());
        }
        Ok(c)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate() {
        assert!(Config::parse(DEFAULTS).is_ok());
        for v in [
            "",
            "gap 10",
            "startup x\ngap -1",
            "bind Super+a next\nbind Super+A prev",
            "bind Super+a panel absent",
            "panel test top 101% 0x0 top",
            "panel a left 10 0x0 sh\npanel a right 20 0x0 sh",
            "startup terminal\nactive aa00fg",
        ] {
            assert!(Config::parse(v).is_err(), "{v}");
        }
    }
}
