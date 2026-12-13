from session import Session
import json
import subprocess as sp
import sys
import time
from urllib.request import Request, urlopen
from urllib.error import HTTPError


def post(data, secret, origin, path="key"):
    req = Request(base + path, data.encode(), {"Authorization": "Bearer " + secret, "Origin": origin})
    try:
        with urlopen(req, timeout=3) as reply:
            return json.load(reply) if data=="list" else reply.status
    except HTTPError as exc:
        return exc.code


with Session("tv-app Цветок | exec weston-flower\ntv-command Тест | touch $HOME/result\nbind Super+b tv\n") as wm, sp.Popen(["./miniwm-remote", "web", "--port", "0"],
                              stdout=sp.PIPE, text=True, env=wm.env) as srv:
    try:
        link = srv.stdout.readline().strip()
        base, token = link.split("#")
        origin = base.rstrip("/")
        with urlopen(base) as page:
            html = page.read().decode()
            assert 'data-k="home"' in html and token not in html
        assert post("home", "", origin) == 403
        assert post("home", token, "http://example.org") == 403
        assert post("quit", token, origin) == 400
        assert not json.loads(wm.ctl("state"))["tv"]["enabled"]
        assert post("home", token, origin) == 204
        assert post("right", token, origin) == 204
        assert json.loads(wm.ctl("state"))["tv"]["selection"] == 1
        def api(action):
            return post(action, token, origin, "remote")
        assert api("run ls") == 400
        assert api("launch 123") == 409
        info = api("list")
        assert "touch" not in str(info)
        assert api("run " + info["commands"][0]["id"]) == 204
        assert api("launch " + info["apps"][0]["id"]) == 204
        for _ in range(80):
            windows = api("list")["windows"]
            if windows:
                break
            time.sleep(.025)
        assert (wm.root / "result").exists()
        wm.ctl("terminal")
        assert len(api("list")["windows"]) == 2
        assert api("focus " + windows[0]["id"]) == 204
        assert api("close " + windows[0]["id"]) == 204
        for _ in range(80):
            if len(api("list")["windows"]) == 1:
                break
            time.sleep(.025)
        assert api("close " + windows[0]["id"]) == 409
        print("phone remote, origin, bearer, allowlist and WM action: ok")
        if "--browser" in sys.argv:
            from playwright.sync_api import sync_playwright
            with sync_playwright() as pw:
                browser = pw.chromium.launch(executable_path="/usr/bin/chromium-headless-shell")
                tab = browser.new_page(viewport={"width":390,"height":844}, is_mobile=True, has_touch=True)
                tab.goto(link)
                assert '#' not in tab.url
                for key in ["home", "down", "right"]:
                    with tab.expect_response("**/key") as resp:
                        tab.locator(f'[data-k="{key}"]').tap()
                    assert resp.value.status == 204
                assert json.loads(wm.ctl("state"))["tv"]["selection"] == 0
                tab.screenshot(path="/tmp/phone.png")
                tab.get_by_text("Окна", exact=True).tap()
                tab.once("dialog", lambda dialog: dialog.accept())
                tab.locator(".close").tap(timeout=3000)
                tab.get_by_text("Нет открытых окон").wait_for(timeout=4000)
                tab.get_by_text("Запуск", exact=True).tap()
                tab.get_by_text("Цветок", exact=True).tap(timeout=3000)
                tab.locator("#keys").wait_for(timeout=3000)
                browser.close()
            print("touch browser: ok")
    finally:
        srv.terminate()
        srv.wait(timeout=4)


with Session(tv=True) as wm, sp.Popen(["./miniwm-remote", "web", "--port", "0"],
                                      stdout=sp.PIPE, text=True, env=wm.env) as srv:
    try:
        base, token = srv.stdout.readline().strip().split("#")
        origin = base.rstrip("/")
        wm.ctl("terminal")
        for key in ["home", "up", "right", "right", "ok"]:
            assert post(key, token, origin) == 204
        def state():
            return json.loads(wm.ctl("state"))
        assert state()["tv"]["tab"] == 2
        assert post("hold-down", token, origin) == 204 and state()["tv"]["holding"]
        assert post("hold-cancel", token, origin) == 204
        assert state()["tv"]["menu"] and not state()["tv"]["holding"]
        assert post("hold-down", token, origin) == 204
        time.sleep(1.05)
        assert not state()["tv"]["holding"]
        assert post("hold-up", token, origin) == 204
        assert state()["tv"]["menu"] and len(state()["windows"]) == 1
        assert post("hold-down", token, origin) == 204
        assert post("hold-up", token, origin) == 204
        assert not state()["tv"]["menu"] and len(state()["windows"]) == 1
        print("Web OK release, cancellation and lost connection: ok")
    finally:
        srv.terminate()
