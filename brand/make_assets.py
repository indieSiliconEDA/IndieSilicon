"""Builds every logo asset from the geometry measured on logo-original.png.

Needs Python with Pillow and Microsoft Edge (headless, used only to rasterise SVG/HTML).
Run from the repo root:  python brand/make_assets.py
Outputs land in brand/ (SVG, PNG). `cargo tauri icon` and the website/docs copies are separate steps (see brand/README.md).
"""
import os, struct, subprocess, sys, tempfile, shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
FONT_DIR = os.environ.get("INDIE_FONT_DIR", r"F:\Projects\IndieSilicon\app\node_modules\@fontsource-variable")

# Geometry in the 1254 px space of logo-original.png (measured from its pixels).
BEAMS = [((345, 350), (577.5, 669), 782), ((363.6, 296), (631, 660), 808), ((385.6, 243), (683, 648), 782)]
VB = "176 141 900 900"  # square crop around the artwork
TEAL, GREY, WHITE = "#5eead4", "#a9b5bd", "#e6edf1"
BG = "#0b0f12"


def mark(p="", ray="currentColor", ring="currentColor", die="currentColor", sw=8, rw=9, dw=7, fade=True, two=False):
    beams = [BEAMS[0], BEAMS[2]] if two else BEAMS
    o = ["<defs>"]
    for i, ((x0, y0), _b, _e) in enumerate(beams):
        o.append(
            f'<linearGradient id="{p}r{i}" gradientUnits="userSpaceOnUse" x1="{x0}" y1="{y0}" x2="{x0 + 110}" y2="{y0 + 150}">'
            f'<stop offset="0" stop-color="{ray}" stop-opacity="{0 if fade else 1}"/><stop offset="1" stop-color="{ray}"/></linearGradient>'
        )
    o.append(
        f'<linearGradient id="{p}f" gradientUnits="userSpaceOnUse" x1="0" y1="662" x2="0" y2="735">'
        '<stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff"/></linearGradient>'
        f'<mask id="{p}m" maskUnits="userSpaceOnUse" x="150" y="600" width="960" height="400">'
        f'<rect x="150" y="600" width="960" height="400" fill="url(#{p}f)"/></mask></defs>'
    )
    o.append(f'<ellipse cx="626" cy="783" rx="406" ry="150" fill="none" stroke="{ring}" stroke-width="{rw}" mask="url(#{p}m)"/>')
    for i, ((x0, y0), (xb, yb), ye) in enumerate(beams):
        o.append(f'<path d="M{x0} {y0} L{xb} {yb} L{xb} {ye}" fill="none" stroke="url(#{p}r{i})" stroke-width="{sw}"/>')
    o.append(f'<path d="M545 779 L630 750 L716 779 L630 813 Z" fill="none" stroke="{die}" stroke-width="{dw}" stroke-linejoin="miter"/>')
    return "\n".join(o)


def svg(body, extra="", vb=VB):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb}" fill="none"{extra}>\n{body}\n</svg>\n'


FINE = dict()                                   # the original line weight
MEDIUM = dict(sw=18, rw=20, dw=14)              # app icon at 64 px and up
BOLD = dict(sw=26, rw=34, dw=24, fade=False)  # 16 to 48 px: heavier lines, still three rays


def write_svgs():
    (ROOT / "logo-mark.svg").write_text(svg(mark("m")), encoding="utf-8")                      # uses currentColor
    (ROOT / "logo-teal.svg").write_text(svg(mark("t", TEAL, GREY, WHITE)), encoding="utf-8")   # brand colours, for dark surfaces
    (ROOT / "logo-small.svg").write_text(svg(mark("s", **BOLD)), encoding="utf-8")             # heavier lines, three rays, currentColor, favicon sizes
    (ROOT / "favicon.svg").write_text(svg(mark("fv", TEAL, TEAL, WHITE, **BOLD), vb="176 141 900 900"), encoding="utf-8")


def shot(html: str, out: Path, w: int, h: int, transparent=False):
    tmp = Path(tempfile.mkdtemp(prefix="brand-", dir=os.environ.get("INDIE_TMP", r"F:\IndieSilicon-downloads\tmp")))
    page = tmp / "p.html"
    page.write_text(html, encoding="utf-8")
    args = [EDGE, "--headless=new", "--disable-gpu", "--hide-scrollbars", f"--window-size={w},{h}", "--force-device-scale-factor=1",
            f"--screenshot={out}", page.as_uri()]
    if transparent:
        args.insert(2, "--default-background-color=00000000")
    subprocess.run(args, check=True, capture_output=True)
    shutil.rmtree(tmp, ignore_errors=True)


def tile(size, inset, kind, radius=0.2237, bg=BG):
    """A square dark tile with the mark centred; `kind` picks the line weight."""
    ray, ring, die = TEAL, GREY, WHITE
    body = mark("i", ray, ring, die, **kind)
    box = size * (1 - 2 * inset)
    return (
        f'<body style="margin:0;background:transparent"><div style="width:{size}px;height:{size}px;background:{bg};'
        f'border-radius:{radius * 100}%;display:flex;align-items:center;justify-content:center">'
        + svg(body, f' width="{box}" height="{box}"') + "</div></body>"
    )


def font_css():
    inter = Path(FONT_DIR) / "inter" / "files" / "inter-latin-wght-normal.woff2"
    mono = Path(FONT_DIR) / "jetbrains-mono" / "files" / "jetbrains-mono-latin-wght-normal.woff2"
    return (
        f"@font-face{{font-family:Inter;src:url('{inter.as_uri()}');font-weight:100 900}}"
        f"@font-face{{font-family:JBM;src:url('{mono.as_uri()}');font-weight:100 800}}"
    )


def wordmark(px, tag=None, tagpx=None):
    t = f'<div style="font:500 {tagpx}px JBM;color:#a9b5bd;margin-top:{px * 0.22}px;letter-spacing:.01em">{tag}</div>' if tag else ""
    return (
        f'<div><div style="font:700 {px}px Inter;letter-spacing:-.02em;color:{WHITE}">Indie<span style="color:{TEAL}">Silicon</span></div>{t}</div>'
    )


MOTTO = "Chip design for everyone."  # the product's positioning line; keep in step with docs/adr/023


def write_pngs(social_only=False):
    if not social_only:
        # App icon master (transparent corners) and per-size bold renders.
        shot(tile(1024, 0.09, MEDIUM), ROOT / "icon-1024.png", 1024, 1024, transparent=True)
        for s in (16, 24, 32, 48):
            shot(tile(s, 0.04, BOLD, radius=0.18), ROOT / f"icon-bold-{s}.png", s, s, transparent=True)
        shot(tile(64, 0.06, MEDIUM, radius=0.2), ROOT / "icon-medium-64.png", 64, 64, transparent=True)
        # YouTube avatar (800 px, shown as a circle: keep the art inside the middle 80 percent).
        shot(tile(800, 0.17, MEDIUM, radius=0), ROOT / "youtube-avatar.png", 800, 800)
    # Open Graph / GitHub social preview, 1200 x 630.
    og = (
        f"<style>{font_css()}body{{margin:0}}</style>"
        f'<body><div style="width:1200px;height:630px;background:radial-gradient(900px 500px at 25% 40%,#0f2a29 0%,{BG} 70%);'
        'display:flex;align-items:center;gap:56px;padding:0 90px;box-sizing:border-box">'
        + svg(mark("o", TEAL, GREY, WHITE, **MEDIUM), ' width="420" height="420"')
        + wordmark(86, MOTTO, 25) + "</div></body>"
    )
    shot(og, ROOT / "og-image.png", 1200, 630)
    # YouTube channel banner 2560 x 1440 (the safe area is the centre 1546 x 423).
    bn = (
        f"<style>{font_css()}body{{margin:0}}</style>"
        f'<body><div style="width:2560px;height:1440px;background:radial-gradient(1400px 800px at 50% 50%,#0f2a29 0%,{BG} 70%);'
        'display:flex;align-items:center;justify-content:center;gap:48px">'
        + svg(mark("b", TEAL, GREY, WHITE, **MEDIUM), ' width="400" height="400"')
        + wordmark(112, MOTTO, 34) + "</div></body>"
    )
    shot(bn, ROOT / "youtube-banner.png", 2560, 1440)


def write_ico(path: Path, frames):
    """Multi-size ICO with PNG-compressed frames: [(size, png_path), ...]."""
    data = [(s, Path(p).read_bytes()) for s, p in frames]
    head = struct.pack("<HHH", 0, 1, len(data))
    off = 6 + 16 * len(data)
    entries, blobs = b"", b""
    for s, png in data:
        entries += struct.pack("<BBBBHHII", 0 if s >= 256 else s, 0 if s >= 256 else s, 0, 0, 1, 32, len(png), off + len(blobs))
        blobs += png
    path.write_bytes(head + entries + blobs)


if __name__ == "__main__":
    write_svgs()
    if "--svg-only" not in sys.argv:
        write_pngs(social_only="--social-only" in sys.argv)
    print("done")
