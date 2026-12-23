"""Reference decks of a board window from the independent raster (kicad_window.Raster): MIT FastCap 2.0 (the
conductors' surfaces and the dielectric interfaces) and FastHenry 3.0.1 (the copper of the port islands as a mesh
of segments, vias as rings of segments). Used by validation/parasitics/windows.py.

Simplifications (validation/parasitics.md, board windows):
* copper is the window's raster (cell centres inside the copper), barrels are solid cylinders of the drill (FastCap)
  or rings of plated segments (FastHenry), every drill a hole in the sheets;
* the dielectrics are kisi's: the stackup's laminates and solder masks only inside the window, air around it; the
  masks are slabs above and below the outer copper, the copper layers' gaps filled with the material above them
  (the mask on the outer layers); permittivities within 1 % of each other are merged into one interface-free slab;
* FastHenry: one filament per segment through the copper (the comparison is at DC and low frequency), port current
  through the pad (its cells joined as one node).
"""
import math, os, re, subprocess

import numpy as np
from scipy import ndimage

AIR = 1.0


# ---- the layered structure ----------------------------------------------------------------------------------------
def slabs(board):
    """Slabs from the bottom up: dict(z0, z1, er, layer (copper index or None), below/above copper index for the
    dielectric between two copper layers)."""
    cu, di, mask = board.copper, board.dielectrics, board.mask
    n = len(cu)
    out = []
    z = 0.0
    def add(t, er, layer=None, between=None):
        nonlocal z
        out.append({"z0": z, "z1": z + t, "er": er, "layer": layer, "between": between})
        z += t
    if "bottom" in mask:
        add(mask["bottom"]["thickness"], mask["bottom"]["epsilon_r"])
    for l in range(n - 1, -1, -1):
        if l == n - 1:
            er = mask["bottom"]["epsilon_r"] if "bottom" in mask else AIR
        elif l == 0:
            er = mask["top"]["epsilon_r"] if "top" in mask else AIR
        else:
            er = di[l - 1]["epsilon_r"]
        add(cu[l]["thickness"], er, layer=l)
        if l > 0:
            add(di[l - 1]["thickness"], di[l - 1]["epsilon_r"], between=(l - 1, l))
    if "top" in mask:
        add(mask["top"]["thickness"], mask["top"]["epsilon_r"])
    # merge permittivities within 1 %
    ers = []
    for s in out:
        for e in ers:
            if abs(s["er"] - e) / e < 0.01:
                s["er"] = e
                break
        else:
            ers.append(s["er"])
    return out


def occupancy(r, sl):
    """Island id per cell in every slab (barrels as solid drill cylinders)."""
    occ = []
    drills = [(b, r.barrel_cells(b), isl) for b, isl in zip(r.barrels, r.barrel_island) if isl]
    for s in sl:
        o = np.zeros((r.nx, r.ny), dtype=np.int32)
        if s["layer"] is not None:
            o[:] = r.island[s["layer"]]
            for b, m, isl in drills:
                if b[3] <= s["layer"] <= b[4]:
                    o[m] = isl
        elif s["between"] is not None:
            a, c = s["between"]
            for b, m, isl in drills:
                if b[3] <= a and b[4] >= c:
                    o[m] = isl
        occ.append(o)
    return occ


# ---- panel merging ------------------------------------------------------------------------------------------------
def merge_blocks(kind, grade=1.0, smax=16):
    """Square blocks (i, j, size) covering the cells with kind > 0, uniform in kind, graded towards changes of
    kind (a block of s cells keeps at least grade × s cells from the nearest other kind)."""
    nx, ny = kind.shape
    # distance (cells) from each cell to the nearest cell of another kind (borders of the map do not count)
    change = np.zeros_like(kind, dtype=bool)
    change[1:, :] |= kind[1:, :] != kind[:-1, :]
    change[:-1, :] |= kind[1:, :] != kind[:-1, :]
    change[:, 1:] |= kind[:, 1:] != kind[:, :-1]
    change[:, :-1] |= kind[:, 1:] != kind[:, :-1]
    dist = ndimage.distance_transform_edt(~change) if change.any() else np.full(kind.shape, 1e9)
    used = kind <= 0
    out = []
    s = smax
    while s >= 1:
        if s == 1:
            ii, jj = np.nonzero(~used)
            out += [(int(i), int(j), 1) for i, j in zip(ii, jj)]
            break
        mx, my = nx // s, ny // s
        if mx and my:
            k = kind[:mx * s, :my * s].reshape(mx, s, my, s)
            u = used[:mx * s, :my * s].reshape(mx, s, my, s)
            d = dist[:mx * s, :my * s].reshape(mx, s, my, s)
            ok = (k.max(axis=(1, 3)) == k.min(axis=(1, 3))) & (~u.any(axis=(1, 3))) & (d.min(axis=(1, 3)) >= grade * s)
            for bi, bj in zip(*np.nonzero(ok)):
                out.append((int(bi * s), int(bj * s), s))
                used[bi * s:(bi + 1) * s, bj * s:(bj + 1) * s] = True
        s //= 2
    return out


def graded_cuts(lo, hi, first, largest):
    """Cuts from lo to hi: `first` at both ends, growing by 2 up to `largest`."""
    if hi - lo <= 2 * first:
        return [lo, hi]
    sizes, t, total = [], first, 0.0
    while 2 * (total + t) <= hi - lo and t < largest:
        sizes.append(t)
        total += t
        t *= 2
    mid = hi - lo - 2 * total
    n = max(1, math.ceil(mid / largest - 1e-9)) if mid > 1e-12 else 0
    steps = sizes + ([mid / n] * n if n else []) + sizes[::-1]
    out, x = [lo], lo
    for st in steps:
        x += st
        out.append(x)
    out[-1] = hi
    return out


def runs(kinds, smax):
    """Graded runs (start, length, kind) of equal kinds > 0 along a line."""
    out = []
    n, a = len(kinds), 0
    while a < n:
        b = a
        while b < n and kinds[b] == kinds[a]:
            b += 1
        if kinds[a] > 0:
            L = b - a
            cuts = graded_cuts(0, L, 1, smax)
            cuts = sorted({int(round(c)) for c in cuts})
            for c0, c1 in zip(cuts, cuts[1:]):
                if c1 > c0:
                    out.append((a + c0, c1 - c0, kinds[a]))
        a = b
    return out


# ---- FastCap ------------------------------------------------------------------------------------------------------
class Panels:
    def __init__(self):
        self.cond = {}     # er -> list of (island, quad)
        self.iface = []    # (er_out, er_in, quads, ref point (on the inner side))

    def c(self, er, isl, quad):
        self.cond.setdefault(er, []).append((isl, quad))


def fastcap_deck(r, board, d, smax_mm=0.1, grade=0.5, zfirst=None):
    """Write the FastCap list file `window.lst` (+ .qui files) into d; returns (conductor names, panel count, depth).

    FastCap 2.0 puts a panel into the cube of its centroid and expands its charge there: a panel larger than the
    finest cube gives wrong couplings (two 4 mm plates 0.2 mm apart with panels up to 0.4 mm: −62 % at the
    automatic six levels, −1.3 % at four, exact at three). Panels are therefore at most `smax_mm`, and `depth`
    is the deepest partition whose cubes are not smaller than that."""
    h = r.h
    x0, y0 = r.bounds[:2]
    sl = slabs(board)
    occ = occupancy(r, sl)
    smax = max(1, int(2 ** math.floor(math.log2(max(1, smax_mm / h)))))
    zfirst = zfirst or h
    P = Panels()
    X = lambda i: x0 + i * h
    Y = lambda j: y0 + j * h
    # media: encode kinds as integers; conductor kinds: 1 + isl * 64 + medium index
    ers = sorted({s["er"] for s in sl} | {AIR})
    mi = {e: k for k, e in enumerate(ers)}
    # horizontal planes: below slab 0, between slabs, above the last
    for k in range(len(sl) + 1):
        z = sl[k]["z0"] if k < len(sl) else sl[-1]["z1"]
        A = occ[k] if k < len(sl) else np.zeros_like(occ[0])          # above
        B = occ[k - 1] if k > 0 else np.zeros_like(occ[0])            # below
        eA = sl[k]["er"] if k < len(sl) else AIR
        eB = sl[k - 1]["er"] if k > 0 else AIR
        kind = np.zeros(A.shape, dtype=np.int64)
        ca = (A > 0) & (B != A)
        cb = (B > 0) & (A != B) & (A == 0)
        kind[ca & (B == 0)] = 1 + A[ca & (B == 0)].astype(np.int64) * 64 + mi[eB]          # A's bottom face in eB
        kind[cb] = 1 + B[cb].astype(np.int64) * 64 + mi[eA]                                 # B's top face in eA
        both = (A > 0) & (B > 0) & (A != B)
        kind[both] = 1 + A[both].astype(np.int64) * 64 + mi[eB]      # touching different islands: A's face only
        if eA != eB:
            kind[(A == 0) & (B == 0)] = -2   # interface, merged separately
        blocks = merge_blocks(np.where(kind > 0, kind, 0), grade, smax)
        for i, j, s in blocks:
            kd = int(kind[i, j])
            isl, m = (kd - 1) // 64, (kd - 1) % 64
            P.c(ers[m], isl, [(X(i), Y(j), z), (X(i + s), Y(j), z), (X(i + s), Y(j + s), z), (X(i), Y(j + s), z)])
        if eA != eB:
            iface = (kind == -2).astype(np.int64)
            quads = [[(X(i), Y(j), z), (X(i + s), Y(j), z), (X(i + s), Y(j + s), z), (X(i), Y(j + s), z)]
                     for i, j, s in merge_blocks(iface, grade, smax)]
            if quads:
                P.iface.append((eA, eB, quads, (x0 + 1e-3, y0 + 1e-3, z - 1e-4)))   # inner: below
    # vertical faces inside each slab and on the window's sides
    for k, s in enumerate(sl):
        o, e = occ[k], s["er"]
        zc = graded_cuts(s["z0"], s["z1"], zfirst, smax * h) if s["layer"] is None else [s["z0"], s["z1"]]
        side_quads = []
        for axis in (0, 1):
            n_lines = r.nx + 1 if axis == 0 else r.ny + 1
            for g in range(n_lines):
                # cells on both sides of grid line g (perpendicular to axis)
                if axis == 0:
                    lo = o[g - 1, :] if g > 0 else None
                    hi = o[g, :] if g < r.nx else None
                else:
                    lo = o[:, g - 1] if g > 0 else None
                    hi = o[:, g] if g < r.ny else None
                m = len(lo if lo is not None else hi)
                kinds = np.zeros(m, dtype=np.int64)
                if lo is not None and hi is not None:
                    a = (lo > 0) & (hi != lo)
                    kinds[a & (hi == 0)] = 1 + lo[a & (hi == 0)].astype(np.int64) * 64 + mi[e]
                    b = (hi > 0) & (lo == 0)
                    kinds[b] = 1 + hi[b].astype(np.int64) * 64 + mi[e]
                    both = (lo > 0) & (hi > 0) & (lo != hi)
                    kinds[both] = 1 + lo[both].astype(np.int64) * 64 + mi[e]
                else:
                    inner = lo if lo is not None else hi
                    kinds[inner > 0] = 1 + inner[inner > 0].astype(np.int64) * 64 + mi[AIR]
                    if e != AIR:
                        kinds[inner == 0] = -2
                c = g * h + (x0 if axis == 0 else y0)
                for st, L, kd in runs(np.where(kinds > 0, kinds, 0), smax):
                    isl, mm = (kd - 1) // 64, (kd - 1) % 64
                    for za, zb in zip(zc, zc[1:]):
                        u0, u1 = (y0 if axis == 0 else x0) + st * h, (y0 if axis == 0 else x0) + (st + L) * h
                        q = [(c, u0, za), (c, u1, za), (c, u1, zb), (c, u0, zb)] if axis == 0 else \
                            [(u0, c, za), (u1, c, za), (u1, c, zb), (u0, c, zb)]
                        P.c(ers[mm], isl, q)
                if e != AIR and (lo is None or hi is None):
                    for st, L, kd in runs(np.where(kinds == -2, 1, 0), smax):
                        for za, zb in zip(zc, zc[1:]):
                            u0, u1 = (y0 if axis == 0 else x0) + st * h, (y0 if axis == 0 else x0) + (st + L) * h
                            side_quads.append([(c, u0, za), (c, u1, za), (c, u1, zb), (c, u0, zb)] if axis == 0 else
                                              [(u0, c, za), (u1, c, za), (u1, c, zb), (u0, c, zb)])
        if side_quads:
            x1, y1 = r.bounds[2:]
            P.iface.append((AIR, e, side_quads, ((x0 + x1) / 2, (y0 + y1) / 2, (s["z0"] + s["z1"]) / 2)))
    # files
    for fn in os.listdir(d):
        if fn.endswith(".qui"):
            os.remove(os.path.join(d, fn))
    names, count = set(), 0
    lst = ["* kisi board window (windows.py)"]
    conds = sorted(P.cond)
    for n, er in enumerate(conds):
        fn = f"cond_{n}.qui"
        with open(os.path.join(d, fn), "w") as f:
            f.write(f"0 conductors in er {er}\n")
            for isl, q in P.cond[er]:
                names.add(isl)
                f.write(f"Q {isl} " + " ".join(f"{v * 1e-3:.10e}" for p in q for v in p) + "\n")
                count += 1
        lst.append(f"C {fn} {er:.6g} 0 0 0" + (" +" if n + 1 < len(conds) else ""))
    for n, (eo, ei, quads, ref) in enumerate(P.iface):
        fn = f"iface_{n}.qui"
        with open(os.path.join(d, fn), "w") as f:
            f.write("0 dielectric interface\n")
            for q in quads:
                f.write("Q 1 " + " ".join(f"{v * 1e-3:.10e}" for p in q for v in p) + "\n")
                count += 1
        lst.append(f"D {fn} {eo:.6g} {ei:.6g} 0 0 0 {ref[0] * 1e-3:.10e} {ref[1] * 1e-3:.10e} {ref[2] * 1e-3:.10e} -")
    open(os.path.join(d, "window.lst"), "w").write("\n".join(lst) + "\n")
    extent = max(r.bounds[2] - r.bounds[0], r.bounds[3] - r.bounds[1], sl[-1]["z1"])
    depth = max(2, int(math.floor(math.log2(extent / (smax * h)))))
    return sorted(names), count, depth


def fastcap_run(exe, d, order=2, tol=1e-3, depth=None):
    """Conductor names and the Maxwell matrix (F) of the deck in d. `depth`: FastCap's partitioning levels – its
    automatic choice is far off on thin board structures (two 4 mm plates 0.2 mm apart: −62 % at its 6 levels,
    −1.3 % at 4), so the windows set it and check it against one level less."""
    args = [exe, "-lwindow.lst", f"-t{tol}", f"-o{order}"] + ([f"-d{depth}"] if depth else [])
    proc = subprocess.run(args, cwd=d, text=True, capture_output=True)
    return fastcap_parse(proc.stdout, proc.stderr)


def fastcap_parse(stdout, stderr=""):
    m = re.search(r"CAPACITANCE MATRIX, (?:every unit is ([\d.eE+-]+) farads|(\w*)farads)", stdout)
    if not m:
        raise RuntimeError("FastCap: " + (stderr or stdout)[-2000:])
    scale = float(m[1]) if m[1] else {"zepto": 1e-21, "atto": 1e-18, "femto": 1e-15, "pico": 1e-12, "nano": 1e-9,
                                      "micro": 1e-6, "": 1.0}[m[2]]
    rows, names = [], []
    for line in stdout[m.end():].splitlines():
        mm = re.match(r"^\s*(\S+)%GROUP\d+\s+\d+\s+(.*)$", line)
        if mm:
            names.append(mm[1])
            rows.append([float(v) * scale for v in mm[2].split()])
    # long rows wrap in FastCap's output? (it prints all columns on one line)
    n = len(rows)
    if any(len(r) != n for r in rows):
        raise RuntimeError(f"FastCap: malformed {n} x ? matrix")
    return names, np.array(rows)


def reduce_floating(names, C, keep):
    """The Maxwell matrix of `keep` (island names) with every other conductor floating (zero charge)."""
    idx = {n: i for i, n in enumerate(names)}
    k = [idx[str(x)] for x in keep]
    f = [i for i in range(len(names)) if i not in k]
    A = C[np.ix_(k, k)]
    if f:
        A = A - C[np.ix_(k, f)] @ np.linalg.solve(C[np.ix_(f, f)], C[np.ix_(f, k)])
    return A


# ---- FastHenry ----------------------------------------------------------------------------------------------------
AREA_ARM_MM = 1e-3      # the arms of an "area" contact: 1 µm long, together this resistance per pad
AREA_ARM_OHM = 0.02


def fasthenry_deck(r, board, islands, ports, plating=0.025, ring=8, rho=1.72e-8, contact="pad", smax=16, grade=1.0):
    """A FastHenry deck of the copper of `islands`. Per layer the island's cells are merged into square blocks of
    up to `smax` cells, graded towards copper edges, the port pads and the barrels (merge_blocks); a node at every
    block's centre, a segment between every two blocks that share a side, as wide as the shared side. Vias are
    `ring` plated segments around the drill, joined at every layer by a ring of segments and spokes to the nearest
    copper. ports: [(pad, pad)] of kicad_window pads (current in at the first). contact "pad": the pad's blocks
    are one node (a soldered terminal); "centre": the block at the pad's centre (a drilled pad: its barrel's ring
    on that layer), as kisi's --port-contact point and the coupons' decks; "area": the current spread over the
    pad's copper in proportion to the area, as kisi's default --port-contact area (drilled pads as "centre", as in
    kisi) – every block of the pad joined to the port node by a 1 µm arm of a conductance proportional to its
    area, all arms together AREA_ARM_OHM, which the deck's caller subtracts (port_offsets).
    Returns (deck, segments, port_offsets: the arms' resistance in series with each port, Ω)."""
    h = r.h
    nl = len(board.copper)
    sl = slabs(board)
    zmid = {s["layer"]: (s["z0"] + s["z1"]) / 2 for s in sl if s["layer"] is not None}
    lines = ["* kisi board window (windows.py)", ".units mm", f".default sigma={1e-3 / rho:.16g} nwinc=1 nhinc=1"]
    X, Y = np.meshgrid(r.xc, r.yc, indexing="ij")
    keep = np.zeros((r.nx, r.ny), dtype=bool)   # stays at the cell size: pads of ports, around barrels
    for pa, pb in ports:
        for pad in (pa, pb):
            for poly in pad["polys"]:
                xs, ys = [q[0] for q in poly], [q[1] for q in poly]
                keep |= (X >= min(xs) - h) & (X <= max(xs) + h) & (Y >= min(ys) - h) & (Y <= max(ys) + h)
    for bb, isl in zip(r.barrels, r.barrel_island):
        if isl in islands:
            keep |= (X - bb[0]) ** 2 + (Y - bb[1]) ** 2 <= (bb[2] / 2 + 3 * h) ** 2
    leaf = np.full((nl, r.nx, r.ny), -1, dtype=np.int64)
    centres = []      # (layer, x, y, side)
    count = 0
    for l in range(nl):
        m = np.isin(r.island[l], list(islands))
        if not m.any():
            continue
        kind = np.where(m, np.where(keep, 2, 1), 0)
        t = board.copper[l]["thickness"]
        for i, j, sz in merge_blocks(kind, grade, smax):
            if kind[i, j] == 2 and sz > 1:
                pass
            k = len(centres)
            leaf[l, i:i + sz, j:j + sz] = k
            x, y = r.bounds[0] + (i + sz / 2) * h, r.bounds[1] + (j + sz / 2) * h
            centres.append((l, x, y, sz * h))
            lines.append(f"N{k} x={x:.6f} y={y:.6f} z={zmid[l]:.6f}")
        L = leaf[l]
        for a, bq in ((L[:-1, :], L[1:, :]), (L[:, :-1], L[:, 1:])):
            sel = (a >= 0) & (bq >= 0) & (a != bq)
            pairs, n = np.unique(np.stack([a[sel], bq[sel]], axis=1), axis=0, return_counts=True)
            for (u, v), c in zip(pairs, n):
                lines.append(f"E{count} N{u} N{v} w={c * h:.6g} h={t:.6g}")
                count += 1
    # vias
    for vi, (bb, isl) in enumerate(zip(r.barrels, r.barrel_island)):
        if isl not in islands:
            continue
        x, y, drill, la, lb, _ = bb
        rm = drill / 2 + plating / 2
        arc = 2 * math.pi * rm / ring
        prev = None
        for l in range(la, lb + 1):
            ring_nodes = []
            for k in range(ring):
                a = 2 * math.pi * (k + 0.5) / ring
                px, py = x + rm * math.cos(a), y + rm * math.sin(a)
                name = f"NV{vi}_{l}_{k}"
                lines.append(f"{name} x={px:.6f} y={py:.6f} z={zmid[l]:.6f}")
                ring_nodes.append((name, px, py, a))
            t = board.copper[l]["thickness"]
            ii, jj = np.nonzero(leaf[l] >= 0)
            near = ii.size and ((r.xc[ii] - x) ** 2 + (r.yc[jj] - y) ** 2).min() < (drill / 2 + 3 * h) ** 2
            if near:
                for k in range(ring):
                    lines.append(f"E{count} {ring_nodes[k][0]} {ring_nodes[(k + 1) % ring][0]} w={h:.6g} h={t:.6g}")
                    count += 1
                for name, px, py, a in ring_nodes:
                    dd = (r.xc[ii] - px) ** 2 + (r.yc[jj] - py) ** 2
                    q = int(np.argmin(dd))
                    if dd[q] < (3 * h) ** 2:
                        lines.append(f"E{count} {name} N{leaf[l, ii[q], jj[q]]} w={arc:.6g} h={t:.6g}")
                        count += 1
            if prev is not None:
                for k in range(ring):
                    a = ring_nodes[k][3]
                    lines.append(f"E{count} {prev[k][0]} {ring_nodes[k][0]} w={arc:.6g} h={plating:.6g} "
                                 f"wx={-math.sin(a):.6f} wy={math.cos(a):.6f} wz=0")
                    count += 1
            prev = ring_nodes
    # ports
    ring_of = {(round(bb[0], 4), round(bb[1], 4)): vi for vi, bb in enumerate(r.barrels)}
    offsets = []
    for pk, (pa, pb) in enumerate(ports):
        ends = []
        offsets.append(0.0)
        for e, pad in enumerate((pa, pb)):
            l = pad["layers"][0]
            if contact == "area" and not pad["drill"] > 0:
                m, l = r.pad_cells(pad)
                ids = sorted({int(v) for v in leaf[l][m] if v >= 0})
                area = sum(centres[k][3] ** 2 for k in ids)
                sigma = AREA_ARM_MM / (AREA_ARM_OHM * area)
                for k in ids:
                    _, x, y, side = centres[k]
                    lines.append(f"NA{pk}_{e}_{k} x={x:.6f} y={y:.6f} z={zmid[l] + AREA_ARM_MM:.6f}")
                    lines.append(f"E{count} NA{pk}_{e}_{k} N{k} w={side:.6g} h={side:.6g} sigma={sigma:.6g} "
                                 "wx=1 wy=0 wz=0")
                    count += 1
                arms = [f"NA{pk}_{e}_{k}" for k in ids]
                for c in range(1, len(arms), 16):
                    lines.append(f".equiv {arms[0]} " + " ".join(arms[c:c + 16]))
                ends.append(arms[0])
                offsets[-1] += AREA_ARM_OHM
                continue
            if contact in ("centre", "area"):
                vi = ring_of.get((round(pad["at"][0], 4), round(pad["at"][1], 4))) if pad["drill"] > 0 else None
                if vi is not None:
                    names = [f"NV{vi}_{l}_{k}" for k in range(ring)]
                    lines.append(".equiv " + " ".join(names))
                    ends.append(names[0])
                    continue
                ii, jj = np.nonzero(leaf[l] >= 0)
                q = int(np.argmin((r.xc[ii] - pad["at"][0]) ** 2 + (r.yc[jj] - pad["at"][1]) ** 2))
                ends.append(f"N{leaf[l, ii[q], jj[q]]}")
                continue
            m, l = r.pad_cells(pad)
            ids = sorted({int(v) for v in leaf[l][m] if v >= 0})
            if not ids:
                raise ValueError(f"pad {pad['ref']}.{pad['number']} has no copper in the FastHenry mesh")
            for c in range(1, len(ids), 16):
                lines.append(f".equiv N{ids[0]} " + " ".join(f"N{v}" for v in ids[c:c + 16]))
            ends.append(f"N{ids[0]}")
        lines.append(f".external {ends[0]} {ends[1]}")
    return "\n".join(lines) + "\n", count, offsets


def fasthenry_run(exe, d, deck, nports, f, args=()):
    """The port impedance matrix [[re, im]] at one frequency."""
    open(os.path.join(d, "window.inp"), "w").write(deck + f".freq fmin={f:g} fmax={f:g} ndec=1\n.end\n")
    proc = subprocess.run([exe, "window.inp", *args], cwd=d, text=True, capture_output=True)
    # the exit status depends on the compiler (coupons.py, fasthenry_matrix): judge by the output
    if proc.returncode < 0 or not os.path.exists(os.path.join(d, "Zc.mat")):
        raise RuntimeError(f"FastHenry (exit status {proc.returncode}): " + (proc.stdout + proc.stderr)[-2000:])
    out = {}
    for part in open(os.path.join(d, "Zc.mat")).read().split("Impedance matrix for frequency = ")[1:]:
        head, *rows = part.splitlines()
        f = float(head.split()[0])
        z = []
        for row in rows[:nports]:
            vals = re.findall(r"([-+]?[\d.eE+-]+)\s*([-+]\s*[\d.eE+-]+)j", row)
            z.append([[float(a), float(b.replace(" ", ""))] for a, b in vals])
        out[f] = z
    os.remove(os.path.join(d, "Zc.mat"))
    z = next(iter(out.values()), [])
    if len(z) != nports or any(len(row) != nports for row in z):
        raise RuntimeError(f"FastHenry (exit status {proc.returncode}): incomplete impedance matrix")
    return z
