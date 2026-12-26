#!/usr/bin/env python3
"""The landing page's picture of `kisi parasitics` (docs/img/parasitics.png).

Usage: parasitics_picture.py <kisi> <Thunderscope_Rev5.3.kicad_pcb> [--config web/samples/ts.kisi.json]
                             [--out docs/img/parasitics.png]

Runs the documentation's example, the input loop of the buck U20 with its capacitor C9 (`--loop C9,U20`), then the
branch currents at 1 MHz in the window kisi chose, and draws their density on the top layer and the plane below it over
the board's copper (needs numpy and matplotlib). The numbers in the picture are those of the runs.
"""
import argparse, io, json, os, subprocess
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np
from matplotlib.collections import PolyCollection
from matplotlib.colors import LinearSegmentedColormap, LogNorm

ap = argparse.ArgumentParser()
ap.add_argument("kisi")
ap.add_argument("board")
ap.add_argument("--config", default="web/samples/ts.kisi.json")
ap.add_argument("--out", default="docs/img/parasitics.png")
a = ap.parse_args()
PARTS, PORTS = "C9,U20", ["C9.2,U20.3", "U20.1,C9.1"]
VIEW = (178.9, 117.2, 185.0, 121.8)  # the part of the window that is drawn (mm)
BG, PANEL, FG, MUTED, LINE, COPPER, ACCENT = "#e9ede9", "#f7f9f7", "#17201b", "#59665f", "#d2d9d4", "#d9dfda", "#a9561f"


def run(*opt):
    p = subprocess.run([a.kisi, "parasitics", a.board, "--config", a.config, *opt], capture_output=True, text=True)
    v = json.loads(p.stdout)
    if "error" in v:
        raise SystemExit(v["error"])
    return v


dc = run("--loop", PARTS)
bounds = ",".join(map(str, dc["model"]["bounds_mm"]))
region = run("--bounds", bounds)["region"]
ports = [x for p in PORTS for x in ("--port", p)]
ac = [run("--bounds", bounds, *ports, "--stage", "mqs", "--frequencies", "1e6", "--mqs-current-port", str(k)) for k in (1, 2)]
z = sum(complex(*x) for row in ac[0]["z_rl_ohm"][0] for x in row)
r1, l1 = z.real, z.imag / (2 * np.pi * 1e6)
r0, l0 = dc["loop"]["r_dc_ohm"], dc["loop"]["l_dc_h"]

# the sheet current density (A/mm for 1 A around the loop) on a fine grid, per layer
H = 0.02
nx, ny = round((VIEW[2] - VIEW[0]) / H), round((VIEW[3] - VIEW[1]) / H)
branches = ac[0]["mqs_currents"]["branches"]
current = sum(np.array(v["mqs_currents"]["currents_a"][0]) @ np.array([1, 1j]) for v in ac)
stack = dc["stackup"]
z0, layers = 0.0, []
for k, c in enumerate(stack["copper"]):
    layers.append((z0 - 1e-6, z0 + c["thickness"] + 1e-6))
    z0 += c["thickness"] + (stack["dielectrics"][k]["thickness"] if k < len(stack["dielectrics"]) else 0)


def density(layer):
    j = np.zeros((2, ny, nx), complex)
    lo, hi = layers[layer]
    for b, i in zip(branches, current):
        p, q = b["a_mm"], b["b_mm"]
        if not (lo <= p[2] <= hi and lo <= q[2] <= hi):
            continue
        ax = 0 if abs(q[0] - p[0]) > abs(q[1] - p[1]) else 1
        w = b["size_mm"][1 - ax]
        c = [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2]
        half = [abs(q[0] - p[0]) / 2, abs(q[1] - p[1]) / 2]
        half[1 - ax] = w / 2
        i0, i1 = (round((c[0] + s * half[0] - VIEW[0]) / H) for s in (-1, 1))
        k0, k1 = (round((c[1] + s * half[1] - VIEW[1]) / H) for s in (-1, 1))
        if i1 <= 0 or k1 <= 0 or i0 >= nx or k0 >= ny:
            continue
        j[ax, max(k0, 0):k1, max(i0, 0):i1] += i / w
    # each direction's branches cover the copper once
    return np.sqrt((abs(j) ** 2).sum(0))


cmap = LinearSegmentedColormap.from_list("kisi", ["#f1e2d6", "#e9b48a", "#d9803f", "#a9561f", "#5d2a0c"])
fig = plt.figure(figsize=(16, 7.6), dpi=100, facecolor=PANEL)
maps = {0: density(0), 1: density(1)}
norm = LogNorm(0.03, 3)
nets = region["nets"]
for n, (layer, title) in enumerate(((0, "Top layer: out over +VUSB, back over GND"), (1, "GND plane below: the return current spreads"))):
    ax = fig.add_axes([0.012 + n * 0.494, 0.125, 0.482, 0.79], facecolor=BG)
    poly = [z["geometry"]["points"] for z in region["zones"] if z["geometry"]["layer"] == layer]
    poly += [q for p in region["pads"] if layer in p["geometry"]["layers"] for q in p["geometry"]["polygons"]]
    ax.add_collection(PolyCollection(poly, facecolor=COPPER, edgecolor="none"))
    for t in region["tracks"]:
        g = t["geometry"]
        if g["layer"] == layer:
            pt = 482 * 0.16 / (VIEW[2] - VIEW[0]) * 72 / 100 * 10  # points per mm
            ax.plot(*zip(g["a"], g["b"]), color=COPPER, lw=g["width"] * pt, solid_capstyle="round", zorder=1)
    m = np.ma.masked_less(maps[layer], norm.vmin)
    im = ax.imshow(m, extent=(VIEW[0], VIEW[2], VIEW[3], VIEW[1]), cmap=cmap, norm=norm, interpolation="bilinear", zorder=2)
    for v in region["vias"]:
        g = v["geometry"]
        ax.add_patch(plt.Circle(g["at"], g["size"] / 2, fc="none", ec=MUTED, lw=0.8, zorder=3))
    for p in region["pads"]:
        g = p["geometry"]
        if g["reference"] in PARTS.split(","):
            for q in g["polygons"]:
                ax.add_patch(plt.Polygon(q, fc="none", ec=FG, lw=1.4 if layer == 0 else 0.8, ls="-" if layer == 0 else ":", zorder=4))
            if layer == 0 and f"{g['reference']}.{g['number']}" in ",".join(PORTS):
                x, y = g["at"]
                ax.text(x, y, f"{g['reference']}.{g['number']}", color=FG, fontsize=12, weight="bold", ha="center", va="center", zorder=5,
                        bbox=dict(fc=PANEL, ec="none", pad=1.6, alpha=.85))
    ax.set_xlim(VIEW[0], VIEW[2]); ax.set_ylim(VIEW[3], VIEW[1]); ax.set_aspect("equal"); ax.set_xticks([]); ax.set_yticks([])
    for s in ax.spines.values():
        s.set_color(LINE)
    fig.text(0.014 + n * 0.494, 0.94, title, color=FG, fontsize=16, weight="bold")
    if n == 1:
        ax.plot([VIEW[2] - 1.3, VIEW[2] - 0.3], [VIEW[3] - 0.25] * 2, color=FG, lw=2, zorder=5)
        ax.text(VIEW[2] - 0.8, VIEW[3] - 0.33, "1 mm", color=FG, fontsize=12, ha="center", va="bottom", zorder=5)
fig.text(0.014, 0.045, f"DC: {r0 * 1e3:.1f} mΩ, {l0 * 1e9:.2f} nH     1 MHz: {r1 * 1e3:.1f} mΩ, {l1 * 1e9:.2f} nH", color=ACCENT, fontsize=19, weight="bold")
fig.text(0.47, 0.047, "the loop's copper, without C9 and U20 themselves (estimate)", color=MUTED, fontsize=12.5)
cax = fig.add_axes([0.82, 0.066, 0.166, 0.022])
cb = fig.colorbar(im, cax=cax, orientation="horizontal"); cb.outline.set_edgecolor(LINE)
cb.set_ticks([0.1, 1]); cb.set_ticklabels(["0.1", "1 A/mm at 1 A"]); cb.ax.minorticks_off(); cb.ax.tick_params(colors=MUTED, labelsize=11.5, length=0)
buf = io.BytesIO()
fig.savefig(buf, format="png")
open(a.out, "wb").write(buf.getvalue())
print(f"{a.out}: DC {r0 * 1e3:.3f} mΩ {l0 * 1e9:.3f} nH, 1 MHz {r1 * 1e3:.3f} mΩ {l1 * 1e9:.3f} nH, {os.path.getsize(a.out) // 1024} KB")
