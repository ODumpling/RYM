"""Where two pictures differ: `difference.py OLD.ppm NEW.ppm` prints the left, top, width and height. It
fails if they are the same."""

import sys


def pixels(path):
    with open(path, "rb") as file:
        kind, size, _depth = (file.readline().split() for _ in range(3))
        assert kind == [b"P6"]
        width, height = map(int, size)
        return width, height, file.read()


(width, height, old), (_, _, new) = map(pixels, sys.argv[1:])
line = width * 3
rows = [(old[i : i + line], new[i : i + line]) for i in range(0, height * line, line)]
changed = [y for y, (before, after) in enumerate(rows) if before != after]
columns = {
    x // 3 for y in changed for x, (before, after) in enumerate(zip(*rows[y])) if before != after
}
if not columns:
    sys.exit(1)
left, top = min(columns), changed[0]
print(left, top, max(columns) + 1 - left, changed[-1] + 1 - top)
