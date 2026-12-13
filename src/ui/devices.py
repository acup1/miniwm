"""One bounded settings request on a worker. JSON stdin carries any secrets."""
import json
import os
import re
import subprocess
import sys

SINK = "@DEFAULT_AUDIO_SINK@"
MIC = "@DEFAULT_AUDIO_SOURCE@"


def run(*args, data=None, limit=4):
    try:
        job = subprocess.run(args, input=data or "", capture_output=True,
                             text=True, errors="replace", timeout=limit,
                             env=dict(os.environ, LC_ALL="C.UTF-8", NO_COLOR="1"))
        if job.returncode == 0:
            return re.sub(r"\x1b\[[0-9;]*m", "", job.stdout).strip()
    except (OSError, subprocess.TimeoutExpired):
        pass
    return None


def nm(*args, **kw):
    return run("nmcli", "--colors", "no", "-t", *args, **kw)


def bt(*args, **kw):
    return run("bluetoothctl", *args, **kw)


def devices(subset=None):
    text = bt("devices", *([subset] if subset else [])) or ""
    return dict(re.findall(r"^Device ([a-fA-F0-9:]{17}) (.+)$", text, re.M))


def wifi_list():
    raw = nm("-f", "IN-USE,BSSID,SSID,SIGNAL,SECURITY", "device", "wifi", "list",
             "--rescan", "no") or ""
    result = {}
    for line in raw.splitlines():
        # Split the first and last fields only. An SSID may contain colons.
        match = re.match(r"^(\*?):((?:[a-fA-F0-9]{2}\\:){5}[a-fA-F0-9]{2}):(.+):(\d+):(.*)$", line)
        if not match:
            continue
        active, mac, name, signal, security = match.groups()
        name = re.sub(r"\\(.)", r"\1", name)
        if active or name not in result:
            result[name] = dict(id=mac.replace("\\", ""), name=name, signal=signal,
                                secure=bool(security.strip("-")), active=bool(active))
    return sorted(result.values(), key=lambda d: (not d["active"], -int(d["signal"])))[:80]


def audio():
    result = {}
    sound = run("wpctl", "get-volume", SINK)
    if sound and re.search(r"\d+\.\d+", sound):
        result.update(volume=round(float(sound.split()[1]) * 100), muted="MUTED" in sound)
    mic = run("wpctl", "get-volume", MIC)
    if mic:
        result["mic"] = "MUTED" not in mic
    return result


def outputs():
    result = []
    section = False
    for line in (run("wpctl", "status") or "").splitlines():
        if line.strip().endswith(":"):
            section = "Sinks:" in line
        elif section:
            match = re.search(r"(\*?)\s*(\d+)\.\s+(.+?)(?:\s+\[vol:.*)?$", line.strip())
            if match:
                mark, index, name = match.groups()
                result.append(dict(id=index, name=name, active=bool(mark)))
    return result


def media(method):
    # The GLib tools are already part of the compositor's runtime.
    buses = run("gdbus", "call", "--session", "-d", "org.freedesktop.DBus",
                "-o", "/org/freedesktop/DBus", "-m", "org.freedesktop.DBus.ListNames") or ""
    targets = re.findall(r"'(org\.mpris\.MediaPlayer2\.[a-zA-Z0-9_.-]+)'", buses)
    for target in targets:
        reply = run("gdbus", "call", "--session", "-d", target, "-o", "/org/mpris/MediaPlayer2",
                    "-m", "org.mpris.MediaPlayer2.Player." + method)
        if reply is not None:
            return True
    return False


def change(op, value, secret):
    if op in ("", "refresh"):
        return True
    if op == "volume":
        return run("wpctl", "set-volume", "-l", "1", SINK, value) is not None
    if op in ("mic", "mute"):
        return run("wpctl", "set-mute", MIC if op == "mic" else SINK, "toggle") is not None
    if op == "output" and value.isdigit():
        return run("wpctl", "set-default", value) is not None
    if op == "wifi":
        return nm("radio", "wifi", value) is not None
    if op == "scan":
        return nm("-w", "8", "device", "wifi", "rescan", limit=10) is not None
    if op == "join":
        return nm("--ask", "-w", "25", "device", "wifi", "connect", value,
                  data=secret + "\n", limit=28) is not None
    if op == "bluetooth":
        return bt("power", value) is not None
    if op == "discover":
        return bt("--timeout", "6", "scan", "on", limit=9) is not None
    if op in ("disconnect", "connect", "pair"):
        if op == "pair":
            # Use Just Works for remotes and gamepads. Never approve a PIN silently.
            if bt("--timeout", "18", "pair", value, limit=20) is None:
                return False
            if value in devices("Connected"):
                return True
        return bt("--timeout", "10", "connect" if op == "pair" else op, value, limit=12) is not None
    if op in ("PlayPause", "Previous", "Next"):
        return media(op)
    if op in ("suspend", "reboot", "poweroff"):
        return run("systemctl", op) is not None
    return False


def request(page, op="", value="", secret=""):
    result = {"ok": change(op, value, secret)}
    if page in ("Guide", "Sound", "Settings"):
        result.update(audio())
    if page == "Sound":
        result["outputs"] = outputs()
    if page in ("Guide", "Settings", "Network"):
        radio = nm("radio", "wifi")
        result["wifi"] = radio == "enabled" if radio else None
        connections = nm("-f", "TYPE,NAME", "connection", "show", "--active") or ""
        result["network"] = next((name.replace(r"\:", ":") for typ, _, name in
                                  (line.partition(":") for line in connections.splitlines())
                                  if typ in ("802-3-ethernet", "802-11-wireless", "ethernet", "wifi")), "")
        if page == "Network":
            result["networks"] = wifi_list() if result["wifi"] else []
    if page in ("Guide", "Settings", "Bluetooth"):
        info = bt("show") or ""
        result["bluetooth"] = "Powered: yes" in info if "Powered:" in info else None
        if page == "Bluetooth":
            paired = devices("Paired") if result["bluetooth"] else {}
            active = devices("Connected") if result["bluetooth"] else {}
            found = devices() if result["bluetooth"] else {}
            result["devices"] = [dict(id=addr, name=name, paired=addr in paired, active=addr in active)
                                 for addr, name in {**active, **paired, **found}.items()][:64]
    return result


if __name__ == "__main__":
    try:
        print(json.dumps(request(**json.load(sys.stdin))))
    except Exception:
        print('{"ok":false}')
