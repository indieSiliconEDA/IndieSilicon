"""Renders the NSIS installer images from the brand artwork (brand/make_assets.py draws the mark).

  python app/src-tauri/installer/make_images.py

Writes header.bmp (150x57) and sidebar.bmp (164x314), 24-bit BMP as NSIS requires. Needs Pillow and
Microsoft Edge (headless), like brand/make_assets.py.
"""
import sys, tempfile, os
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "brand"))
import make_assets as m  # noqa: E402
from PIL import Image  # noqa: E402


def bmp(html, name, w, h):
    png = Path(tempfile.mkdtemp(dir=os.environ.get("INDIE_TMP", r"F:\IndieSilicon-downloads\tmp"))) / "i.png"
    m.shot(html, png, w, h)
    Image.open(png).convert("RGB").save(HERE / name, format="BMP")
    png.unlink()


mark = lambda px: m.svg(m.mark("i", m.TEAL, m.GREY, m.WHITE, **(m.BOLD if px <= 48 else m.MEDIUM)), f' width="{px}" height="{px}"', vb=m.VB)
body = lambda inner, w, h, extra="": f'<body style="margin:0;width:{w}px;height:{h}px;background:{m.BG};overflow:hidden;{extra}">{inner}</body>'

bmp(m.font_css().join(["<style>", "</style>"]) + body(
    f'<div style="display:flex;align-items:center;gap:8px;height:57px;padding-left:10px">{mark(36)}{m.wordmark(17)}</div>', 150, 57), "header.bmp", 150, 57)
bmp(m.font_css().join(["<style>", "</style>"]) + body(
    f'<div style="display:flex;flex-direction:column;align-items:center;padding-top:40px;gap:14px">{mark(120)}{m.wordmark(22, "chip design", 11)}</div>', 164, 314), "sidebar.bmp", 164, 314)
print("done")
