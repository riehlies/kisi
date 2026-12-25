#!/usr/bin/env python3
"""Check the isolation and the self and transfer impedances of kisi's supply filters (PDN per IC) with a nodal analysis of its own,
and in ngspice.

Usage:
  compare.py <kisi-validate> [--board FILE.kicad_pcb --config FILE.json --rail NET]... [--ngspice] [--strict]

`kisi-validate pdn-net` gives a rail's result with the elements of its AC grid. This script shares no code with kisi:
it computes every element's admittance from its parameters, builds the nodal matrix, solves it with scipy and
compares |Z11|, |Z22|, |Z21|, the isolation |Z11/Z21| and back |Z22/Z12| – and the same without the beads' DC bias, which kisi derives from one solution
as changes of single branches – at the frequencies of kisi's own sweep. Per case also: the real part of the Z matrix
positive semidefinite (passive) and Z12 = Z21.

Cases on boards that the script writes (all part data given, so nothing comes from kisi's estimates):
  bead    regulator – bead – IC, no capacitor: the series impedance between the ports is the bead's, and in 50 ohm
          its insertion loss is the closed form 2·50/(2·50 + Z) (a check of this script's analysis only)
  caps    bead with a capacitor on either side, under DC current (z100@ point)
  lc      inductor and capacitor, resonance near 23 kHz, damped only by its resistances
Below 1 MHz the last two are also compared with a five-element ladder written down by hand (no copper;
the part values are large against the copper's few mΩ and hundred pH).
`--board`: a rail of a real board, its whole network (thousands of nodes); `--ngspice` runs every network in
ngspice (.ac, one run per frequency, since the copper's resistance depends on it).
`--strict`: exit code 1 when anything differs by more than 1e-6 (nodal analysis; relative, isolations as a ratio), 1e-3
(ngspice) 5 % (closed form) or 10 % (hand-written ladder; the copper is the rest).
"""
import json, math, os, subprocess, sys, tempfile
import numpy as np
import scipy.sparse as sp
import scipy.sparse.linalg as sla

MU0, RHO = 4e-7 * math.pi, 1.72e-8


def z_bead(e, f):
    w = 2 * math.pi * f
    z = max(e["r"], 1e-4) + 1j * w * e["l"]
    if e["rp"] > 0 and e["lp"] > 0:
        z += 1 / (1 / e["rp"] + 1j * w * e["cp"] + 1 / (1j * w * e["lp"]))
    return z


def y_link(l, f):
    w = 2 * math.pi * f
    if l == "short":
        return 1e4
    (kind, e), = l.items()
    if kind == "sheet":
        rs = max(RHO / e["t_m"], math.sqrt(math.pi * f * MU0 * RHO))
        return e["wf"] / (2 * rs + 1j * w * MU0 * e["d_m"])
    if kind == "via":
        return 1 / (e["r"] + 1j * w * e["l"])
    return 1 / z_bead(e, f)


def y_shunt(s, f):
    w = 2 * math.pi * f
    (kind, e), = s.items()
    if kind == "plane":
        return w * e["c"] * (e["tand"] + 1j)
    z = e["r"] + 1j * w * e["l"]
    return 1 / (z + 1 / (1j * w * e["c"]) if kind == "cap" else z)


def solve(net, f, nodes):
    """Z between `nodes` (complex, len(nodes) squared)."""
    a = np.array([x[0] for x in net["links"]]); b = np.array([x[1] for x in net["links"]])
    y = np.array([y_link(x[2], f) for x in net["links"]], complex)
    s = np.array([x[0] for x in net["shunts"]]); ys = np.array([y_shunt(x[1], f) for x in net["shunts"]], complex)
    n = net["n"]
    m = sp.csc_matrix((np.concatenate([y, y, -y, -y, ys]), (np.concatenate([a, b, a, b, s]), np.concatenate([a, b, b, a, s]))), (n, n))
    rhs = np.zeros((n, len(nodes)), complex)
    rhs[nodes, range(len(nodes))] = 1
    x = sla.splu(m).solve(rhs)
    x += sla.splu(m).solve(rhs - m @ x)  # one step of refinement
    return x[nodes, :]


def spice(net, f, nodes, folder):
    """The same Z in ngspice: every element at its value at f, 1 A into one port after the other."""
    w = 2 * math.pi * f
    out = []

    def branch(k, a, b, z):  # R + L or R + C in series
        out.append(f"R{k} {a} x{k} {z.real!r}")
        out.append(f"L{k} x{k} {b} {z.imag / w!r}" if z.imag >= 0 else f"C{k} x{k} {b} {-1 / (w * z.imag)!r}")

    nm = lambda i: f"n{i}"
    for k, (a, b, l) in enumerate(net["links"]):
        if isinstance(l, dict) and "series" in l and l["series"]["rp"] > 0:
            e = l["series"]
            branch(k, nm(a), f"m{k}", complex(max(e["r"], 1e-4), w * e["l"]))
            out += [f"RP{k} m{k} {nm(b)} {e['rp']!r}", f"LP{k} m{k} {nm(b)} {e['lp']!r}", f"CP{k} m{k} {nm(b)} {e['cp']!r}"]
        else:
            branch(k, nm(a), nm(b), complex(1 / y_link(l, f)))
    for k, (i, s) in enumerate(net["shunts"]):
        if "plane" in s:
            y = y_shunt(s, f)
            out += [f"CS{k} {nm(i)} 0 {y.imag / w!r}", f"RS{k} {nm(i)} 0 {1 / y.real!r}"]
        else:
            branch(f"s{k}", nm(i), "0", complex(1 / y_shunt(s, f)))
    zs = np.zeros((len(nodes), len(nodes)), complex)
    for j, p in enumerate(nodes):
        path = os.path.join(folder, "net.cir")
        with open(path, "w") as o:
            o.write("* kisi pdn-net\n" + "\n".join(out) + f"\nIIN 0 {nm(p)} dc 0 ac 1\n.options klu reltol=1e-9 noopiter\n.control\n"
                    f"ac lin 1 {f!r} {f!r}\nset numdgt=12\nprint " + " ".join(f"v({nm(q)})" for q in nodes) + "\n.endc\n.end\n")
        t = subprocess.run(["ngspice", "-b", path], capture_output=True, text=True, timeout=600)
        v = [l.split("=")[1].split(",") for l in t.stdout.splitlines() if l.startswith("v(n") and "=" in l]
        if len(v) != len(nodes):
            sys.exit(f"ngspice failed:\n{t.stdout[-2000:]}\n{t.stderr[-2000:]}")
        zs[:, j] = [complex(float(x[0]), float(x[1])) for x in v]
    return zs


def board(filt, field, caps, half=10):
    """+3V3 (regulator U2, 50 mΩ + 1 µH) – filter part between the pours – +3V3A (U1, 0.1 A), GND plane below."""
    cap = lambda r, x, net, name, v: f'''(footprint "C" (layer "F.Cu") (at {x} 30) (property "Reference" "{r}") (property "Value" "1u") (property "PI_CAP" "{v}")
  (pad "1" smd rect (at -0.5 0) (size 0.5 0.6) (layers "F.Cu") (net {net} "{name}")) (pad "2" smd rect (at 0.5 0) (size 0.5 0.6) (layers "F.Cu") (net 2 "GND")))
  (via (at {x + 0.9} 30) (size 0.45) (drill 0.2) (layers "F.Cu" "B.Cu") (net 2))'''
    cs = "\n".join(cap(*c) for c in caps)
    zone = lambda n, name, l, x0, x1: f'(zone (net {n}) (net_name "{name}") (layer "{l}") (filled_polygon (layer "{l}") (pts (xy {x0} {30 - half}) (xy {x1} {30 - half}) (xy {x1} {30 + half}) (xy {x0} {30 + half}))))'
    return f'''(kicad_pcb (version 20240108) (generator "pcbnew") (general (thickness 1.6))
(layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (31 "B.Cu" signal))
(setup (stackup (layer "F.Cu" (type "copper") (thickness 0.035)) (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.3) (loss_tangent 0.02))
 (layer "In1.Cu" (type "copper") (thickness 0.035)) (layer "dielectric 2" (type "core") (thickness 1.2) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02)) (layer "B.Cu" (type "copper") (thickness 0.035))))
(net 0 "") (net 1 "+3V3") (net 2 "GND") (net 3 "+3V3A")
(footprint "U" (layer "F.Cu") (at 55 30) (property "Reference" "U1") (property "Value" "ADC") (property "PI_LOAD" "+3V3A=0.1A") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 3 "+3V3A")))
(footprint "U" (layer "F.Cu") (at 30 30) (property "Reference" "U2") (property "Value" "REG") (property "PI_REG" "+3V3@3.3V input zout=50m lout=1u") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3")))
(footprint "L" (layer "F.Cu") (at 42.5 30) (property "Reference" "{filt}") (property "Value" "x") (property "PI_REG" "+3V3 > +3V3A pass") (property "PI_SERIES" "{field}")
 (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 1 "+3V3")) (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 3 "+3V3A")))
{cs}
{zone(1, "+3V3", "F.Cu", 20, 41.5)} {zone(3, "+3V3A", "F.Cu", 43.5, 65)} {zone(2, "GND", "In1.Cu", 20, 65)})
'''


C10, C1 = "c=22u esr=20m esl=5n c@3.3V=22u", "c=10u esr=20m esl=5n c@3.3V=10u"
CASES = {
    "bead": board("FB1", "rdc=0.1 rp=900 lp=1u cp=0.5p", [], half=1.5),
    "caps": board("FB1", "z100=600 rdc=0.1 z100@0.1A=150", [("C10", 36, 1, "+3V3", C10), ("C1", 50, 3, "+3V3A", C1)]),
    "lc": board("L1", "l=5u dcr=50m", [("C10", 36, 1, "+3V3", C10), ("C1", 50, 3, "+3V3A", C1)]),
}


def rel(a, b):
    return abs(a / b - 1) if b else abs(a)


def check(name, r, ngspice, strict):
    net, bad = r["network"], []
    freq = r["freq"]
    pick = range(len(freq)) if net["n"] < 3000 else sorted({min(range(len(freq)), key=lambda i: abs(math.log(freq[i] / f))) for f in np.logspace(3.5, 8, 10)})
    node = {**dict(net["ics"]), **dict(net["regulators"])}
    # the beads' values without DC current
    free = json.loads(json.dumps(net))
    beads = {(s["lp"], s["rp"]): s["bias"]["lp_unbiased"] for s in r["series"] if s.get("bias")}
    for x in free["links"]:
        if isinstance(x[2], dict) and "series" in x[2] and x[2]["series"]["rp"] > 0:
            e = x[2]["series"]
            lp0 = beads[(e["lp"], e["rp"])]
            e["rp"], e["lp"] = e["rp"] / (e["lp"] / lp0) ** 0.222, lp0
    worst = dict.fromkeys(["Z11", "Z22", "Z21", "isolation", "isolation back", "Z22 no DC", "Z21 no DC", "isolation no DC", "Z12-Z21", "ngspice"], 0.0)
    eig, above, clamped = math.inf, 0, 0
    names = list(node)
    ports = {p["label"]: p for p in r["ports"]}
    nodes = [node[n] for n in names]
    with tempfile.TemporaryDirectory() as tmp:
        for n_f, k in enumerate(pick):
            f = freq[k]
            z, z0 = solve(net, f, nodes), solve(free, f, nodes)
            floor = math.hypot(1e-5, 2 * math.pi * f * 2.7e-12)
            worst["Z12-Z21"] = max(worst["Z12-Z21"], np.max(np.abs(z - z.T)) / np.max(np.abs(z)))
            for x in r["isolation"]:
                p, q = names.index(x["from"]), names.index(x["to"])
                pt = ports[x["to"]]
                s = z[np.ix_([p, q], [p, q])]
                eig = min(eig, np.linalg.eigvalsh((s.real + s.real.T) / 2)[0] / np.linalg.norm(s.real))
                worst["Z11"] = max(worst["Z11"], rel(x["z11"][k], abs(z[p, p])))
                worst["Z22"] = max(worst["Z22"], rel(pt["z"][k], abs(z[q, q])))
                if pt.get("z_unbiased"):
                    worst["Z22 no DC"] = max(worst["Z22 no DC"], rel(pt["z_unbiased"][k], abs(z0[q, q])))
                    worst["Z21 no DC"] = max(worst["Z21 no DC"], rel(x["z21_unbiased"][k], max(abs(z0[q, p]), floor)))
                worst["Z21"] = max(worst["Z21"], rel(x["z21"][k], max(abs(z[q, p]), floor)))
                for z_, curves, names_ in ((z, x["iso_db"], ("isolation", "isolation back")), (z0, x.get("iso_unbiased_db"), ("isolation no DC",) * 2)):
                    for a, curve, n in zip((p, q), curves or (), names_):
                        # (the curves are in single precision)
                        worst[n] = max(worst[n], abs(curve[k] - 20 * math.log10(abs(z_[a, a]) / max(abs(z_[q, p]), floor))) / 20 * math.log(10))
                above, clamped = above + (abs(z[q, p]) >= floor), clamped + (abs(z[q, p]) < floor)
            if ngspice and (n_f % 6 == 0 if net["n"] < 3000 else n_f in (2, 5, 8)):
                zs = spice(net, f, nodes, tmp)
                worst["ngspice"] = max(worst["ngspice"], np.max(np.abs(zs - z) / np.abs(z)) if net["n"] < 3000 else np.max(np.abs(zs - z)) / np.max(np.abs(z)))
    # the rows of the table (isolation; exact frequencies)
    for x in r["isolation"]:
        p, q = names.index(x["from"]), names.index(x["to"])
        for w in x["rows"] if net["n"] < 3000 else x["rows"][:4]:
            z = solve(net, w["hz"], [nodes[p], nodes[q]])
            floor = math.hypot(1e-5, 2 * math.pi * w["hz"] * 2.7e-12)
            z21 = max(abs(z[1, 0]), floor)
            worst["isolation"] = max(worst["isolation"], rel(10 ** (w["iso_db"] / 20), abs(z[0, 0]) / z21))
            worst["isolation back"] = max(worst["isolation back"], rel(10 ** (w["iso_back_db"] / 20), abs(z[1, 1]) / z21))
    print(f"{name}: {net['n']} nodes, {len(pick)} frequencies, {len(r['isolation'])} port pairs ({above} values above the floor, {clamped} at it)")
    print("   largest relative difference: " + ", ".join(f"{k} {v:.1e}" for k, v in worst.items() if v or k != "ngspice"))
    print(f"   smallest eigenvalue of Re(Z) / its norm: {eig:.1e}")
    lim = lambda k: 1e-3 if k == "ngspice" else 1e-6
    bad += [f"{name}: {k} {v:.1e}" for k, v in worst.items() if v > lim(k)]
    if eig < -1e-9:
        bad.append(f"{name}: not passive ({eig:.1e})")
    return bad


def ladder(name, r):
    """regulator ∥ C10 – series part – C1, by hand; the mounting inductance as kisi reports it."""
    lg = {c["refdes"]: c["l_gnd"] for c in r["caps"]}
    s, x, z22 = r["series"][0], r["isolation"][0], r["ports"][0]["z"]
    worst = (0.0, 0.0)
    for k, f in enumerate(r["freq"]):
        if f > 1e6:
            break
        w = 2j * math.pi * f
        c = lambda ref, cap: 0.02 + w * (5e-9 + lg[ref]) + 1 / (w * cap)
        a = 1 / (1 / (0.05 + w * 1e-6) + 1 / c("C10", 22e-6))
        b = c("C1", 10e-6)
        zs = z_bead({q: s.get(q) or 0.0 for q in ("r", "l", "rp", "lp", "cp")}, f)
        t = a + zs + b
        for kisi, hand in ((x["z11"][k], a * (zs + b) / t), (z22[k], b * (zs + a) / t), (x["z21"][k], a * b / t)):
            if kisi is x["z21"][k] and abs(hand) < math.hypot(1e-5, abs(w) * 2.7e-12) * 1.1:
                continue
            worst = max(worst, (rel(kisi, abs(hand)), f))
    print(f"   against the ladder by hand up to 1 MHz: {worst[0] * 100:.1f} % (at {worst[1] / 1e3:.0f} kHz), lowest isolation (Hz, dB amplified) {x.get('gain')}")
    return [f"{name}: ladder {worst[0]:.2f}"] if worst[0] > 0.1 else []


def closed_form(r):
    """The bead alone: −1/Y21 of the two ports is its impedance; in 50 ohm its S21 is 2·50/(2·50 + Z)."""
    net, e = r["network"], next(x[2]["series"] for x in r["network"]["links"] if isinstance(x[2], dict) and "series" in x[2])
    nodes = [net["regulators"][0][1], net["ics"][0][1]]
    worst = 0.0
    for f in (1e5, 1e6, 5e6):
        y = np.linalg.inv(solve(net, f, nodes))
        w = 2j * math.pi * f
        y[0, 0] -= 1 / (0.05 + w * 1e-6)  # the 50 ohm port in the regulator's place
        n = np.eye(2) + 50 * y
        s21 = (np.linalg.inv(n) @ (np.eye(2) - 50 * y))[1, 0]
        worst = max(worst, abs(s21 / (100 / (100 + z_bead(e, f))) - 1))
    print(f"   bead alone in 50 ohm against 2·50/(2·50 + Z), to 5 MHz: {worst * 100:.2f} % (the pours are the rest)")
    return [f"bead: closed form {worst:.3f}"] if worst > 0.05 else []


def main():
    sys.stdout.reconfigure(line_buffering=True)
    a = sys.argv[1:]
    exe, boards, ngspice, strict = a[0], [], "--ngspice" in a, "--strict" in a
    for i, x in enumerate(a):
        if x == "--board":
            boards.append({"board": a[i + 1]})
        elif x in ("--config", "--rail"):
            boards[-1][x[2:]] = a[i + 1]
    run = lambda *c: json.loads(subprocess.run([exe, "pdn-net", *c], check=True, capture_output=True, text=True).stdout)
    bad = []
    with tempfile.TemporaryDirectory() as tmp:
        for name, pcb in CASES.items():
            p = os.path.join(tmp, name + ".kicad_pcb")
            with open(p, "w") as o:
                o.write(pcb)
            r = run(p, "+3V3A")
            bad += check(name, r, ngspice, strict)
            bad += closed_form(r) if name == "bead" else ladder(name, r)
    for b in boards:
        name = f"{os.path.basename(b['board'])} {b['rail']}"
        bad += check(name, run(b["board"], b["rail"], *([b["config"]] if "config" in b else [])), ngspice, strict)
    print("OK" if not bad else "differences:\n  " + "\n  ".join(bad))
    sys.exit(1 if bad and strict else 0)


if __name__ == "__main__":
    main()
