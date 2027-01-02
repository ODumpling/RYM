"""The tray of a desktop. `tray.py watch FILE` writes the address of each icon to FILE, one per line.
`tray.py menu ADDRESS` prints the items of its menu, and `tray.py click ADDRESS LABEL` chooses one."""

import sys

from gi.repository import Gio, GLib

WATCHER = """<node><interface name="org.kde.StatusNotifierWatcher">
  <method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method>
  <method name="RegisterStatusNotifierHost"><arg type="s" direction="in"/></method>
  <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
  <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
  <property name="ProtocolVersion" type="i" access="read"/>
</interface></node>"""
PROPERTIES = {
    "RegisteredStatusNotifierItems": GLib.Variant("as", []),
    "IsStatusNotifierHostRegistered": GLib.Variant("b", True),
    "ProtocolVersion": GLib.Variant("i", 0),
}
bus = Gio.bus_get_sync(Gio.BusType.SESSION)


def watch(path):
    def called(_bus, sender, _path, _interface, _method, arguments, call):
        item = arguments.unpack()[0]
        with open(path, "a") as file:
            # Some send their name, and others the path of the icon.
            print(f"{sender} {item if item.startswith('/') else '/StatusNotifierItem'}", file=file)
        call.return_value(None)

    interface = Gio.DBusNodeInfo.new_for_xml(WATCHER).interfaces[0]
    get = lambda _bus, _sender, _path, _interface, name: PROPERTIES[name]  # noqa: E731
    bus.register_object("/StatusNotifierWatcher", interface, called, get, None)
    Gio.bus_own_name_on_connection(bus, interface.name, Gio.BusNameOwnerFlags.NONE, None, None)
    GLib.MainLoop().run()


def call(name, path, interface, method, arguments):
    return bus.call_sync(name, path, interface, method, arguments, None, 0, 5000, None).unpack()


def menu(address):
    """The address of the menu, and the ID of each item by its label."""
    name, path = address.split()
    of_icon = GLib.Variant("(ss)", ("org.kde.StatusNotifierItem", "Menu"))
    path = call(name, path, "org.freedesktop.DBus.Properties", "Get", of_icon)[0]
    everything = GLib.Variant("(iias)", (0, -1, ["label"]))
    _, root = call(name, path, "com.canonical.dbusmenu", "GetLayout", everything)
    items = {}

    def add(item):
        number, about, children = item
        items[about.get("label", "").replace("_", "")] = number
        for child in children:
            add(child)

    add(root)
    return name, path, items


match sys.argv[1:]:
    case ["watch", file]:
        watch(file)
    case ["menu", address]:
        print("\n".join(filter(None, menu(address)[2])))
    case ["click", address, label]:
        name, path, items = menu(address)
        click = GLib.Variant("(isvu)", (items[label], "clicked", GLib.Variant("i", 0), 0))
        call(name, path, "com.canonical.dbusmenu", "Event", click)
