"""A window whose title says what is in its text field. `field.py 3|4 selected|empty|none`, for a GTK
version and a field with selected text, an empty one, or no field."""

import sys

import gi

version, kind = sys.argv[1:]
gi.require_version("Gtk", f"{version}.0")
from gi.repository import GLib, Gtk  # noqa: E402


def show(window):
    window.set_title("ready:")
    if kind == "none":
        return
    entry = Gtk.Entry()
    if kind == "selected":
        entry.set_text("selected")
    entry.connect("changed", lambda entry: window.set_title("ready:" + entry.get_text()))
    window.add(entry) if version == "3" else window.set_child(entry)
    entry.grab_focus()
    entry.select_region(0, -1)


if version == "3":
    window = Gtk.Window()
    show(window)
    window.show_all()
    Gtk.main()
else:
    window = Gtk.Window()
    show(window)
    window.present()
    GLib.MainLoop().run()
