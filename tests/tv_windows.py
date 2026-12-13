"""One TV desktop per application, including extra windows and dialogs."""
import json
import time

from session import Session
from xdg import Window


def wait(count, *, menu=False):
    for _ in range(160):
        state = json.loads(wm.ctl("state"))
        windows = state["windows"]
        if len(windows) == count and state["tv"]["menu"] == menu:
            if not menu:
                assert sum(v["focused"] and v["visible"] for v in windows) == 1, windows
            return windows
        time.sleep(.025)
    raise AssertionError(state)


def window(name, color):
    return Window(wm, name, color, initial_size=(0, 0))


def check_input(client, *, dialog=False):
    wm.ctl("tv-pad right")
    client.sync()
    target = client.focus
    assert target and (target != 7) == dialog
    assert client.keys == [(target, 106, 1), (target, 106, 0)], client.keys
    client.keys.clear()


def launch(name):
    apps = json.loads(wm.ctl("remote list"))["apps"]
    key = next(a["id"] for a in apps if a["title"] == name)
    wm.ctl("remote launch " + key)


session = Session("tv-app Editor | exec true\ntv-app Viewer | exec false\n", tv=True)
apps = session.root / "share/applications"
apps.mkdir(parents=True)
for name, exe in (("Editor", "true"), ("Viewer", "false")):
    (apps / (name + ".desktop")).write_text(
        f"[Desktop Entry]\nType=Application\nName={name}\nExec={exe}\n")

with session as wm:
    launch("Editor")
    editor = window("Editor", 0xFF0000)
    first, = wait(1)
    editor.watch_keyboard()
    check_input(editor)
    # A second Wayland connection in the same application.
    second = window("editor", 0x00FF00)
    one, two = wait(2)
    assert first["slot"] == one["slot"] == two["slot"] and two["focused"]
    assert not one["visible"]
    editor.present(0xFFFF00)  # hidden sibling must not block a shared event loop
    second.present(0x00FF00)
    assert wm.capture().getpixel((640, 360)) == (0, 255, 0)

    wm.ctl("tv-key home")
    launch("Viewer")
    viewer = window("Viewer", 0x0000FF)
    one, two, three = wait(3)
    assert three["focused"] and three["slot"] != one["slot"]
    # A window from an already running background app must stay there.
    background = window("Editor", 0xA04060)
    one, two, three, four = wait(4)
    assert four["slot"] == one["slot"] and not four["visible"] and three["focused"]
    viewer.watch_keyboard()
    check_input(viewer)
    viewer.present(0x0000FF)
    assert wm.capture().getpixel((640, 360)) == (0, 0, 255)
    launch("Editor")
    assert wait(4)[1]["focused"]  # last actually focused, not last created
    second.close()
    assert wait(3)[0]["focused"]
    for _ in range(3):
        close = editor.dialog(0xFF00FF)
        parent, other, sibling, child = wait(4)
        assert parent["visible"] and child["focused"] and parent["slot"] == child["slot"]
        assert not other["visible"] and not sibling["visible"]
        check_input(editor, dialog=True)
        editor.present(0x00FFFF)
        frame = wm.capture()
        assert frame.getpixel((640, 360)) == (255, 0, 255)
        assert frame.getpixel((100, 100)) == (0, 255, 255)
        close()
        assert wait(3)[0]["focused"]
        check_input(editor)
        editor.present(0xFFFF00)
        assert wm.capture().getpixel((640, 360)) == (255, 255, 0)
    background.close()
    viewer.close()
    assert wait(1)[0]["focused"]
    editor.close()
    wait(0, menu=True)
    assert all(d["number"] <= 9 for d in json.loads(wm.ctl("state"))["desktops"])
    print("TV app desktops, background windows, hidden callbacks, dialog stacking and focus: ok")
