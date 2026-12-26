#!/usr/bin/env python3
"""icons.py ICO PNG FOLDER: the sizes inside the .ico and the large .png, laid out as a hicolor icon theme."""
import pathlib
import struct
import sys

ico, big, out = pathlib.Path(sys.argv[1]).read_bytes(), pathlib.Path(sys.argv[2]).read_bytes(), pathlib.Path(sys.argv[3])
PNG = b"\x89PNG\r\n\x1a\n"
images = [big]
for i in range(struct.unpack_from("<H", ico, 4)[0]):
    size, at = struct.unpack_from("<II", ico, 6 + 16 * i + 8)
    images.append(ico[at : at + size])
for data in images:
    if data.startswith(PNG):
        w, h = struct.unpack_from(">II", data, 16)
        to = out / f"{w}x{h}" / "apps" / "quicktube-desktop.png"
        to.parent.mkdir(parents=True, exist_ok=True)
        to.write_bytes(data)
