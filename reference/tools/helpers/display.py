# Copyright 2026
# SPDX-License-Identifier: GPL-3.0-or-later
"""Display bootstrap for the Waydroid session.

This is the display-resolution part of tools/actions/session_manager.py
extracted into pure functions, plus the X11 fallback: when there is no
usable Wayland socket but an X11 display is present, the session runs on
a nested Weston compositor that uses the x11 backend.

Pure functions only: everything the session manager reads from the
environment (WAYLAND_DISPLAY, XDG_RUNTIME_DIR, DISPLAY) and from the
filesystem (does the socket exist?) is passed in as an argument, and
the outcome is returned as a plain dict.
"""

import os

DEFAULT_WAYLAND_DISPLAY = "wayland-0"
DEFAULT_X11_SOCKET = "waydroid-x11-0"
DEFAULT_WIDTH = 480
DEFAULT_HEIGHT = 960
X11_BACKEND = "x11-backend.so"
# Waydroid's hwcomposer draws an Android surface of exactly the display size
# and attaches a buffer of that size. A shell that configures the surface
# maximised to a different size makes it a protocol error, so the nested
# Weston output must match the Android display: kiosk-shell fullscreens the
# surface at the output size.
X11_SHELL = "kiosk-shell.so"


def session_wayland_display(wayland_display):
    """Return [display, warning] the way the session manager does.

    WAYLAND_DISPLAY unset ("None") or empty defaults to "wayland-0"
    with a warning (session_manager.start()).
    """
    if wayland_display == "None" or not wayland_display:
        return [DEFAULT_WAYLAND_DISPLAY, True]
    return [wayland_display, False]


def wayland_socket_path(wayland_display, xdg_runtime_dir):
    """Return the host path of a Wayland socket.

    Absolute display names are used as-is, otherwise the name lives in
    XDG_RUNTIME_DIR. Raises ValueError with the message the session
    manager logs before exiting when XDG_RUNTIME_DIR is unusable.
    """
    if os.path.isabs(wayland_display):
        return wayland_display
    if xdg_runtime_dir == "None" or not xdg_runtime_dir:
        raise ValueError("XDG_RUNTIME_DIR is not set; please don't start a Waydroid session with 'sudo'!")
    return os.path.join(xdg_runtime_dir, wayland_display)


def weston_command(socket_name, width, height):
    """Return the argv of the nested Weston compositor (x11 backend)."""
    return ["weston",
            "--backend=" + X11_BACKEND,
            "--shell=" + X11_SHELL,
            "--socket=" + socket_name,
            "--width=" + str(width),
            "--height=" + str(height),
            "--no-config",
            "--idle-time=0"]


def display_size(width, height):
    """Return [width, height] of the nested Weston output.

    width and height are the persist.waydroid.width / persist.waydroid.height
    values from waydroid.cfg (strings, or None when unset); a missing or
    unusable value falls back to Waydroid's default 480x960 display.
    """
    def one(value, default):
        try:
            number = int(value)
        except (TypeError, ValueError):
            return default
        return number if number > 0 else default

    return [one(width, DEFAULT_WIDTH), one(height, DEFAULT_HEIGHT)]


def plan_session_display(wayland_display, xdg_runtime_dir, x11_display, socket_exists):
    """Decide how the session gets its Wayland display.

    wayland_display / xdg_runtime_dir / x11_display are the raw
    environment values (None when unset, as os.environ.get returns).
    socket_exists says whether the resolved Wayland socket exists.

    Returns one of:
      {"action": "use", "wayland_display": str, "socket_path": str, "warning": bool}
      {"action": "weston", "wayland_display": str, "socket_path": str,
       "x11_display": str, "warning": bool}
      {"action": "error", "message": str}
    """
    warning = False
    display = wayland_display
    if display is None or display == "None" or not display:
        display = DEFAULT_WAYLAND_DISPLAY
        warning = True

    try:
        socket_path = wayland_socket_path(display, xdg_runtime_dir)
    except ValueError as e:
        return {"action": "error", "message": str(e)}

    if socket_exists:
        return {"action": "use", "wayland_display": display,
                "socket_path": socket_path, "warning": warning}

    # X11 fallback: run the session on a nested Weston (x11 backend).
    if x11_display is not None and x11_display != "None" and x11_display:
        if xdg_runtime_dir is None or xdg_runtime_dir == "None" or not xdg_runtime_dir:
            return {"action": "error",
                    "message": "XDG_RUNTIME_DIR is not set; please don't start a Waydroid session with 'sudo'!"}
        socket_path = os.path.join(xdg_runtime_dir, DEFAULT_X11_SOCKET)
        return {"action": "weston", "wayland_display": DEFAULT_X11_SOCKET,
                "socket_path": socket_path, "x11_display": x11_display,
                "warning": warning}

    return {"action": "error",
            "message": "Wayland socket '" + socket_path + "' doesn't exist; are you running a Wayland compositor?"}
