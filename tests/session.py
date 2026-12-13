"""Isolated headless session, two physical wlroots outputs."""
import os
from pathlib import Path
import subprocess as sp
from tempfile import TemporaryDirectory
import time
from PIL import Image


class Session:
    def __init__(self, conf="bind Super+v split right\n", *, tv=False):
        self.tv = tv
        self.compositor_env = {}
        self.temp = TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.config = self.root / "config"
        self.config.write_text("animation 0\n" + conf)

    def __enter__(self):
        env = dict(os.environ, XDG_RUNTIME_DIR=self.temp.name, HOME=self.temp.name,
                   XDG_CONFIG_HOME=self.temp.name, WLR_BACKENDS="headless",
                   WLR_HEADLESS_OUTPUTS="2", WLR_RENDERER="pixman", LANG="C.UTF-8")
        for key in ("WAYLAND_SOCKET", "DISPLAY", "WAYLAND_DISPLAY"):
            env.pop(key, None)
        if self.tv:
            env.update(XDG_DATA_HOME=str(self.root / "share"), XDG_DATA_DIRS=str(self.root / "other"))
        self.env = dict(env, WAYLAND_DISPLAY="wayland-0")
        env.update(self.compositor_env)
        self.wm = sp.Popen(["./miniwm", *(["--tv"] if self.tv else []), "--screencopy", "-c", self.config], env=env)
        for _ in range(100):
            if (self.root / "wayland-0.miniwm").exists():
                return self
            time.sleep(.02)
        self.__exit__()
        raise RuntimeError("no miniWM socket")

    def __exit__(self, *exc):
        if self.wm.poll() is None:
            self.ctl("quit")
        assert self.wm.wait(timeout=4) == 0, self.wm.returncode
        self.temp.cleanup()

    def ctl(self, command="status"):
        return sp.check_output(["./miniwm", "ctl", *command.split()], env=self.env, text=True, timeout=4)

    def capture(self):
        path = self.root / "shot.png"
        sp.run(["grim", path], env=self.env, timeout=4, check=True)
        with Image.open(path) as src:
            return src.convert("RGB")
