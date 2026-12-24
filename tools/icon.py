"""Makes app/assets/icon.ico and the PNGs beside it from the SVGs there. Run it after a change to one of them:

    pip install skia-python
    python tools/icon.py
"""

import struct
from pathlib import Path

import skia

ASSETS = Path(__file__).parent.parent / "app" / "assets"
SIZES = [16, 20, 24, 32, 48, 64, 128, 256]
# Those the window takes: see app/ui/main.slint.
WINDOW = [24, 32, 48, 64]


def png(side: int) -> bytes:
    """Of the drawing for this size, else of the large one."""
    own = ASSETS / f"icon-{side}.svg"
    svg = own if own.exists() else ASSETS / "icon.svg"
    drawing = skia.SVGDOM.MakeFromStream(skia.MemoryStream(svg.read_bytes(), True))
    if drawing is None:
        raise SystemExit(f"{svg} is not an SVG that Skia can read.")
    drawn_for = side if own.exists() else 256
    surface = skia.Surface(side, side)
    with surface as canvas:
        canvas.clear(skia.ColorTRANSPARENT)
        canvas.scale(side / drawn_for, side / drawn_for)
        drawing.setContainerSize((drawn_for, drawn_for))
        drawing.render(canvas)
    return bytes(surface.makeImageSnapshot().encodeToData())


pictures = {side: png(side) for side in SIZES}
for side in WINDOW:
    (ASSETS / f"icon-{side}.png").write_bytes(pictures[side])

# An .ico is a table of contents, then the PNGs. 256 is written as 0.
head = struct.pack("<HHH", 0, 1, len(SIZES))
offset = len(head) + 16 * len(SIZES)
for side, data in pictures.items():
    head += struct.pack("<BBBBHHII", side % 256, side % 256, 0, 0, 1, 32, len(data), offset)
    offset += len(data)
(ASSETS / "icon.ico").write_bytes(head + b"".join(pictures.values()))
