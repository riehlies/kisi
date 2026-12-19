"""An independent reader of a KiCad board window for the reference decks of validation/parasitics/windows.py.

It reads the .kicad_pcb itself – tracks, arcs, vias, pads (rect, roundrect, oval, circle, custom polygons) and the
zones' filled polygons – and rasterises the window on a uniform grid of its own (cell centres inside the copper),
with copper islands from that grid. Nothing here comes from kisi's parser or raster; the stackup changes of a
kisi.json (`stackup`) are applied as kisi applies them, since they define the problem both solve.

numpy, scipy (ndimage) and matplotlib (Path) are needed.
"""
import json, math, re

import numpy as np
from matplotlib.path import Path
from scipy import ndimage

# ---- s-expressions ------------------------------------------------------------------------------------------------
TOKEN = re.compile(r'\(|\)|"(?:[^"\\]|\\.)*"|[^\s()"]+')


class Q(str):
    """A quoted string of the file (written back with its quotes)."""


def parse(text):
    stack, cur = [], []
    for m in TOKEN.finditer(text):
        t = m.group()
        if t == "(":
            stack.append(cur)
            cur = []
        elif t == ")":
            done = cur
            cur = stack.pop()
            cur.append(done)
        else:
            cur.append(Q(t[1:-1].replace('\\"', '"')) if t[0] == '"' else t)
    return cur[0]


def dump(node):
    if isinstance(node, list):
        return "(" + " ".join(dump(c) for c in node) + ")"
    if isinstance(node, Q):
        return '"' + node.replace('"', '\\"') + '"'
    return str(node)


def kids(node, name):
    return [c for c in node[1:] if isinstance(c, list) and c and c[0] == name]


def kid(node, name):
    k = kids(node, name)
    return k[0] if k else None


def nums(node, n=None):
    v = [float(x) for x in node[1:] if not isinstance(x, list)]
    return v[:n] if n else v


# ---- geometry helpers ---------------------------------------------------------------------------------------------
def rot(x, y, deg):
    """KiCad's rotation (y down, positive angles counter-clockwise on screen)."""
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return x * c + y * s, -x * s + y * c


def arc_points(a, m, b, seg=0.02):
    """Points along the circular arc through a, m, b (mm), about `seg` apart."""
    ax, ay = a
    bx, by = b
    mx, my = m
    d = 2 * (ax * (my - by) + mx * (by - ay) + bx * (ay - my))
    if abs(d) < 1e-12:
        return [a, b]
    ux = ((ax**2 + ay**2) * (my - by) + (mx**2 + my**2) * (by - ay) + (bx**2 + by**2) * (ay - my)) / d
    uy = ((ax**2 + ay**2) * (bx - mx) + (mx**2 + my**2) * (ax - bx) + (bx**2 + by**2) * (mx - ax)) / d
    r = math.hypot(ax - ux, ay - uy)
    t0, tm, t1 = (math.atan2(p[1] - uy, p[0] - ux) for p in (a, m, b))
    # the direction that passes through m
    def between(t0, t1, tm):
        span = (t1 - t0) % (2 * math.pi)
        return (tm - t0) % (2 * math.pi) <= span
    sweep = (t1 - t0) % (2 * math.pi)
    if not between(t0, t1, tm):
        sweep -= 2 * math.pi
    n = max(2, int(abs(sweep) * r / seg) + 1)
    return [(ux + r * math.cos(t0 + sweep * i / n), uy + r * math.sin(t0 + sweep * i / n)) for i in range(n + 1)]


def roundrect(w, h, r, n=8):
    """Outline of a rounded rectangle centred at 0 (r = corner radius)."""
    r = min(r, w / 2, h / 2)
    if r <= 1e-9:
        return [(-w / 2, -h / 2), (w / 2, -h / 2), (w / 2, h / 2), (-w / 2, h / 2)]
    pts = []
    for cx, cy, a0 in ((w / 2 - r, -h / 2 + r, -90), (w / 2 - r, h / 2 - r, 0), (-w / 2 + r, h / 2 - r, 90),
                       (-w / 2 + r, -h / 2 + r, 180)):
        for i in range(n + 1):
            a = math.radians(a0 + 90 * i / n)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


# ---- the board ----------------------------------------------------------------------------------------------------
class Board:
    """Copper of a KiCad board in board coordinates (mm, y down)."""

    def __init__(self, pcb, config=None):
        root = parse(open(pcb, encoding="utf-8").read())
        self.root = root
        self.nets, self._by_name = {}, {}
        for n in kids(root, "net"):
            if len(n) > 2:
                self.nets[int(n[1])] = n[2]
                self._by_name[n[2]] = int(n[1])
            else:   # KiCad 10: nets by name only
                self.net_id(n)
        setup = kid(root, "setup")
        st = kid(setup, "stackup") if setup else None
        self.copper, self.dielectrics, self.mask = [], [], {}
        if st is None:   # no stackup in the file: the copper layers of (layers …), 35 µm, 1.5 mm FR4 in all
            cu = [l[1] for l in kid(root, "layers")[1:] if isinstance(l, list) and len(l) > 2 and l[1].endswith(".Cu")]
            cu = [c for c in cu if c == "F.Cu"] + [c for c in cu if c not in ("F.Cu", "B.Cu")] + [c for c in cu if c == "B.Cu"]
            st = ["stackup"]
            for i, c in enumerate(cu):
                st.append(["layer", c, ["type", "copper"], ["thickness", "0.035"]])
                if i + 1 < len(cu):
                    st.append(["layer", f"dielectric {i + 1}", ["type", "core"], ["thickness", f"{1.5 / (len(cu) - 1):.4f}"]])
        for layer in kids(st, "layer"):
            name, ty = layer[1], (kid(layer, "type") or [None, ""])[1]
            th = kid(layer, "thickness")
            th = float(th[1]) if th else 0.0
            if ty == "copper":
                self.copper.append({"name": name, "thickness": th})
            elif name.endswith(".Mask"):
                er = kid(layer, "epsilon_r")
                self.mask["top" if name.startswith("F") else "bottom"] = {
                    "thickness": th, "epsilon_r": float(er[1]) if er else 3.3}
            elif ty in ("core", "prepreg") or name.startswith("dielectric"):
                er = kid(layer, "epsilon_r")
                lt = kid(layer, "loss_tangent")
                self.dielectrics.append({"name": name, "thickness": th, "epsilon_r": float(er[1]) if er else 4.5,
                                         "loss_tangent": float(lt[1]) if lt else 0.02})
        if config:
            self.apply_stackup(json.load(open(config, encoding="utf-8")).get("stackup") or {})
        self.layer_index = {c["name"]: i for i, c in enumerate(self.copper)}
        self.tracks, self.vias, self.pads, self.zones = [], [], [], []
        L = self.layer_index
        layer_of = lambda s: (kid(s, "layer") or kid(s, "layers") or [None, None])[1]
        for s in kids(root, "segment"):
            self.tracks.append({"pts": [tuple(nums(kid(s, "start"), 2)), tuple(nums(kid(s, "end"), 2))],
                                "width": float((kid(s, "width") or [0, 0])[1]), "layer": L.get(layer_of(s)),
                                "net": self.net_id(kid(s, "net"))})
        for s in kids(root, "arc"):
            pts = arc_points(tuple(nums(kid(s, "start"), 2)), tuple(nums(kid(s, "mid"), 2)), tuple(nums(kid(s, "end"), 2)))
            self.tracks.append({"pts": pts, "width": float((kid(s, "width") or [0, 0])[1]), "layer": L.get(layer_of(s)),
                                "net": self.net_id(kid(s, "net"))})
        self.tracks = [t for t in self.tracks if t["layer"] is not None]
        for v in kids(root, "via"):
            lay = kid(v, "layers")[1:]
            a, b = sorted((L[lay[0]], L[lay[-1]]))
            self.vias.append({"at": tuple(nums(kid(v, "at"), 2)), "size": float(kid(v, "size")[1]),
                              "drill": float(kid(v, "drill")[1]), "from": a, "to": b, "net": self.net_id(kid(v, "net"))})
        for fp in kids(root, "footprint"):
            at = nums(kid(fp, "at"))
            fx, fy, frot = at[0], at[1], (at[2] if len(at) > 2 else 0.0)
            ref = next((p[2] for p in kids(fp, "property") if p[1] == "Reference"), None)
            if ref is None:   # KiCad 6 and 7
                ref = next((t[2] for t in kids(fp, "fp_text") if t[1] == "reference"), "")
            for p in kids(fp, "pad"):
                self.pads.append(self._pad(p, ref, fx, fy, frot))
        for z in kids(root, "zone"):
            net = self.net_id(kid(z, "net"))
            for fpoly in kids(z, "filled_polygon"):
                layer = L.get(kid(fpoly, "layer")[1])
                if layer is None:
                    continue
                pts = []
                for e in kid(fpoly, "pts")[1:]:
                    if e[0] == "xy":
                        pts.append(tuple(nums(e, 2)))
                    elif e[0] == "arc":
                        pts += arc_points(tuple(nums(kid(e, "start"), 2)), tuple(nums(kid(e, "mid"), 2)),
                                          tuple(nums(kid(e, "end"), 2)))[:-1]
                self.zones.append({"layer": layer, "net": net, "pts": pts})

    def net_id(self, node):
        """The net of a (net N "name"), (net N) or KiCad 10's (net "name") item."""
        if node is None:
            return 0
        v = node[1]
        if not isinstance(v, Q):
            return int(v)
        if v not in self._by_name:
            i = max(self.nets, default=0) + 1 if v else 0
            self._by_name[v] = i
            self.nets[i] = v
        return self._by_name[v]

    def apply_stackup(self, s):
        for d in s.get("dielectrics", []):
            i = d["index"]
            for k in ("epsilon_r", "loss_tangent", "thickness"):
                if k in d:
                    self.dielectrics[i][k] = d[k]
        for c in s.get("copper", []):
            self.copper[c["index"]]["thickness"] = c["thickness"]
        for side in self.mask.values():
            if "mask_epsilon_r" in s:
                side["epsilon_r"] = s["mask_epsilon_r"]
            if "mask_thickness" in s:
                side["thickness"] = s["mask_thickness"]

    def _pad(self, p, ref, fx, fy, frot):
        number, kind, shape = p[1], p[2], p[3]
        at = nums(kid(p, "at"))
        px, py = rot(at[0], at[1], frot)
        x, y = fx + px, fy + py
        prot = at[2] if len(at) > 2 else 0.0   # KiCad 6+: the pad's angle on the board (none: 0)
        w, h = nums(kid(p, "size"), 2)
        net = self.net_id(kid(p, "net"))
        layers = kid(p, "layers")[1:]
        cu = set()
        for name in layers:
            if name in ("*.Cu", "F&B.Cu"):
                cu |= set(range(len(self.copper))) if name == "*.Cu" else {0, len(self.copper) - 1}
            elif name in self.layer_index:
                cu.add(self.layer_index[name])
        drill = kid(p, "drill")
        dr = 0.0
        if drill:
            dv = [float(v) for v in drill[1:] if not isinstance(v, list) and v != "oval"]
            dr = min(dv) if dv else 0.0
        if shape == "rect":
            local = roundrect(w, h, 0)
        elif shape == "roundrect":
            rr = kid(p, "roundrect_rratio")
            local = roundrect(w, h, (float(rr[1]) if rr else 0.25) * min(w, h))
        elif shape in ("oval", "circle"):
            local = roundrect(w, h, min(w, h) / 2, 16)
        elif shape == "custom":
            local = []
            prims = kid(p, "primitives")
            polys = []
            for g in kids(prims, "gr_poly") if prims else []:
                pts = [tuple(nums(e, 2)) for e in kid(g, "pts")[1:] if e[0] == "xy"]
                if len(pts) > 2:
                    polys.append(pts)
            anchor = roundrect(w, h, 0)
            local = None
            polys_local = [anchor] + polys
        else:
            local = roundrect(w, h, 0)
        def place(poly):
            return [(x + q[0], y + q[1]) for q in (rot(a, b, prot) for a, b in poly)]
        polys = [place(local)] if local is not None else [place(q) for q in polys_local]
        return {"ref": ref, "number": number, "at": (x, y), "net": net, "layers": sorted(cu), "drill": dr,
                "plated": kind == "thru_hole", "polys": polys, "kind": kind}

    def find_pad(self, name):
        ref, num = name.rsplit(".", 1)
        for p in self.pads:
            if p["ref"] == ref and p["number"] == num:
                return p
        raise KeyError(f"pad {name} not found")


# ---- the raster ---------------------------------------------------------------------------------------------------
class Raster:
    """The window on a uniform grid of cell `h` (mm): per copper layer the net of every cell (0: none), its islands
    (connected cells of one net per layer, joined across layers by vias and plated holes), the barrels."""

    def __init__(self, board, bounds, h):
        self.board, self.bounds, self.h = board, bounds, h
        x0, y0, x1, y1 = bounds
        self.nx, self.ny = int(round((x1 - x0) / h)), int(round((y1 - y0) / h))
        self.xc = x0 + (np.arange(self.nx) + 0.5) * h
        self.yc = y0 + (np.arange(self.ny) + 0.5) * h
        X, Y = np.meshgrid(self.xc, self.yc, indexing="ij")
        self.pts = np.column_stack([X.ravel(), Y.ravel()])
        nl = len(board.copper)
        self.net = np.zeros((nl, self.nx, self.ny), dtype=np.int32)
        self.hole = np.zeros((self.nx, self.ny), dtype=bool)      # drills (no sheet copper on any layer)
        margin = 1.0
        inside = lambda bb: bb[2] >= x0 - margin and bb[0] <= x1 + margin and bb[3] >= y0 - margin and bb[1] <= y1 + margin
        bbox = lambda pts: (min(p[0] for p in pts), min(p[1] for p in pts), max(p[0] for p in pts), max(p[1] for p in pts))
        for z in board.zones:
            if len(z["pts"]) > 2 and inside(bbox(z["pts"])):
                self._fill_poly(z["layer"], z["net"], z["pts"])
        for t in board.tracks:
            b = bbox(t["pts"])
            if inside((b[0] - t["width"], b[1] - t["width"], b[2] + t["width"], b[3] + t["width"])):
                for a, c in zip(t["pts"], t["pts"][1:]):
                    self._fill_capsule(t["layer"], t["net"], a, c, t["width"] / 2)
        self.barrels = []   # (x, y, drill, from, to, net)
        for p in board.pads:
            for poly in p["polys"]:
                if inside(bbox(poly)):
                    for l in p["layers"]:
                        self._fill_poly(l, p["net"], poly)
            if p["drill"] > 0 and inside((p["at"][0], p["at"][1], p["at"][0], p["at"][1])):
                if p["plated"] and p["layers"]:
                    self.barrels.append((p["at"][0], p["at"][1], p["drill"], min(p["layers"]), max(p["layers"]), p["net"]))
        for v in board.vias:
            if inside((v["at"][0], v["at"][1], v["at"][0], v["at"][1])):
                for l in range(v["from"], v["to"] + 1):
                    self._fill_capsule(l, v["net"], v["at"], v["at"], v["size"] / 2)
                self.barrels.append((v["at"][0], v["at"][1], v["drill"], v["from"], v["to"], v["net"]))
        for p in board.pads:   # every drill is a hole in the sheets (plated ones become barrels)
            if p["drill"] > 0:
                self._mark_hole(p["at"], p["drill"] / 2)
        for b in self.barrels:
            self._mark_hole(b[:2], b[2] / 2)
        self.net[:, self.hole] = 0
        self._islands()

    def _cells_near(self, xmin, ymin, xmax, ymax):
        x0, y0 = self.bounds[:2]
        i0 = max(0, int(math.floor((xmin - x0) / self.h)))
        i1 = min(self.nx, int(math.ceil((xmax - x0) / self.h)) + 1)
        j0 = max(0, int(math.floor((ymin - y0) / self.h)))
        j1 = min(self.ny, int(math.ceil((ymax - y0) / self.h)) + 1)
        return i0, i1, j0, j1

    def _fill_poly(self, layer, net, poly):
        xs, ys = [p[0] for p in poly], [p[1] for p in poly]
        i0, i1, j0, j1 = self._cells_near(min(xs), min(ys), max(xs), max(ys))
        if i0 >= i1 or j0 >= j1:
            return
        X, Y = np.meshgrid(self.xc[i0:i1], self.yc[j0:j1], indexing="ij")
        m = Path(np.array(poly)).contains_points(np.column_stack([X.ravel(), Y.ravel()])).reshape(X.shape)
        self.net[layer, i0:i1, j0:j1][m] = net

    def _fill_capsule(self, layer, net, a, b, r):
        i0, i1, j0, j1 = self._cells_near(min(a[0], b[0]) - r, min(a[1], b[1]) - r, max(a[0], b[0]) + r, max(a[1], b[1]) + r)
        if i0 >= i1 or j0 >= j1:
            return
        X, Y = np.meshgrid(self.xc[i0:i1], self.yc[j0:j1], indexing="ij")
        dx, dy = b[0] - a[0], b[1] - a[1]
        ll = dx * dx + dy * dy
        t = np.clip(((X - a[0]) * dx + (Y - a[1]) * dy) / ll, 0, 1) if ll > 0 else 0.0
        d2 = (X - a[0] - t * dx) ** 2 + (Y - a[1] - t * dy) ** 2
        self.net[layer, i0:i1, j0:j1][d2 <= r * r] = net

    def _mark_hole(self, at, r):
        i0, i1, j0, j1 = self._cells_near(at[0] - r, at[1] - r, at[0] + r, at[1] + r)
        if i0 >= i1 or j0 >= j1:
            return
        X, Y = np.meshgrid(self.xc[i0:i1], self.yc[j0:j1], indexing="ij")
        self.hole[i0:i1, j0:j1] |= (X - at[0]) ** 2 + (Y - at[1]) ** 2 <= r * r

    def barrel_cells(self, b, extra=0.0):
        """Cells inside a barrel's drill (+ extra)."""
        x, y, d = b[0], b[1], b[2] / 2 + extra
        X, Y = np.meshgrid(self.xc, self.yc, indexing="ij")
        return (X - x) ** 2 + (Y - y) ** 2 <= d * d

    def _islands(self):
        """Island id per cell (0: none): per layer and net 4-connected cells, joined by barrels."""
        nl = self.net.shape[0]
        self.island = np.zeros_like(self.net)
        nxt = 1
        for l in range(nl):
            for net in np.unique(self.net[l]):
                if net == 0:
                    continue
                lab, n = ndimage.label(self.net[l] == net)
                m = lab > 0
                self.island[l][m] = lab[m] + nxt - 1
                nxt += n
        parent = list(range(nxt))
        def find(a):
            while parent[a] != a:
                parent[a] = parent[parent[a]]
                a = parent[a]
            return a
        self.barrel_island = []
        for b in self.barrels:
            ring = self.barrel_cells(b, self.h * 1.5) & ~self.barrel_cells(b)
            ids = set()
            for l in range(b[3], b[4] + 1):
                ids |= {int(v) for v in np.unique(self.island[l][ring & (self.net[l] == b[5])]) if v}
            ids = sorted(ids)
            for a in ids[1:]:
                parent[find(a)] = find(ids[0])
            self.barrel_island.append(ids[0] if ids else None)
        # renumber 1..n
        roots, ren = {}, np.zeros(nxt, dtype=np.int32)
        for a in range(1, nxt):
            r = find(a)
            roots.setdefault(r, len(roots) + 1)
            ren[a] = roots[r]
        self.island = ren[self.island]
        self.barrel_island = [int(ren[i]) if i else None for i in self.barrel_island]
        self.n_islands = len(roots)
        self.island_net = {}
        for l in range(nl):
            for i, n in zip(self.island[l].ravel(), self.net[l].ravel()):
                if i:
                    self.island_net[int(i)] = int(n)

    def pad_cells(self, pad, layer=None):
        """Cells of a pad's copper on a layer (its first by default)."""
        layer = pad["layers"][0] if layer is None else layer
        m = np.zeros((self.nx, self.ny), dtype=bool)
        for poly in pad["polys"]:
            m |= Path(np.array(poly)).contains_points(self.pts).reshape(self.nx, self.ny)
        return m & (self.net[layer] == pad["net"]), layer

    def pad_island(self, pad):
        best = None
        for l in pad["layers"]:
            m, _ = self.pad_cells(pad, l)
            ids = self.island[l][m]
            ids = ids[ids > 0]
            if ids.size:
                v = np.bincount(ids).argmax()
                best = best or int(v)
        if best is None:
            raise ValueError(f"pad {pad['ref']}.{pad['number']} has no copper in the window raster")
        return best


# ---- the board cut to the window (the DC reference: kisi-validate pi-dc on the same copper) ------------------------
def clip_poly(pts, b):
    """Sutherland–Hodgman clip of a ring to the rectangle b."""
    x0, y0, x1, y1 = b
    for inside, cut in ((lambda p: p[0] >= x0, lambda p, q: (x0, p[1] + (q[1] - p[1]) * (x0 - p[0]) / (q[0] - p[0]))),
                        (lambda p: p[0] <= x1, lambda p, q: (x1, p[1] + (q[1] - p[1]) * (x1 - p[0]) / (q[0] - p[0]))),
                        (lambda p: p[1] >= y0, lambda p, q: (p[0] + (q[0] - p[0]) * (y0 - p[1]) / (q[1] - p[1]), y0)),
                        (lambda p: p[1] <= y1, lambda p, q: (p[0] + (q[0] - p[0]) * (y1 - p[1]) / (q[1] - p[1]), y1))):
        out = []
        for i, p in enumerate(pts):
            q = pts[i - 1]
            if inside(p):
                if not inside(q):
                    out.append(cut(q, p))
                out.append(p)
            elif inside(q):
                out.append(cut(q, p))
        pts = out
        if not pts:
            break
    return pts


def clip_segment(a, b, r):
    """Liang–Barsky: the part of a–b inside the rectangle r, or None."""
    x0, y0, x1, y1 = r
    dx, dy = b[0] - a[0], b[1] - a[1]
    t0, t1 = 0.0, 1.0
    for p, q in ((-dx, a[0] - x0), (dx, x1 - a[0]), (-dy, a[1] - y0), (dy, y1 - a[1])):
        if p == 0:
            if q < 0:
                return None
        else:
            t = q / p
            if p < 0:
                t0 = max(t0, t)
            else:
                t1 = min(t1, t)
    if t0 > t1:
        return None
    return (a[0] + t0 * dx, a[1] + t0 * dy), (a[0] + t1 * dx, a[1] + t1 * dy)


def write_window_board(board, bounds, out):
    """The board with only its copper inside the window: tracks and zones' fills clipped to it, the vias and the
    pads whose centres lie in it, the window as the outline. KiCad's own format, for kisi's DC IR-drop solver."""
    x0, y0, x1, y1 = bounds
    inside = lambda x, y: x0 <= x <= x1 and y0 <= y <= y1
    f = lambda v: f"{v:.6f}"
    items = []
    for c in board.root[1:]:
        if not isinstance(c, list):
            continue
        k = c[0]
        if k in ("version", "generator", "generator_version", "general", "layers", "setup", "net"):
            items.append(dump(c))
        elif k == "segment":
            seg = clip_segment(tuple(nums(kid(c, "start"), 2)), tuple(nums(kid(c, "end"), 2)), bounds)
            if seg:
                items.append(f'(segment (start {f(seg[0][0])} {f(seg[0][1])}) (end {f(seg[1][0])} {f(seg[1][1])}) '
                             f'{dump(kid(c, "width"))} {dump(kid(c, "layer"))} {dump(kid(c, "net"))})')
        elif k == "arc":
            pts = arc_points(tuple(nums(kid(c, "start"), 2)), tuple(nums(kid(c, "mid"), 2)), tuple(nums(kid(c, "end"), 2)))
            for a, b in zip(pts, pts[1:]):
                seg = clip_segment(a, b, bounds)
                if seg:
                    items.append(f'(segment (start {f(seg[0][0])} {f(seg[0][1])}) (end {f(seg[1][0])} {f(seg[1][1])}) '
                                 f'{dump(kid(c, "width"))} {dump(kid(c, "layer"))} {dump(kid(c, "net"))})')
        elif k == "via":
            at = nums(kid(c, "at"), 2)
            if inside(*at):
                items.append(dump(c))
        elif k == "footprint":
            at = nums(kid(c, "at"))
            fx, fy, frot = at[0], at[1], (at[2] if len(at) > 2 else 0.0)
            keep = [p for p in kids(c, "pad") if inside(*(lambda d: (fx + d[0], fy + d[1]))(rot(*nums(kid(p, "at"), 2), frot)))]
            if keep:
                head = [x for x in c if not (isinstance(x, list) and x and x[0] in ("pad", "fp_line", "fp_text", "fp_poly",
                        "fp_circle", "fp_arc", "fp_rect", "model", "zone", "group", "embedded_fonts"))]
                items.append(dump(head[:-0] if False else head + keep))
        elif k == "zone":
            parts = [x for x in c if not (isinstance(x, list) and x and x[0] in ("polygon", "filled_polygon", "fill"))]
            fills = []
            for fp in kids(c, "filled_polygon"):
                pts = [tuple(nums(e, 2)) for e in kid(fp, "pts")[1:] if e[0] == "xy"]
                pts = clip_poly(pts, bounds)
                if len(pts) > 2:
                    fills.append(f'(filled_polygon {dump(kid(fp, "layer"))} (pts ' +
                                 " ".join(f"(xy {f(p[0])} {f(p[1])})" for p in pts) + "))")
            if fills:
                outline = f"(polygon (pts (xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1})))"
                items.append(dump(parts)[:-1] + " " + outline + " " + " ".join(fills) + ")")
    items.append(f'(gr_rect (start {x0} {y0}) (end {x1} {y1}) (stroke (width 0.05) (type default)) (fill none) '
                 '(layer "Edge.Cuts"))')
    with open(out, "w", encoding="utf-8") as fh:
        fh.write("(kicad_pcb " + "\n ".join(items) + ")\n")
