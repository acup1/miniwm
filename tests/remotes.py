from session import Session
import json
import struct
import subprocess as sp


with Session() as wm:
    def tv():
        return json.loads(wm.ctl("state"))["tv"]

    def events(*data):
        path = wm.root / "events"
        path.write_bytes(b"".join(struct.pack("@llHHi", 0, 0, *entry) for entry in data))
        sp.run(["./miniwm-remote", "input", path], env=wm.env, check=True, timeout=4)

    events((1,315,1), (3,17,1), (3,17,0), (1,547,1), (1,547,0))
    assert tv()["selection"] == 0
    events((1,305,1))
    assert not tv()["enabled"]
    events((1,172,1), (1,106,1), (1,106,0))
    assert tv()["selection"] == 1
    log = """DEBUG: [1] key pressed: root menu (9) current(ff) duration(0)
DEBUG: [2] key pressed: right (4) current(ff) duration(0)
DEBUG: [3] key pressed: right (4, 0)
DEBUG: [4] key released: right (4) D:96ms
DEBUG: [5] key pressed: down (2, 0)
"""
    sp.run(["./miniwm-remote", "cec", "--stdin"], input=log, text=True, env=wm.env, check=True, timeout=4)
    assert tv()["selection"] == 1
    print("replayed gamepad and remote input_event records + libCEC debug messages: ok")

# Use a real Wayland client and check the button press and release on its seat.
import time
with Session('tv-app Flower | WAYLAND_DEBUG=client weston-flower 2>"$HOME/wayland.log"\n', tv=True) as wm:
    def pointer():
        return tv()["pointer"]

    events((3, 0, 32000))
    assert pointer() is None
    events((1, 304, 1))
    for _ in range(150):
        if not tv()["menu"]:
            break
        time.sleep(.025)
    assert not tv()["menu"]
    events((3, 0, 800), (3, 1, -700))
    assert pointer() is None
    events((3, 0, 28000))
    first = pointer()
    assert first
    events((3, 1, 32000))
    second = pointer()
    assert second["y"] > first["y"]
    for _ in range(20):
        pt = pointer()
        dx, dy = [max(-90, min(90, goal - pt[axis])) for axis, goal in (("x", 80), ("y", 80))]
        wm.ctl(f"tv-pointer move {dx} {dy}")
        if abs(dx)+abs(dy) < 1:
            break
    events((1, 304, 1))
    time.sleep(.1)
    trace = (wm.root / "wayland.log").read_text()
    assert any("wl_pointer" in l and ".button(" in l and "272, 1" in l for l in trace.splitlines()), trace[-600:]
    assert any("wl_pointer" in l and ".button(" in l and "272, 0" in l for l in trace.splitlines())
    events((3,16,1))
    assert pointer() is None
    events((1,316,1), (3,0,32000))
    assert tv()["quick"] and pointer() is None
    print("Left stick dead zone, X/Y movement, seat click, D-pad and Guide guard: ok")
