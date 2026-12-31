#!/bin/sh
# Opens a program on headless Wayland and on X11, and fails if it exits early.
set -eu
app=$1
XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR LIBGL_ALWAYS_SOFTWARE=1

stays_open() {
    code=0
    timeout 5 "$@" || code=$?
    [ "$code" -eq 124 ] || { echo "$* exited early with code $code"; exit 1; }
}

weston --backend=headless-backend.so --use-gl --socket=wayland-test >"$XDG_RUNTIME_DIR/weston.log" 2>&1 &
weston=$!
trap 'kill $weston' EXIT
tries=0
until [ -S "$XDG_RUNTIME_DIR/wayland-test" ]; do
    tries=$((tries + 1))
    [ "$tries" -le 60 ] || { cat "$XDG_RUNTIME_DIR/weston.log"; exit 1; }
    sleep 0.5
done
stays_open env -u DISPLAY WAYLAND_DISPLAY=wayland-test "$app"
echo "Wayland: ok"
stays_open env -u WAYLAND_DISPLAY xvfb-run -a "$app"
echo "X11: ok"
