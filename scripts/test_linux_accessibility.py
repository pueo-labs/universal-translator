"""Check the packaged Slint app inside a dedicated, offline Xvfb session."""

import os
import subprocess
import time

from gi.repository import Gio, GLib
from PIL import ImageGrab

VIEWS = ("home", "translate", "interpret", "files", "review", "media", "jobs",
         "models", "first-contact", "discover", "patterns", "help")
CONTROLS = {"push button", "button", "check box", "toggle button", "radio button", "combo box"}


def descendants(node, depth=0):
    if node is None or depth > 20:
        return
    yield node
    for child in range(node.childCount):
        yield from descendants(node.getChildAtIndex(child), depth + 1)


def check_view(tab, desktop, atspi):
    app = subprocess.Popen(
        ["./bin/ut-desktop", "--tab", tab, "--backend", "fake"], stdout=subprocess.DEVNULL
    )
    try:
        for _ in range(80):
            time.sleep(0.25)
            if app.poll() is not None:
                raise RuntimeError(f"{tab} closed at startup with {app.returncode}")
            windows = subprocess.run(
                ["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                capture_output=True, text=True, check=False,
            ).stdout.splitlines()
            if windows and desktop.childCount:
                controls = [node for node in descendants(desktop) if node.getRoleName() in CONTROLS]
                if len(controls) >= 6 and ImageGrab.grab().convert("RGB").getcolors(maxcolors=20) is None:
                    break
        else:
            raise RuntimeError(f"No rendered, accessible window for {tab}")
        if any(not node.name.strip() for node in controls):
            raise AssertionError(f"Unnamed control in {tab}")
        subprocess.run(["xdotool", "windowfocus", windows[-1]], check=True)
        focused = set()
        for _ in range(6):
            subprocess.run(["xdotool", "key", "Tab"], check=True)
            time.sleep(0.18)
            for node in descendants(desktop):
                if node.getState().contains(atspi.STATE_FOCUSED):
                    focused.add((node.getRoleName(), node.name))
        if len(focused) < 2:
            raise AssertionError(f"Tab did not advance in {tab}")
        print(f"{tab} exposed {len(controls)} named controls and {len(focused)} focus targets", flush=True)
    finally:
        if app.poll() is None:
            app.terminate()
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait()
        time.sleep(0.4)


def main():
    if os.environ.get("UT_ISOLATED_XVFB") != "1":
        raise SystemExit("Run via scripts/linux-release.sh verify in the isolated display")
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    bus.call_sync(
        "org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Set",
        GLib.Variant("(ssv)", ("org.a11y.Status", "IsEnabled", GLib.Variant("b", True))),
        None, 0, 3000, None,
    )
    import pyatspi

    desktop = pyatspi.Registry.getDesktop(0)
    for tab in VIEWS:
        check_view(tab, desktop, pyatspi)


if __name__ == "__main__":
    main()
