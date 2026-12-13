"""Exercise the installed UI and the external programs' argument boundary, offline."""
from session import Session
from pathlib import Path
import json
import os
import sys
import time

session = Session("bind Super+s tv-key settings\n", tv=True)
root = session.root
conf = root / "miniwm/tv.json"
conf.parent.mkdir()
conf.write_text(json.dumps({"language": "en", "brightness": 80, "night": True,
                            "accent": 3, "glass": True, "wallpaper": "miniwm-aurora.png"}))
fake = root / "bin"
fake.mkdir()
for name in ("nmcli", "bluetoothctl", "wpctl", "systemctl", "gdbus"):
    program = fake / name
    program.write_text("#!" + sys.executable + "\n" + r'''
import sys
from pathlib import Path
tool = Path(sys.argv[0]).name
cmd = " ".join(sys.argv[1:])
log = Path.home() / "calls"
with log.open("a") as out:
    print(tool, cmd, file=out)
if tool == "nmcli":
    if cmd.endswith("radio wifi"):
        print("enabled")
    elif "wifi list" in cmd:
        print(r"*:AA\:11\:22\:33\:44\:55:Home\:Lab:92:WPA2")
        print(r":AB\:11\:22\:33\:44\:55:Second:70:WPA2")
    elif "wifi connect" in cmd:
        assert sys.stdin.read().strip() == "12345678"
        (Path.home() / "joined").touch()
elif tool == "bluetoothctl":
    if cmd == "show":
        print("Powered: yes")
    elif cmd in ("devices", "devices Paired"):
        print("Device AA:11:22:33:44:55 Remote")
elif tool == "wpctl":
    if cmd == "status":
        print(" ├─ Sinks:\n │  *   38. HDMI [vol: 0.62]\n ├─ Sources:")
    else:
        print("Volume: 0.62")
elif tool == "gdbus":
    print("(['org.mpris.MediaPlayer2.Test'],)")
''')
    program.chmod(0o700)

os.environ["PATH"] = str(fake) + os.pathsep + os.environ["PATH"]
with session as wm:
    def tv():
        return json.loads(wm.ctl("state"))["tv"]

    def keys(seq):
        for key in seq.split():
            wm.ctl("tv-key " + key)

    def ready(page):
        for _ in range(250):
            m = tv()["panel"]
            if m and m["page"] == page and not m["busy"]:
                assert not m["error"], m
                return
            time.sleep(.025)
        raise AssertionError(tv())

    prefs = tv()["preferences"]
    assert prefs["language"] == "en" and prefs["accent"] == 3 and prefs["night"] and prefs["glass"]
    assert prefs["brightness"] == 80 and prefs["wallpaper"] == "miniwm-aurora.png"
    keys("settings ok")
    ready("Network")
    keys("up ok")
    ready("Password")
    keys("ok right ok right ok right ok right ok right ok right ok right ok")
    assert "12345678" not in wm.ctl("state")
    keys("up ok")
    ready("Network")
    assert (root / "joined").exists()
    keys("back down ok")
    ready("Bluetooth")
    keys("up ok")
    ready("Bluetooth")
    keys("back down ok")
    ready("Sound")
    keys("up ok")
    ready("Sound")
    keys("back back menu")
    ready("Guide")
    keys("left")
    ready("Guide")
    keys("down down down down ok ok")
    ready("Media")
    calls = (root / "calls").read_text()
    assert "wifi connect AB:11:22:33:44:55" in calls and "12345678" not in calls
    assert "connect AA:11:22:33:44:55" in calls
    assert "wpctl set-default 38" in calls and "wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%-" in calls
    assert "org.mpris.MediaPlayer2.Player.PlayPause" in calls
    assert "systemctl" not in calls
    print("Saved preferences, Wi-Fi keyboard and stdin, Bluetooth, audio routing and MPRIS: ok")
