"""Ports and series capacitors for the whole-lane case exported by `kisi-validate via-case --lane-window`.

The exported case holds the copper of the window (all layers, the lane's own tracks, pads and vias) but no ports.
This script adds, in the port order of kisi's Touchstone export of the lane (`kisi export --lane ... --format
touchstone`):
  1 J8.44 (M2_PER0_P), 2 J8.42 (M2_PER0_N), 3 U18.B2 (MGT_TX3_P), 4 U18.B1 (MGT_TX3_N),
each a lumped port from the pad to the nearest plane (J8 on B.Cu: In4.Cu; U18 on F.Cu: In1.Cu) with kisi's
reference impedance, and the AC-coupling capacitors C43 (P) and C42 (N) as lumped series R-L-C between their two pads,
with the parasitics kisi uses for an 0402 part (data/components.json: ESL 0.35 nH, ESR 0.03 ohm) and 220 nF.

usage: python3 make_lane_case.py exported.json out.json --z0 42.5 [--cap-ports]
"""
import json, sys

src, out = sys.argv[1], sys.argv[2]
z0 = float(sys.argv[sys.argv.index("--z0") + 1]) if "--z0" in sys.argv else 50.0
case = json.load(open(src))
org = case["meta"]["params"]["origin"]
assert abs(case["meta"]["params"]["rotation_deg"]) < 1e-9


def tc(x, y):
    """board coordinates (mm, y down) -> case coordinates (origin, y up), as the exporter (rotation 0)"""
    return round(x - org[0], 6), round(-(y - org[1]), 6)


Z = {"F.Cu": 1.4618, "In1.Cu": 1.32075, "In4.Cu": 0.13035, "B.Cu": 0.0}
assert [round(v, 5) for v in case["meta"]["copper_z"]] == [1.4618, 1.32075, 1.20165, 0.25855, 0.13035, 0.0]

# pads from the board file (boardpads.py): centre (board mm), size, layer
PADS = {
    "J8.44": dict(x=185.9761, y=131.2536, w=0.3048, h=1.5494, layer="B.Cu", plane="In4.Cu"),
    "J8.42": dict(x=185.4761, y=131.2536, w=0.3048, h=1.5494, layer="B.Cu", plane="In4.Cu"),
    "U18.B2": dict(x=164.9511, y=122.9661, w=0.35, h=0.35, layer="F.Cu", plane="In1.Cu"),
    "U18.B1": dict(x=164.9511, y=123.7661, w=0.35, h=0.35, layer="F.Cu", plane="In1.Cu"),
}
ports, port_meta = [], []
for name in ["J8.44", "J8.42", "U18.B2", "U18.B1"]:
    p = PADS[name]
    cx, cy = tc(p["x"], p["y"])
    za, zb = sorted([Z[p["layer"]], Z[p["plane"]]])
    # a sheet across the pad's width at its centre, in the plane normal to its long side
    if p["h"] > p["w"]:  # pad long in board y: the sheet spans x at the pad centre (form with x1)
        ports.append({"r": z0, "x": round(cx - p["w"] / 2, 6), "x1": round(cx + p["w"] / 2, 6), "y0": cy, "y1": cy, "z0": za, "z1": zb})
    else:
        ports.append({"r": z0, "x": cx, "y0": round(cy - p["h"] / 2, 6), "y1": round(cy + p["h"] / 2, 6), "z0": za, "z1": zb})
    port_meta.append({"pad": name, "layer": p["layer"], "to": p["plane"], "at": [cx, cy], "r": z0})

# series capacitors: pads 1 and 2 of the 0402 parts on F.Cu, along board y (footprint rotation 90 deg)
CAPS = {"C43": [(159.9761, 128.7386), (159.9761, 127.8186)], "C42": [(160.9761, 128.7386), (160.9761, 127.8186)]}
PAD = 0.64
lumped = []
for ref, (p1, p2) in CAPS.items():
    (x1, y1), (x2, y2) = tc(*p1), tc(*p2)
    assert abs(x1 - x2) < 1e-6
    ya, yb = sorted([y1, y2])
    # the element bridges the gap between the pad edges, as wide as the pads
    lumped.append({"ref": ref, "dir": "y", "x0": round(x1 - PAD / 2, 6), "x1": round(x1 + PAD / 2, 6),
                   "y0": round(ya + PAD / 2, 6), "y1": round(yb - PAD / 2, 6), "z": Z["F.Cu"],
                   "r": 0.03, "l": 0.35e-9, "c": 220e-9})

if "--cap-ports" in sys.argv:
    # the capacitors as ports 5 (C43, P) and 6 (C42, N) across the gap between their pads; the part is inserted
    # afterwards by terminating these ports (openEMS's series R-L-C lumped element made the case unstable)
    for e in lumped:
        ports.append({"r": z0, "dir": "y", "x0": e["x0"], "x1": e["x1"], "y0": e["y0"], "y1": e["y1"], "z": e["z"]})
        port_meta.append({"pad": e["ref"] + " gap", "layer": "F.Cu", "to": "across the pads", "r": z0,
                          "part": {k: e[k] for k in ("r", "l", "c")}})
    lumped = []
case["ports"] = ports
case["lumped_h"] = lumped
case["fmax"] = 20e9
case["nf"] = 400
case["excite"] = [0, 1, 2, 3]
case["meta"]["ports"] = port_meta
case["meta"]["lumped"] = lumped
case["meta"]["title"] = "ThunderScope Rev5.3, variant TS-USB4: lane M2_PER0 (J8.44/42 to U18.B2/B1 through C43/C42)"
case["meta"]["approximations"] = [a for a in case["meta"]["approximations"] if "own net" not in a and "keep box" not in a] + [
    "whole lane: all copper of the window on every layer, the lane's tracks, pads and vias included",
    "ports: lumped, from the pad centre to the nearest plane, kisi's reference impedance",
    "C43/C42: lumped series R-L-C across the gap between their pads (kisi's 0402 parasitics); C41/C40 not fitted (pads as copper)",
    "copper: openEMS conducting sheets (conductivity and thickness per layer); via barrels PEC",
]
json.dump(case, open(out, "w"))
print(json.dumps({"ports": port_meta, "lumped": lumped}, indent=1))
