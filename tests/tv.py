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

# A standalone TV login never falls back to the desktop, even for an empty
# XDG catalogue. Pins replace matching desktop files and retain their icons.
from PIL import Image
import struct
import subprocess as sp

session = Session("startup terminal\ntv-app Видео | exec weston-flower\ntv-pair exec weston-flower\n", tv=True)
apps = session.root / "share/applications"
icons = session.root / "share/icons/hicolor/128x128/apps"
apps.mkdir(parents=True)
icons.mkdir(parents=True)
Image.new("RGBA", (128, 128), (250, 10, 25, 255)).save(icons / "flower.png")
for name, details in [
    ("flower", "Name=Flower\nExec=weston-flower\nIcon=flower"),
    ("hidden", "Name=Hidden\nExec=true\nNoDisplay=true"),
    ("top", "Name=Top\nExec=top\nTerminal=true"),
]:
    (apps / (name+".desktop")).write_text("[Desktop Entry]\nType=Application\n"+details+"\n")

with session as wm:
    assert state()["tv"]["dedicated"] and state()["tv"]["menu"] and not state()["windows"]
    assert [a["title"] for a in json.loads(wm.ctl("remote list"))["apps"]] == ["Видео","Top"]
    assert wm.capture().getpixel((200, 151)) == (250, 10, 25)
    for k in ("exit", "back", "back"):
        key(k)
        assert state()["tv"]["menu"]
    wm.ctl("tv")
    assert state()["tv"]["enabled"]
    key("right")
    key("ok")
    assert state()["fullscreen"] and not state()["tv"]["menu"]
    event = wm.root / "guide"
    event.write_bytes(struct.pack("@llHHi", 0, 0, 1, 316, 1))
    sp.run(["./miniwm-remote", "input", event], env=wm.env, check=True, timeout=4)
    assert state()["tv"]["quick"]
    key("back")
    assert not state()["tv"]["quick"] and not state()["tv"]["menu"]
    for k in ("menu","down","ok"):
        key(k)
    assert state()["tv"]["menu"]
    for k in ("menu","up","right","ok"):
        key(k)
    assert len(state()["windows"]) == 1
    key("ok")
    assert not state()["windows"]
    key("back")
    assert not state()["tv"]["quick"]

with Session("bind Super+b tv\n", tv=True) as wm:
    key("ok")
    key("back")
    assert state()["tv"]["menu"] and not json.loads(wm.ctl("remote list"))["apps"]
    print("Dedicated TV, XDG apps and icons, Guide, switch, close confirmation and empty list: ok")
