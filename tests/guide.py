"""Client frames must remain visible through Guide without WM input or a timer."""
import json

from session import Session
from xdg import Window


for glass in (False, True):
    session = Session("tv-app Video | exec true\n", tv=True)
    settings = session.root / "miniwm/tv.json"
    settings.parent.mkdir()
    settings.write_text(json.dumps({"glass": glass, "blur": 60}))
    with session as wm:
        wm.ctl("tv-key ok")
        client = Window(wm, "video", 0xFF0000, initial_size=(0, 0))
        client.present(0xFF0000)
        assert wm.capture().getpixel((320, 360)) == (255, 0, 0)
        wm.ctl("tv-key menu")
        for page in ("Guide", "Media"):
            state = json.loads(wm.ctl("state"))
            assert state["tv"]["panel"]["page"] == page
            assert state["tv"]["preferences"]["glass"] == glass
            assert state["tv"]["cursorHidden"]
            samples = []
            for color in (0x00FF00, 0x0000FF, 0xFF0000):
                client.present(color)
                frame = wm.capture()
                # Unobstructed client area, then an empty strip inside the panel.
                samples.append((frame.getpixel((320, 360)), frame.getpixel((746, 360))))
            for point in (0, 1):
                green, blue, red = [pair[point] for pair in samples]
                assert green[1] > red[1] + 8 and blue[2] > green[2] + 8 and red[0] > blue[0] + 8, (page, glass, samples)
            if page == "Guide":
                for key in ("down", "down", "down", "down", "ok"):
                    wm.ctl("tv-key " + key)
        wm.ctl("tv-key menu")
        client.present(0x32C172)
        assert wm.capture().getpixel((320, 360)) == (50, 193, 114)
        client.close()
        print("Live frames under Guide and Media, glass =", glass, "ok")
