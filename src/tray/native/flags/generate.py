"""Generate Windows DIB tiles from npm flag-icons@7.3.2 (MIT, see LICENSE).
Run with the extracted package/flags/4x3 directory as argument.
Requires resvg-py 0.5.0 and Pillow only when regenerating.
"""
from io import BytesIO
from pathlib import Path
import sys

from PIL import Image
from resvg_py import svg_to_bytes

tiles = bytearray()
codes = []
for svg in sorted(Path(sys.argv[1]).glob("[a-z][a-z].svg")):
    if svg.stem == "xx":
        continue
    png = svg_to_bytes(svg_path=str(svg), width=128, height=96, background="#ffffff")
    image = Image.open(BytesIO(png)).convert("RGB").resize((32, 24), Image.Resampling.LANCZOS)
    tiles.extend(image.tobytes("raw", "BGR"))
    codes.append(svg.stem.upper())

assert len(codes) >= 249
Path(__file__).with_name("codes.txt").write_text("".join(codes), encoding="ascii")
Path(__file__).with_name("flags.bgr").write_bytes(tiles)
