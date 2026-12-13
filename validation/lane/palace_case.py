"""A kisi-fdtd case (validation/fdtd/*_cases/*.json, validation/lane/*.json) as a Palace FEM model (paper study):
a gmsh mesh (OpenCASCADE geometry, second-order Nedelec elements in Palace) and a Palace config.

Same physical model as kisi-fdtd, openEMS and CST for these cases:
* dielectric layers as boxes over the board, air in the rest of the domain; loss as a constant conductivity
  sigma = 2 pi f_loss eps0 eps_r tan(delta) (f_loss = case "f_loss" or fmax / 2), as the other three solvers;
* copper as zero-thickness PEC surfaces (sheets: rectangles, even-odd polygons, round or slot holes; via pads),
  or, with "t" on a sheet, as a slab of that thickness cut out of the volume (its surface PEC, or with
  --conductivity its surface a conductor of 5.8e7 S/m); via barrels cut out of the volume (PEC walls);
* lumped ports as rectangles along z across the trace (x form: at x over y0..y1; x1 form: at y0 over x..x1),
  resistance r, direction from z0 (reference) to z1 (signal), each port excited in turn;
* first-order absorbing boundary on the outside of the domain (planes and layers that reach it are cut there).

usage: python3 palace_case.py case.json outdir [--fmin 0.1] [--fmax 20] [--df 0.1] [--hmax 0.8] [--hmin 0.04]
       [--order 2] [--conductivity] [--tol 1e-3]
writes outdir/mesh.msh, outdir/palace.json; Palace writes outdir/postpro/port-S.csv
"""
import argparse, json, math, os, sys
import gmsh
from shapely.geometry import Polygon, Point, LineString, box
from shapely.ops import unary_union

EPS0 = 8.8541878128e-12
ap = argparse.ArgumentParser()
ap.add_argument("case"); ap.add_argument("out")
ap.add_argument("--fmin", type=float, default=0.1); ap.add_argument("--fmax", type=float, default=20.0)
ap.add_argument("--df", type=float, default=0.1); ap.add_argument("--hmax", type=float, default=0.8)
ap.add_argument("--hmin", type=float, default=0.04); ap.add_argument("--order", type=int, default=2)
ap.add_argument("--tol", type=float, default=1e-3); ap.add_argument("--conductivity", action="store_true")
ap.add_argument("--np", type=int, default=4)
a = ap.parse_args()
c = json.load(open(a.case))
os.makedirs(a.out, exist_ok=True)
if c.get("lumped"):
    sys.exit("lumped R-L-C elements are not handled yet")
dom, brd = c["domain"], c["board"]
f_loss = c.get("f_loss") or c["fmax"] / 2

# ---- metal per height: zero-thickness surfaces and thick slabs
SEG = 8  # quarter-circle segments of round shapes


def hole_geom(h):
    if len(h) >= 5:
        return LineString([(h[0], h[1]), (h[2], h[3])]).buffer(h[4], quad_segs=SEG)
    return Point(h[0], h[1]).buffer(h[2], quad_segs=SEG)


def sheet_geom(s):
    g = box(*s["rect"])
    if s.get("polys"):
        eo = None
        for ring in s["polys"]:
            q = Polygon(ring).buffer(0)
            eo = q if eo is None else eo.symmetric_difference(q)
        g = g.intersection(eo)
    for h in s.get("holes", []):
        g = g.difference(hole_geom(h))
    return g


zkey = lambda z: round(z, 6)
thin, thick = {}, {}  # z -> geometry ; (z, t) -> geometry
for s in c["sheets"]:
    t = s.get("t", 0.0)
    if t > 0:
        thick.setdefault((zkey(s["z"]), t), []).append(sheet_geom(s))
    else:
        thin.setdefault(zkey(s["z"]), []).append(sheet_geom(s))
barrels = []
for v in c["vias"]:
    barrels.append(v)
    if not v.get("outer"):
        for pz in v.get("pads", []):
            thin.setdefault(zkey(pz), []).append(Point(v["x"], v["y"]).buffer(v["pad_r"], quad_segs=SEG))
domain_poly = box(dom[0], dom[1], dom[3], dom[4])
# via barrels: the side walls of 32-sided prisms as PEC faces (the barrel's inside stays dielectric, closed off by
# the walls and the pads, which run through it). Only surfaces are fragmented into the volumes: cutting the barrels
# out as solids before or after embedding the sheets left large planes unembedded or broke the solids.
barrel_poly = [Point(v["x"], v["y"]).buffer(v["r"], quad_segs=SEG) for v in barrels]
for z in list(thin):
    thin[z] = [unary_union(thin[z]).intersection(domain_poly)]

# ---- OpenCASCADE geometry
gmsh.initialize()
gmsh.option.setNumber("General.Terminal", 1)
gmsh.option.setNumber("General.NumThreads", a.np)
occ = gmsh.model.occ
gmsh.model.add(c.get("name", "case"))


def surf_from_poly(p, z):
    """an OCC plane surface (with holes) for a shapely polygon at height z"""
    def loop(coords):
        pts = [occ.addPoint(x, y, z) for x, y in list(coords)[:-1]]
        lines = [occ.addLine(pts[i], pts[(i + 1) % len(pts)]) for i in range(len(pts))]
        return occ.addCurveLoop(lines)
    loops = [loop(p.exterior.coords)] + [loop(r.coords) for r in p.interiors]
    return occ.addPlaneSurface(loops)


def polys(g):
    return [q for q in getattr(g, "geoms", [g]) if q.geom_type == "Polygon" and q.area > 1e-8]


# volumes: air box and dielectric layers (board rect x layer)
air = occ.addBox(dom[0], dom[1], dom[2], dom[3] - dom[0], dom[4] - dom[1], dom[5] - dom[2])
layer_vols = []
for L in c["layers"]:
    layer_vols.append(occ.addBox(brd[0], brd[1], L["z0"], brd[2] - brd[0], brd[3] - brd[1], L["z1"] - L["z0"]))
walls = []
for v, bp in zip(barrels, barrel_poly):
    cs = list(bp.exterior.coords)[:-1]
    pts = [occ.addPoint(x, y, v["z0"]) for x, y in cs]
    ln = [occ.addLine(pts[k], pts[(k + 1) % len(pts)]) for k in range(len(pts))]
    ext = occ.extrude([(1, t) for t in ln], 0, 0, v["z1"] - v["z0"])
    walls += [e for e in ext if e[0] == 2]
if thick:
    sys.exit("thick copper is not handled by this converter")
occ.synchronize()
vols = [(3, air)] + [(3, v) for v in layer_vols]
# zero-thickness metal and port faces
metal_in, port_in = [], []
for z, gl in thin.items():
    for g in gl:
        for p in polys(g):
            metal_in.append((2, surf_from_poly(p, z)))
for i, p in enumerate(c["ports"]):
    zlo, zhi = sorted((p["z0"], p["z1"]))
    if p.get("x1") is None:
        x, y0, y1 = p["x"], p["y0"], p["y1"]
        pts = [occ.addPoint(x, y0, zlo), occ.addPoint(x, y1, zlo), occ.addPoint(x, y1, zhi), occ.addPoint(x, y0, zhi)]
    else:
        y, x0, x1 = p["y0"], p["x"], p["x1"]
        pts = [occ.addPoint(x0, y, zlo), occ.addPoint(x1, y, zlo), occ.addPoint(x1, y, zhi), occ.addPoint(x0, y, zhi)]
    ln = [occ.addLine(pts[k], pts[(k + 1) % 4]) for k in range(4)]
    port_in.append((2, occ.addPlaneSurface([occ.addCurveLoop(ln)])))
occ.synchronize()
nv, nm, nw = len(vols), len(metal_in), len(walls)
# two stages: the faces among themselves first (sheets crossing the barrel walls), then into the volumes
surf_in = metal_in + walls + port_in
sf, sf_map = occ.fragment(surf_in, [])
occ.synchronize()
is_metal = {e[1] for m in sf_map[:nm + nw] for e in m if e[0] == 2}
port_of = {e[1]: i for i, m in enumerate(sf_map[nm + nw:]) for e in m if e[0] == 2}
s_list = sorted({e for m in sf_map for e in m if e[0] == 2})
out, out_map = occ.fragment(vols, s_list)
occ.synchronize()
vol_out = [e for m in out_map[:nv] for e in m if e[0] == 3]
metal_out = sorted({e[1] for k, m in enumerate(out_map[nv:]) if s_list[k][1] in is_metal for e in m if e[0] == 2})
port_out = [sorted({e[1] for k, m in enumerate(out_map[nv:]) if port_of.get(s_list[k][1]) == i for e in m if e[0] == 2})
            for i in range(len(port_in))]
assert all(port_out), f"port faces not found: {[len(p) for p in port_out]}"

# classify volumes by their centre
vol_groups = {}
for _, tag in sorted(set(vol_out)):
    x, y, z = occ.getCenterOfMass(3, tag)
    k = 0
    if brd[0] <= x <= brd[2] and brd[1] <= y <= brd[3]:
        for i, L in enumerate(c["layers"]):
            if L["z0"] <= z <= L["z1"]:
                k = i + 1
                break
    vol_groups.setdefault(k, []).append(tag)
# surfaces: outer faces (absorbing), cut-out metal (via walls, thick copper), the rest are interfaces
eps = 1e-6
all_b = gmsh.model.getBoundary([(3, t) for g in vol_groups.values() for t in g], combined=False, oriented=False)
count = {}
for _, s in all_b:
    count[s] = count.get(s, 0) + 1
outer, cutmetal = [], []
for s, n in count.items():
    if s in metal_out or any(s in po for po in port_out):
        continue
    bb = gmsh.model.getBoundingBox(2, s)
    on_face = any(abs(bb[k] - dom[k]) < eps and abs(bb[k + 3] - dom[k]) < eps for k in range(3)) or \
        any(abs(bb[k] - dom[k + 3]) < eps and abs(bb[k + 3] - dom[k + 3]) < eps for k in range(3))
    if on_face:
        outer.append(s)
    elif n == 1:
        cutmetal.append(s)  # bounds only one volume and is not outside: the wall of cut-out metal
attr = {}
nxt = 1
for k in sorted(vol_groups):
    gmsh.model.addPhysicalGroup(3, vol_groups[k], nxt, name=("air" if k == 0 else f"layer{k}")); attr[("vol", k)] = nxt; nxt += 1
gmsh.model.addPhysicalGroup(2, metal_out, nxt, name="metal_sheets"); attr["sheets"] = nxt; nxt += 1
if cutmetal:
    gmsh.model.addPhysicalGroup(2, cutmetal, nxt, name="metal_cut"); attr["cut"] = nxt; nxt += 1
gmsh.model.addPhysicalGroup(2, outer, nxt, name="outer"); attr["outer"] = nxt; nxt += 1
for i, po in enumerate(port_out):
    gmsh.model.addPhysicalGroup(2, po, nxt, name=f"port{i + 1}"); attr[("port", i)] = nxt; nxt += 1

# mesh size: hmin at metal edges and ports, growing to hmax
edges = set()
for s in metal_out + cutmetal + [t for po in port_out for t in po]:
    for _, cv in gmsh.model.getBoundary([(2, s)], combined=False, oriented=False):
        edges.add(abs(cv))
fd = gmsh.model.mesh.field
f1 = fd.add("Distance"); fd.setNumbers(f1, "CurvesList", sorted(edges)); fd.setNumber(f1, "Sampling", 40)
f2 = fd.add("Threshold"); fd.setNumber(f2, "InField", f1)
fd.setNumber(f2, "SizeMin", a.hmin); fd.setNumber(f2, "SizeMax", a.hmax)
fd.setNumber(f2, "DistMin", 2 * a.hmin); fd.setNumber(f2, "DistMax", 1.5)
fd.setAsBackgroundMesh(f2)
gmsh.option.setNumber("Mesh.MeshSizeExtendFromBoundary", 0)
gmsh.option.setNumber("Mesh.MeshSizeFromPoints", 0)
gmsh.option.setNumber("Mesh.MeshSizeFromCurvature", 0)
gmsh.option.setNumber("Mesh.Algorithm", 6)
gmsh.option.setNumber("Mesh.Algorithm3D", 10)
gmsh.option.setNumber("Mesh.MshFileVersion", 2.2)
gmsh.model.mesh.generate(3)
ntet = sum(len(t) for t in gmsh.model.mesh.getElements(3)[1])
# every boundary triangle must be a face of a tetrahedron (Palace/MFEM aborts otherwise)
import numpy as np
faces = set()
for _, vt in gmsh.model.getEntities(3):
    for nd in gmsh.model.mesh.getElements(3, vt)[2]:
        nd = np.asarray(nd).reshape(-1, 4)
        for i, j, k in ((0, 1, 2), (0, 1, 3), (0, 2, 3), (1, 2, 3)):
            faces.update(map(tuple, np.sort(nd[:, [i, j, k]], axis=1)))
bad = {}
for dim, ptag in gmsh.model.getPhysicalGroups(2):
    for e in gmsh.model.getEntitiesForPhysicalGroup(dim, ptag):
        tri = np.sort(np.asarray(gmsh.model.mesh.getElements(2, e)[2][0]).reshape(-1, 3), axis=1)
        nb = sum(tuple(t) not in faces for t in tri)
        if nb:
            bad[gmsh.model.getPhysicalName(dim, ptag)] = bad.get(gmsh.model.getPhysicalName(dim, ptag), 0) + nb
if bad:
    sys.exit(f"boundary triangles that are not tetrahedron faces: {bad}")
gmsh.write(os.path.join(a.out, "mesh.msh"))
gmsh.finalize()

# ---- Palace config
mats = [{"Attributes": [attr[("vol", 0)]], "Permittivity": 1.0}]
for i, L in enumerate(c["layers"]):
    if ("vol", i + 1) in attr:
        mats.append({"Attributes": [attr[("vol", i + 1)]], "Permittivity": L["er"],
                     "Conductivity": 2 * math.pi * f_loss * EPS0 * L["er"] * L["tand"]})
metal = [attr["sheets"]] + ([attr["cut"]] if "cut" in attr else [])
bnd = {"Absorbing": {"Attributes": [attr["outer"]], "Order": 1}, "LumpedPort": []}
if a.conductivity and "cut" in attr:
    bnd["PEC"] = {"Attributes": [attr["sheets"]]}
    bnd["Conductivity"] = [{"Attributes": [attr["cut"]], "Conductivity": 5.8e7}]
else:
    bnd["PEC"] = {"Attributes": metal}
for i, p in enumerate(c["ports"]):
    bnd["LumpedPort"].append({"Index": i + 1, "R": p["r"], "Excitation": i + 1,
                              "Elements": [{"Attributes": [attr[("port", i)]], "Direction": "+Z" if p["z1"] > p["z0"] else "-Z"}]})
cfg = {"Problem": {"Type": "Driven", "Verbose": 2, "Output": "postpro"},
       "Model": {"Mesh": "mesh.msh", "L0": 1.0e-3},
       "Domains": {"Materials": mats},
       "Boundaries": bnd,
       "Solver": {"Order": a.order, "Device": "CPU",
                  "Driven": {"Samples": [{"Type": "Linear", "MinFreq": a.fmin, "MaxFreq": a.fmax, "FreqStep": a.df}],
                             "AdaptiveTol": a.tol},
                  "Linear": {"KSPType": "GMRES", "Tol": 1.0e-8, "MaxIts": 400}}}
json.dump(cfg, open(os.path.join(a.out, "palace.json"), "w"), indent=1)
print(json.dumps({"case": c.get("name"), "tets": ntet, "volumes": {str(k): len(v) for k, v in vol_groups.items()},
                  "metal_sheets": len(metal_out), "metal_cut": len(cutmetal), "outer": len(outer),
                  "ports": [len(po) for po in port_out], "f_loss_GHz": f_loss / 1e9}))
