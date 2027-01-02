"""A keyboard of the kernel. Each line of the input is a key code and 1 for down or 0 for up. Needs
root. It is gone when the input ends."""

import fcntl
import os
import struct
import sys

NAME = b"rym-test-keyboard"
UI_SET_EVBIT, UI_SET_KEYBIT = 0x40045564, 0x40045565
UI_DEV_SETUP, UI_DEV_CREATE = 0x405C5503, 0x5501
EV_SYN, EV_KEY = 0, 1

device = os.open("/dev/uinput", os.O_WRONLY)
fcntl.ioctl(device, UI_SET_EVBIT, EV_KEY)
for code in range(1, 249):
    fcntl.ioctl(device, UI_SET_KEYBIT, code)
fcntl.ioctl(device, UI_DEV_SETUP, struct.pack("HHHH80sI", 3, 1, 1, 1, NAME, 0))
fcntl.ioctl(device, UI_DEV_CREATE)


def send(kind, code, value):
    os.write(device, struct.pack("qqHHi", 0, 0, kind, code, value))


for line in sys.stdin:
    send(EV_KEY, *map(int, line.split()))
    send(EV_SYN, 0, 0)
