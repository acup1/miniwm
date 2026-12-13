#!/bin/sh
# Two real Wayland servers. Tiling the inner one resizes its virtual monitor.
set -eu
dir=$(mktemp -d)
outer='' inner='' flower=''
cleanup() {
    rc=$?
    trap - EXIT
    for pid in "$flower" "$inner" "$outer"; do
        if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; fi
    done
    if [ "$rc" -ne 0 ]; then
        cat "$dir"/*.log >&2
        echo "Test artifacts in $dir" >&2
    else
        rm -rf "$dir"
    fi
    exit "$rc"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$dir" HOME="$dir" XDG_CONFIG_HOME="$dir"
export WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1 LANG=C.UTF-8
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET

parent() { WAYLAND_DISPLAY=wayland-0 ./miniwm ctl "$@"; }
child() { WAYLAND_DISPLAY=wayland-1 ./miniwm ctl "$@"; }
await_status() {
    for attempt in $(seq 1 100); do
        if "$1" status 2>/dev/null | grep -Eq "$2"; then return 0; fi
        sleep 0.05
    done
    echo "Timeout waiting for $1: $2" >&2
    "$1" status >&2
    exit 1
}

echo 'bind Super+Shift+Escape quit' > "$dir/parent"
WLR_BACKENDS=headless ./miniwm -c "$dir/parent" --screencopy >"$dir/parent.log" 2>&1 &
outer=$!
await_status parent 'screen=1280x720'

cat > "$dir/config" <<'CONFIG'
panel monitor right 25% 1100x0 exec top
panel shell bottom 25% 0x480 while :; do stty size >> "$HOME/sizes"; sleep 0.1; done
startup weston-flower
bind Super+Tab next
CONFIG
WAYLAND_DISPLAY=wayland-0 WLR_BACKENDS=wayland ./miniwm --screencopy -c "$dir/config" >"$dir/child.log" 2>&1 &
inner=$!
await_status child 'view .*flower .*visible=1 focus=1'
await_status child 'panel monitor pid=[1-9][0-9]* visible=1'
await_status child 'panel shell pid=[1-9][0-9]* visible=1'
monitor=$(child status | grep '^panel monitor' | cut -d' ' -f3)
shell=$(child status | grep '^panel shell' | cut -d' ' -f3)
await_status child 'effective=wide'
child size monitor 42%
await_status child 'effective=tall'
child panels
await_status child "$shell visible=0"
child panels
await_status child "$monitor visible=1"
child focus shell
await_status child 'view miniwm.shell .*focus=1'
child focus shell
await_status child 'view .*flower .*focus=1'
child fullscreen
await_status child 'fullscreen=1'
child fullscreen
child layout mono
await_status child 'layout=mono'
child ratio 70
if child ratio 99 2>/dev/null; then exit 1; fi
await_status child 'ratio=70'

# Replacing the file atomically must not discard the live config on error.
echo 'gap -2' > "$dir/new"
mv "$dir/new" "$dir/config"
if child reload 2>/dev/null; then exit 1; fi
await_status child 'ratio=70'
cat > "$dir/new" <<'CONFIG'
gap 8
bar on
panel shell bottom 36% 0x480 while :; do stty size >> "$HOME/sizes"; sleep 0.1; done
panel monitor right 26% 1100x0 exec top
CONFIG
mv "$dir/new" "$dir/config"
await_status child 'gap=8'
await_status child "$monitor visible=1"
await_status child "$shell visible=1"

# Narrow the nested output, then make it wide again.
WAYLAND_DISPLAY=wayland-0 weston-flower >"$dir/flower.log" 2>&1 &
flower=$!
await_status child "$monitor visible=0"
await_status child "$shell visible=1"
sleep 0.3
WAYLAND_DISPLAY=wayland-1 grim "$dir/narrow.png"
python3 - "$dir/narrow.png" <<'PY'
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB")
assert im.width < 880
assert (143,230,212) in set(im.crop((0,0,im.width,40)).getdata())
PY
kill "$flower"
wait "$flower" 2>/dev/null || :
flower=''
await_status child "$monitor visible=1"
await_status child "$shell visible=1"
test "$(sort -u "$dir/sizes" | wc -l)" -gt 1

sed 's/^panel monitor/panel-hold monitor/;s/exec top/echo Done/' "$dir/config" > "$dir/new"
mv "$dir/new" "$dir/config"
for attempt in $(seq 1 100); do
    if ! child status | grep -q "$monitor "; then break; fi
    sleep 0.05
done
await_status child 'panel monitor pid=[1-9][0-9]* visible=1'
if child status | grep -q "$monitor "; then exit 1; fi
await_status child "$shell visible=1"
WAYLAND_DISPLAY=wayland-0 grim "$dir/frame.png"
test -s "$dir/frame.png"
child quit
wait "$inner"
inner=''
parent quit
wait "$outer"
outer=''
echo "Wayland, XDG clients, PTY resize, hot reload and capture: ok"
