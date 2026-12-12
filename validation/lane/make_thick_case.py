"""Whole-lane case with the copper and solder mask as built (paper study), for kisi-fdtd with the patch
`fdtd-thick.patch` (sheet thickness "t", dielectric "blocks"):

* copper with its thickness from the stackup (F.Cu/B.Cu 43.2 um, inner 17.5 um) around the layer's mid-plane
  (kisi's layer heights are the mid-planes), via barrels to the outer copper faces;
* the dielectrics between the copper faces (inner copper embedded in the neighbouring prepreg), Djordjevic-Sarkar
  at 8 GHz as before (taken from the zero-thickness case);
* solder mask 15.2 um, er 3.3, tand 0.025 (board file; kisi's mask loss), conformal: a film on the laminate and a
  coat 15.2 um around every outer-layer copper shape, with openings at the pads (pad_to_mask_clearance 0);
* C43/C42 as their 0402 bodies (1.0 x 0.5 x 0.5 mm, metal) on their pads - a 220 nF part is a short at GHz, so the
  body carries the mounting inductance (kisi: 0.35 nH);
* J8 ports at the pad's edge where the track enters (kisi's lane starts there), U18 ports at the ball pad's centre
  (a diagonal track enters the round pad; the pad half is about 0.9 ps);
* conformal metal, MUR walls.

usage: python3 make_thick_case.py base.json board.kicad_pcb out.json [--conformal-base] [--no-c4x]
  base.json: fdtd_conformal.json (with the stub) or fdtd_staircase_nostub.json (without; --no-c4x drops the
  C41/C40 pad openings)
"""
import json, math, sys
from shapely.geometry import Polygon, box, Point
from shapely.ops import unary_union

sys.path.insert(0, __file__.rsplit("/", 1)[0])
import boardpads

src, pcb, out = sys.argv[1], sys.argv[2], sys.argv[3]
NO_C4X = "--no-c4x" in sys.argv
c = json.load(open(src))
org = c["meta"]["params"]["origin"]
tc = lambda x, y: (x - org[0], -(y - org[1]))

ZF, Z1, Z2, Z3, Z4, ZB = 1.4618, 1.32075, 1.20165, 0.25855, 0.13035, 0.0
T = {ZF: 0.0432, Z1: 0.0175, Z2: 0.0175, Z3: 0.0175, Z4: 0.0175, ZB: 0.0432}
face = {k: (k - t / 2, k + t / 2) for k, t in T.items()}
MASK_T, MASK_ER, MASK_TAND = 0.0152, 3.3, 0.025

# dielectrics between the copper faces; inner copper gaps filled with the prepreg next to them
L = c["layers"]  # zero-thickness case: d5, d4, d3, d2, d1 from B.Cu up
lay = lambda l, z0, z1: {"z0": round(z0, 6), "z1": round(z1, 6), "er": l["er"], "tand": l["tand"]}
c["layers"] = [lay(L[0], face[ZB][1], face[Z4][0]), lay(L[1], face[Z4][0], face[Z3][1]), lay(L[2], face[Z3][1], face[Z2][0]),
               lay(L[3], face[Z2][0], face[Z1][1]), lay(L[4], face[Z1][1], face[ZF][0])]

# copper thickness; the capacitor bridges give way to the part bodies
sheets = []
for s in c["sheets"]:
    if s.get("net", "").endswith(" bridge"):
        continue
    k = min(T, key=lambda q: abs(q - s["z"]))
    assert abs(k - s["z"]) < 1e-6, s["z"]
    s["t"] = T[k]
    sheets.append(s)
for ref, xc in (("C43", -1.5), ("C42", -0.5)):
    sheets.append({"net": f"{ref} body", "z": round(face[ZF][1] + 0.25, 6), "t": 0.5, "rect": [xc - 0.25, 1.775, xc + 0.25, 2.775]})
c["sheets"] = sheets
for v in c["vias"]:
    if abs(v["z0"] - ZB) < 1e-9:
        v["z0"] = face[ZB][0]
    if abs(v["z1"] - ZF) < 1e-9:
        v["z1"] = face[ZF][1]


# solder mask: film on the laminate and a coat around the copper, both without the pad openings
def union_at(z):
    parts = []
    for s in sheets:
        if abs(s["z"] - z) > 1e-9:
            continue
        r = s["rect"]
        g = box(*r)
        if s.get("polys"):
            eo = None
            for ring in s["polys"]:
                q = Polygon(ring).buffer(0)
                eo = q if eo is None else eo.symmetric_difference(q)
            g = g.intersection(eo)
        parts.append(g)
    return unary_union(parts)


dom = c["domain"]
win = box(dom[0], dom[1], dom[3], dom[4])
openings = {"F": [], "B": []}
for p in boardpads.pads(pcb):
    if NO_C4X and p["ref"] in ("C41", "C40"):
        continue
    x, y = tc(p["x"], p["y"])
    if not win.buffer(1.0).contains(Point(x, y)):
        continue
    if p["shape"] == "circle":
        g = Point(x, y).buffer(p["w"] / 2, quad_segs=16)
    else:
        a = math.radians(p["rot"])  # KiCad: counter-clockwise on screen (board y down); case y is up
        w2, h2 = p["w"] / 2, p["h"] / 2
        pts = []
        for dx, dy in ((-w2, -h2), (w2, -h2), (w2, h2), (-w2, h2)):
            bx, by = dx * math.cos(a) + dy * math.sin(a), -dx * math.sin(a) + dy * math.cos(a)  # board frame
            pts.append((x + bx, y - by))
        g = Polygon(pts)
    sides = ["F", "B"] if p["type"] == "thru_hole" else [p["side"][0]]
    for sd in sides:
        openings[sd].append(g)


def rings(geom):
    geom = geom.simplify(0.001, preserve_topology=True)
    out_ = []
    for g in getattr(geom, "geoms", [geom]):
        if g.geom_type != "Polygon" or g.is_empty:
            continue
        out_.append([[round(x, 6), round(y, 6)] for x, y in list(g.exterior.coords)[:-1]])
        out_ += [[[round(x, 6), round(y, 6)] for x, y in list(r.coords)[:-1]] for r in g.interiors]
    return out_


blocks = []
brd = box(*c["board"])
for sd, z, (lam, top) in (("F", ZF, (face[ZF][0], face[ZF][1] + MASK_T)), ("B", ZB, (face[ZB][1], face[ZB][0] - MASK_T))):
    op = unary_union(openings[sd])
    coat = union_at(z).buffer(MASK_T, quad_segs=2).difference(op).intersection(brd)
    film = brd.difference(op)
    z0f, z1f = (lam, lam + MASK_T) if sd == "F" else (lam - MASK_T, lam)
    z0c, z1c = (lam, top) if sd == "F" else (top, lam)
    for g, z0, z1 in ((coat, z0c, z1c), (film, z0f, z1f)):
        b = g.bounds
        blocks.append({"z0": round(z0, 6), "z1": round(z1, 6), "er": MASK_ER, "tand": MASK_TAND, "cell": MASK_T,
                       "rect": [round(v, 6) for v in b], "polys": rings(g)})
c["blocks"] = blocks

# ports: J8 at the pad edge where the track enters (case y 0.0747), 0.05 mm inside; U18 at the centre
ports = c["ports"]
for p in ports[:2]:
    p["y0"] = p["y1"] = 0.0247
    p["z0"], p["z1"] = round(face[ZB][1], 6), round(face[Z4][0], 6)
for p in ports[2:]:
    p["z0"], p["z1"] = round(face[Z1][1], 6), round(face[ZF][0], 6)

c["conformal"] = c["conformal_polys"] = True
c["boundary"] = "mur"
c["name"] = c["name"].split(" (")[0] + (" no stub" if NO_C4X else "") + " (kisi-fdtd, conformal, copper and mask as built)"
c["meta"]["approximations"] = [a for a in c["meta"]["approximations"] if not a.startswith(("copper has zero", "solder mask", "ports:"))] + [
    "copper with its thickness around kisi's mid-plane heights, PEC (lossless); via barrels to the outer copper faces",
    "solder mask 15.2 um, er 3.3, tand 0.025: film on the laminate and a 15.2 um coat around the outer copper, openings at the pads",
    "C43/C42 as metal 0402 bodies 1.0 x 0.5 x 0.5 mm on their pads",
    "ports: J8 at the pad edge where the track enters (0.05 mm inside), U18 at the ball pad's centre, kisi's reference impedance"]
c["meta"]["capacitors"] = "C43/C42 as metal 0402 bodies"
json.dump(c, open(out, "w"))
print(out, len(sheets), "sheets,", len(c["vias"]), "vias,", [len(b["polys"]) for b in blocks], "mask rings,",
      {k: len(v) for k, v in openings.items()}, "pad openings")
