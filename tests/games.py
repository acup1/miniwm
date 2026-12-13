"""Model a Qt launcher and SDL stream using separate real Wayland connections."""
import json
import struct
import subprocess as sp
import time

from session import Session
from xdg import Window


def window(app_id, pixel):
    client = Window(wm, app_id, pixel)
    wait_for(lambda s: any(v["appId"] == app_id for v in s["windows"]))
    return client


def state():
    return json.loads(wm.ctl("state"))


def wait_for(predicate):
    for _ in range(160):
        s = state()
        if predicate(s):
            return s
        time.sleep(.025)
    raise AssertionError(s)


def focused(name):
    s = state()
    assert not s["tv"]["menu"] and not s["tv"]["quick"] and s["fullscreen"], s
    assert [v["appId"] for v in s["windows"] if v["focused"] and v["visible"] and v["game"]] == [name]


def pad(*codes):
    path = wm.root / "events"
    path.write_bytes(b"".join(struct.pack("@llHHi", 0, 0, 1, code, value)
                              for code in codes for value in (1, 0)))
    sp.run(["./miniwm-remote", "input", path], env=wm.env, check=True, timeout=4)


session = Session("tv-app Moonlight | exec sleep 30\n", tv=True)
apps = session.root / "share/applications"
apps.mkdir(parents=True)
(apps / "example.desktop").write_text(
    "[Desktop Entry]\nType=Application\nName=Example\nExec=example\nCategories=Game;ActionGame;\n")
with session as wm:
    moon = "com.moonlight_stream.Moonlight"
    wm.ctl("tv-key ok")
    launcher = window(moon, 0x134577)
    focused(moon)
    desk = state()["windows"][0]["slot"]
    launcher.close()
    gap = wait_for(lambda s: not s["windows"])
    assert not gap["tv"]["menu"]
    stream = window("SDL-stream", 0x32C172)
    focused("SDL-stream")
    assert state()["windows"][0]["slot"] == desk
    assert wm.capture().getpixel((640, 360)) == (50, 193, 114)
    pad(316, 305, 304, 547, 314, 315)
    focused("SDL-stream")
    for key in ("menu", "back", "ok", "right", "start", "select"):
        assert wm.ctl("tv-pad " + key).strip() == "native"
    assert wm.ctl("tv-pointer move 40 30").strip() == "inactive"

    # Transient video surfaces can also disappear while the game stays mapped.
    popup = window("SDL-probe", 0xDF2020)
    focused("SDL-probe")
    assert {v["slot"] for v in state()["windows"]} == {desk}
    stream.present(0x20B060)
    popup.close()
    wait_for(lambda s: len(s["windows"]) == 1)
    focused("SDL-stream")
    stream.present(0x32C172)
    assert wm.capture().getpixel((640, 360)) == (50, 193, 114)
    stream.close()
    wait_for(lambda s: not s["windows"] and s["tv"]["menu"])
    stream = window("late-stream", 0x32C172)
    focused("late-stream")
    wm.ctl("tv-hold pad guide")
    for _ in range(4):
        time.sleep(.4)
        wm.ctl("tv-hold pad pulse")
    wm.ctl("tv-hold pad up")
    assert state()["tv"]["menu"] and not state()["tv"]["quick"]
    stream.close()
    wait_for(lambda s: not s["windows"])
    late = window(moon, 0x134577)
    assert state()["tv"]["menu"]  # An explicit Home takes precedence.
    late.close()
    wait_for(lambda s: not s["windows"])
    for name in ("steam_app_123", "example"):
        wm.ctl("tv-key ok")
        game = window(name, 0xA04060)
        pad(316)
        focused(name)
        wm.ctl("tv-key home")
        game.close()
        wait_for(lambda s: not s["windows"])
    print("Qt to SDL window handover, first frame, transient windows, Steam and XDG games, Guide hold: ok")
