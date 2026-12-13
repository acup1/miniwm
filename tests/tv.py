from session import Session
import json
import time

with Session("startup tv\ntv-app Цветок | exec weston-flower\nbind Super+b tv\n") as wm:
    def state():
        return json.loads(wm.ctl("state"))

    def key(k):
        wm.ctl("tv-key " + k)

    assert state()["tv"]["menu"]
    key("home")
    assert wm.capture().getpixel((250, 220)) == (143, 230, 212)
    key("down")
    assert state()["tv"]["selection"] == 2
    key("up")
    key("ok")
    for _ in range(80):
        if state()["windows"]:
            break
        time.sleep(.025)
    assert state()["fullscreen"] and not state()["tv"]["menu"], state()
    assert "flower" in state()["windows"][0]["appId"]
    key("back")
    key("right")
    key("ok")
    assert len(state()["windows"]) == 2 and state()["fullscreen"]
    assert len({v["slot"] for v in state()["windows"]}) == 2
    assert len([d for d in state()["desktops"] if d["number"] > 9]) == 2
    key("back")
    key("right")
    key("ok")
    assert state()["windows"][0]["focused"]
    key("exit")
    assert len({v["slot"] for v in state()["windows"]}) == 1 and state()["desktop"] == 1
    assert not state()["tv"]["enabled"] and not state()["fullscreen"]
    print("TV launcher pixels, navigation, Wayland app, terminal, switching and exit: ok")
