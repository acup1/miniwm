"""Simulate a busy display in an isolated headless compositor."""
import json
import subprocess as sp
import time
from concurrent.futures import ThreadPoolExecutor

from session import Session
from xdg import Window


# Interpose only the output commit in the test process. Keep the Wayland
# client, damage tracking and frame callbacks real. No test hooks in the WM.
session = Session("tv-app Video | exec true\n", tv=True)
shim = session.root / "busy.so"
sp.run(["cc", "-shared", "-fPIC", "-x", "c", "-", "-o", shim, "-ldl"], check=True,
       text=True, input=r"""
#include <dlfcn.h>
#include <errno.h>
#include <stdbool.h>
#include <stdlib.h>
#include <unistd.h>
struct wlr_scene_output;
struct wlr_scene_output_state_options;
bool wlr_scene_output_commit(struct wlr_scene_output *out,
                             const struct wlr_scene_output_state_options *opts) {
    const char *busy = getenv("MINIWM_TEST_BUSY");
    if (busy && access(busy, F_OK) == 0) {
        errno = EBUSY;
        return false;
    }
    __typeof__(&wlr_scene_output_commit) commit = dlsym(RTLD_NEXT, "wlr_scene_output_commit");
    return commit(out, opts);
}
""")
busy = session.root / "busy"
session.compositor_env = {"LD_PRELOAD": str(shim), "MINIWM_TEST_BUSY": str(busy),
                          "WLR_HEADLESS_OUTPUTS": "1"}
with session as wm, ThreadPoolExecutor(max_workers=1) as pool:
    wm.ctl("tv-key ok")
    client = Window(wm, "video", 0xFF0000, initial_size=(0, 0))
    client.present(0xFF0000)
    assert wm.capture().getpixel((640, 360)) == (255, 0, 0)
    busy.touch()
    pending = pool.submit(client.present, 0x00FF00)
    try:
        for _ in range(60):
            output = json.loads(wm.ctl("state"))["outputs"][0]
            if output["failedCommits"] >= 3:
                break
            time.sleep(.015)
        assert not pending.done() and output["recoveries"] == 0
        assert 3 <= output["failedCommits"] <= 8
    finally:
        busy.unlink()
    # Do not damage the scene or send another input event to unstick it.
    pending.result(timeout=2)
    result = json.loads(wm.ctl("state"))
    assert result["outputs"][0]["recoveries"] == 1
    assert not result["tv"]["menu"] and result["windows"][0]["focused"]
    assert wm.capture().getpixel((640, 360)) == (0, 255, 0)
    client.present(0x0000FF)
    assert wm.capture().getpixel((640, 360)) == (0, 0, 255)
    client.close()
    print("Busy output retries, delayed callback and continued playback without reopening: ok")
