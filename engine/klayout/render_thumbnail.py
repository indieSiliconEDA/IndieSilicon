# IndieSilicon batch thumbnail renderer (no GUI).
#
#   klayout -zz -nc -rx -r render_thumbnail.py -rd gds=<in> -rd out=<png> -rd w=<px> -rd h=<px> [-rd lyp=<lyp>]
#
# Prints one line, "indie-thumbnail: ok <top_cell> <layers>", on success. On failure the
# exception makes KLayout exit non-zero.

import os

import pya

_g = globals()
_gds = _g.get("gds")
_out = _g.get("out")
if not _gds or not _out:
    raise RuntimeError("render_thumbnail.py needs -rd gds=... -rd out=...")
_w = int(_g.get("w", 512))
_h = int(_g.get("h", 512))
_lyp = _g.get("lyp")

view = pya.LayoutView()
view.load_layout(_gds, True)
cv = view.active_cellview()
if not cv.is_valid():
    raise RuntimeError("could not load %s" % _gds)
if _lyp:
    view.load_layer_props(_lyp)
view.max_hier()
view.zoom_fit()
view.save_image(_out, _w, _h)
if not os.path.isfile(_out):
    raise RuntimeError("KLayout did not write %s" % _out)
print("indie-thumbnail: ok %s %d" % (cv.cell.name, len(cv.layout().layer_indexes())), flush=True)
