#!/bin/sh
# Run in a miniWM terminal. Use paths relative to media-root.
# sh examples/media.sh 1 play clip.webm
# sh examples/media.sh 1 place 10 5 80 90
set -eu
[ "$#" -ge 2 ] || { echo "usage: $0 CHANNEL COMMAND [ARG...]" >&2; exit 2; }
case "$1" in [0-7]) ;; *) echo "channel must be 0..7" >&2; exit 2 ;; esac
if [ "$2" = png ]; then
    # Inline PNG doesn't require media-root. Base64 must be one line.
    png=$(base64 -w0 -- "$3")
    printf '\033]777;%s;png;%s\007' "$1" "$png"
else
    IFS=';'
    printf '\033]777;%s\007' "$*"
fi
