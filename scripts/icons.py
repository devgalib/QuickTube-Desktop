#!/usr/bin/env python3
"""Lists every picture in assets/icons for the interface: writes crates/qt-ui/ui/icons.slint."""
import os
os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
out = "// Made by scripts/icons.py from assets/icons. Material Symbols Rounded (Apache-2.0), Simple Icons (CC0).\nexport global Icons {\n"
for folder, prefix in (("ui", ""), ("brand", "brand-")):
    for f in sorted(os.listdir(f"assets/icons/{folder}")):
        n = f[:-4]
        out += f'    out property <image> {prefix}{n}: @image-url("../../../assets/icons/{folder}/{f}");\n'
open("crates/qt-ui/ui/icons.slint", "w").write(out + "}\n")
