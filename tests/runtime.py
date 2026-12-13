"""Black-box checks against the release compositor, a real PTY and captured pixels."""
import base64
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile
import time

from PIL import Image, ImageChops


def media_files(root):
    for pipeline, name in (
        ("videotestsrc num-buffers=240 pattern=ball ! video/x-raw,width=320,height=180,framerate=24/1 ! vp8enc deadline=1 ! webmmux", "movie.webm"),
        ("audiotestsrc num-buffers=450 ! audioconvert ! wavenc", "tone.wav"),
        ("videotestsrc num-buffers=1 pattern=smpte ! video/x-raw,width=256,height=192 ! pngenc", "test.png"),
    ):
        sp.run(["gst-launch-1.0", "-q", *pipeline.split(), "!", "filesink", f"location={root/name}"],
               check=True, timeout=20)


def ctl(*args):
    return sp.check_output(["./miniwm", "ctl", *args], env=client, text=True, timeout=4)


def wait(pattern):
    deadline = time.monotonic() + 6
    status = ""
    while time.monotonic() < deadline:
        assert wm.poll() is None, "compositor died"
        if (root / "wayland-0.miniwm").exists():
            status = ctl("status")
            if re.search(pattern, status):
                return status
        time.sleep(0.02)
    raise AssertionError(f"timed out waiting for {pattern}\n{status}")


def capture():
    path = root / "frame.png"
    sp.run(["grim", str(path)], env=client, check=True, timeout=3)
    with Image.open(path) as picture:
        return picture.convert("RGB")


def osc(channel, command):
    feed.write(f"\033]777;{channel};{command}\033\\".encode())


def counter(key):
    return int(re.search(rf"\b{key}=(\d+)", ctl("status"))[1])


def layout():
    wait("moving=0")
    blank = capture()
    assert blank.getpixel((0, 0)) == (0, 0, 0)
    assert max(blank.getcolors(1024))[1] == (21, 25, 32)
    assert max(blank.getcolors(1024))[0] > 1280 * 720 - 1024  # cursor and corners
    ctl("split", "right")
    for action in ("prev", "next"):
        ctl(action)
        assert "view " not in ctl("status")
        assert not ImageChops.difference(blank, capture()).getbbox()
    ctl("join")
    ctl("terminal")
    wait("moving=0")
    assert ImageChops.difference(blank, capture()).getbbox()
    ctl("split", "right")
    widths = []
    for _ in range(5):
        widths.append(int(re.search(r"view miniwm.terminal .*slot=0 current=\d+,\d+,(\d+)x", ctl("status"))[1]))
        time.sleep(0.035)
    assert widths[0] > widths[-1] and len(set(widths)) >= 3, widths
    wait("moving=0")
    assert not ImageChops.difference(blank, capture()).crop((642,0,1280,720)).getbbox()
    ctl("split", "down")
    wait("slots=3 active=3")
    ctl("resize", "60")
    ctl("terminal")
    wait(r"view miniwm.terminal .*focus=1 slot=3")
    ctl("close")
    wait(r"slot 3 .*windows=0")
    ctl("join")
    ctl("join")
    wait("slots=1 active=0")
    wait("moving=0")
    ctl("close")
    wait("windows=0")
    assert not ImageChops.difference(blank, capture()).getbbox()
    print("empty nested splits leave pixels unchanged, occupied slot animates: ok")


def terminal():
    wait("view miniwm.feed")
    wait("moving=0")
    feed.write(b"\033[?25l\033[H\033[1;36mminiWM\033[0m")
    wait("glyphs=[1-9]")
    before = capture()
    rows = counter("rows")
    misses = counter("glyphs")
    feed.write(b"\033[H\033[1;36mWMmini\033[0m")
    time.sleep(0.12)
    assert 0 < counter("rows") - rows <= 2
    assert counter("glyphs") == misses
    after = capture()
    assert ImageChops.difference(before, after).getbbox()
    n = counter("bytes")
    data = b"\r\033[32m0123456789abcdef\033[0m" * 80000
    start = time.monotonic()
    feed.write(data)
    while counter("bytes") < n + len(data):
        assert time.monotonic() - start < 10
    elapsed = time.monotonic() - start
    print(f"dirty rows and warm glyph cache: ok. PTY -> VT {len(data)/elapsed/1e6:.1f} MB/s, {len(data)} bytes")
    feed.write(b"\033[0m\033[2J")


def media():
    osc(0, "place;0;0;50;100")
    osc(0, "image;test.png")
    osc(1, "place;50;0;50;100")
    osc(1, "play;movie.webm")
    osc(2, "play;tone.wav")
    wait(r"ch0=image .*ch1=playing .*video=[1-9].*ch2=playing .*pcm=[1-9]")
    first = capture()
    w, h = first.size
    left, right = (0, 0, w//2, h), (w//2, 0, w, h)
    assert len(first.crop(left).getcolors(100000) or []) > 10
    time.sleep(0.25)
    second = capture()
    diff = ImageChops.difference(first, second)
    assert not diff.crop(left).getbbox() and diff.crop(right).getbbox()
    osc(1, "pause")
    osc(2, "volume;17")
    osc(2, "loop;1")
    wait(r"ch1=paused .*ch2=playing volume=17 .*loop=true")
    frozen = capture()
    time.sleep(0.2)
    assert not ImageChops.difference(frozen, capture()).getbbox()
    osc(1, "seek;4000")
    osc(1, "resume")
    osc(2, "pause")
    wait(r"ch1=playing .*ms=4\d{3} video=.*ch2=paused")
    osc(1, "stop")
    osc(2, "resume")
    status = wait(r"ch2=playing")
    assert "ch1=" not in status
    osc(0, "stop")
    osc(2, "stop")
    png = base64.b64encode((media_dir/"test.png").read_bytes()).decode()
    osc(3, f"png;{png}")
    wait("ch3=image")
    osc(4, "image;../outside.png")
    osc(5, "image;link.png")
    time.sleep(0.1)
    assert "ch4=" not in ctl("status") and "ch5=" not in ctl("status")
    print("concurrent OSC image, inline PNG, moving video, decoded audio and independent playback controls: ok")


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    media_dir = root / "assets"
    media_dir.mkdir()
    media_files(media_dir)
    (root/"outside.png").write_bytes((media_dir/"test.png").read_bytes())
    (media_dir/"link.png").symlink_to(root/"outside.png")
    config = root / "config"
    config.write_text("border 6\nactive ff0000\nanimation 450\nbind Super+v split right\n")
    env = dict(os.environ, XDG_RUNTIME_DIR=tmp, HOME=tmp, XDG_CONFIG_HOME=tmp, WLR_BACKENDS="headless",
               WLR_HEADLESS_OUTPUTS="1", WLR_RENDERER="pixman", MINIWM_AUDIO_PROBE="1", LANG="C.UTF-8")
    for key in ("WAYLAND_SOCKET", "DISPLAY", "WAYLAND_DISPLAY"):
        env.pop(key, None)
    client = dict(env, WAYLAND_DISPLAY="wayland-0")
    wm = sp.Popen(["./miniwm", "--screencopy", "-c", str(config)], env=env)
    try:
        layout()
        os.mkfifo(root/"pipe")
        with os.fdopen(os.open(root/"pipe", os.O_RDWR), "wb", buffering=0) as feed:
            config.write_text(f"media-root {media_dir}\npanel feed top 85% 0x0 exec cat {root}/pipe\n")
            terminal()
            media()
        ctl("quit")
        assert wm.wait(timeout=5) == 0
    finally:
        if wm.poll() is None:
            wm.terminate()
            wm.wait(timeout=5)
