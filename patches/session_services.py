# Copyright 2026
# SPDX-License-Identifier: GPL-3.0-or-later
"""Waydroid session services, started by the Rust session manager.

The Rust session manager (waydroid-session) runs the session and starts this
helper for the parts that still need gbinder/GLib: the user manager (app
desktop files, adb autoconnect, the unlock event), the clipboard manager and
the notification manager. It prints "UNLOCKED" on stdout when Android reports
the user unlocked; the session manager runs the --on-unlock command then.
"""

import argparse
import json
import logging
import os
import signal
import sys
import threading


def main():
    if len(sys.argv) < 2:
        print("usage: session_services.py <session-json>", file=sys.stderr)
        return 2
    session = json.loads(sys.argv[1])

    args = argparse.Namespace()
    args.cache = {}
    args.work = "/var/lib/waydroid"
    args.config = args.work + "/waydroid.cfg"
    args.log = args.work + "/waydroid.log"
    args.sudo_timer = True
    args.timeout = 1800
    args.verbose = False
    args.quiet = False
    args.details_to_stdout = False
    args.action = "session"
    args.subaction = "start"

    logging.basicConfig(level=logging.INFO, format="[%(asctime)s] %(message)s",
                        datefmt="%H:%M:%S")

    # tools.main() sets this up before the session manager runs.
    import dbus.mainloop.glib
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    dbus.mainloop.glib.threads_init()
    from gi.repository import GLib

    from tools.helpers import drivers
    drivers.loadBinderNodes(args)

    from tools import services

    def unlocked_cb():
        print("UNLOCKED", flush=True)

    loop = GLib.MainLoop()
    threading.Thread(target=loop.run, daemon=True).start()

    services.user_manager.start(args, session, unlocked_cb)
    services.clipboard_manager.start(args)
    services.notification_manager.start(args, session)

    stop = threading.Event()

    def on_signal(*_):
        stop.set()

    signal.signal(signal.SIGTERM, on_signal)
    signal.signal(signal.SIGINT, on_signal)
    while not stop.is_set():
        stop.wait(0.5)
    loop.quit()
    # the service threads block in gbinder and never return
    os._exit(0)


if __name__ == "__main__":
    sys.exit(main())
