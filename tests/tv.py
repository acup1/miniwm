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


def check_pairing_code(wm, shot):
    white = (255, 255, 255)
    # 432 px square, centred at 640,360. The corners follow the panel's
    # curvature while the straight sides and the quiet zone stay intact.
    for x, dx in ((424, 1), (855, -1)):
        for y, dy in ((144, 1), (575, -1)):
            assert shot.getpixel((x + 4*dx, y + 4*dy)) != white
            assert shot.getpixel((x + 12*dx, y + 12*dy)) == white
        assert shot.getpixel((x, 360)) == white
        assert shot.getpixel((x - dx, 360)) != white
    for y, dy in ((144, 1), (575, -1)):
        assert shot.getpixel((640, y)) == white
        assert shot.getpixel((640, y - dy)) != white
    path = wm.root / "code.png"
    shot.save(path)
    decoded = sp.check_output(["zbarimg", "-q", "--raw", path], text=True)
    assert decoded.strip() == "https://example.invalid/test"


session = Session("startup terminal\ntv-app Видео | exec weston-flower\ntv-pair exec qrencode -s 8 -m 5 -o - https://example.invalid/test\n", tv=True)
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
    def wait_for(pred):
        for _ in range(150):
            if pred(state()["tv"]):
                return
            time.sleep(.025)
        raise AssertionError(state()["tv"])
    wait_for(lambda t: t["wallpaperReady"])
    assert state()["tv"]["cursorHidden"]
    assert sum(1 for c in wm.capture().getdata() if c == (250, 10, 25)) > 2500
    key("down")
    assert state()["tv"]["tab"] == 1
    key("up")
    key("right")
    key("ok")
    assert state()["tv"]["tab"] == 2
    key("home")
    for k in ("exit", "back", "back"):
        key(k)
        assert state()["tv"]["menu"]
    wm.ctl("tv")
    assert state()["tv"]["enabled"]
    key("right")
    key("ok")
    assert state()["fullscreen"] and not state()["tv"]["menu"]
    event = wm.root / "guide"
    event.write_bytes(b"".join(struct.pack("@llHHi", 0, 0, 1, 316, v) for v in (1, 0)))
    sp.run(["./miniwm-remote", "input", event], env=wm.env, check=True, timeout=4)
    assert state()["tv"]["quick"] and state()["tv"]["cursorHidden"]
    key("back")
    assert state()["tv"]["cursorHidden"]
    assert not state()["tv"]["quick"] and not state()["tv"]["menu"]
    def keys(seq):
        for button in seq.split():
            key(button)

    def panel():
        return state()["tv"]["panel"]

    def qr():
        key("pair")
        wait_for(lambda t: t["panel"]["qrReady"])
        assert len(state()["windows"]) == 1
        assert "example.invalid" not in wm.ctl("state")
        shot = wm.capture().crop((0, 0, 1280, 720))
        check_pairing_code(wm, shot)
        key("back")
        assert not state()["tv"]["quick"]

    qr()
    keys("menu down down down down down ok")
    assert panel()["page"] == "Windows"
    key("ok")
    assert len(state()["windows"]) == 1 and not state()["tv"]["menu"]
    # Media spans both columns. The old Home slot cannot receive focus.
    keys("menu down down down down right")
    assert panel()["row"] == 6
    key("ok")
    assert panel()["page"] == "Media" and not state()["tv"]["menu"]
    keys("back down right ok")
    assert panel()["page"] == "Settings"
    keys("back up up right down")
    assert panel()["row"] == 6
    key("home")
    assert state()["tv"]["menu"]
    qr()
    # Previously this exact sequence selected the destructive window action.
    keys("menu up right ok ok")
    assert panel()["page"] == "Confirm" and panel()["row"] == 0
    assert len(state()["windows"]) == 1
    keys("ok menu")
    assert not state()["tv"]["quick"]

    path = wm.root / "Pictures/Wallpapers/album"
    path.mkdir(parents=True)
    Image.new("RGB", (880, 456), (10, 240, 32)).save(path / "green.png")
    keys("settings down down down down ok")
    assert panel()["page"] == "Appearance"
    keys("down ok down right down ok down right")
    prefs = state()["tv"]["preferences"]
    assert prefs["glass"] and prefs["light"] and prefs["accent"] == 1 and prefs["blur"] == 70
    keys("down ok")
    assert panel()["page"] == "Wallpapers" and panel()["wallpapers"] == 3
    key("up")
    wait_for(lambda t: t["panel"]["preview"] == "album/green.png")
    assert wm.capture().getpixel((350, 260))[1] > 170
    key("back")
    assert state()["tv"]["preferences"] == prefs
    keys("ok up")
    wait_for(lambda t: t["panel"]["preview"] == "album/green.png")
    keys("ok back down ok down ok")
    assert panel()["page"] == "Language"
    keys("back up up ok left down ok")
    prefs = state()["tv"]["preferences"]
    assert prefs["wallpaper"] == "album/green.png" and prefs["language"] == "en"
    assert prefs["brightness"] == 95 and prefs["night"]
    assert json.loads((wm.root / "miniwm/tv.json").read_text()) == prefs
    keys("home")
    assert state()["tv"]["menu"] and len(state()["windows"]) == 1
    print("Guide navigation preserves windows, centered QR decodes on app and Home, wallpaper preview and preferences: ok")

with Session("bind Super+b tv\n", tv=True) as wm:
    key("ok")
    key("back")
    assert state()["tv"]["menu"] and not json.loads(wm.ctl("remote list"))["apps"]
    print("Dedicated TV, XDG apps and icons, Guide, switch, settings and empty list: ok")

# A missing cairo_close_path used to leave both panels without a top rim.
session = Session("bind Super+v split right\ntv-pair exec qrencode -s 8 -m 5 -o - https://example.invalid/test\n", tv=True)
settings = session.root / "miniwm/tv.json"
settings.parent.mkdir()
settings.write_text(json.dumps({"glass": True, "wallpaper": "miniwm-aurora.png"}))
with session as wm:
    wait_for(lambda t: t["wallpaperReady"])
    wm.ctl("terminal")
    wm.ctl("terminal")
    keys("home up right right ok menu")
    for page, top in (("Guide", 59), ("Windows", 245)):
        assert panel()["page"] == page
        time.sleep(.1)
        frame = wm.capture()
        for x in (820, 900, 1020):
            rim = sum(frame.getpixel((x, top-1)))
            outside = sum(frame.getpixel((x, top-2)))
            assert rim > outside + 40, (page, x, rim, outside)
        if page == "Guide":
            keys("down down down down down ok")
    key("pair")
    wait_for(lambda t: t["panel"]["qrReady"])
    frame = wm.capture().crop((0, 0, 1280, 720))
    for x in (480, 560, 640):
        rim = sum(frame.getpixel((x, 115)))
        outside = sum(frame.getpixel((x, 114)))
        assert rim > outside + 40, (x, rim, outside)
    check_pairing_code(wm, frame)
    print("Liquid Glass top rim on Guide, Running apps and rounded scannable pairing code: ok")
