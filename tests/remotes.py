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
