# /// script
# requires-python = ">=3.11"
# dependencies = ["fonttools==4.60.1"]
# ///
"""Writes glyphs.ttf, a font of three letters that each draw another way. Run it with `uv run glyphs.py`.

a: a square outline.
b: nothing of its own, only COLR v0 layers: a red bar that sticks out on both sides, and a square in the color of the text.
c: a PNG picture as wide as the em, near black on its left half and half see-through on its right.
"""
import struct
import zlib
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import newTable
from fontTools.ttLib.tables.sbixGlyph import Glyph
from fontTools.ttLib.tables.sbixStrike import Strike

SIDE = 40


def box(left, bottom, right, top):
    pen = TTGlyphPen(None)
    pen.moveTo((left, bottom))
    pen.lineTo((left, top))
    pen.lineTo((right, top))
    pen.lineTo((right, bottom))
    pen.closePath()
    return pen.glyph()


def png():
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    row = b"\0" + bytes([16, 24, 32, 255]) * (SIDE // 2) + bytes([16, 24, 32, 128]) * (SIDE // 2)
    header = struct.pack(">IIBBBBB", SIDE, SIDE, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(row * SIDE, 9)) + chunk(b"IEND", b"")


empty = TTGlyphPen(None).glyph()
glyphs = {".notdef": empty, "space": empty, "a": box(100, 0, 900, 800), "b": empty, "c": empty, "bar": box(-300, 300, 1300, 500), "dot": box(400, 0, 600, 800)}
font = FontBuilder(1000, isTTF=True)
font.setupGlyphOrder(list(glyphs))
font.setupCharacterMap({ord(c): "space" if c == " " else c for c in " abc"})
font.setupGlyf(glyphs)
font.setupHorizontalMetrics({name: (1000, glyph.xMin if glyph.numberOfContours else 0) for name, glyph in glyphs.items()})
font.setupHorizontalHeader(ascent=800, descent=-200)
font.setupNameTable({"familyName": "Sheet Test Glyphs", "styleName": "Regular"})
font.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
font.setupPost()
font.setupCOLR({"b": [("bar", 0), ("dot", 0xFFFF)]}, version=0)
font.setupCPAL([[(1, 0, 0, 1)]])
sbix = newTable("sbix")
strike = Strike(ppem=SIDE, resolution=72)
strike.glyphs["c"] = Glyph(glyphName="c", graphicType="png ", imageData=png())
sbix.strikes[SIDE] = strike
font.font["sbix"] = sbix
font.font["head"].created = font.font["head"].modified = 0
font.font.recalcTimestamp = False
font.save(Path(__file__).with_name("glyphs.ttf"))
