# Generates tiny.gds, the fixture for the real-KLayout tests (public domain: made for this repo).
#   klayout -zz -nc -rx -r make_tiny_gds.py -rd out=tiny.gds
import pya

ly = pya.Layout()
ly.dbu = 0.001
top = ly.create_cell("TOP")
sub = ly.create_cell("SUB")
l1 = ly.layer(1, 0)
l2 = ly.layer(2, 0)
l3 = ly.layer(3, 0)
sub.shapes(l1).insert(pya.Box(0, 0, 2000, 1000))
sub.shapes(l2).insert(pya.Box(200, 200, 1800, 800))
for i in range(4):
    top.insert(pya.CellInstArray(sub.cell_index(), pya.Trans(i * 3000, 0)))
top.shapes(l3).insert(pya.Box(-500, 1500, 12500, 1800))
top.shapes(l2).insert(pya.Polygon([pya.Point(0, 2500), pya.Point(4000, 2500), pya.Point(2000, 4000)]))
ly.write(out)
