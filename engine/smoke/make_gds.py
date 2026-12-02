# Writes a tiny GDS for the KLayout smoke test (no PDK, no checked-in binary).
#
#   klayout -zz -nc -rx -r make_gds.py -rd out=<file.gds>

import pya

_out = globals().get("out")
if not _out:
    raise RuntimeError("make_gds.py needs -rd out=<file.gds>")

ly = pya.Layout()
ly.dbu = 0.001
top = ly.create_cell("TOP")
m1 = ly.layer(1, 0)
m2 = ly.layer(2, 0)
top.shapes(m1).insert(pya.Box(0, 0, 4000, 1000))
top.shapes(m2).insert(pya.Box(1000, -500, 2000, 1500))
ly.write(_out)
print("make_gds: wrote", _out, flush=True)
