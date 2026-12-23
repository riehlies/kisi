#!/usr/bin/env python3
"""Coupons of `kisi parasitics` against independent references (validation/parasitics.md).

Every coupon is defined here once, as rectangles in mm: this script writes the KiCad board kisi reads and, from
the same definition – not from kisi's raster –, the decks of the reference solvers, MIT FastCap 2.0 and
FastHenry 3.0.1, plus the analytic values where there are some.

  coupons.py boards [--check]                         write coupons/*.kicad_pcb (--check: fail if they differ)
  coupons.py references --fastcap EXE --fasthenry EXE [--out FILE] [--check]
                                                      run the reference solvers (references.json; --check: compare
                                                      with the stored file instead of writing it)
  coupons.py compare KISI [--update] [--strict]       kisi at every accuracy preset against the references
                                                      (results/coupons.json; --update: store the results,
                                                      --strict: fail when an error exceeds data/accuracy.json or
                                                      a value moved from the stored results)

Python 3 standard library only; FastCap and FastHenry are built by build_solvers.sh.
"""
import argparse, json, math, os, re, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
RHO = 1.72e-8          # copper resistivity (Ω·m) as kisi_pi::pi::PiParams
T_CU = 0.035           # copper thickness (mm)
PLATING = 0.025        # via plating (mm), kisi's default
PRESETS = ["fast", "standard", "fine"]

# ---- the coupons --------------------------------------------------------------------------------------------------
# conductor: (net, layer "F"/"B", x0, y0, x1, y1); a pad (REF P1, number) per conductor end as kisi's terminal.
COUPONS = {
    "air_plates": {
        "about": "two 4 × 4 mm plates over a 0.2 mm air gap: self and mutual capacitance",
        "window": [0, 0, 6, 6], "gap": 0.2, "er": 1.0,
        "plates": [("TOP", "F", 1, 1, 5, 5), ("BOT", "B", 1, 1, 5, 5)],
    },
    "fr4_plates": {
        "about": "the same plates with εr 4 between them (the laminate is the window, air around it)",
        "window": [0, 0, 6, 6], "gap": 0.2, "er": 4.0,
        "plates": [("TOP", "F", 1, 1, 5, 5), ("BOT", "B", 1, 1, 5, 5)],
    },
    "air_guard": {
        "about": "drive, guard and sense strips 0.75 × 2 mm, 0.75 mm apart, in air: a small coupling",
        "window": [0, 0, 6, 6], "gap": 0.2, "er": 1.0,
        "plates": [("DRIVE", "F", 1, 2, 1.75, 4), ("GUARD", "F", 2.5, 2, 3.25, 4), ("SENSE", "F", 4, 2, 4.75, 4)],
    },
    "fr4_guard": {
        "about": "the guard strips on a 0.2 mm FR4 slab (εr 4) of the window's size",
        "window": [0, 0, 6, 6], "gap": 0.2, "er": 4.0,
        "plates": [("DRIVE", "F", 1, 2, 1.75, 4), ("GUARD", "F", 2.5, 2, 3.25, 4), ("SENSE", "F", 4, 2, 4.75, 4)],
    },
    "plated_via": {
        "about": "a through via, drill 0.25 mm, 25 µm plating, 0.5 mm laminate, pads of 0.6 mm on both layers",
        "window": [0, 0, 2.25, 2.25], "gap": 0.5, "er": 4.0,
        "via": (1.125, 1.125, 0.6, 0.25),
    },
    "strips": {
        "about": "two parallel strips 2 × 0.5 mm, 1 mm apart, contacts over their ends, opposite currents",
        "window": [0, -0.125, 4, 3.875], "gap": 0.2, "er": 4.0,
        "strips": [("OUT", "F", 1.0, 0.875, 3.25, 1.375), ("RETURN", "F", 1.0, 1.875, 3.25, 2.375)],
    },
    "buck_loop": {
        "about": "a switching loop: 2 mm forward strip on top, 0.75 mm return strip below, two plated vias",
        "window": [0, 0, 4.25, 3.25], "gap": 0.2, "er": 4.0,
        "strips": [("FORWARD", "F", 1.0, 0.75, 3.25, 1.25), ("PGND", "B", 1.0, 1.75, 3.25, 2.5)],
        "loop_vias": [(1.125, 2.125), (3.125, 2.125)], "via_size": 0.25, "via_drill": 0.2,
    },
}

# What kisi runs per coupon and how its result maps to the reference quantities.
KISI = {
    "air_plates": ["--stage", "es", "--pad", "P1.1", "--pad", "P1.2"],
    "fr4_plates": ["--stage", "es", "--pad", "P1.1", "--pad", "P1.2"],
    "air_guard": ["--stage", "es", "--pad", "P1.1", "--pad", "P1.2", "--pad", "P1.3"],
    "fr4_guard": ["--stage", "es", "--pad", "P1.1", "--pad", "P1.2", "--pad", "P1.3"],
    # the barrel alone: centre contacts (by default the pads' spreading into the annulus adds about 10 %)
    "plated_via": ["--stage", "ms", "--port", "P1.1,P1.2", "--port-contact", "point", "--via-contact", "centre"],
    "strips": ["--stage", "mqs", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3", "--frequencies", "0,1e6,1e7,1e8"],
    "buck_loop": ["--stage", "mqs", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3", "--frequencies", "0,1e6,1e7,1e8"],
}
FREQS = [1e3, 1e6, 1e7, 1e8]   # the references' sweep; kisi's 0 Hz is compared with 1 kHz (DC within 1e-5)


# ---- KiCad boards -------------------------------------------------------------------------------------------------
def board(name):
    c = COUPONS[name]
    out = ['(kicad_pcb (version 20241229) (generator "kisi coupons.py")',
           ' (layers (0 "F.Cu" signal) (2 "B.Cu" signal))',
           f' (setup (stackup (layer "F.Cu" (type "copper") (thickness {T_CU}))',
           f'  (layer "dielectric 1" (type "core") (thickness {c["gap"]}) (material "{"Air" if c["er"] == 1 else "FR4"}")'
           f' (epsilon_r {c["er"]:g}) (loss_tangent 0))',
           f'  (layer "B.Cu" (type "copper") (thickness {T_CU}))))']
    x0, y0, x1, y1 = c["window"]
    out.append(f' (gr_rect (start {x0:g} {y0:g}) (end {x1:g} {y1:g}) (stroke (width 0.05) (type default)) (fill none)'
               ' (layer "Edge.Cuts"))')
    nets = [p[0] for p in c.get("plates", []) + c.get("strips", [])] or ["THRU"]
    out.append(' (net 0 "")' + "".join(f' (net {i} "{n}")' for i, n in enumerate(nets, 1)))
    pads, zones, extra = [], [], []
    num = lambda v: f"{v:g}"
    if "plates" in c:   # one pad per conductor, the conductor's full size
        for i, (net, layer, a, b, cc, d) in enumerate(c["plates"], 1):
            pads.append(f'  (pad "{i}" smd rect (at {num((a + cc) / 2)} {num((b + d) / 2)}) (size {num(cc - a)} {num(d - b)})'
                        f' (layers "{layer}.Cu") (net {i} "{net}"))')
    if "strips" in c:   # a zone per strip, contact pads 0.25 mm long over its ends
        for i, (net, layer, a, b, cc, d) in enumerate(c["strips"], 1):
            yc, w = (b + d) / 2, d - b
            zones.append(f' (zone (net {i}) (net_name "{net}") (layer "{layer}.Cu")\n  (filled_polygon (layer "{layer}.Cu")'
                         f' (pts (xy {num(a)} {num(b)}) (xy {num(cc)} {num(b)}) (xy {num(cc)} {num(d)}) (xy {num(a)} {num(d)}))))')
            if "loop_vias" in c and layer == "B":
                for k, (vx, vy) in enumerate(c["loop_vias"]):
                    pads.append(f'  (pad "{2 * i - 1 + k}" thru_hole circle (at {num(vx)} {num(vy)}) (size {num(c["via_size"])}'
                                f' {num(c["via_size"])}) (drill {num(c["via_drill"])}) (layers "*.Cu") (net {i} "{net}"))')
            else:
                for k, x in enumerate((a + 0.125, cc - 0.125)):
                    pads.append(f'  (pad "{2 * i - 1 + k}" smd rect (at {num(x)} {num(yc)}) (size 0.25 {num(w)})'
                                f' (layers "{layer}.Cu") (net {i} "{net}"))')
    if "via" in c:
        x, y, size, drill = c["via"]
        for i, layer in ((1, "F"), (2, "B")):
            pads.append(f'  (pad "{i}" smd circle (at {num(x)} {num(y)}) (size {num(size)} {num(size)}) (layers "{layer}.Cu")'
                        ' (net 1 "THRU"))')
        extra.append(f' (via (at {num(x)} {num(y)}) (size {num(size)}) (drill {num(drill)}) (layers "F.Cu" "B.Cu") (net 1))')
    out.append(' (footprint "coupon" (layer "F.Cu") (at 0 0) (property "Reference" "P1")')
    out.append("\n".join(pads) + ")")
    out += zones + extra
    return "\n".join(out) + ")\n"


def boards(check):
    bad = []
    for name in COUPONS:
        path = os.path.join(HERE, "coupons", f"{name}.kicad_pcb")
        text = board(name)
        if check:
            if not os.path.exists(path) or open(path, encoding="utf-8").read() != text:
                bad.append(path)
        else:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            open(path, "w", encoding="utf-8", newline="\n").write(text)
    for b in bad:
        print("differs from coupons.py:", os.path.relpath(b, ROOT))
    return 1 if bad else 0


# ---- FastCap 2.0 --------------------------------------------------------------------------------------------------
def z_of(layer, gap):
    """Bottom and top of a copper layer (mm, z up from the board's bottom face is not needed: top copper at 0)."""
    return (0.0, T_CU) if layer == "F" else (T_CU + gap, 2 * T_CU + gap)


def quad(f, cond, pts):
    f.write(f"Q {cond} " + " ".join(f"{v * 1e-3:.12e}" for p in pts for v in p) + "\n")


def graded(lo, hi, pitch, marks=()):
    """Panel boundaries from lo to hi: at most `pitch`, refined geometrically (× 1.6) down to pitch / 8 towards lo,
    hi and every mark between them (the edges of conductors, where the charge density is singular)."""
    if pitch >= hi - lo:
        return [lo, hi]
    cuts = sorted({lo, hi, *[m for m in marks if lo < m < hi]})
    out = [lo]
    for a, b in zip(cuts, cuts[1:]):
        sizes, h, total = [], pitch / 8, 0.0
        while h < pitch and 2 * (total + h) <= b - a:
            sizes.append(h)
            total += h
            h *= 1.6
        n = max(1, math.ceil((b - a - 2 * total) / pitch - 1e-9))
        x = a
        for step in sizes + [(b - a - 2 * total) / n] * n + sizes[::-1]:
            x += step
            out.append(x)
        out[-1] = b
    return out


def face_panels(f, cond, axis, level, lo, hi, pitch, skip=None, marks=((), ())):
    """Panels of an axis-normal rectangle [lo, hi] (the other two axes, in order) at a fixed coordinate, graded
    towards its edges and `marks` (per axis); `pitch` one number or one per axis."""
    u, v = [a for a in range(3) if a != axis]
    pu, pv = pitch if isinstance(pitch, tuple) else (pitch, pitch)
    us, vs = graded(lo[0], hi[0], pu, marks[0]), graded(lo[1], hi[1], pv, marks[1])
    for a0, a1 in zip(us, us[1:]):
        for b0, b1 in zip(vs, vs[1:]):
            if skip and skip((a0 + a1) / 2, (b0 + b1) / 2):
                continue
            pts = []
            for a, b in ((a0, b0), (a1, b0), (a1, b1), (a0, b1)):
                p = [0.0] * 3
                p[axis], p[u], p[v] = level, a, b
                pts.append(p)
            quad(f, cond, pts)


def fastcap_deck(d, c, pitch):
    """The list file: conductor faces in air and in the laminate, the laminate slab's faces as interfaces."""
    gap, er = c["gap"], c["er"]
    x0, y0, x1, y1 = c["window"]
    lam = (T_CU, T_CU + gap)   # the laminate between the copper layers
    air = open(os.path.join(d, "cond_air.qui"), "w")
    die = open(os.path.join(d, "cond_lam.qui"), "w")
    air.write("0 conductor faces in air\n")
    die.write("0 conductor faces on the laminate\n")
    for i, (_, layer, a, b, cc, dd) in enumerate(c["plates"], 1):
        z0, z1 = z_of(layer, gap)
        on_lam = er != 1.0
        for axis, level in ((2, z0), (2, z1)):
            touching = on_lam and (level == lam[0] or level == lam[1])
            face_panels(die if touching else air, i, axis, level, (a, b), (cc, dd), pitch)
        for level in (a, cc):   # the copper's edges: one panel through the thickness
            face_panels(air, i, 0, level, (b, z0), (dd, z1), (pitch, T_CU))
        for level in (b, dd):
            face_panels(air, i, 1, level, (a, z0), (cc, z1), (pitch, T_CU))
    air.close(), die.close()
    lines = ["* kisi coupon", "C cond_air.qui 1.0 0 0 0 +" if er != 1.0 else "C cond_air.qui 1.0 0 0 0"]
    if er != 1.0:
        lines.append(f"C cond_lam.qui {er} 0 0 0")
        with open(os.path.join(d, "slab.qui"), "w") as f:
            f.write("0 laminate faces not covered by copper\n")
            for level, layer in ((lam[0], "F"), (lam[1], "B")):
                rects = [p[2:] for p in c["plates"] if p[1] == layer]
                covered = lambda x, y, r=rects: any(a < x < cc and b < y < dd for a, b, cc, dd in r)
                edges = ([v for r in rects for v in (r[0], r[2])], [v for r in rects for v in (r[1], r[3])])
                face_panels(f, 1, 2, level, (x0, y0), (x1, y1), pitch, covered, edges)
            for level in (x0, x1):
                face_panels(f, 1, 0, level, (y0, lam[0]), (y1, lam[1]), pitch)
            for level in (y0, y1):
                face_panels(f, 1, 1, level, (x0, lam[0]), (x1, lam[1]), pitch)
        cx, cy, cz = (x0 + x1) / 2e3, (y0 + y1) / 2e3, (lam[0] + lam[1]) / 2e3
        lines.append(f"D slab.qui 1.0 {er} 0 0 0 {cx:.9e} {cy:.9e} {cz:.9e} -")
    open(os.path.join(d, "coupon.lst"), "w").write("\n".join(lines) + "\n")
    return len(c["plates"])


def fastcap_matrix(exe, d, n):
    proc = subprocess.run([exe, "-lcoupon.lst", "-t0.0001", "-o4"], cwd=d, text=True, capture_output=True)
    m = re.search(r"CAPACITANCE MATRIX, (femtofarads|picofarads|nanofarads)", proc.stdout)
    if not m:
        raise RuntimeError("FastCap: " + (proc.stderr or proc.stdout)[-2000:])
    scale = {"femtofarads": 1e-15, "picofarads": 1e-12, "nanofarads": 1e-9}[m[1]]
    rows = [[float(v) * scale for v in line.split()[2:]] for line in proc.stdout[m.end():].splitlines()
            if re.match(r"^\s*\d+%GROUP\d+\s+\d+\s+", line)]
    if len(rows) != n or any(len(r) != n for r in rows):
        raise RuntimeError(f"FastCap: incomplete {n} × {n} matrix")
    panels = re.search(r"Total number of panels:\s*(\d+)", proc.stdout)
    return rows, int(panels[1]) if panels else None


# ---- FastHenry 3.0.1 ----------------------------------------------------------------------------------------------
def fasthenry_deck(c, nw, nh):
    """Strips between the pad centres as segments (graded filaments rw = rh = 2), vias as square bars of the
    plated annulus' area; ports as kisi's: P1.1→P1.2, P1.4→P1.3."""
    gap = c["gap"]
    lines = [f"* kisi coupon, {nw} x {nh} filaments", ".units mm", f".default sigma={1e-3 / RHO:.16g}"]
    seg = lambda n0, n1, w, h: f"{n0} {n1} w={w:.9g} h={h:.9g} nwinc={nw} nhinc={nh} rw=2 rh=2"
    ends = {}
    for k, (net, layer, a, b, cc, d) in enumerate(c["strips"], 1):
        z = sum(z_of(layer, gap)) / 2
        y, w = (b + d) / 2, d - b
        xs = [a + 0.125 + i * 0.25 for i in range(round((cc - a - 0.25) / 0.25) + 1)]
        for i, x in enumerate(xs):
            lines.append(f"N{k}_{i} x={x:.9g} y={y:.9g} z={z:.9g}")
        for i in range(len(xs) - 1):
            lines.append(f"E{k}_{i} " + seg(f"N{k}_{i}", f"N{k}_{i + 1}", w, T_CU))
        ends[k] = (f"N{k}_0", f"N{k}_{len(xs) - 1}", xs)
    if "loop_vias" in c:   # the return strip's ends are the vias' bottoms; the ports at the vias' tops
        side = math.sqrt(math.pi * PLATING * (c["via_drill"] + PLATING))
        z_top, z_bot = sum(z_of("F", gap)) / 2, sum(z_of("B", gap)) / 2
        for k, (vx, vy) in enumerate(c["loop_vias"]):
            i = min(range(len(ends[2][2])), key=lambda i: abs(ends[2][2][i] - vx))
            lines.append(f"NV{k} x={vx:.9g} y={vy:.9g} z={z_top:.9g}")
            lines.append(f"EV{k} NV{k} N2_{i} w={side:.9g} h={side:.9g} nwinc=3 nhinc=3")
        ports = [(ends[1][0], ends[1][1]), ("NV1", "NV0")]
    else:
        ports = [(ends[1][0], ends[1][1]), (ends[2][1], ends[2][0])]
    lines += [f".external {a} {b}" for a, b in ports]
    lines += [".freq fmin=1e3 fmax=1e8 ndec=1", ".end"]
    return "\n".join(lines) + "\n"


def fasthenry_matrix(exe, d, deck):
    open(os.path.join(d, "coupon.inp"), "w").write(deck)
    proc = subprocess.run([exe, "coupon.inp", "-s", "ludecomp", "-m", "direct"], cwd=d, text=True,
                          capture_output=True)
    # FastHenry's main() returns no value, so its exit status depends on the compiler: only a signal (negative) or
    # missing output is a failure; an incomplete sweep is caught below
    if proc.returncode < 0 or not os.path.exists(os.path.join(d, "Zc.mat")):
        raise RuntimeError(f"FastHenry (exit status {proc.returncode}): " + (proc.stdout + proc.stderr)[-2000:])
    out = {}
    for part in open(os.path.join(d, "Zc.mat")).read().split("Impedance matrix for frequency = ")[1:]:
        head, *rows = part.splitlines()
        f = float(head.split()[0])
        z = [[float(v.replace("j", "")) for v in r.split()] for r in rows[:2]]
        out[f"{f:g}"] = [[r[i:i + 2] for i in range(0, 4, 2)] for r in z]
    if any(f"{f:g}" not in out for f in FREQS):
        raise RuntimeError(f"FastHenry: incomplete sweep {list(out)}")
    return {f"{f:g}": out[f"{f:g}"] for f in FREQS}


# ---- analytic -----------------------------------------------------------------------------------------------------
def analytic():
    c = COUPONS["plated_via"]
    _, _, _, drill = c["via"]
    length = c["gap"] + T_CU      # between the copper mid-planes
    area = math.pi * PLATING * (drill + PLATING)
    strip = COUPONS["strips"]["strips"][0]
    return {
        "plated_via": {"r_barrel_ohm": RHO * length * 1e-3 / (area * 1e-6),
                       "about": "ρ l / A of the plated annulus between the copper mid-planes"},
        "strips": {"r_dc_ohm": RHO * 2e-3 / ((strip[5] - strip[3]) * 1e-3 * T_CU * 1e-3),
                   "about": "ρ l / A between the contact centres, 2 mm"},
        "fr4_plates": {"c12_f": -8.8541878128e-12 * 4.0 * 16e-6 / 0.2e-3,
                       "about": "−ε A / d without fringing (the parallel-plate formula)"},
    }


# ---- references ---------------------------------------------------------------------------------------------------
CAP_PITCH = [0.5, 0.25, 0.125, 0.0625]
HENRY_FIL = [(11, 7), (17, 9)]


def references(fastcap, fasthenry):
    ref = {"about": "Reference matrices of the coupons (coupons.py references); capacitance in F, impedance "
                    "[re, im] in Ω per frequency; each solver at several discretisations, the last the finest "
                    "(coupons.py compare extrapolates the capacitances from the last three).",
           "fastcap": {"solver": "MIT FastCap 2.0 (ediloren/FastCap2, build_solvers.sh), open space, graded panels, expansion order 4, GCR tolerance 1e-4",
                       "pitch_mm": CAP_PITCH, "coupons": {}},
           "fasthenry": {"solver": "FastHenry 3.0.1 (ediloren/FastHenry2, build_solvers.sh), direct LU, graded "
                                   "filaments rw = rh = 2", "filaments": [list(x) for x in HENRY_FIL],
                         "frequencies_hz": FREQS, "coupons": {}},
           "analytic": analytic()}
    with tempfile.TemporaryDirectory(prefix="kisi-coupons-") as d:
        for name, c in COUPONS.items():
            if "plates" in c:
                runs = []
                for p in CAP_PITCH:
                    n = fastcap_deck(d, c, p)
                    m, panels = fastcap_matrix(fastcap, d, n)
                    runs.append({"pitch_mm": p, "panels": panels, "c_maxwell_f": m})
                    print(f"{name} FastCap {p} mm: {panels} panels", file=sys.stderr)
                ref["fastcap"]["coupons"][name] = runs
            if "strips" in c:
                runs = []
                for nw, nh in HENRY_FIL:
                    runs.append({"filaments": [nw, nh], "z_ohm": fasthenry_matrix(fasthenry, d, fasthenry_deck(c, nw, nh))})
                    print(f"{name} FastHenry {nw}x{nh}", file=sys.stderr)
                ref["fasthenry"]["coupons"][name] = runs
    return ref


# ---- kisi against the references ----------------------------------------------------------------------------------
def rel(a, b):
    return (a - b) / abs(b) * 100.0


def guard_couplings(c):
    """Drive–sense coupling with the guard grounded (C13) and with it floating (zero charge eliminated)."""
    grounded = -c[0][2]
    floating = -(c[0][2] - c[0][1] * c[1][2] / c[1][1])
    return grounded, floating


def quantities(name, out):
    """The compared quantities of a kisi result or a reference: {key: value}."""
    if name.endswith("plates"):
        c = out
        return {"C11": c[0][0], "C12": -c[0][1]}
    if name.endswith("guard"):
        g, f = guard_couplings(out)
        return {"C11": out[0][0], "C13 guard grounded": g, "C13 guard floating": f}
    raise KeyError(name)


def loop(z, ports_sum):
    """Loop R and L at one frequency from a 2-port matrix of [re, im]: both ports (sum of all entries) or port 1."""
    if ports_sum:
        re_ = sum(z[i][j][0] for i in range(2) for j in range(2))
        im = sum(z[i][j][1] for i in range(2) for j in range(2))
    else:
        re_, im = z[0][0]
    return re_, im


def mqs_quantities(name, z_by_f):
    q = {}
    for f in FREQS:
        z = z_by_f[f"{f:g}"]
        r, x = loop(z, name == "buck_loop")
        w = 2 * math.pi * f
        lab = f"{f:.0e}".replace("e+0", "e")
        if name == "buck_loop":
            q[f"R loop {lab}"], q[f"L loop {lab}"] = r, x / w
        else:
            q[f"R11 {lab}"], q[f"L11 {lab}"] = r, x / w
            q[f"L12 {lab}"] = z[0][1][1] / w
    return q


def run_kisi(kisi, name, preset):
    c = COUPONS[name]
    args = [kisi, "parasitics", os.path.join(HERE, "coupons", f"{name}.kicad_pcb"),
            "--bounds", ",".join(f"{v:g}" for v in c["window"]), "--accuracy", preset, *KISI[name]]
    proc = subprocess.run(args, capture_output=True, text=True)
    out = json.loads(proc.stdout)
    if "error" in out:
        raise RuntimeError(f"{name} {preset}: {out['error']}")
    return out


def kisi_quantities(name, out):
    if "c_maxwell_f" in out:
        return quantities(name, out["c_maxwell_f"])
    if name == "plated_via":
        return {"R barrel": out["r_dc_ohm"][0][0]}
    fs = out["frequencies_hz"]
    z = {f"{(FREQS[0] if f == 0 else f):g}": m for f, m in zip(fs, out["z_rl_ohm"])}
    # 0 Hz has no reactance: L from the 1 MHz sample's low end is not DC; take kisi's DC R and its 1e6 L
    q = {}
    for f in FREQS:
        zz = z[f"{f:g}"]
        r, x = loop(zz, name == "buck_loop")
        lab = f"{f:.0e}".replace("e+0", "e")
        if name == "buck_loop":
            q[f"R loop {lab}"] = r
            if f > FREQS[0]:
                q[f"L loop {lab}"] = x / (2 * math.pi * f)
        else:
            q[f"R11 {lab}"] = r
            if f > FREQS[0]:
                q[f"L11 {lab}"] = x / (2 * math.pi * f)
                q[f"L12 {lab}"] = zz[0][1][1] / (2 * math.pi * f)
    return q


def reference_quantities(ref):
    """{coupon: {quantity: (value, spread %)}}: the finest reference and its change from the one before."""
    out = {}
    for name, runs in ref["fastcap"]["coupons"].items():
        # panel halvings: Richardson-extrapolated from the last three where they converge geometrically, the
        # extrapolation's step as the reference's own uncertainty
        q = [quantities(name, r["c_maxwell_f"]) for r in runs[-3:]]
        out[name] = {}
        for k in q[-1]:
            a, b, c = (x[k] for x in q)
            ratio = (c - b) / (b - a) if b != a else 0.0
            limit = c + (c - b) * ratio / (1 - ratio) if 0 < ratio < 0.9 else c
            out[name][k] = (limit, max(abs(rel(limit, c)), abs(rel(b, c)) if ratio >= 0.9 or ratio <= 0 else 0.0))
    for name, runs in ref["fasthenry"]["coupons"].items():
        fine, prev = (mqs_quantities(name, r["z_ohm"]) for r in (runs[-1], runs[-2]))
        out[name] = {k: (v, abs(rel(prev[k], v))) for k, v in fine.items() if not k.startswith("L") or "1e3" not in k}
    a = ref["analytic"]
    out["plated_via"] = {"R barrel": (a["plated_via"]["r_barrel_ohm"], 0.0)}
    out["strips"]["R11 1e3"] = (a["strips"]["r_dc_ohm"], 0.0)
    out["fr4_plates"]["C12 (εA/d)"] = (-a["fr4_plates"]["c12_f"], 0.0)
    return out


def kind(q):
    """The accuracy.json quantity a row is judged by."""
    if q.startswith("C"):
        return "c_small_coupling_pct" if "C13" in q else "c_pct"
    if q.startswith("L"):
        return "l_pct"
    return "r_dc_pct" if q.endswith("1e3") or q == "R barrel" else "r_ac"


def compare(kisi, update, strict):
    ref = json.load(open(os.path.join(HERE, "references.json"), encoding="utf-8"))
    refq = reference_quantities(ref)
    acc = json.load(open(os.path.join(ROOT, "data", "accuracy.json"), encoding="utf-8"))["parasitics"]
    rows, results, problems = [], {}, []
    for name in COUPONS:
        for preset in PRESETS:
            out = run_kisi(kisi, name, preset)
            q = kisi_quantities(name, out)
            if name == "fr4_plates":
                q["C12 (εA/d)"] = q["C12"]
            resolved = out.get("accuracy", {}).get("r_ac", {}).get("resolved_to_hz")
            res = {}
            for k, (rv, spread) in refq[name].items():
                if k not in q:
                    continue
                err = rel(q[k], rv)
                res[k] = {"kisi": q[k], "ref": rv, "err_pct": round(err, 3), "ref_spread_pct": round(spread, 3)}
                kd = kind(k)
                f = float(k.split()[-1]) if k.split()[-1][0].isdigit() else 0.0
                if kd == "r_ac" and resolved and f > resolved:
                    res[k]["unresolved"] = True
                elif "(εA/d)" not in k:
                    lim = acc["r_ac_resolved_pct" if kd == "r_ac" else kd][preset]
                    if abs(err) > lim + spread:
                        problems.append(f"{name} {preset} {k}: {err:+.1f} % (accuracy.json {lim} %)")
                rows.append((name, preset, k, q[k], rv, err, spread, res[k].get("unresolved", False)))
            results.setdefault(name, {})[preset] = {"model": {k: out["model"].get(k) for k in (
                "cell_mm", "copper_cells") if k in out["model"]}, "quantities": res,
                "r_ac_resolved_to_hz": resolved}
    print(f"{'coupon':11} {'preset':8} {'quantity':22} {'kisi':>12} {'reference':>12} {'error':>8} {'ref Δ':>6}")
    for name, preset, k, a, b, e, s, u in rows:
        print(f"{name:11} {preset:8} {k:22} {a:12.5g} {b:12.5g} {e:+7.2f}% {s:5.2f}%" + ("  (above resolved f)" if u else ""))
    path = os.path.join(HERE, "results", "coupons.json")
    if update:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        open(path, "w", encoding="utf-8", newline="\n").write(json.dumps(results, indent=1, ensure_ascii=False) + "\n")
        print("stored", os.path.relpath(path, ROOT))
    elif os.path.exists(path):
        stored = json.load(open(path, encoding="utf-8"))
        for name, by in results.items():
            for preset, r in by.items():
                for k, v in r["quantities"].items():
                    s = stored.get(name, {}).get(preset, {}).get("quantities", {}).get(k)
                    if s is None or abs(rel(v["kisi"], s["kisi"])) > 1e-4:
                        problems.append(f"{name} {preset} {k}: {v['kisi']:.6g} (stored {s and s['kisi']}) – "
                                        "rerun with --update if intended")
    for p in problems:
        print("PROBLEM:", p)
    return 1 if strict and problems else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("boards")
    b.add_argument("--check", action="store_true")
    r = sub.add_parser("references")
    r.add_argument("--fastcap", required=True)
    r.add_argument("--fasthenry", required=True)
    r.add_argument("--out", default=os.path.join(HERE, "references.json"))
    r.add_argument("--check", action="store_true")
    c = sub.add_parser("compare")
    c.add_argument("kisi")
    c.add_argument("--update", action="store_true")
    c.add_argument("--strict", action="store_true")
    a = ap.parse_args()
    if a.cmd == "boards":
        return boards(a.check)
    if a.cmd == "compare":
        return compare(os.path.abspath(a.kisi), a.update, a.strict)
    ref = references(os.path.abspath(a.fastcap), os.path.abspath(a.fasthenry))
    if a.check:
        stored = json.load(open(a.out, encoding="utf-8"))
        bad = []

        def walk(x, y, path):
            if isinstance(x, dict):
                for k in x:
                    walk(x[k], y.get(k) if isinstance(y, dict) else None, f"{path}.{k}")
            elif isinstance(x, list):
                for i, v in enumerate(x):
                    walk(v, y[i] if isinstance(y, list) and i < len(y) else None, f"{path}[{i}]")
            elif isinstance(x, float):
                if not isinstance(y, (int, float)) or abs(x - y) > 1e-6 * max(abs(x), 1e-30):
                    bad.append(f"{path}: {x} (stored {y})")
        walk(ref, stored, "$")
        for p in bad[:20]:
            print("PROBLEM:", p)
        print(f"references: {'identical to the stored file' if not bad else f'{len(bad)} value(s) differ'}")
        return 1 if bad else 0
    open(a.out, "w", encoding="utf-8", newline="\n").write(json.dumps(ref, indent=1, ensure_ascii=False) + "\n")
    print("wrote", os.path.relpath(a.out, ROOT))
    return 0


if __name__ == "__main__":
    sys.exit(main())
