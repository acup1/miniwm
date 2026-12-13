import json
import subprocess as sp
from session import Session


def send(method, params=None, notify=False):
    req = dict(jsonrpc="2.0", method=method, params=params or {})
    if not notify:
        req["id"] = 42
    print(json.dumps(req), file=server.stdin, flush=True)
    if not notify:
        reply = json.loads(server.stdout.readline())
        assert reply["id"] == 42
        return reply


def tool(key, **args):
    return send("tools/call", dict(name=key, arguments=args))


def call(key, **args):
    res = tool(key, **args)["result"]
    assert not res["isError"], res
    assert json.loads(res["content"][0]["text"]) == res["structuredContent"]
    return res["structuredContent"]


with Session("panel shell bottom 25% 0x0 exec cat\n") as wm, sp.Popen(
    ["./miniwm", "mcp", "--display", "wayland-0"], env=wm.env,
    stdin=sp.PIPE, stdout=sp.PIPE, text=True
) as server:
    assert send("initialize", dict(protocolVersion="2025-11-25"))["result"]["capabilities"] == {"tools": {}}
    send("notifications/initialized", notify=True)
    names = {t["name"] for t in send("tools/list")["result"]["tools"]}
    assert "exec" not in names and "quit" not in names and "state" in names
    assert call("state")["windows"] == []
    assert call("size", name="shell", size="30%")["panels"][0]["visible"]
    assert call("panel", **{"name":"shell"})["panels"][0]["visible"] is False
    assert len(call("split", direction="right")["desktops"][0]["slots"]) == 2
    slot = call("state")["slot"]
    win = call("terminal")["windows"][0]
    assert win["slot"] == slot
    assert not call("send", number=4)["windows"][0]["visible"]
    assert call("focus-view", id=win["id"])["desktop"] == 4
    assert call("select", slot=slot)["desktop"] == 1
    assert call("output", number=2)["output"] == 2
    assert call("mode", mode="linked")["mode"] == "linked"
    assert tool("join")["result"]["isError"]
    for bad in (tool("exec"), tool("gap", pixels=-1), tool("desktop", number=True),
                tool("terminal", command="true"), tool("panel", **{"name":"bad\nquit"})):
        assert bad["error"]["code"] == -32602, bad
    server.stdin.close()
    assert server.wait(timeout=3) == 0
    print(f"MCP handshake, {len(names)} tools, state, transitions, validation: ok")
