//! Stdio bridge. Only typed tools below can reach the private ctl socket.
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn tools() -> Vec<Value> {
    let mut list = vec![];
    let mut add = |name: &str, description: &str, fields: &[(&str, Value)]| {
        let properties: serde_json::Map<_, _> = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        let required: Vec<_> = fields.iter().map(|f| f.0).collect();
        list.push(json!({"name":name,"description":description,
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
            "annotations":{"readOnlyHint":name=="state","destructiveHint":matches!(name,"close"|"reload"),"openWorldHint":false}
        }));
    };
    let number = |min: i32, max: i32| json!({"type":"integer","minimum":min,"maximum":max});
    let options = |values: &[&str]| json!({"type":"string","enum":values});
    let panel = json!({"type":"string","pattern":"^[a-zA-Z0-9_-]{1,48}$"});
    add(
        "state",
        "Inspect outputs, desktops, slots, windows and panels. Output 0 denotes the shared canvas.",
        &[],
    );
    add(
        "tv-key",
        "TV navigation. Home opens the menu. OK can launch a configured app.",
        &[("key", options(&crate::config::TV_KEYS))],
    );
    add(
        "desktop",
        "Switch to desktop 1–9 on the selected output or group.",
        &[("number", number(1, 9))],
    );
    add(
        "send",
        "Send the focused window to a desktop without following.",
        &[("number", number(1, 9))],
    );
    add(
        "output",
        "Focus an output by its number.",
        &[("number", number(1, 64))],
    );
    add(
        "move-output",
        "Move the focused window to the visible desktop on another output.",
        &[("number", number(1, 64))],
    );
    add(
        "mode",
        "Use independent desktops, linked numbers or a shared canvas.",
        &[("mode", options(&["independent", "linked", "shared"]))],
    );
    add(
        "select",
        "Focus a slot by ID, including empty slots.",
        &[("slot", number(0, i32::MAX))],
    );
    add(
        "focus-view",
        "Focus a window by ID and switch to its desktop.",
        &[("id", number(1, i32::MAX))],
    );
    add(
        "split",
        "Split the active slot and focus the new empty slot.",
        &[("direction", options(&["right", "down"]))],
    );
    add(
        "resize",
        "Set active branch share as a percent.",
        &[("percent", number(10, 90))],
    );
    add(
        "layout",
        "Set the current desktop layout.",
        &[("layout", options(&crate::config::LAYOUTS))],
    );
    add(
        "ratio",
        "Set master window share.",
        &[("percent", number(10, 90))],
    );
    add(
        "place",
        "Position and size the focused floating window.",
        &[
            ("x", number(0, 1000000)),
            ("y", number(0, 1000000)),
            ("width", number(1, 65535)),
            ("height", number(1, 65535)),
        ],
    );
    add("workspaces", "Toggle desktop previews.", &[]);
    add("overview", "Toggle the window overview.", &[]);
    add(
        "maximize",
        "Toggle maximization of the focused floating window.",
        &[],
    );
    add(
        "gap",
        "Set the current desktop gap in pixels.",
        &[("pixels", number(0, 64))],
    );
    add("panel", "Toggle one panel.", &[("name", panel.clone())]);
    add(
        "focus",
        "Toggle focus between a panel and its last slot.",
        &[("name", panel.clone())],
    );
    add(
        "size",
        "Set panel extent as pixels or percent.",
        &[
            ("name", panel),
            (
                "size",
                json!({"type":"string","pattern":"^[1-9][0-9]{0,4}%?$"}),
            ),
        ],
    );
    for (name, description) in [
        ("next", "Focus next window, slot or panel."),
        ("prev", "Focus previous window, slot or panel."),
        ("terminal", "Open the default interactive terminal."),
        ("fullscreen", "Toggle fullscreen."),
        ("master", "Promote focused window to master."),
        ("join", "Merge active slot into its sibling."),
        ("tv", "Toggle TV mode."),
        ("help", "Toggle searchable key bindings."),
        ("bar", "Toggle the system bar."),
        ("panels", "Toggle all terminal panels."),
        (
            "close",
            "Close the focused window or panel. Unsaved work may be lost.",
        ),
        ("reload", "Reload trusted local config. May restart panels."),
    ] {
        add(name, description, &[]);
    }
    list
}

fn command(list: &[Value], params: &Value) -> Result<String, &'static str> {
    let name = params["name"].as_str().ok_or("missing tool name")?;
    let tool = list
        .iter()
        .find(|t| t["name"] == name)
        .ok_or("unknown tool")?;
    let schema = &tool["inputSchema"];
    let empty = json!({});
    let args = params
        .get("arguments")
        .unwrap_or(&empty)
        .as_object()
        .ok_or("invalid arguments")?;
    let required = schema["required"].as_array().unwrap();
    if args.len() != required.len() {
        return Err("unexpected or missing argument");
    }
    let mut cmd = String::from(name);
    for field in required {
        let k = field.as_str().unwrap();
        let v = args.get(k).ok_or("missing argument")?;
        let spec = &schema["properties"][k];
        cmd.push(' ');
        if spec["type"] == "integer" {
            let n = v.as_i64().ok_or("expected integer")?;
            if !(spec["minimum"].as_i64().unwrap()..=spec["maximum"].as_i64().unwrap()).contains(&n)
            {
                return Err("argument out of range");
            }
            cmd.push_str(&n.to_string());
        } else {
            let s = v.as_str().ok_or("expected string")?;
            let valid = match k {
                "name" => {
                    !s.is_empty()
                        && s.len() <= 48
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                }
                "size" => {
                    s.len() <= 6
                        && s.starts_with(|c: char| matches!(c, '1'..='9'))
                        && crate::config::Size::parse(s).is_ok()
                }
                _ => spec["enum"]
                    .as_array()
                    .is_some_and(|options| options.contains(v)),
            };
            if !valid {
                return Err("invalid value");
            }
            cmd.push_str(s);
        }
    }
    Ok(cmd)
}
fn call(cmd: &str) -> Value {
    let run = || -> io::Result<Value> {
        if cmd != "state" {
            crate::ctl(cmd)?;
        }
        let state = crate::ctl("state")?;
        Ok(serde_json::from_str(&state)?)
    };
    match run() {
        Ok(state) => {
            json!({"structuredContent":state,"content":[{"type":"text","text":state.to_string()}],"isError":false})
        }
        Err(e) => json!({"content":[{"type":"text","text":e.to_string()}],"isError":true}),
    }
}
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
#[derive(PartialEq)]
enum Phase {
    New,
    Initializing,
    Ready,
}
struct Server {
    phase: Phase,
    list: Vec<Value>,
}
impl Server {
    fn request(&mut self, req: &Value) -> Result<Value, (i32, &'static str)> {
        let method = req["method"].as_str().ok_or((-32600, "invalid request"))?;
        let p = &req["params"];
        match method {
            "ping" => Ok(json!({})),
            "initialize" if self.phase == Phase::New => {
                let ver = p["protocolVersion"]
                    .as_str()
                    .ok_or((-32602, "missing protocolVersion"))?;
                let version = if VERSIONS.contains(&ver) {
                    ver
                } else {
                    VERSIONS[0]
                };
                self.phase = Phase::Initializing;
                Ok(
                    json!({"protocolVersion":version,"capabilities":{"tools":{}},
                    "serverInfo":{"name":"miniwm","version":env!("CARGO_PKG_VERSION")}}),
                )
            }
            _ if self.phase != Phase::Ready => Err((-32002, "server not initialized")),
            "tools/list" => Ok(json!({"tools":self.list})),
            "tools/call" => Ok(call(&command(&self.list, p).map_err(|e| (-32602, e))?)),
            _ => Err((-32601, "method not found")),
        }
    }
    fn reply(&mut self, line: &str) -> Option<Value> {
        let error = |id: &Value, code: i32, message: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
        let Ok(req) = serde_json::from_str::<Value>(line) else {
            return Some(error(&Value::Null, -32700, "parse error"));
        };
        let id = &req["id"];
        if req["jsonrpc"] != "2.0"
            || !req["method"].is_string()
            || (req.get("id").is_some() && !(id.is_string() || id.is_i64() || id.is_u64()))
        {
            return Some(error(&Value::Null, -32600, "invalid request"));
        }
        if req.get("id").is_none() {
            if req["method"] == "notifications/initialized" && self.phase == Phase::Initializing {
                self.phase = Phase::Ready;
            }
            return None;
        }
        Some(match self.request(&req) {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err((code, msg)) => error(id, code, msg),
        })
    }
}
pub fn serve(args: &[String]) -> Result<(), String> {
    match args {
        [] => {}
        [flag, name] if flag == "--display" && !name.is_empty() && !name.contains('/') => {
            std::env::set_var("WAYLAND_DISPLAY", name)
        }
        _ => return Err(crate::USAGE.into()),
    }
    let mut server = Server {
        phase: Phase::New,
        list: tools(),
    };
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        if let Some(reply) = server.reply(&line.map_err(|e| e.to_string())?) {
            writeln!(out, "{reply}")
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
