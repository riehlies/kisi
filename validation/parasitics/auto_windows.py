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
CASES = {
    "ts_u20_loop": ("ts", ["--loop", "C9,U20"], [0.15, 0.1]),
    "ts_u14_loop": ("ts", ["--loop", "U14,C117"], [0.15, 0.1]),
    "ts_u20_sw": ("ts", ["--net", "Net-(U20-SW)"], [0.07, 0.05]),
    "ts_buf_in": ("ts", ["--pad", "U1009_1.2", "--reference-pad", "U1009_1.17", "--stage", "es"], [0.07, 0.05]),
}


def kisi_run(kisi, board, args):
    pcb, cfg = W.BOARDS[board]
    t0 = time.time()
    p = subprocess.run([kisi, "parasitics", pcb, "--config", cfg] + args, capture_output=True, text=True, cwd=W.ROOT)
    out = json.loads(p.stdout)
    if "error" in out:
        raise SystemExit(f"{args}: {out['error']}")
    keep = {k: out[k] for k in ("window", "loop", "electrodes", "c_maxwell_f", "r_dc_ohm", "l_dc_h", "warnings") if k in out}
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
        b = W.board_of({"board": board})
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
            pads = [e[0] for e in k["electrodes"]]
            for h in hs if a.fastcap else []:
                key = f"fastcap {h:g}"
                if key in c:
                    continue
                t0 = time.time()
                r = kicad_window.Raster(b, bounds, h)
                with tempfile.TemporaryDirectory(prefix="kisi-win-") as d:
                    names, panels, depth = ref_decks.fastcap_deck(r, b, d)
                    nm, C = ref_decks.fastcap_run(a.fastcap, d, depth=depth)
                C = ref_decks.reduce_floating(nm, C, [r.pad_island(b.find_pad(p)) for p in pads])
                c[key] = {"panels": panels, "seconds": round(time.time() - t0), "c_maxwell_f": C.tolist()}
                print(name, key, c[key], flush=True)
                W.store(res, RES)
    for name, c in res.items():
        k = c["kisi"]
        print(f"\n{name}: window {k['bounds_mm']}, {k['seconds']} s")
        if "loop" in k:
            print(f"  kisi  R {k['loop']['r_dc_ohm'] * 1e3:.3f} mΩ  L {k['loop']['l_dc_h'] * 1e9:.3f} nH")
        else:
            print(f"  kisi  C {k['c_maxwell_f'][0][0] * 1e12:.4f} pF")
        for key, v in c.items():
            if key.startswith("fasthenry"):
                print(f"  {key} mm  R {v['r_ohm'] * 1e3:.3f} mΩ ({(k['loop']['r_dc_ohm'] / v['r_ohm'] - 1) * 100:+.1f} %)"
                      f"  L {v['l_h'] * 1e9:.3f} nH ({(k['loop']['l_dc_h'] / v['l_h'] - 1) * 100:+.1f} %)  {v['seconds']} s")
            if key.startswith("fastcap"):
                x = v["c_maxwell_f"][0][0]
                print(f"  {key} mm  C {x * 1e12:.4f} pF ({(k['c_maxwell_f'][0][0] / x - 1) * 100:+.1f} %)  {v['seconds']} s")


if __name__ == "__main__":
    sys.exit(main())
