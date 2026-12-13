"""Minimal xdg-shell test client using only the Python standard library."""
import os
import socket
import struct


def words(*items):
    return struct.pack("=" + "I" * len(items), *items)


def string(value):
    raw = value.encode() + b"\0"
    return words(len(raw)) + raw + b"\0" * (-len(raw) % 4)


class Window:
    """Submit real Wayland buffers and wait for compositor frame callbacks."""
    def __init__(self, wm, app_id, pixel, *, initial_size=(1280, 720)):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(4)
        self.keyboard = None
        self.focus = None
        self.keys = []
        self.sock.connect(str(wm.root / wm.env["WAYLAND_DISPLAY"]))
        self.send(1, 1, words(2))  # wl_display.get_registry
        self.send(1, 0, words(3))  # wl_display.sync
        ids = {}
        while True:
            obj, op, data = self.event()
            if obj == 3:
                break
            if (obj, op) == (2, 0):
                name, length = struct.unpack_from("=II", data)
                interface = data[8:8+length-1].decode()
                if interface == "wl_seat":
                    self.seat_name = name
                if interface in ("wl_compositor", "xdg_wm_base", "wl_shm"):
                    ids[interface] = 4 + len(ids)
                    self.send(2, 0, words(name) + string(interface) + words(1, ids[interface]))
        self.send(ids["wl_compositor"], 0, words(7))
        self.send(ids["xdg_wm_base"], 2, words(8, 7))
        self.send(8, 1, words(9))       # get_toplevel
        self.send(9, 3, string(app_id))
        self.send(7, 6)                 # initial commit
        size = None
        while True:
            obj, op, data = self.event()
            if (obj, op) == (9, 0):
                size = struct.unpack_from("=ii", data)
            if (obj, op) == (8, 0):
                self.send(8, 4, data)   # ack_configure
                break
        assert size == initial_size, size
        self.compositor = ids["wl_compositor"]
        self.shm = ids["wl_shm"]
        self.shell = ids["xdg_wm_base"]
        self.next_id = 10
        self.present(pixel, wait=False)

    def watch_keyboard(self):
        seat = self.next_id
        self.keyboard = seat + 1
        self.next_id += 2
        self.send(2, 0, words(self.seat_name) + string("wl_seat") + words(1, seat))
        self.send(seat, 1, words(self.keyboard))  # get_keyboard
        self.sync()

    def sync(self):
        callback = self.next_id
        self.next_id += 1
        self.send(1, 0, words(callback))
        while True:
            obj, op, data = self.event()
            if obj == callback:
                return
            if (obj, op) == (8, 0):
                self.send(8, 4, data)

    def dialog(self, pixel, *, size=(420, 240)):
        """An unlabelled transient on the parent's Wayland connection."""
        surface = self.next_id
        base, top = surface + 1, surface + 2
        self.next_id += 3
        self.send(self.compositor, 0, words(surface))
        self.send(self.shell, 2, words(base, surface))
        self.send(base, 1, words(top))
        self.send(top, 1, words(9))  # xdg_toplevel.set_parent
        self.send(surface, 6)
        configured = None
        while True:
            obj, op, data = self.event()
            if (obj, op) == (top, 0):
                configured = struct.unpack_from("=ii", data)
            if obj in (8, base) and op == 0:
                self.send(obj, 4, data)
                if obj == base:
                    break
        assert configured == (0, 0), configured
        self.present(pixel, surface=surface, size=size, wait=False)

        def dismiss():
            for obj in (top, base, surface):
                self.send(obj, 0)
        return dismiss

    def present(self, pixel, *, wait=True, surface=7, size=(1280, 720)):
        w, h = size
        pool = self.next_id
        buffer, frame = pool + 1, pool + 2
        self.next_id += 3 if wait else 2
        with os.fdopen(os.memfd_create("miniwm-frame"), "wb", buffering=0) as f:
            f.write(words(pixel) * (w * h))
            self.send(self.shm, 0, words(pool, w*h*4), f.fileno())
            self.send(pool, 0, words(buffer, 0, w, h, w*4, 1))  # XRGB8888
        self.send(pool, 1)                          # destroy pool
        self.send(surface, 1, words(buffer, 0, 0))
        self.send(surface, 2, words(0, 0, w, h))
        if wait:
            self.send(surface, 3, words(frame))           # wl_surface.frame
        self.send(surface, 6)
        while wait:
            obj, op, data = self.event()
            if (obj, op) == (frame, 0):
                return
            if (obj, op) == (8, 0):
                self.send(8, 4, data)
            if (obj, op) == (self.shell, 0):
                self.send(self.shell, 3, data)

    def send(self, obj, op, data=b"", fd=None):
        msg = words(obj, (len(data)+8) << 16 | op) + data
        ancillary = [] if fd is None else [(socket.SOL_SOCKET, socket.SCM_RIGHTS, words(fd))]
        assert self.sock.sendmsg([msg], ancillary) == len(msg)

    def event(self):
        obj, header = struct.unpack("=II", self.sock.recv(8, socket.MSG_WAITALL))
        size = (header >> 16) - 8
        data = self.sock.recv(size, socket.MSG_WAITALL) if size else b""
        assert (obj, header & 0xffff) != (1, 0), data
        op = header & 0xffff
        if obj == self.keyboard:
            if op == 1:  # enter
                self.focus, = struct.unpack_from("=I", data, 4)
            elif op == 2:  # leave
                self.focus = None
            elif op == 3:  # key
                key, state = struct.unpack_from("=II", data, 8)
                self.keys.append((self.focus, key, state))
        return obj, op, data

    def close(self):
        self.sock.close()
