#!/usr/bin/env python3
"""Which capacitors the PDN per IC does not join to an IC, against the board's copper by geometry.

Usage:
  compare.py <kisi-validate> [--old <kisi-validate>] [--board FILE.kicad_pcb [CONFIG]]... [--corpus DIR] [--out DIR]
             [--strict]

`kisi-validate pdn-caps` lists per supply net the capacitors that hang on no load IC in the AC grid. This script reads
the board file itself (no code of kisi) and builds with shapely the copper of the net: fills, tracks, arcs, pads and via
rings per layer, joined where they touch, layers joined by vias and plated holes. A listed capacitor whose supply pad
lies on the same copper as a pad of an IC on that net is flagged wrongly: the grid has lost copper.
Series parts are not followed: a capacitor joined to its IC only through one (and a second time on the same net) counts
as truly separate here. `--corpus DIR`: the boards of data/corpus.json (`tools/corpus.py fetch`) in their cache folder.
"""
import json, math, os, re, subprocess, sys
from shapely import affinity
from shapely.geometry import LineString, Point, Polygon, box
from shapely.ops import unary_union
from shapely.strtree import STRtree

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOK = re.compile(r'"(?:[^"\\]|\\.)*"|[()]|[^\s()"]+')


def parse(path):
    st = [[]]
    for m in TOK.finditer(open(path, encoding="utf-8").read()):
        t = m[0]
        if t == "(":
            st.append([])
        elif t == ")":
            x = st.pop()
            st[-1].append(x)
        else:
            st[-1].append(t[1:-1].replace('\\"', '"') if t[0] == '"' else t)
    return st[0][0]


def sub(x, k):
    return [y for y in x if isinstance(y, list) and y and y[0] == k]


def one(x, k):
    s = sub(x, k)
    return s[0] if s else None


def xy(v):
    return float(v[1]), float(v[2])


def pad_shape(p, at, rot):
    s, w, h = p[3], *xy(one(p, "size"))
    if s == "circle":
        g = Point(0, 0).buffer(w / 2)
    elif s in ("oval", "roundrect"):
        r = min(w, h) / 2 if s == "oval" else min(w, h) * float((one(p, "roundrect_rratio") or [0, 0.25])[1])
        g = box(-w / 2 + r, -h / 2 + r, w / 2 - r, h / 2 - r).buffer(r) if r else box(-w / 2, -h / 2, w / 2, h / 2)
    else:
        g = box(-w / 2, -h / 2, w / 2, h / 2)
    if s == "custom":
        g = Point(0, 0).buffer(w / 2) if (one(one(p, "options") or [], "anchor") or [0, "circle"])[1] == "circle" else g
        for q in one(p, "primitives") or []:
            if q[0] == "gr_poly":
                g = g.union(Polygon([xy(v) for v in one(q, "pts")[1:] if v[0] == "xy"]).buffer(0))
    return affinity.translate(affinity.rotate(g, -rot, origin=(0, 0)), *at)


def arc(t):
    (x1, y1), (x2, y2), (x3, y3) = (xy(one(t, k)) for k in ("start", "mid", "end"))
    d = 2 * (x1 * (y2 - y3) + x2 * (y3 - y1) + x3 * (y1 - y2))
    if abs(d) < 1e-9:
        return LineString([(x1, y1), (x3, y3)])
    a, b, c = x1 * x1 + y1 * y1, x2 * x2 + y2 * y2, x3 * x3 + y3 * y3
    cx, cy = (a * (y2 - y3) + b * (y3 - y1) + c * (y1 - y2)) / d, (a * (x3 - x2) + b * (x1 - x3) + c * (x2 - x1)) / d
    r = math.hypot(x1 - cx, y1 - cy)
    t0, t1, t2 = (math.atan2(y - cy, x - cx) for x, y in ((x1, y1), (x2, y2), (x3, y3)))
    s = (t2 - t0) % (2 * math.pi)
    if (t1 - t0) % (2 * math.pi) > s:
        s -= 2 * math.pi
    return LineString([(cx + r * math.cos(t0 + s * k / 32), cy + r * math.sin(t0 + s * k / 32)) for k in range(33)])


class Board:
    def __init__(self, path):
        self.b = parse(path)
        self.nets = {n[1]: n[2] for n in sub(self.b, "net") if len(n) > 2}
        self.cu = [l[1] for l in one(self.b, "layers")[1:] if len(l) > 2 and l[1].endswith(".Cu")]
        self.cu.sort(key=lambda n: (n != "F.Cu", n == "B.Cu", int(re.sub(r"\D", "", n) or 0)))
        self.fps = []
        for f in sub(self.b, "footprint"):
            a = one(f, "at")
            ref = next((p[2] for p in sub(f, "property") if p[1] == "Reference"), None) or next((t[2] for t in sub(f, "fp_text") if t[1] == "reference"), "")
            self.fps.append((ref, (float(a[1]), float(a[2])), float(a[3]) if len(a) > 3 else 0.0, sub(f, "pad")))

    def net(self, x):
        n = one(x, "net")
        return None if n is None else n[2] if len(n) > 2 else self.nets.get(n[1], n[1])

    def layers(self, x):
        want = (one(x, "layers") or one(x, "layer") or [0])[1:]
        return [l for l in self.cu if l in want or "*.Cu" in want or ("F&B.Cu" in want and l in ("F.Cu", "B.Cu"))]

    def pieces(self, net):
        """{pad (ref, number, at): piece}; pieces of copper of the net over all layers."""
        per = {l: [] for l in self.cu}
        pads, joins = {}, []
        for z in sub(self.b, "zone"):
            zn = one(z, "net_name")
            if (zn[1] if zn else self.net(z)) == net:
                for f in sub(z, "filled_polygon"):
                    if one(f, "layer") and one(f, "layer")[1] in per:
                        per[one(f, "layer")[1]].append(Polygon([xy(p) for p in one(f, "pts")[1:]]).buffer(0))
        for kind in ("segment", "arc"):
            for t in sub(self.b, kind):
                if self.net(t) == net and one(t, "layer")[1] in per:
                    line = arc(t) if kind == "arc" else LineString([xy(one(t, "start")), xy(one(t, "end"))])
                    per[one(t, "layer")[1]].append(line.buffer(float(one(t, "width")[1]) / 2))
        for v in sub(self.b, "via"):
            if self.net(v) == net:
                a, b = (self.cu.index(x) for x in one(v, "layers")[1:3])
                g = Point(xy(one(v, "at"))).buffer(float(one(v, "size")[1]) / 2)
                joins.append((g, self.cu[min(a, b):max(a, b) + 1]))
        for ref, (fx, fy), rot, ps in self.fps:
            for p in ps:
                if self.net(p) != net or p[2] == "np_thru_hole":
                    continue
                a = one(p, "at")
                c, s = math.cos(math.radians(rot)), math.sin(math.radians(rot))
                x, y = float(a[1]), float(a[2])
                at = (fx + x * c + y * s, fy - x * s + y * c)
                g = pad_shape(p, at, float(a[3]) if len(a) > 3 else 0.0)
                joins.append((g, self.layers(p)))
                pads[(ref, p[1], round(at[0], 3), round(at[1], 3))] = len(joins) - 1
        # pieces per layer, then union-find over what spans layers
        for g, ls in joins:
            for l in ls:
                per[l].append(g)
        parts = []
        for l in self.cu:
            u = unary_union([g.buffer(0.001) for g in per[l]]) if per[l] else None
            parts += [(l, g) for g in ([] if u is None else getattr(u, "geoms", [u]))]
        uf = list(range(len(parts)))

        def root(k):
            while uf[k] != k:
                k = uf[k]
            return k

        tree = STRtree([g for _, g in parts]) if parts else None
        home = []
        for g, ls in joins:
            hit = [int(k) for k in tree.query(g, predicate="intersects") if parts[int(k)][0] in ls]
            for k in hit[1:]:
                a, b = root(hit[0]), root(k)
                uf[max(a, b)] = min(a, b)
            home.append(hit[0] if hit else None)
        return {p: (None if home[j] is None else root(home[j])) for p, j in pads.items()}


def judge(path, rows):
    """[(net, capacitor, wrongly flagged)], once per capacitor."""
    board, out, seen, known = None, [], set(), {}
    for r in rows:
        for c in r.get("flagged", []):
            if (c["net"], c["ref"]) in seen:
                continue
            seen.add((c["net"], c["ref"]))
            board = board or Board(path)
            pc = known.setdefault(c["net"], board.pieces(c["net"]))
            ics = {ref for ref, n in r["ics"] if n == c["net"]}
            on = {v for (ref, *_), v in pc.items() if ref in ics and v is not None}
            mine = {v for (ref, *_), v in pc.items() if ref == c["ref"] and v is not None}
            out.append((c["net"], c["ref"], bool(on & mine)))
    return out


def main():
    a = sys.argv[1:]
    exes, boards, out, k = {"new": a[0]}, [], None, 1
    while k < len(a):
        if a[k] == "--old":
            exes["old"] = a[k + 1]
        elif a[k] == "--board":
            cfg = a[k + 2:k + 3] if k + 2 < len(a) and not a[k + 2].startswith("--") else []
            boards.append((os.path.basename(a[k + 1]), [a[k + 1], *cfg]))
            k += len(cfg)
        elif a[k] == "--corpus":
            for b in json.load(open(os.path.join(ROOT, "data", "corpus.json")))["sets"]["weekly"]:
                p = os.path.join(a[k + 1], b["name"], b["pcb"])
                if os.path.isfile(p):
                    boards.append((b["name"], [p]))
        elif a[k] == "--out":
            out = a[k + 1]
        k += 1 if a[k] == "--strict" else 2
    total = {v: [0, 0] for v in exes}
    print(f"{'board':34} " + "  ".join(f"{v + ': wrong / truly separate':>32}" for v in sorted(exes, reverse=True)))
    bad = 0
    for name, args in boards:
        cells = []
        for v in sorted(exes, reverse=True):
            r = subprocess.run([exes[v], "pdn-caps", *args], capture_output=True, text=True, timeout=3600)
            if r.returncode:
                cells.append(f"exit {r.returncode}: {r.stderr.strip()[-60:]}")
                continue
            rows = [json.loads(l) for l in r.stdout.splitlines()]
            j = judge(args[0], rows)
            if out:
                json.dump({"rows": rows, "judged": j}, open(os.path.join(out, f"{name}-{v}.json"), "w"))
            wrong, right = sum(x[2] for x in j), sum(not x[2] for x in j)
            total[v][0] += wrong
            total[v][1] += right
            bad += wrong if v == "new" else 0
            cells.append(f"{wrong} / {right}")
        print(f"{name:34} " + "  ".join(f"{c:>32}" for c in cells), flush=True)
    print(f"{'all':34} " + "  ".join(f"{total[v][0]:>27} / {total[v][1]}" for v in sorted(exes, reverse=True)))
    sys.exit(1 if bad and "--strict" in a else 0)


if __name__ == "__main__":
    main()
