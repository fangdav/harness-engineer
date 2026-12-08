"""Writes the Harness Engineer logo files next to this script.

Run: uv run --with fonttools python docs/brand/make_logo.py <Bold.ttf> <Medium.ttf>

The two fonts are Schibsted Grotesk Bold and Medium (SIL Open Font License, from Google Fonts).
The letters are written into the SVG as outlines, so the files need no font to show.
"""

import pathlib
import sys

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

HERE = pathlib.Path(__file__).parent
ACCENT = "#5046e5"
ACCENT_DARK = "#8b84ff"
INK, INK2 = "#0b0e16", "#4b5464"
INK_DARK, INK2_DARK = "#eef1f8", "#a7b0c2"

# The mark on a 32-unit grid: two uprights joined by an arch. It is an H, and it is the loop
# that carries a lesson from one session to the next.
GLYPH = "M10.5 8.5v15M21.5 8.5v15M10.5 18.5c0-6.6 11-6.6 11 0"


def badge(fill):
    return (
        f'<rect width="32" height="32" rx="8" fill="{fill}"/>'
        f'<path d="{GLYPH}" stroke="#fff" stroke-width="2.6" fill="none" '
        f'stroke-linecap="round" stroke-linejoin="round"/>'
    )


def outlines(font, text, x, scale, baseline):
    """The letters of `text` as SVG paths starting at x. Returns the paths and the end x."""
    glyphs, cmap, hmtx = font.getGlyphSet(), font.getBestCmap(), font["hmtx"]
    out = []
    for ch in text:
        name = cmap[ord(ch)]
        pen = SVGPathPen(glyphs)
        glyphs[name].draw(TransformPen(pen, (scale, 0, 0, -scale, x, baseline)))
        if pen.getCommands():
            out.append(pen.getCommands())
        x += hmtx[name][0] * scale
    return " ".join(out), x


def lockup(bold, medium, ink, ink2, accent):
    """The badge and the name. The badge keeps one colour on any background."""
    size, baseline = 22.0, 23.6
    scale = size / bold["head"].unitsPerEm
    xheight = bold["OS/2"].sxHeight * scale
    x = 42.0
    first, x = outlines(bold, "Har", x, scale, baseline)
    # The n of Harness is the arch of the mark, in the accent colour.
    stem, width = 3.8, 12.0
    left, right, top = x + 1.3 + stem / 2, x + 1.3 + width - stem / 2, baseline - xheight - 0.3 + stem / 2
    arch = (
        f"M{left:.2f} {baseline:.2f}V{top + 4.1:.2f}"
        f"a{(right - left) / 2:.2f} 4.1 0 0 1 {right - left:.2f} 0V{baseline:.2f}"
    )
    x += width + 2.6
    rest, x = outlines(bold, "ess", x, scale, baseline)
    x += 6.0
    second, x = outlines(medium, "Engineer", x, scale, baseline)
    total = x + 2
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total:.1f} 32" width="{total * 2:.0f}" height="64" '
        f'role="img" aria-label="Harness Engineer">'
        f"{badge(ACCENT)}"
        f'<path d="{first} {rest}" fill="{ink}"/>'
        f'<path d="{arch}" stroke="{accent}" stroke-width="{stem}" fill="none" stroke-linecap="butt" stroke-linejoin="round"/>'
        f'<path d="{second}" fill="{ink2}"/>'
        f"</svg>\n"
    )


def main():
    bold, medium = TTFont(sys.argv[1]), TTFont(sys.argv[2])
    (HERE / "mark.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="256" height="256" '
        f'role="img" aria-label="Harness Engineer">{badge(ACCENT)}</svg>\n'
    )
    # The app icon: the same badge with the margin macOS icons keep around them.
    (HERE / "app-icon.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40" width="1024" height="1024">'
        f'<g transform="translate(4 4)">{badge(ACCENT)}</g></svg>\n'
    )
    (HERE / "logo.svg").write_text(lockup(bold, medium, INK, INK2, ACCENT))
    (HERE / "logo-dark.svg").write_text(lockup(bold, medium, INK_DARK, INK2_DARK, ACCENT_DARK))


if __name__ == "__main__":
    main()
