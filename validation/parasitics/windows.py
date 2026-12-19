#!/usr/bin/env python3
"""Windows of the example boards for `kisi parasitics` against independent references (validation/parasitics.md).

Every window is defined once here (WINDOWS). The references come from the .kicad_pcb read by a separate reader
(kicad_window.py: its own s-expression parser, pad shapes and raster, not kisi's), as decks of MIT FastCap 2.0 and
FastHenry 3.0.1 (ref_decks.py), and from kisi's own independent DC path: the IR-drop solver (`kisi-validate pi-dc
--port`) on the board cut to the window by the same reader. kisi runs at every accuracy preset and with its
convergence settings (cell, window margin, boundary).

  windows.py references --fastcap EXE --fasthenry EXE --kisi-validate EXE [--only W,...] [--force]
        the references (hours on two cores; cached per run in results/windows_references.json, --force recomputes)
  windows.py kisi KISI [--only W,...] [--skip-mqs]
        kisi on every window: presets and convergence variants (results/windows_kisi.json)
  windows.py report
        the tables of validation/parasitics.md from the results
  windows.py summary
        the largest and median deviation per preset and quantity over the windows (data/accuracy.json)

The example boards: `sh tools/fetch_examples.sh examples`. numpy, scipy and matplotlib are needed.
"""
import argparse, json, math, os, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
# references and kisi's results apart, so that both can run at once
REFS = os.environ.get("KISI_WINDOWS_REFS") or os.path.join(HERE, "results", "windows_references.json")
KISIRES = os.path.join(HERE, "results", "windows_kisi.json")
BOARDS = {"ts": ("examples/Thunderscope_Rev5.3.kicad_pcb", "web/samples/ts.kisi.json"),
          "vna": ("examples/VNA.kicad_pcb", "web/samples/vna.kisi.json")}
PRESETS = ["fast", "standard", "fine"]

# ---- the windows --------------------------------------------------------------------------------------------------
# ports: PLUS,MINUS (current in at PLUS); loop: the ports are one loop (its R and L are the sums of the matrices);
# electrodes / reference: the pads of the capacitance matrix; frequencies of the MQS run (Hz).
WINDOWS = {
    "ts_u20_buck": {
        "board": "ts", "bounds": [180.5, 117.7, 183.5, 121.1],
        "about": "ThunderScope U20 (TPS62A02 buck, +VUSB to +1V0): the input loop C9 – U20 VIN/PGND, drawn tight "
                 "(3 × 3.4 mm) around C9 and U20 pins 1–3; the switch node's capacitance",
        "ports": ["C9.2,U20.3", "U20.1,C9.1"], "loop": True, "frequencies": [0, 1e6], "fasthenry_f": [1e3, 1e6],
        "electrodes": ["U20.2", "C9.2"], "reference": "U20.1",
    },
    "ts_u14_ldo": {
        "board": "ts", "bounds": [150.0, 96.1, 156.0, 99.2],
        "about": "ThunderScope U14 (LDO, +2V5_R_ACQ to +1V8_ACQ): output pin to the output capacitor C117 and back "
                 "on GND, with C118 beside it",
        "ports": ["U14.1,C117.2", "C117.1,U14.4"], "loop": True, "frequencies": [0, 1e6],
    },
    "ts_atten": {
        "board": "ts", "bounds": [112.0, 61.5, 117.5, 67.5],
        "about": "ThunderScope CH1 50× compensated attenuator (R1024, C1024, C1021, R1026, C1023): its three nodes",
        "electrodes": ["R1024_1.1", "R1024_1.2", "C1024_1.2"], "reference": "R1026_1.1",
        "fastcap_h": [0.05, 0.025],
    },
    "ts_bufin": {
        "board": "ts", "bounds": [120.5, 62.5, 127.5, 69.0],
        "about": "ThunderScope CH1 buffer U1009: BUF_IN (C1030, R1038, U1009 pin 2) and its small couplings to "
                 "BUF_OUT and the ±5 V supplies",
        "electrodes": ["U1009_1.2", "U1009_1.11", "U1009_1.1", "U1009_1.5"], "reference": "U1009_1.17",
        "fastcap_h": [0.07, 0.05],   # 0.035 mm needs about 5 GB
    },
    "vna_lo1": {
        "board": "vna", "bounds": [159.5, 108.6, 168.5, 113.2],
        "about": "LibreVNA LO1 supply filter: from the output capacitor C82 of IC19 (LDO) to the filter inductor L28 "
                 "(towards IC21), and C82's GND back to IC19 (IC19's output pin cannot be a port: it is two pad "
                 "instances, pin and tab)",
        "ports": ["C82.1,L28.1", "C82.2,IC19.1"], "frequencies": [0, 1e6],
        "fasthenry_h": [0.07],
    },
    "vna_rf_via": {
        "board": "vna", "bounds": [143.0, 130.0, 147.0, 133.2],
        "about": "LibreVNA RF_HBLB_PORT1: IC16 pin 13, the F.Cu trace, the via to In2.Cu with its stub and twelve "
                 "GND vias around it (the 3D reference case BV_vna_rf_hblb1, validation/vias.md)",
        "electrodes": ["IC16.13"], "reference": "IC16.12",
    },
}

FASTCAP_H = [0.05, 0.035]          # the reference raster (mm); Richardson-extrapolated (first order) from the last two
FASTHENRY_H = [0.05]
FASTHENRY_F = [1e3]


def load(path):
    return json.load(open(path, encoding="utf-8")) if os.path.exists(path) else {}


def store(res, path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(json.dumps(res, indent=1, ensure_ascii=False) + "\n")


def board_of(w):
    import kicad_window
    pcb, cfg = BOARDS[w["board"]]
    return kicad_window.Board(os.path.join(ROOT, pcb), os.path.join(ROOT, cfg))


# ---- references ---------------------------------------------------------------------------------------------------
def references(fastcap, fasthenry, validate, only, force):
    import numpy as np
    import kicad_window, ref_decks
    res = load(REFS)
    for name, w in WINDOWS.items():
        if only and name not in only:
            continue
        ref = res.setdefault(name, {})
        b = board_of(w)
        if "electrodes" in w:
            pads = w["electrodes"] + [w["reference"]]
            runs = ref.setdefault("fastcap", {})
            for h in w.get("fastcap_h", FASTCAP_H):
                key = f"{h:g}"
                if key in runs and not force:
                    continue
                t0 = time.time()
                r = kicad_window.Raster(b, w["bounds"], h)
                with tempfile.TemporaryDirectory(prefix="kisi-win-") as d:
                    names, panels, depth = ref_decks.fastcap_deck(r, b, d)
                    nm, C = ref_decks.fastcap_run(fastcap, d, depth=depth)
                isl = [r.pad_island(b.find_pad(p)) for p in pads]
                if len(set(isl)) != len(isl):
                    raise SystemExit(f"{name}: two electrodes on one island of the reference raster at {h} mm")
                A = ref_decks.reduce_floating(nm, C, isl)
                runs[key] = {"panels": panels, "depth": depth, "islands": len(nm), "seconds": round(time.time() - t0),
                             "c_maxwell_f": A.tolist()}
                print(f"{name} FastCap {h} mm: {panels} panels, {len(nm)} islands, {runs[key]['seconds']} s", flush=True)
                store(res, REFS)
        if "ports" in w:
            pp = [tuple(b.find_pad(x) for x in p.split(",")) for p in w["ports"]]
            runs = ref.setdefault("fasthenry", {})
            for h in w.get("fasthenry_h", FASTHENRY_H):
                r = None
                for contact in ("pad", "centre", "area"):
                    for f in w.get("fasthenry_f", FASTHENRY_F) if contact == "area" else FASTHENRY_F[:1]:
                        key = f"{h:g} {contact} {f:g}"
                        if key in runs and not force:
                            continue
                        if r is None:
                            r = kicad_window.Raster(b, w["bounds"], h)
                            isl = {r.pad_island(p) for pr in pp for p in pr}
                        deck, segs, offs = ref_decks.fasthenry_deck(r, b, isl, pp, contact=contact, grade=2.0)
                        t0 = time.time()
                        with tempfile.TemporaryDirectory(prefix="kisi-win-") as d:
                            # no preconditioner: the same matrices to 1e-6 on the buck coupon, 4 × faster
                            z = ref_decks.fasthenry_run(fasthenry, d, deck, len(pp), f, ("-p", "off"))
                        for i, o in enumerate(offs):   # the arms of an area contact
                            z[i][i][0] -= o
                        runs[key] = {"segments": segs, "seconds": round(time.time() - t0), "z_ohm": z}
                        print(f"{name} FastHenry {key}: {segs} segments, {runs[key]['seconds']} s", flush=True)
                        store(res, REFS)
            dc = ref.setdefault("ir_drop", {})
            if force or not dc:
                with tempfile.TemporaryDirectory(prefix="kisi-win-") as d:
                    pcb = os.path.join(d, "window.kicad_pcb")
                    kicad_window.write_window_board(b, w["bounds"], pcb)
                    for p in w["ports"]:
                        out = os.path.join(d, "dc.json")
                        subprocess.run([validate, "pi-dc", pcb, "--no-config", "--port", p, "--repeat", "1",
                                        "--fine", "2", "--json", out], check=True, capture_output=True, text=True)
                        row = json.load(open(out))["rails"][0]
                        dc[p] = {"r_ohm": row["max_drop_mv"] * 1e-3, "cell_mm": row["cell_mm"],
                                 "r_fine_ohm": row["fine"]["max_drop_mv"] * 1e-3, "fine_level": row["fine"]["level"]}
                        print(f"{name} IR drop {p}: {dc[p]['r_fine_ohm'] * 1e3:.4f} mΩ (cell/{2 ** dc[p]['fine_level']}),"
                              f" {dc[p]['r_ohm'] * 1e3:.4f} mΩ at {dc[p]['cell_mm']} mm", flush=True)
                store(res, REFS)
    return 0


# ---- kisi ---------------------------------------------------------------------------------------------------------
def kisi_args(name, w, stage, extra=()):
    pcb, cfg = BOARDS[w["board"]]
    a = ["parasitics", pcb, "--config", cfg, "--bounds", ",".join(f"{v:g}" for v in w["bounds"]), "--stage", stage]
    if stage == "es":
        for p in w["electrodes"]:
            a += ["--pad", p]
        a += ["--reference-pad", w["reference"]]
    else:
        for p in w["ports"]:
            a += ["--port", p]
        if stage == "mqs":
            a += ["--frequencies", ",".join(f"{f:g}" for f in w["frequencies"])]
    return a + list(extra)


def run_kisi(kisi, args, bounds=None):
    if bounds:
        i = args.index("--bounds")
        args = args[:i + 1] + [",".join(f"{v:g}" for v in bounds)] + args[i + 2:]
    t0 = time.time()
    p = subprocess.run([kisi] + args, capture_output=True, text=True, cwd=ROOT)
    secs = time.time() - t0
    try:
        out = json.loads(p.stdout)
    except ValueError:
        raise RuntimeError(f"kisi {' '.join(args)}: {p.stderr[-800:]}")
    if "error" in out:
        return {"error": out["error"], "seconds": round(secs, 1)}
    keep = {k: out[k] for k in ("c_maxwell_f", "electrodes", "r_dc_ohm", "l_dc_h", "frequencies_hz", "z_rl_ohm",
                                "warnings") if k in out}
    m = out.get("model", {})
    keep["model"] = {k: m.get(k) for k in ("cell_mm", "finest_cell_mm", "copper_cells", "islands", "raster_levels")}
    if "electric" in m:
        keep["model"]["voxels"] = m["electric"].get("voxels")
    keep["accuracy"] = out.get("accuracy", {}).get("r_ac")
    keep["seconds"] = round(secs, 1)
    return keep


def variants(w):
    """kisi's convergence settings: (label, extra args, bounds)."""
    x0, y0, x1, y1 = w["bounds"]
    base = max(x1 - x0, y1 - y0) / 16      # standard's base cell (docs/cli.md)
    out = [("cell ×0.7", ["--cell-mm", f"{max(0.1, base * 0.7):.4g}"], None),
           ("cell ×1.4", ["--cell-mm", f"{min(0.5, base * 1.4):.4g}"], None),
           ("margin +0.5 mm", [], [x0 - 0.5, y0 - 0.5, x1 + 0.5, y1 + 0.5])]
    return out


def kisi_runs(kisi, only, skip_mqs, force=False):
    res = load(KISIRES)
    for name, w in WINDOWS.items():
        if only and name not in only:
            continue
        k = res.setdefault(name, {})
        if force:
            k.clear()
        stages = (["es"] if "electrodes" in w else []) + (["ms"] if "ports" in w else [])
        for stage in stages:
            todo = [(f"{stage} {p}", ["--accuracy", p], None) for p in PRESETS]
            todo += [(f"{stage} standard {label}", extra, bounds) for label, extra, bounds in variants(w)]
            if stage == "es":
                side = max(w["bounds"][2] - w["bounds"][0], w["bounds"][3] - w["bounds"][1])
                todo += [("es standard boundary grounded", ["--boundary", "grounded"], None),
                         ("es standard air ×2", ["--air-mm", f"{4 * side:g}"], None)]
            for key, extra, bounds in todo:
                if key in k:
                    continue
                k[key] = run_kisi(kisi, kisi_args(name, w, stage, extra), bounds)
                print(f"{name} {key}: {k[key]['seconds']} s {k[key].get('error', '')}", flush=True)
                store(res, KISIRES)
        if "ports" in w and not skip_mqs and "mqs standard" not in k:
            k["mqs standard"] = run_kisi(kisi, kisi_args(name, w, "mqs"))
            print(f"{name} mqs standard: {k['mqs standard']['seconds']} s", flush=True)
        store(res, KISIRES)
    return 0


# ---- the comparison -----------------------------------------------------------------------------------------------
def c_quantities(w, C):
    """{label: F}: the self capacitances, the couplings between electrodes and to the reference."""
    names = w["electrodes"] + [w["reference"]]
    q = {}
    n = len(names)
    for i in range(n - 1):
        q[f"C {names[i]}"] = C[i][i]
    for i in range(n):
        for j in range(i + 1, n):
            q[f"C {names[i]}–{names[j]}"] = -C[i][j]
    return q


def rl_quantities(w, r, l):
    q = {}
    n = len(w["ports"])
    for i in range(n):
        q[f"R {w['ports'][i]}"] = r[i][i]
        if l is not None:
            q[f"L {w['ports'][i]}"] = l[i][i]
    if w.get("loop") and n > 1:
        q["R loop"] = sum(r[i][j] for i in range(n) for j in range(n))
        if l is not None:
            q["L loop"] = sum(l[i][j] for i in range(n) for j in range(n))
    return q


def z_quantities(w, z, f):
    r = [[c[0] for c in row] for row in z]
    l = [[c[1] / (2 * math.pi * f) for c in row] for row in z]
    return rl_quantities(w, r, l)


def reference_values(w, ref):
    """{quantity: (value, uncertainty %, source)}."""
    out = {}
    fc = ref.get("fastcap", {})
    if fc:
        hs = sorted(fc, key=float, reverse=True)
        qs = [c_quantities(w, fc[h]["c_maxwell_f"]) for h in hs]
        for k in qs[-1]:
            if len(qs) >= 2:
                h1, h2 = float(hs[-2]), float(hs[-1])
                a, b = qs[-2][k], qs[-1][k]
                ext = b + (b - a) * h2 / (h1 - h2)       # first order in h (the coupons converge so)
                out[k] = (ext, abs(ext - b) / abs(ext) * 100, f"FastCap {hs[-2]}/{hs[-1]} mm, extrapolated")
            else:
                out[k] = (qs[-1][k], float("nan"), f"FastCap {hs[-1]} mm")
    fh = ref.get("fasthenry", {})
    for key, run in fh.items():
        h, contact, f = key.split()
        q = z_quantities(w, run["z_ohm"], float(f))
        for k, v in q.items():
            if k.startswith("R") and float(f) > 1e3:
                continue
            lab = f"{k} ({'DC' if float(f) <= 1e3 else f'{float(f):.0e}'.replace('+0', '')})"
            out[f"{lab} FastHenry {contact}"] = (v, float("nan"), f"FastHenry {h} mm, contact {contact}")
    for p, d in ref.get("ir_drop", {}).items():
        out[f"R {p} (DC) IR drop"] = (d["r_fine_ohm"], abs(d["r_fine_ohm"] - d["r_ohm"]) / d["r_fine_ohm"] * 100,
                                      "kisi IR drop on the cut board")
    return out


def kisi_values(w, k):
    out = {}
    for key, run in k.items():
        if "error" in run:
            continue
        out[key] = {}
        if "c_maxwell_f" in run:
            out[key] = c_quantities(w, run["c_maxwell_f"])
        elif "r_dc_ohm" in run:
            q = rl_quantities(w, run["r_dc_ohm"], run["l_dc_h"])
            out[key] = {f"{n} (DC)": v for n, v in q.items()}
        if "z_rl_ohm" in run:
            for f, z in zip(run["frequencies_hz"], run["z_rl_ohm"]):
                if f > 0:
                    out[key].update({f"{n} ({f:.0e})".replace("+0", ""): v for n, v in z_quantities(w, z, f).items()
                                     if n.startswith("L")})
                else:
                    out[key].update({f"{n} (DC)": v for n, v in z_quantities(w, z, 1.0).items() if n.startswith("R")})
    return out


def kind(q, C):
    """The accuracy.json quantity a comparison counts for (c_small_coupling_pct below a tenth of the smaller of the
    two self capacitances)."""
    if q.startswith("C"):
        if "–" in q:
            a, b = q[2:].split("–")
            selfs = [v for k, v in C.items() if k in (f"C {a}", f"C {b}")]
            return "c_small_coupling_pct" if selfs and C[q] < 0.1 * min(selfs) else "c_pct"
        return "c_pct"
    return "l_pct" if q.startswith("L") else "r_dc_pct"


def comparisons():
    """Per window and quantity: the reference, its bounds, kisi per preset (deviation %), its convergence."""
    refs, kres = load(REFS), load(KISIRES)
    out = {}
    for name, w in WINDOWS.items():
        ref, k = reference_values(w, refs.get(name, {})), kisi_values(w, kres.get(name, {}))
        rows = {}
        for rk, (rv, unc, src) in ref.items():
            if " FastHenry " in rk and not rk.endswith(" area"):
                continue
            if rk.endswith(" IR drop"):
                continue
            base = rk.split(" FastHenry")[0]
            stage = "es" if rk.startswith("C") else "ms"
            if "(1e6)" in base:
                stage = "mqs"
            row = {"reference": rv, "uncertainty_pct": None if unc != unc else round(unc, 2), "source": src}
            for c in ("pad", "centre"):
                alt = ref.get(base + f" FastHenry {c}")
                if alt:
                    row[f"fasthenry_{c}"] = alt[0]
            ir = ref.get(f"{base} IR drop")
            if ir:
                row["ir_drop"] = ir[0]
            for p in PRESETS + ["standard"] if stage != "mqs" else ["standard"]:
                v = k.get(f"{stage} {p}", {}).get(base)
                if v is not None:
                    row[p] = {"kisi": v, "err_pct": round((v - rv) / abs(rv) * 100, 2)}
            std = k.get(f"{stage} standard", {}).get(base)
            if std:
                conv = {}
                for key, run in k.items():
                    if key.startswith(f"{stage} standard ") and base in run:
                        conv[key.split(" standard ")[1]] = round((run[base] - std) / abs(std) * 100, 2)
                row["convergence_pct"] = conv
            rows[base] = row
        cs = {q: r["reference"] for q, r in rows.items() if q.startswith("C")}
        for q, r in rows.items():
            r["kind"] = kind(q, cs)
        out[name] = rows
    return out


def report():
    comp = comparisons()
    lines = []
    fmt = lambda q, v: f"{v * (1e15 if q.startswith('C') else 1e3 if q.startswith('R') else 1e9):.4g}"
    unit = lambda q: "fF" if q.startswith("C") else "mΩ" if q.startswith("R") else "nH"
    for name, rows in comp.items():
        w = WINDOWS[name]
        lines += [f"#### `{name}`", "", w["about"] + f"; window {', '.join(f'{v:g}' for v in w['bounds'])}.", ""]
        if not rows:
            continue
        lines.append("| quantity | reference | fast | standard | fine | cell ×0.7 / ×1.4 |")
        lines.append("|---|---|---|---|---|---|")
        for q, r in rows.items():
            ref = f"{fmt(q, r['reference'])} {unit(q)}" + (f" ±{r['uncertainty_pct']:.1f} %" if r["uncertainty_pct"] else "")
            if "fasthenry_pad" in r:
                ref += f" (pad {fmt(q, r['fasthenry_pad'])}, centre {fmt(q, r['fasthenry_centre'])})"
            if "ir_drop" in r:
                ref += f"; IR drop {fmt(q, r['ir_drop'])}"
            cells = [f"{r[p]['err_pct']:+.1f} %" if p in r else "–" for p in PRESETS]
            cv = r.get("convergence_pct", {})
            cells.append(" / ".join(f"{cv[c]:+.1f} %" for c in ("cell ×0.7", "cell ×1.4") if c in cv) or "–")
            lines.append(f"| {q}{' (small)' if r['kind'] == 'c_small_coupling_pct' else ''} | {ref} | " + " | ".join(cells) + " |")
        lines.append("")
    print("\n".join(lines))
    return 0


def summary():
    """The largest deviation per preset and accuracy.json quantity over the windows."""
    comp = comparisons()
    agg = {}
    for name, rows in comp.items():
        for q, r in rows.items():
            for p in PRESETS:
                if p in r:
                    k = r["kind"] + (" (1 MHz)" if "(1e6)" in q else "")
                    a = agg.setdefault(k, {}).setdefault(p, [])
                    a.append((abs(r[p]["err_pct"]), f"{name} {q}", r.get("uncertainty_pct")))
    for k, by in agg.items():
        for p in PRESETS:
            if p in by:
                worst = max(by[p])
                med = sorted(x[0] for x in by[p])[len(by[p]) // 2]
                print(f"{k:24} {p:8} n={len(by[p]):2} median {med:5.1f} %  max {worst[0]:5.1f} % ({worst[1]}"
                      + (f", reference ±{worst[2]} %" if worst[2] else "") + ")")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("references")
    r.add_argument("--fastcap", required=True)
    r.add_argument("--fasthenry", required=True)
    r.add_argument("--kisi-validate", required=True)
    r.add_argument("--only", default="")
    r.add_argument("--force", action="store_true")
    k = sub.add_parser("kisi")
    k.add_argument("kisi")
    k.add_argument("--only", default="")
    k.add_argument("--skip-mqs", action="store_true")
    sub.add_parser("report")
    sub.add_parser("summary")
    a = ap.parse_args()
    only = set(a.only.split(",")) - {""} if hasattr(a, "only") else set()
    if a.cmd == "references":
        return references(os.path.abspath(a.fastcap), os.path.abspath(a.fasthenry), os.path.abspath(a.kisi_validate),
                          only, a.force)
    if a.cmd == "kisi":
        return kisi_runs(os.path.abspath(a.kisi), only, a.skip_mqs)
    if a.cmd == "summary":
        return summary()
    return report()


if __name__ == "__main__":
    sys.exit(main())
