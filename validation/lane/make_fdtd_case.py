"""kisi-fdtd variant of the whole-lane case (paper study): the capacitors C43/C42 as flat copper bridges across their
pad gap (kisi-fdtd's lumped parts stand only along z), the dielectrics from kisi's Djordjevic-Sarkar model at 8 GHz
(as openems_lane.py), conformal or staircased metal.

usage: python3 make_fdtd_case.py lane_M2_PER0.json out.json --conformal|--staircase [--max-steps N] [--threads N]
"""
import json, math, sys
import numpy as np

src, out = sys.argv[1], sys.argv[2]
conf = "--conformal" in sys.argv
assert conf != ("--staircase" in sys.argv)
arg = lambda k, d: type(d)(sys.argv[sys.argv.index(k) + 1]) if k in sys.argv else d
c = json.load(open(src))


def ds_eps(er, tand, f, m1=4.0, m2=12.0):
    def k(fq):
        w = 2 * math.pi * fq
        w1, w2 = 2 * math.pi * 10 ** m1, 2 * math.pi * 10 ** m2
        return np.log((w2 + 1j * w) / (w1 + 1j * w)) / (math.log(10) * (m2 - m1))
    k1 = k(1e9)
    de = er * tand / -k1.imag
    return er - de * k1.real + de * k(f)


F = 8e9
for l in c["layers"]:
    e = ds_eps(l["er"], l.get("tand", 0.0), F)
    l["er"], l["tand"] = float(e.real), float(-e.imag / e.real)
c["f_loss"] = F
for e in c.pop("lumped_h", []):
    c["sheets"].append({"z": e["z"], "rect": [e["x0"], e["y0"] - 0.05, e["x1"], e["y1"] + 0.05], "net": e["ref"] + " bridge"})
c["conformal"] = conf
c["conformal_polys"] = conf
c["max_steps"] = arg("--max-steps", 110000)
c["threads"] = arg("--threads", 4)
c["nf"] = 400
c["fmax"] = 20e9
c["name"] = c["name"] + (" (kisi-fdtd, conformal)" if conf else " (kisi-fdtd, staircase)")
c["monitors"] = []
c["meta"]["capacitors"] = "C43/C42 as flat copper bridges across the pad gap (no ESL)"
json.dump(c, open(out, "w"))
print(out, "conformal" if conf else "staircase", "layers", [(round(l["er"], 3), round(l["tand"], 4)) for l in c["layers"]])
