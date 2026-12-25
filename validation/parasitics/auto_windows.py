#!/usr/bin/env python3
"""The windows `kisi parasitics` chooses itself (--loop, --net, no --bounds), against FastHenry and FastCap
on the same window (validation/parasitics.md; the reader, the decks and the solvers of windows.py).

  auto_windows.py KISI [--fasthenry EXE] [--fastcap EXE] [--only CASE,...]
        runs what is not yet in results/auto_windows.json (delete an entry to repeat it) and prints the table

The example boards: `sh tools/fetch_examples.sh examples`. numpy is needed.
"""
import argparse, json, os, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import kicad_window, ref_decks, windows as W

RES = os.path.join(HERE, "results", "auto_windows.json")
# board, kisi's options, raster of the reference (mm)
PAIR = os.path.join("validation", "parasitics", "coupons", "pair_2layer.kicad_pcb")
# a smaller window for FastCap, which needs more than 8 GB for kisi's own (1 mm around the node)
REFERENCE_BOUNDS = {"ts_buf_in": [119.72, 63.05, 126.95, 68.36]}
CASES = {
    "ts_u20_loop": ("ts", ["--loop", "C9,U20"], [0.15, 0.1]),
    "ts_u14_loop": ("ts", ["--loop", "U14,C117"], [0.15, 0.1]),
    "ts_u20_sw": ("ts", ["--net", "Net-(U20-SW)"], [0.05, 0.035]),
    "pair_2layer": (PAIR, ["--net", "NODE"], [0.05, 0.025]),
    "ts_buf_in": ("ts", ["--pad", "U1009_1.2", "--reference-pad", "U1009_1.17", "--stage", "es"], [0.07, 0.05]),
}


def files(board):
    """The board file and kisi's options for its configuration."""
    if board in W.BOARDS:
        pcb, cfg = W.BOARDS[board]
        return pcb, ["--config", cfg]
    return board, ["--no-config"]


def connected(r, board, nm, C, island):
    """{net: F} as `couplings` of kisi: the electrode at 1 V, every other net at 0 V, copper without a net floating;
    the electrode's own net is its total."""
    import numpy as np
    name = lambda i: board.nets.get(r.island_net[int(i)], "")
    floats = lambda n: n == "" or n.startswith("unconnected-")
    A = ref_decks.reduce_floating(nm, C, [int(i) for i in nm if not floats(name(i))])
    nets = [name(i) for i in nm if not floats(name(i))]
    own = name(island)
    drive = np.array([n == own for n in nets], dtype=float)
    q = A @ drive
    out = {}
    for n, x in zip(nets, q):
        out[n] = out.get(n, 0.0) + (x if n == own else -x)
    return out


def kisi_run(kisi, board, args):
    pcb, cfg = files(board)
    t0 = time.time()
    p = subprocess.run([kisi, "parasitics", pcb] + cfg + args, capture_output=True, text=True, cwd=W.ROOT)
    out = json.loads(p.stdout)
    if "error" in out:
        raise SystemExit(f"{args}: {out['error']}")
    keep = {k: out[k] for k in ("window", "loop", "electrodes", "c_maxwell_f", "couplings", "r_dc_ohm", "l_dc_h", "warnings") if k in out}
    keep.update(bounds_mm=out["model"]["bounds_mm"], seconds=round(time.time() - t0, 1))
    return keep


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("kisi")
    for a in ("--fasthenry", "--fastcap", "--only"):
        ap.add_argument(a)
    a = ap.parse_args()
    res = W.load(RES)
    for name, (board, args, hs) in CASES.items():
        if a.only and name not in a.only.split(","):
            continue
        c = res.setdefault(name, {})
        if "kisi" not in c:
            c["options"] = args
            c["kisi"] = kisi_run(a.kisi, board, args)
            W.store(res, RES)
        k = c["kisi"]
        bounds = k["bounds_mm"]
        b = W.board_of({"board": board}) if board in W.BOARDS else kicad_window.Board(os.path.join(W.ROOT, board))
        if "loop" in k:
            ports = [p["port"] for p in k["window"]["loop"]["ports"]]
            pp = [tuple(b.find_pad(x) for x in p.split(",")) for p in ports]
            for h in hs if a.fasthenry else []:
                key = f"fasthenry {h:g}"
                if key in c:
                    continue
                r = kicad_window.Raster(b, bounds, h)
                isl = {r.pad_island(p) for pr in pp for p in pr}
                deck, segs, offs = ref_decks.fasthenry_deck(r, b, isl, pp, contact="area", grade=2.0)
                t0 = time.time()
                with tempfile.TemporaryDirectory(prefix="kisi-win-") as d:
                    z = ref_decks.fasthenry_run(a.fasthenry, d, deck, len(pp), 1e3, ("-p", "off"))
                for i, o in enumerate(offs):
                    z[i][i][0] -= o
                w = 2 * 3.141592653589793 * 1e3
                c[key] = {"segments": segs, "seconds": round(time.time() - t0), "r_ohm": sum(x[0] for q in z for x in q),
                          "l_h": sum(x[1] for q in z for x in q) / w}
                print(name, key, c[key], flush=True)
                W.store(res, RES)
        else:
            for h in hs if a.fastcap else []:
                key = f"fastcap {h:g}"
                if key in c:
                    continue
                t0 = time.time()
                # (on multiples of h: kisi's own bounds follow its raster)
                r = kicad_window.Raster(b, [round(x / h) * h for x in REFERENCE_BOUNDS.get(name, bounds)], h)
                with tempfile.TemporaryDirectory(prefix="kisi-win-") as d:
                    names, panels, depth = ref_decks.fastcap_deck(r, b, d)
                    nm, C = ref_decks.fastcap_run(a.fastcap, d, depth=depth)
                own = r.pad_island(b.find_pad(k["electrodes"][0][0]))
                c[key] = {"panels": panels, "seconds": round(time.time() - t0), "c_f": connected(r, b, nm, C, own)}
                print(name, key, c[key], flush=True)
                W.store(res, RES)
    for name, c in res.items():
        k = c["kisi"]
        print(f"\n{name}: window {k['bounds_mm']}, {k['seconds']} s")
        if "loop" in k:
            print(f"  kisi  R {k['loop']['r_dc_ohm'] * 1e3:.3f} mΩ  L {k['loop']['l_dc_h'] * 1e9:.3f} nH")
        else:
            x = k["couplings"][0]
            ours = {x["net"]: x["c_total_f"], **{t["net"]: t["c_f"] for t in x["to"][:5]}}
            print("  kisi  " + "  ".join(f"{n} {v * 1e15:.1f} fF" for n, v in ours.items()))
        for key, v in c.items():
            if key.startswith("fasthenry"):
                print(f"  {key} mm  R {v['r_ohm'] * 1e3:.3f} mΩ ({(k['loop']['r_dc_ohm'] / v['r_ohm'] - 1) * 100:+.1f} %)"
                      f"  L {v['l_h'] * 1e9:.3f} nH ({(k['loop']['l_dc_h'] / v['l_h'] - 1) * 100:+.1f} %)  {v['seconds']} s")
            if key.startswith("fastcap"):
                print(f"  {key} mm  " + "  ".join(
                    f"{n} {v['c_f'].get(n, 0) * 1e15:.1f} fF ({(x / v['c_f'][n] - 1) * 100:+.1f} %)" if v["c_f"].get(n) else f"{n} –"
                    for n, x in ours.items()) + f"  {v['seconds']} s")


if __name__ == "__main__":
    sys.exit(main())
