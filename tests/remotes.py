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
    assert first and not tv()["cursorHidden"]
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
    time.sleep(3.2)
    assert pointer() is None and tv()["cursorHidden"]
    events((3, 0, 28000))
    assert pointer() and not tv()["cursorHidden"]
    events((3,16,1))
    assert pointer() is None and tv()["cursorHidden"]
    events((1,316,1), (3,0,32000))
    assert tv()["quick"] and pointer() is None
    print("Left stick dead zone, X/Y movement, seat click, D-pad and Guide guard: ok")

# Feed a live event stream to distinguish a tap, a sustained hold and a
# controller unplug. A list reordering must never redirect a pending close.
import os
with Session("tv-app A | exec sleep 15\ntv-app B | exec sleep 15\n", tv=True) as wm:
    def keys(seq):
        for key in seq.split():
            wm.ctl("tv-key "+key)

    def test_windows():
        return json.loads(wm.ctl("state"))["windows"]

    events((3, 0, 28000), (3, 0, 0))
    assert tv()["selection"] == 1
    events((3, 0, -28000), (3, 0, 0))
    assert tv()["selection"] == 0
    keys("menu")
    events((3, 1, 29500), (3, 1, 0))
    assert tv()["panel"]["row"] == 1
    keys("back")
    for _ in range(2):
        wm.ctl("terminal")
    keys("home up right right ok")
    assert len(test_windows()) == 2 and tv()["tab"] == 2
    selected = test_windows()[-1]["id"]
    events((1,304,1),(1,304,0))
    assert not tv()["menu"] and next(w["id"] for w in test_windows() if w["focused"]) == selected
    keys("home up right right ok")
    events((1,304,1))
    assert not tv()["holding"] and len(test_windows()) == 2
    wm.ctl("tv-hold web down")
    assert tv()["holding"]
    keys("right")
    wm.ctl("tv-hold web up")
    assert not tv()["holding"] and tv()["menu"] and len(test_windows()) == 2
    keys("left")
    fifo = wm.root / "pad"
    os.mkfifo(fifo)
    with sp.Popen(["./miniwm-remote","input",fifo],env=wm.env) as pad:
        with fifo.open("wb",buffering=0) as writer:
            writer.write(struct.pack("@llHHi",0,0,1,304,1))
            for _ in range(60):
                if tv()["holding"]:
                    break
                time.sleep(.025)
            assert tv()["holding"]
            time.sleep(2.4)
            assert len(test_windows())==2 and tv()["menu"]
            for _ in range(60):
                if len(test_windows())==1:
                    break
                time.sleep(.03)
            writer.write(struct.pack("@llHHi",0,0,1,304,0))
        assert pad.wait(timeout=3)==0
    assert len(test_windows())==1 and test_windows()[0]["id"]!=selected
    assert tv()["menu"] and not tv()["holding"]
    print("Stick navigation, OK tap, cancelled hold and 3 s close for the selected window only: ok")
