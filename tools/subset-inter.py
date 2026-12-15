#!/usr/bin/env python3
"""Make assets/fonts/InterUI.ttf: the interface's text font, Inter (the logo's) at its
text optical size, regular weight, cut down to the scripts the interface writes in itself
(Latin with Vietnamese, Greek, Cyrillic, and the signs its texts use). Other scripts come
from the system's fonts (src/sysfont.rs).

    python3 tools/subset-inter.py   (needs fonttools)
"""
from pathlib import Path
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
from fontTools import subset

RANGES = [
    (0x0020, 0x024F),  # Latin, Latin-1, Latin Extended A and B
    (0x0300, 0x036F),  # combining marks
    (0x0370, 0x03FF),  # Greek
    (0x0400, 0x052F),  # Cyrillic and its supplement
    (0x1E00, 0x1EFF),  # Latin Extended Additional (Vietnamese)
    (0x2000, 0x206F),  # punctuation: dashes, quotes, the ellipsis, thin spaces
    (0x2070, 0x209F),  # superscripts and subscripts (km²)
    (0x20A0, 0x20CF),  # currencies
    (0x2100, 0x214F),  # letterlike (№, ℃)
    (0x2190, 0x21FF),  # arrows
    (0x2200, 0x22FF),  # mathematical operators (×, −, ≈, ≤)
    (0x25A0, 0x25FF),  # geometric shapes
]

fonts = Path(__file__).resolve().parent.parent / "assets" / "fonts"
font = instancer.instantiateVariableFont(TTFont(fonts / "InterVariable.ttf"), {"wght": 400, "opsz": 14})
opts = subset.Options()
opts.layout_features = ["kern", "liga", "calt", "ccmp", "locl", "mark", "mkmk", "tnum"]
opts.name_IDs = ["*"]
opts.notdef_outline = True
sub = subset.Subsetter(opts)
sub.populate(unicodes=[c for a, b in RANGES for c in range(a, b + 1)])
sub.subset(font)
out = fonts / "InterUI.ttf"
font.save(out)
print(f"{out}: {out.stat().st_size} bytes")
