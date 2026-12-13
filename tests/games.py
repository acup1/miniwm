"""Model a Qt launcher and SDL stream using separate real Wayland connections."""
import json
import os
import socket
import struct
import subprocess as sp
import time

from session import Session


def words(*items):
    return struct.pack("=" + "I" * len(items), *items)


def string(value):
    raw = value.encode() + b"\0"
    return words(len(raw)) + raw + b"\0" * (-len(raw) % 4)


class Window:
    """Small one-frame xdg-shell client using only Python's standard library."""
    def __init__(self, wm, app_id, pixel):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(4)
        self.sock.connect(str(wm.root / wm.env["WAYLAND_DISPLAY"]))
        self.send(1, 1, words(2))  # wl_display.get_registry
        self.send(1, 0, words(3))  # wl_display.sync
        ids = {}
        while True:
            obj, op, data = self.event()
            if obj == 3:
                break
            if (obj, op) == (2, 0):
                name, length = struct.unpack_from("=II", data)
                interface = data[8:8+length-1].decode()
                if interface in ("wl_compositor", "xdg_wm_base", "wl_shm"):
                    ids[interface] = 4 + len(ids)
                    self.send(2, 0, words(name) + string(interface) + words(1, ids[interface]))
        self.send(ids["wl_compositor"], 0, words(7))
        self.send(ids["xdg_wm_base"], 2, words(8, 7))
        self.send(8, 1, words(9))       # get_toplevel
        self.send(9, 3, string(app_id))
        self.send(7, 6)                 # initial commit
        size = None
        while True:
            obj, op, data = self.event()
            if (obj, op) == (9, 0):
                size = struct.unpack_from("=ii", data)
            if (obj, op) == (8, 0):
                self.send(8, 4, data)   # ack_configure
                break
        assert size == (1280, 720), size
        w, h = size
        with os.fdopen(os.memfd_create("miniwm-game"), "wb", buffering=0) as f:
            f.write(words(pixel) * (w * h))
            self.send(ids["wl_shm"], 0, words(10, w*h*4), f.fileno())
            self.send(10, 0, words(11, 0, w, h, w*4, 1))  # XRGB8888
        self.send(7, 1, words(11, 0, 0))
        self.send(7, 2, words(0, 0, w, h))
        self.send(7, 6)
        wait_for(lambda s: any(v["appId"] == app_id for v in s["windows"]))

    def send(self, obj, op, data=b"", fd=None):
        msg = words(obj, (len(data)+8) << 16 | op) + data
        ancillary = [] if fd is None else [(socket.SOL_SOCKET, socket.SCM_RIGHTS, words(fd))]
        assert self.sock.sendmsg([msg], ancillary) == len(msg)

    def event(self):
        obj, header = struct.unpack("=II", self.sock.recv(8, socket.MSG_WAITALL))
        size = (header >> 16) - 8
        data = self.sock.recv(size, socket.MSG_WAITALL) if size else b""
        assert (obj, header & 0xffff) != (1, 0), data
        return obj, header & 0xffff, data

    def close(self):
        self.sock.close()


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
    launcher = Window(wm, moon, 0x134577)
    focused(moon)
    launcher.close()
    gap = wait_for(lambda s: not s["windows"])
    assert not gap["tv"]["menu"]
    stream = Window(wm, "SDL-stream", 0x32C172)
    focused("SDL-stream")
    assert wm.capture().getpixel((640, 360)) == (50, 193, 114)
    pad(316, 305, 304, 547, 314, 315)
    focused("SDL-stream")
    for key in ("menu", "back", "ok", "right", "start", "select"):
        assert wm.ctl("tv-pad " + key).strip() == "native"
    assert wm.ctl("tv-pointer move 40 30").strip() == "inactive"

    # Transient video surfaces can also disappear while the game stays mapped.
    popup = Window(wm, "SDL-probe", 0xDF2020)
    focused("SDL-probe")
    popup.close()
    wait_for(lambda s: len(s["windows"]) == 1)
    focused("SDL-stream")
    stream.close()
    wait_for(lambda s: not s["windows"] and s["tv"]["menu"])
    stream = Window(wm, "late-stream", 0x32C172)
    focused("late-stream")
    wm.ctl("tv-hold pad guide")
    for _ in range(4):
        time.sleep(.4)
        wm.ctl("tv-hold pad pulse")
    wm.ctl("tv-hold pad up")
    assert state()["tv"]["menu"] and not state()["tv"]["quick"]
    stream.close()
    wait_for(lambda s: not s["windows"])
    late = Window(wm, moon, 0x134577)
    assert state()["tv"]["menu"]  # An explicit Home takes precedence.
    late.close()
    wait_for(lambda s: not s["windows"])
    for name in ("steam_app_123", "example"):
        wm.ctl("tv-key ok")
        game = Window(wm, name, 0xA04060)
        pad(316)
        focused(name)
        wm.ctl("tv-key home")
        game.close()
        wait_for(lambda s: not s["windows"])
    print("Qt to SDL window handover, first frame, transient windows, Steam and XDG games, Guide hold: ok")
