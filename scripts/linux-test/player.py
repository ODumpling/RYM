"""An app with media controls that plays. `player.py NAME FILE` logs the commands it gets to the file."""

import sys

from gi.repository import Gio, GLib

name, log = sys.argv[1:]
PLAYER = """<node><interface name="org.mpris.MediaPlayer2.Player">
  <method name="Play"/><method name="Pause"/>
  <property name="PlaybackStatus" type="s" access="read"/>
</interface></node>"""
status = "Playing"


def write(line):
    with open(log, "a") as file:
        print(line, file=file)


def called(bus, sender, path, interface, method, arguments, invocation):
    global status
    status = {"Play": "Playing", "Pause": "Paused"}[method]
    write(method)
    invocation.return_value(None)


bus = Gio.bus_get_sync(Gio.BusType.SESSION)
bus.register_object(
    "/org/mpris/MediaPlayer2",
    Gio.DBusNodeInfo.new_for_xml(PLAYER).interfaces[0],
    called,
    lambda *_: GLib.Variant("s", status),
)
Gio.bus_own_name_on_connection(
    bus, f"org.mpris.MediaPlayer2.{name}", 0, lambda *_: write("ready"), lambda *_: sys.exit("name taken")
)
GLib.MainLoop().run()
