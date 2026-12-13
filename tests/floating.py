from session import Session
import json
import time

with Session("layout floating\nstartup weston-flower\nbar on\nbind Super+o overview\n") as wm:
    def state():
        return json.loads(wm.ctl("state"))

    for _ in range(80):
        if state()["windows"]:
            break
        time.sleep(.025)
    wm.ctl("place 40 95 600 450")
    wm.ctl("terminal")
    wm.ctl("place 320 210 610 380")
    a,b = state()["windows"]
    assert a["bounds"]["x"] == 40 and b["bounds"]["x"] == 320 and b["focused"]
    wm.ctl("maximize")
    assert state()["windows"][1]["bounds"]["width"] == 1272
    wm.ctl("maximize")
    assert state()["windows"][1]["bounds"] == b["bounds"]
    wm.ctl("layout wide")
    assert state()["windows"][1]["bounds"]["x"] >= 720
    wm.ctl("layout floating")
    assert state()["windows"][0]["bounds"] == a["bounds"]
    time.sleep(.3)
    wm.ctl("overview")
    assert state()["overview"]
    shot = wm.capture().crop((0,0,1280,720))
    shot.resize((768,432)).save('/tmp/overview.png')
    assert len(shot.crop((675,295,953,426)).getcolors(100000) or []) > 20
    wm.ctl("overview")
    assert not state()["overview"] and state()["windows"][1]["bounds"] == b["bounds"]
    wm.ctl("desktop 2")
    wm.ctl("terminal")
    wm.ctl("workspaces")
    assert state()["workspaceOverview"]
    preview = wm.capture().crop((0,0,1280,720))
    preview.resize((768,432)).save("/tmp/desks.png")
    assert len(preview.crop((70,58,162,100)).getcolors(100000) or []) > 4
    wm.ctl("workspaces")
    assert not state()["overview"]
    print("overlapping windows, placement, maximize, tiling restoration, live previews: ok")
