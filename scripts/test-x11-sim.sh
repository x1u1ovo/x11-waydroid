#!/bin/sh
# Simulate a pure-X11 session (no Wayland compositor) and check that
# waydroid-x11 starts a nested Weston (x11 backend) and hands its Wayland
# socket to the session command. Uses Xephyr as the X server and a private
# XDG_RUNTIME_DIR + D-Bus session bus, so the running Waydroid is untouched.
set -eu
BIN="${1:-$PWD/crates/waydroid-x11/target/release/waydroid-x11}"
RUN=$(mktemp -d)
cleanup() { kill "$XEPHYR_PID" 2>/dev/null || true; rm -rf "$RUN"; }
trap cleanup EXIT

Xephyr :99 -screen 1280x720 -nolisten tcp >/dev/null 2>&1 &
XEPHYR_PID=$!
sleep 2

dbus-run-session -- env -u WAYLAND_DISPLAY DISPLAY=:99 XDG_RUNTIME_DIR="$RUN" \
  "$BIN" --timeout 15 -- sh -c 'echo "WAYLAND_DISPLAY=$WAYLAND_DISPLAY"; test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"'
echo "x11 bootstrap ok"
