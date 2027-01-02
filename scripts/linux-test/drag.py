"""Drags with a mouse of its own on a Wayland desktop that allows it, by DX to the right and DY down.

    python3 drag.py WIDTH HEIGHT X Y DX DY   (the size of the screen, and where the drag starts)
"""

import os
import socket
import struct
import sys
import time

DISPLAY, REGISTRY, SYNC, MANAGER, MOUSE = 1, 2, 3, 4, 5
NO_SEAT = 0
LEFT_BUTTON = 0x110
STEPS = 10

desktop = socket.socket(socket.AF_UNIX)
desktop.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))


def text(value):
    data = value.encode() + b"\0"
    return struct.pack("=I", len(data)) + data.ljust((len(data) + 3) // 4 * 4, b"\0")


def send(target, request, *arguments):
    body = b"".join(text(it) if isinstance(it, str) else struct.pack("=I", it & 0xFFFFFFFF) for it in arguments)
    desktop.sendall(struct.pack("=II", target, (8 + len(body)) << 16 | request) + body)


def receive(size):
    data = b""
    while len(data) < size:
        part = desktop.recv(size - len(data))
        if not part:
            sys.exit("the desktop is gone")
        data += part
    return data


def events_until_synced():
    while True:
        target, head = struct.unpack("=II", receive(8))
        body = receive((head >> 16) - 8)
        if target == DISPLAY and head & 0xFFFF == 0:
            sys.exit(f"the desktop says {body}")
        if target == SYNC:
            return
        yield target, body


send(DISPLAY, 1, REGISTRY)
send(DISPLAY, 0, SYNC)
interface = "zwlr_virtual_pointer_manager_v1"
found = [body for target, body in events_until_synced() if target == REGISTRY and interface.encode() in body]
if not found:
    sys.exit("the desktop allows no virtual mouse")
send(REGISTRY, 0, struct.unpack_from("=I", found[0])[0], interface, 1, MANAGER)
send(MANAGER, 0, NO_SEAT, MOUSE)


def now():
    return int(time.monotonic() * 1000)


def frame():
    send(MOUSE, 4)
    time.sleep(0.05)


width, height, x, y, right, down = map(int, sys.argv[1:])
time.sleep(0.3)
# Twice, because an app that just learned of the mouse can miss the first.
for off in (1, 0):
    send(MOUSE, 1, now(), x + off, y, width, height)
    frame()
send(MOUSE, 2, now(), LEFT_BUTTON, 1)
frame()
for _ in range(STEPS):
    send(MOUSE, 0, now(), right * 256 // STEPS, down * 256 // STEPS)
    frame()
send(MOUSE, 2, now(), LEFT_BUTTON, 0)
frame()
time.sleep(0.3)
