from session import Session


def visible(x):
    return any(f"terminal {x},4," in line and "visible=1" in line for line in wm.ctl().splitlines())


with Session() as wm:
    ctl = wm.ctl
    assert "screen=2560x720" in ctl(), ctl()
    ctl("terminal")
    ctl("split right")
    ctl("output 2")
    ctl("terminal")
    ctl("desktop 2")
    assert visible(4) and not visible(1284), ctl()
    frame = wm.capture()
    assert frame.size == (2560, 720)
    assert frame.getpixel((330, 400)) != frame.getpixel((1820, 400))
    ctl("desktop 1")
    assert visible(4) and visible(1284)
    ctl("fullscreen")
    assert visible(4) and "terminal 1280,0,1280x720 visible=1" in ctl(), ctl()
    ctl("fullscreen")
    ctl("send 3")
    ctl("desktop 3")
    assert visible(4) and visible(1284)
    ctl("mode linked")
    assert not visible(4) and visible(1284)
    ctl("move-output 1")
    assert visible(4) and not visible(1284)
    ctl("output 1")
    ctl("mode shared")
    assert "terminal 4,4,2552x712 visible=1" in ctl(), ctl()
    ctl("desktop 1")
    assert "slots=1" in ctl() and ctl().count("visible=1") == 1
    ctl("split down")
    ctl("mode independent")
    assert "slots=2" in ctl() and "4,4,634x712" in ctl(), ctl()
    ctl("mode shared")
    assert "4,4,2552x354" in ctl(), ctl()
    ctl("desktop 3")
    assert "slots=1" in ctl()
    print("two outputs, independent, linked, shared, fullscreen, transfers, restored splits: ok")
