#!/usr/bin/env python3
"""Run time and memory of `kisi parasitics`, MIT FastCap 2.0 and FastHenry 3.0.1 at equal accuracy
(validation/parasitics.md, "Performance"). Measurement only: the windows, their references and the decks are those
of windows.py, ref_decks.py and coupons.py, unchanged.

Every solver run is timed the same way, by `/usr/bin/time -v` (wall time, user + system time, maximum resident set
size), one run at a time; runs under 5 s are repeated three times (the median time, the largest memory). kisi runs
twice per setting: as it starts (all cores; `--workers` = the cores for `mqs`) and pinned to one core
(`taskset -c 0`, KISI_THREADS=1, RAYON_NUM_THREADS=1, `--workers 1`), as FastCap and FastHenry are
single-threaded; kisi.mjs (WebAssembly in Node) at `standard`. The reference decks are written by Python before
the solver starts (not timed); kisi's time includes reading the board.

  bench.py run TARGET --kisi EXE --kisi-mjs FILE --fastcap EXE --fasthenry EXE --out FILE [--budget-min N]
        one window of windows.py (or `coupons`): kisi's presets and cell scalings, FastCap's panel sizes or
        FastHenry's meshes from coarse to fine; a setting whose predicted time or memory exceeds what is left is
        skipped and recorded
  bench.py dump FILE [--summary FILE]
        the result between ===BENCH-JSON-BEGIN TARGET=== and ===BENCH-JSON-END=== (for the job's log), and a short
        Markdown table (the job summary)
  bench.py merge LOG... [--run-id ID]
        the results from job logs (`gh run view ID --log`) into results/bench.json
  bench.py evaluate [--md FILE] [--svg-dir DIR]
        time and memory to reach 10 / 5 / 2 % per window, quantity and tool, the ratios; tables and plots

numpy, scipy and matplotlib are needed (kicad_window.py, ref_decks.py; the plots of `evaluate`).
"""
import argparse, json, math, os, platform, re, signal, statistics, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import windows  # noqa: E402

RESULTS = os.path.join(HERE, "results", "bench.json")
BEGIN, END = "===BENCH-JSON-BEGIN {}===", "===BENCH-JSON-END==="
LEVELS = [10.0, 5.0, 2.0]
KISI_PRESETS = ["fast", "standard", "fine"]
KISI_CELL = [2.0, 1.4, 0.7, 0.5]                 # × standard's base cell (the window's longer side / 16)
FASTCAP_H = [0.2, 0.14, 0.1, 0.07, 0.05, 0.035]  # mm, with each window's own reference rasters (windows.py)
FASTHENRY_H = [0.2, 0.14, 0.1, 0.07, 0.05, 0.035]   # 0.035: finer than the references
COUPON_PITCH = [0.5, 0.25, 0.125, 0.0625]        # coupons.py's FastCap sweep
COUPON_FIL = [(1, 1), (3, 3), (5, 3), (7, 5), (11, 7), (17, 9)]   # FastHenry filaments across × through a strip
REPEAT_BELOW_S = 5.0
KISI_RUN_MAX_S = 20 * 60


# ---- measuring ----------------------------------------------------------------------------------------------------
def _time_file(path):
    t = open(path, encoding="utf-8", errors="replace").read()
    def num(label):
        m = re.search(re.escape(label) + r":\s*([\d.:]+)", t)
        return m[1] if m else None
    wall = num("Elapsed (wall clock) time (h:mm:ss or m:ss)")
    secs = 0.0
    for part in (wall or "0").split(":"):
        secs = secs * 60 + float(part)
    return {"wall_s": secs, "cpu_s": float(num("User time (seconds)") or 0) + float(num("System time (seconds)") or 0),
            "rss_mb": int(num("Maximum resident set size (kbytes)") or 0) / 1024.0,
            "exit": int(num("Exit status") or 0)}


def measure_once(cmd, cwd, env=None, timeout=None, pin=False):
    with tempfile.NamedTemporaryFile(prefix="kisi-bench-", suffix=".time", delete=False) as tf:
        tpath = tf.name
    full = (["taskset", "-c", "0"] if pin else []) + ["/usr/bin/time", "-v", "-o", tpath] + list(cmd)
    p = subprocess.Popen(full, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                         start_new_session=True)
    try:
        out, err = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        os.unlink(tpath)
        return {"timeout_s": timeout}, "", ""
    m = _time_file(tpath)
    os.unlink(tpath)
    return m, out, err


def measure(cmd, cwd, env=None, timeout=None, pin=False):
    """(measurement, stdout, stderr) of the last run; runs under REPEAT_BELOW_S three times."""
    m, out, err = measure_once(cmd, cwd, env, timeout, pin)
    if "timeout_s" in m or m["exit"] or m["wall_s"] >= REPEAT_BELOW_S:
        m["repeats"] = 1
        return m, out, err
    ms = [m]
    for _ in range(2):
        mm, out, err = measure_once(cmd, cwd, env, timeout, pin)
        ms.append(mm)
    return {"wall_s": statistics.median(x["wall_s"] for x in ms), "cpu_s": statistics.median(x["cpu_s"] for x in ms),
            "rss_mb": max(x["rss_mb"] for x in ms), "exit": max(x["exit"] for x in ms), "repeats": 3,
            "wall_all_s": [x["wall_s"] for x in ms]}, out, err


def system_info():
    cpu = ""
    for line in open("/proc/cpuinfo", encoding="utf-8"):
        if line.startswith("model name"):
            cpu = line.split(":", 1)[1].strip()
            break
    mem = 0
    for line in open("/proc/meminfo", encoding="utf-8"):
        if line.startswith("MemTotal"):
            mem = int(line.split()[1]) // 1024
    def cmd(*a):
        try:
            return subprocess.run(a, capture_output=True, text=True, cwd=ROOT).stdout.strip().splitlines()[0]
        except (OSError, IndexError):
            return None
    version = re.search(r'^version = "([^"]+)"', open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8").read(), re.M)
    solvers = open(os.path.join(HERE, "build_solvers.sh"), encoding="utf-8").read()
    return {"cpu": cpu, "cpus": os.cpu_count(), "mem_total_mb": mem, "kernel": platform.release(),
            "runner": os.environ.get("RUNNER_NAME"), "image": f"{os.environ.get('ImageOS', '')} {os.environ.get('ImageVersion', '')}".strip(),
            "kisi": version[1] if version else None, "commit": cmd("git", "rev-parse", "--short", "HEAD"),
            "rustc": cmd("rustc", "--version"), "node": cmd("node", "--version"), "gcc": cmd("gcc", "--version"),
            "python": platform.python_version(),
            "fastcap": "FastCap 2.0, ediloren/FastCap2 " + re.search(r"FASTCAP_COMMIT=(\w{7})", solvers)[1],
            "fasthenry": "FastHenry 3.0.1, ediloren/FastHenry2 " + re.search(r"FASTHENRY_COMMIT=(\w{7})", solvers)[1]}


class Budget:
    def __init__(self, minutes):
        self.end = time.time() + minutes * 60

    def left(self):
        return self.end - time.time()


def mem_total_mb():
    for line in open("/proc/meminfo", encoding="utf-8"):
        if line.startswith("MemTotal"):
            return int(line.split()[1]) / 1024
    return 8192


class Family:
    """A solver's sweep from coarse to fine: predicts the next run's time and memory from its size (panels,
    segments) by the power law of the last two runs."""

    def __init__(self):
        self.pts = []

    def add(self, size, m):
        if size and "wall_s" in m and not m.get("exit"):
            self.pts.append((size, m["wall_s"], m["rss_mb"]))

    def predict(self, size):
        if not self.pts or not size:
            return None, None
        s1, t1, r1 = self.pts[-1]
        if len(self.pts) >= 2 and self.pts[-2][0] != s1:
            s0, t0, r0 = self.pts[-2]
            a = min(3.0, max(1.0, math.log(max(t1, 0.05) / max(t0, 0.05)) / math.log(s1 / s0)))
            b = min(2.0, max(0.7, math.log(max(r1, 1) / max(r0, 1)) / math.log(s1 / s0)))
        else:
            a, b = 2.0, 1.2
        q = size / s1
        return t1 * q ** a, r1 * q ** b


# ---- quantities ---------------------------------------------------------------------------------------------------
def window_reference(name):
    """{quantity: [value, uncertainty %]} of a window: FastCap extrapolated, FastHenry with kisi's area contact at
    1 kHz (DC) and, for the U20 loop, 1 MHz (R and L) – windows.py's references, unchanged."""
    w = windows.WINDOWS[name]
    refs = windows.load(windows.REFS).get(name, {})
    out = {}
    for k, (v, unc, _) in windows.reference_values(w, refs).items():
        if k.startswith("C"):
            out[k] = [v, 0.0 if unc != unc else unc]
    for key, run in refs.get("fasthenry", {}).items():
        h, contact, f = key.split()
        if contact != "area":
            continue
        lab = "DC" if float(f) <= 1e3 else "1e6"
        for q, v in windows.z_quantities(w, run["z_ohm"], float(f)).items():
            out[f"{q} ({lab})"] = [v, 0.0]
    return out


def coupon_reference():
    import coupons
    ref = json.load(open(os.path.join(HERE, "references.json"), encoding="utf-8"))
    out = {}
    for name, q in coupons.reference_quantities(ref).items():
        if name == "plated_via":
            continue
        for k, (v, unc) in q.items():
            if "εA/d" in k:
                continue
            out[f"{name} {k}"] = [v, unc]
    return out


def classify(q):
    """The quantity class a row of the tables counts for."""
    if q.endswith("(1e6)"):
        return "R 1 MHz" if q.startswith("R") else "L 1 MHz"
    if q.endswith("(DC)"):
        return "R DC" if q.startswith("R") else "L DC"
    if q.startswith("C") or " C1" in q:
        return "C"
    tail = q.split()[-1]            # coupons: "<coupon> R loop 1e3"
    if " R" in q:
        return "R DC" if tail == "1e3" else "R AC"
    return "L"


def small_couplings(ref):
    """The couplings below a tenth of the smaller self capacitance (windows.kind)."""
    cs = {q: v[0] for q, v in ref.items() if q.startswith("C")}
    return {q for q in cs if windows.kind(q, cs) == "c_small_coupling_pct"} | {q for q in ref if " C13 " in q}


# ---- one window ---------------------------------------------------------------------------------------------------
def kisi_env(single):
    env = dict(os.environ)
    if single:
        env.update(KISI_THREADS="1", RAYON_NUM_THREADS="1")
    return env


def kisi_settings(w, stage):
    x0, y0, x1, y1 = w["bounds"]
    base = min(0.5, max(0.1, max(x1 - x0, y1 - y0) / 16))
    out = [(p, ["--accuracy", p]) for p in KISI_PRESETS]
    out += [(f"standard cell ×{s:g}", ["--cell-mm", f"{base * s:.4g}"]) for s in KISI_CELL]
    if stage != "es":   # R and L: finer still (cheap; the electric grid makes it costly for C)
        out += [("standard cell ×0.35", ["--cell-mm", f"{base * 0.35:.4g}"]),
                ("fine cell ×0.5", ["--accuracy", "fine", "--cell-mm", f"{base * 0.5:.4g}"])]
    return out


def parse_kisi(stdout):
    try:
        out = json.loads(stdout)
    except ValueError:
        return {"error": "no JSON"}
    return out


def window_quantities(name, stage, out):
    w = windows.WINDOWS[name]
    if "error" in out:
        return None
    if stage == "es":
        return windows.c_quantities(w, out["c_maxwell_f"])
    if stage == "ms":
        return {f"{q} (DC)": v for q, v in windows.rl_quantities(w, out["r_dc_ohm"], out["l_dc_h"]).items()}
    fs = out["frequencies_hz"]
    z = out["z_rl_ohm"][fs.index(1e6)]
    return {f"{q} (1e6)": v for q, v in windows.z_quantities(w, z, 1e6).items()}


def model_size(out):
    m = out.get("model", {}) if isinstance(out, dict) else {}
    s = {k: m.get(k) for k in ("cell_mm", "finest_cell_mm", "copper_cells") if m.get(k) is not None}
    if isinstance(m.get("electric"), dict) and m["electric"].get("voxels"):
        s["voxels"] = m["electric"]["voxels"]
    mag = m.get("magnetic") if isinstance(m.get("magnetic"), dict) else {}
    for k in ("filaments", "branches", "nodes"):
        if k in mag:
            s[k] = mag[k]
    return s


class Recorder:
    def __init__(self, target, path, ref):
        self.path = path
        self.res = {"target": target, "system": system_info(), "reference": ref, "runs": [],
                    "started": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
        self.save()

    def add(self, run):
        self.res["runs"].append(run)
        self.save()
        q = run.get("quantities") or {}
        state = run.get("error") or run.get("skipped") or (f"timeout {run['timeout_s']} s" if "timeout_s" in run else "")
        print(f"{run['tool']:9} {run.get('mode', ''):6} {run['stage']:4} {run['setting']:22} "
              f"{run.get('wall_s', float('nan')):9.2f} s {run.get('rss_mb', float('nan')):8.1f} MB "
              f"{len(q):3} q  {state}", flush=True)

    def save(self):
        self.res["finished"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        os.makedirs(os.path.dirname(os.path.abspath(self.path)), exist_ok=True)
        with open(self.path, "w", encoding="utf-8") as f:
            json.dump(self.res, f, indent=1, ensure_ascii=False)


def run_kisi_sweep(rec, name, kisi, mjs, budget, kisi_share):
    w = windows.WINDOWS[name]
    stages = (["es"] if "electrodes" in w else []) + (["ms"] if "ports" in w else [])
    if 1e6 in w.get("fasthenry_f", []):
        stages.append("mqs")
    cpus = len(os.sched_getaffinity(0))
    stop = time.time() + kisi_share * 60
    for stage in stages:
        for label, extra in kisi_settings(w, stage):
            args = windows.kisi_args(name, w, "ms" if stage == "mqs" else stage, extra)
            if stage == "mqs":
                args[args.index("--stage") + 1] = "mqs"
                args += ["--frequencies", "1e6"]
            timed_out = False
            for mode in ("1t", "all"):
                run = {"tool": "kisi", "mode": mode, "stage": stage, "setting": label, "args": args[4:]}
                if timed_out or time.time() > stop or budget.left() < 120:
                    run["skipped"] = "timed out on one core" if timed_out else "kisi's share of the job's budget"
                    rec.add(run)
                    continue
                a = list(args) + (["--workers", "1" if mode == "1t" else str(cpus)] if stage == "mqs" else [])
                m, out, err = measure([kisi] + a, ROOT, kisi_env(mode == "1t"),
                                      min(KISI_RUN_MAX_S, budget.left() - 60), pin=mode == "1t")
                run.update(m)
                if "timeout_s" in m:
                    timed_out = True
                else:
                    o = parse_kisi(out)
                    run["quantities"] = window_quantities(name, stage, o)
                    run["model"] = model_size(o)
                    if "error" in o:
                        run["error"] = str(o["error"])[:300] + (err[-300:] if o["error"] == "no JSON" else "")
                rec.add(run)
        # kisi.mjs: one setting (standard)
        if mjs:
            args = windows.kisi_args(name, w, "ms" if stage == "mqs" else stage, ["--accuracy", "standard"])
            if stage == "mqs":
                args[args.index("--stage") + 1] = "mqs"
                args += ["--frequencies", "1e6"]
            run = {"tool": "kisi.mjs", "mode": "wasm", "stage": stage, "setting": "standard", "args": args[4:]}
            if budget.left() < 300:
                run["skipped"] = "budget"
            else:
                m, out, err = measure(["node", mjs] + args, ROOT, None, min(KISI_RUN_MAX_S, budget.left() - 60))
                run.update(m)
                if "timeout_s" not in m:
                    o = parse_kisi(out)
                    run["quantities"] = window_quantities(name, stage, o)
                    if "error" in o:
                        run["error"] = str(o["error"])[:300] + (err[-300:] if o["error"] == "no JSON" else "")
            rec.add(run)


def run_fastcap_sweep(rec, name, fastcap, budget):
    import kicad_window, ref_decks
    w = windows.WINDOWS[name]
    b = windows.board_of(w)
    pads = w["electrodes"] + [w["reference"]]
    hs = sorted(set(FASTCAP_H) | set(w.get("fastcap_h", windows.FASTCAP_H)), reverse=True)
    fam, mem = Family(), mem_total_mb()
    for h in hs:
        run = {"tool": "FastCap", "mode": "1t", "stage": "es", "setting": f"{h:g} mm", "h_mm": h}
        if budget.left() < 300:
            run["skipped"] = "budget"
            rec.add(run)
            continue
        with tempfile.TemporaryDirectory(prefix="kisi-bench-") as d:
            try:
                r = kicad_window.Raster(b, w["bounds"], h)
                names, panels, depth = ref_decks.fastcap_deck(r, b, d)
                isl = [r.pad_island(b.find_pad(p)) for p in pads]
            except Exception as e:                      # noqa: BLE001 – recorded, the sweep goes on
                run["error"] = f"deck: {e}"[:300]
                rec.add(run)
                continue
            run.update(size=panels, depth=depth)
            if len(set(isl)) != len(isl) or None in isl:
                run["error"] = "two electrodes on one island of the raster (or none)"
                rec.add(run)
                continue
            pt, pm = fam.predict(panels)
            run.update(predicted_s=pt, predicted_mb=pm)
            if pt and (pt > budget.left() - 120 or pm > 0.85 * mem):
                run["skipped"] = f"predicted {pt:.0f} s, {pm:.0f} MB; left {budget.left():.0f} s, {mem:.0f} MB"
                rec.add(run)
                continue
            # as the references (ref_decks.fastcap_run): expansion order 2, tolerance 1e-3, the deck's depth
            m, out, err = measure([fastcap, "-lwindow.lst", "-t0.001", "-o2", f"-d{depth}"], d, None,
                                  budget.left() - 60)
            run.update(m)
            fam.add(panels, m)
            if "timeout_s" not in m:
                try:
                    nm, C = ref_decks.fastcap_parse(out, err)
                    A = ref_decks.reduce_floating(nm, C, isl)
                    run["quantities"] = windows.c_quantities(w, A.tolist())
                except Exception as e:                  # noqa: BLE001
                    run["error"] = f"FastCap: {e}"[:300]
        rec.add(run)


def parse_zc(path, nports):
    z = []
    part = open(path, encoding="utf-8").read().split("Impedance matrix for frequency = ")[1]
    for row in part.splitlines()[1:nports + 1]:
        vals = re.findall(r"([-+]?[\d.eE+-]+)\s*([-+]\s*[\d.eE+-]+)j", row)
        z.append([[float(a), float(bb.replace(" ", ""))] for a, bb in vals])
    return z


def run_fasthenry_sweep(rec, name, fasthenry, budget):
    import kicad_window, ref_decks
    w = windows.WINDOWS[name]
    b = windows.board_of(w)
    pp = [tuple(b.find_pad(x) for x in p.split(",")) for p in w["ports"]]
    hs = sorted(set(FASTHENRY_H) | set(w.get("fasthenry_h", windows.FASTHENRY_H)), reverse=True)
    mem = mem_total_mb()
    for f in w.get("fasthenry_f", windows.FASTHENRY_F):
        fam = Family()
        stage, lab = ("ms", "DC") if f <= 1e3 else ("mqs", "1e6")
        for h in hs:
            run = {"tool": "FastHenry", "mode": "1t", "stage": stage, "setting": f"{h:g} mm", "h_mm": h,
                   "frequency_hz": f}
            if budget.left() < 300:
                run["skipped"] = "budget"
                rec.add(run)
                continue
            with tempfile.TemporaryDirectory(prefix="kisi-bench-") as d:
                try:
                    r = kicad_window.Raster(b, w["bounds"], h)
                    isl = {r.pad_island(p) for pr in pp for p in pr}
                    deck, segs, offs = ref_decks.fasthenry_deck(r, b, isl, pp, contact="area", grade=2.0)
                except Exception as e:                  # noqa: BLE001
                    run["error"] = f"deck: {e}"[:300]
                    rec.add(run)
                    continue
                run["size"] = segs
                pt, pm = fam.predict(segs)
                run.update(predicted_s=pt, predicted_mb=pm)
                if pt and (pt > budget.left() - 120 or pm > 0.85 * mem):
                    run["skipped"] = f"predicted {pt:.0f} s, {pm:.0f} MB; left {budget.left():.0f} s, {mem:.0f} MB"
                    rec.add(run)
                    continue
                open(os.path.join(d, "window.inp"), "w").write(deck + f".freq fmin={f:g} fmax={f:g} ndec=1\n.end\n")
                # as the references (windows.py): no preconditioner
                m, out, err = measure([fasthenry, "window.inp", "-p", "off"], d, None, budget.left() - 60)
                run.update(m)
                fam.add(segs, m)
                zc = os.path.join(d, "Zc.mat")
                if "timeout_s" not in m:
                    if m.get("exit") or not os.path.exists(zc):
                        run["error"] = "FastHenry: " + (out + err)[-300:]
                    else:
                        z = parse_zc(zc, len(pp))
                        for i, o in enumerate(offs):
                            z[i][i][0] -= o
                        run["quantities"] = {f"{q} ({lab})": v for q, v in windows.z_quantities(w, z, f).items()}
            rec.add(run)


# ---- the coupons --------------------------------------------------------------------------------------------------
def run_coupons(rec, kisi, mjs, fastcap, fasthenry, budget):
    import coupons
    cpus = len(os.sched_getaffinity(0))
    for name, c in coupons.COUPONS.items():
        if name == "plated_via":
            continue
        board = os.path.join(HERE, "coupons", f"{name}.kicad_pcb")
        stage = "es" if "plates" in c else "mqs"
        x0, y0, x1, y1 = c["window"]
        base = min(0.5, max(0.1, max(x1 - x0, y1 - y0) / 16))
        settings = [(p, ["--accuracy", p]) for p in KISI_PRESETS]
        settings += [(f"standard cell ×{s:g}", ["--cell-mm", f"{base * s:.4g}"]) for s in KISI_CELL]
        base_args = ["parasitics", board, "--bounds", ",".join(f"{v:g}" for v in c["window"]), *coupons.KISI[name]]
        for label, extra in settings + [("standard (kisi.mjs)", ["--accuracy", "standard"])]:
            for mode in (("wasm",) if "kisi.mjs" in label else ("1t", "all")):
                a = base_args + extra + (["--workers", "1" if mode == "1t" else str(cpus)] if stage == "mqs" else [])
                run = {"tool": "kisi.mjs" if mode == "wasm" else "kisi", "mode": mode, "stage": stage,
                       "setting": label.replace(" (kisi.mjs)", ""), "coupon": name, "args": a[2:]}
                if mode == "wasm" and not mjs:
                    continue
                cmd = (["node", mjs] if mode == "wasm" else [kisi]) + a
                m, out, err = measure(cmd, ROOT, kisi_env(mode == "1t"), min(KISI_RUN_MAX_S, budget.left() - 60),
                                      pin=mode == "1t")
                run.update(m)
                if "timeout_s" not in m:
                    o = parse_kisi(out)
                    if "error" in o:
                        run["error"] = str(o["error"])[:300]
                    else:
                        run["quantities"] = {f"{name} {k}": v for k, v in coupons.kisi_quantities(name, o).items()}
                rec.add(run)
        with tempfile.TemporaryDirectory(prefix="kisi-bench-") as d:
            if "plates" in c:
                for p in COUPON_PITCH:
                    n = coupons.fastcap_deck(d, c, p)
                    run = {"tool": "FastCap", "mode": "1t", "stage": stage, "setting": f"{p:g} mm", "coupon": name,
                           "h_mm": p}
                    # as coupons.fastcap_matrix: expansion order 4, tolerance 1e-4
                    m, out, err = measure([fastcap, "-lcoupon.lst", "-t0.0001", "-o4"], d, None, budget.left() - 60)
                    run.update(m)
                    if "timeout_s" not in m:
                        mm = re.search(r"CAPACITANCE MATRIX, (femtofarads|picofarads|nanofarads)", out)
                        if not mm:
                            run["error"] = "FastCap: " + (err or out)[-300:]
                        else:
                            scale = {"femtofarads": 1e-15, "picofarads": 1e-12, "nanofarads": 1e-9}[mm[1]]
                            rows = [[float(v) * scale for v in line.split()[2:]] for line in out[mm.end():].splitlines()
                                    if re.match(r"^\s*\d+%GROUP\d+\s+\d+\s+", line)][:n]
                            panels = re.search(r"Total number of panels:\s*(\d+)", out)
                            run["size"] = int(panels[1]) if panels else None
                            run["quantities"] = {f"{name} {k}": v for k, v in coupons.quantities(name, rows).items()}
                    rec.add(run)
            else:
                for nw, nh in COUPON_FIL:
                    run = {"tool": "FastHenry", "mode": "1t", "stage": stage, "setting": f"{nw}×{nh} filaments",
                           "coupon": name, "filaments": [nw, nh]}
                    open(os.path.join(d, "coupon.inp"), "w").write(coupons.fasthenry_deck(c, nw, nh))
                    # as coupons.fasthenry_matrix: direct LU; its sweep 1 kHz – 100 MHz, one point per decade
                    m, out, err = measure([fasthenry, "coupon.inp", "-s", "ludecomp", "-m", "direct"], d, None,
                                          budget.left() - 60)
                    run.update(m)
                    if "timeout_s" not in m:
                        try:
                            zz = {}
                            for part in open(os.path.join(d, "Zc.mat")).read().split("Impedance matrix for frequency = ")[1:]:
                                head, *rows = part.splitlines()
                                z = [[float(v.replace("j", "")) for v in r.split()] for r in rows[:2]]
                                zz[f"{float(head.split()[0]):g}"] = [[r[i:i + 2] for i in range(0, 4, 2)] for r in z]
                            q = coupons.mqs_quantities(name, zz)
                            run["quantities"] = {f"{name} {k}": v for k, v in q.items()}
                        except Exception as e:          # noqa: BLE001
                            run["error"] = f"FastHenry: {e}"[:300]
                    rec.add(run)


def run(target, kisi, mjs, fastcap, fasthenry, out, budget_min, kisi_share):
    budget = Budget(budget_min)
    if target == "coupons":
        rec = Recorder(target, out, coupon_reference())
        run_coupons(rec, kisi, mjs, fastcap, fasthenry, budget)
    else:
        w = windows.WINDOWS[target]
        rec = Recorder(target, out, window_reference(target))
        run_kisi_sweep(rec, target, kisi, mjs, budget, kisi_share)
        if "electrodes" in w:
            run_fastcap_sweep(rec, target, fastcap, budget)
        if "ports" in w:
            run_fasthenry_sweep(rec, target, fasthenry, budget)
    rec.res["budget_left_s"] = round(budget.left())
    rec.save()
    return 0


# ---- the job's log and summary ------------------------------------------------------------------------------------
def errors_of(run, ref):
    q = run.get("quantities") or {}
    return {k: (q[k] - v[0]) / abs(v[0]) * 100 for k, v in ref.items() if k in q and v[0]}


def dump(path, summary):
    res = json.load(open(path, encoding="utf-8"))
    text = json.dumps(res, ensure_ascii=True, separators=(",", ":"))
    print(BEGIN.format(res["target"]))
    for i in range(0, len(text), 2000):
        print(text[i:i + 2000])
    print(END, flush=True)
    if summary:
        ref, small = res["reference"], small_couplings(res["reference"])
        s = res["system"]
        lines = [f"### {res['target']}", "", f"{s['cpu']}, {s['cpus']} CPUs, {s['mem_total_mb']} MB; kisi {s['kisi']} "
                 f"({s['commit']}), {s['fastcap']}, {s['fasthenry']}", "",
                 "| tool | mode | stage | setting | wall s | MB | largest error % (class) |", "|---|---|---|---|---|---|---|"]
        for r in res["runs"]:
            e = errors_of(r, ref)
            by = {}
            for k, v in e.items():
                c = classify(k) + (" small" if k in small else "")
                by[c] = max(by.get(c, 0), abs(v))
            state = r.get("error") or r.get("skipped") or ("timeout" if "timeout_s" in r else "")
            lines.append(f"| {r['tool']} | {r.get('mode', '')} | {r.get('coupon', '') + ' ' if 'coupon' in r else ''}"
                         f"{r['stage']} | {r['setting']} | {r.get('wall_s', float('nan')):.2f} | "
                         f"{r.get('rss_mb', float('nan')):.0f} | "
                         + (", ".join(f"{v:.1f} ({c})" for c, v in sorted(by.items())) or state[:80]) + " |")
        with open(summary, "a", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n\n")
    return 0


TS = re.compile(r"^(?:[^\t]*\t[^\t]*\t)?\ufeff?\d{4}-\d\d-\d\dT[\d:.]+Z ?")


def store(res):
    """bench.json with one measurement per line, so that the file stays short and a diff readable."""
    marks = {}

    def mark(run):
        key = f"@run{len(marks)}@"
        marks[f'"{key}"'] = json.dumps(run, ensure_ascii=False)
        return key

    def job(j):
        return {k: [mark(r) for r in v] if k == "runs" else v for k, v in j.items()}

    out = {k: {n: job(j) for n, j in v.items()} if k in ("jobs", "earlier_runs") else v for k, v in res.items()}
    text = json.dumps(out, indent=1, ensure_ascii=False)
    text = re.sub(r'"@run\d+@"', lambda m: marks[m[0]], text)
    with open(RESULTS, "w", encoding="utf-8") as f:
        f.write(text + "\n")


def merge(logs, run_id):
    res = windows.load(RESULTS) or {"about": "Performance of kisi parasitics, FastCap 2.0 and FastHenry 3.0.1 on "
                                             "GitHub runners (validation/parasitics/bench.py; validation/parasitics.md)",
                                    "jobs": {}}
    found = 0
    for path in logs:
        chunks, target = None, None
        for line in open(path, encoding="utf-8", errors="replace"):
            line = TS.sub("", line.rstrip("\n"))
            m = re.search(r"===BENCH-JSON-BEGIN (\S+)===", line)
            if m and not line.lstrip().startswith(("print", "echo")):
                chunks, target = [], m[1]
                continue
            if chunks is not None and END in line and "BEGIN" not in line:
                job = json.loads("".join(chunks))
                if run_id:
                    job["run_id"] = run_id
                old = res["jobs"].get(target)
                if old and old.get("run_id") != job.get("run_id"):    # an earlier run of the window: kept apart
                    res.setdefault("earlier_runs", {})[f"{target} {old.get('run_id')}"] = old
                res["jobs"][target] = job
                found += 1
                chunks = None
                continue
            if chunks is not None:
                chunks.append(line)
    res["jobs"] = dict(sorted(res["jobs"].items()))
    store(res)
    print(f"{found} job result(s) merged into {os.path.relpath(RESULTS, ROOT)}")
    return 0 if found else 1


# ---- evaluation ---------------------------------------------------------------------------------------------------
def reach(points, level):
    """points: [(wall_s, rss_mb, error %)] of one tool's settings. The time and memory from which on every costlier
    setting stays within `level`: interpolated (log-log) between the last setting above it and the first within,
    measured settings only. Returns (time, memory, note) or None (never reached)."""
    pts = sorted(points)
    if not pts:
        return None
    env, worst = [], 0.0
    for t, m, e in reversed(pts):
        worst = max(worst, e)
        env.append((t, m, worst))
    env.reverse()
    for i, (t, m, e) in enumerate(env):
        if e <= level:
            if i == 0:
                return t, m, "≤"
            t0, m0, e0 = env[i - 1]
            le, le0, le1 = math.log(level), math.log(max(e0, 1e-3)), math.log(max(e, 1e-3))
            f = (le0 - le) / (le0 - le1) if le0 != le1 else 1.0
            t0, t = max(t0, 0.01), max(t, 0.01)     # /usr/bin/time's resolution
            return (math.exp(math.log(t0) + f * (math.log(t) - math.log(t0))),
                    math.exp(math.log(max(m0, 1)) + f * (math.log(max(m, 1)) - math.log(max(m0, 1)))), "")
    return None


def cheapest(points, level):
    """The cheapest single setting within `level` (no interpolation), whatever the costlier ones do."""
    ok = sorted(p for p in points if p[2] <= level)
    return ok[0] if ok else None


def tool_series(job):
    """{(tool, mode): [run]} of the runs with quantities."""
    out = {}
    for r in job["runs"]:
        if r.get("quantities") and "wall_s" in r:
            key = (r["tool"], r.get("mode", ""), r.get("coupon", ""))
            out.setdefault(key, []).append(r)
    return out


def class_rows(job):
    """[(group, class, [quantities])]: per window (per coupon) and class, small couplings apart."""
    ref, small = job["reference"], small_couplings(job["reference"])
    groups = {}
    for q in ref:
        g = q.split()[0] if job["target"] == "coupons" else ""
        c = classify(q) + (" small" if q in small else "")
        groups.setdefault((g, c), []).append(q)
    return [(g, c, qs) for (g, c), qs in groups.items()]


def reference_mesh(target):
    """The finest raster (mm) of a window's references per solver (windows.py)."""
    w = windows.WINDOWS.get(target, {})
    return {"FastCap": min(w.get("fastcap_h", windows.FASTCAP_H)),
            "FastHenry": min(w.get("fasthenry_h", windows.FASTHENRY_H))}


def checked_reference(job):
    """The references with the uncertainty the sweep shows: where a reference solver also ran finer than its
    reference, at least the change it made. Those finer runs only judge the reference, they are not settings of
    the sweep. (The FastHenry references are one mesh each, stored without an uncertainty.)"""
    ref = {q: list(v) for q, v in job["reference"].items()}
    if job["target"] == "coupons":
        return ref, job["runs"]
    finest, keep = reference_mesh(job["target"]), []
    for r in job["runs"]:
        if r["tool"] in finest and r["h_mm"] < finest[r["tool"]] - 1e-9:
            for q, v in (r.get("quantities") or {}).items():
                if q in ref:
                    ref[q][1] = max(ref[q][1], abs(v / ref[q][0] - 1) * 100)
        else:
            keep.append(r)
    return ref, keep


def run_error(run, ref, qs, level):
    """The largest |error| % over the quantities judged at `level` (reference uncertainty within it); None when no
    quantity is judged; inf when one is missing."""
    judged = [q for q in qs if ref[q][1] <= level]
    if not judged:
        return None
    vals = run.get("quantities") or {}
    if any(q not in vals for q in judged):
        return math.inf
    return max(abs((vals[q] - ref[q][0]) / ref[q][0] * 100) for q in judged)


def evaluate(md, svg_dir):
    res = windows.load(RESULTS)
    if not res:
        raise SystemExit("no results/bench.json: run `bench.py merge` first")
    full, plots = [], {}
    systems = {}
    for target, job in res["jobs"].items():
        s = job["system"]
        systems[f"{s['cpu']} ({s['cpus']} CPUs, {s['mem_total_mb'] // 1024} GB)"] = s
        ref, kept = checked_reference(job)
        series = tool_series({"runs": kept})
        for g, cls, qs in class_rows(job):
            stage = "es" if cls.startswith("C") else ("mqs" if "MHz" in cls or g in ("strips", "buck_loop") else "ms")
            row = {"target": target + (f" {g}" if g else ""), "class": cls, "quantities": len(qs), "levels": {},
                   "reference_uncertainty_pct": {q: round(ref[q][1], 2) for q in qs}}
            for level in LEVELS:
                cell = {}
                for (tool, mode, coupon), runs in series.items():
                    if coupon != g:
                        continue
                    pts = []
                    for r in runs:
                        if r["stage"] != stage:
                            continue
                        e = run_error(r, ref, qs, level)
                        if e is not None:
                            pts.append((r["wall_s"], r["rss_mb"], e))
                    if not pts:
                        continue
                    name = tool if tool != "kisi" else f"kisi {mode}"
                    if tool == "kisi.mjs":
                        t, m, e = pts[0]
                        cell[name] = {"seconds": t, "mb": m, "error_pct": e}
                        continue
                    hit, any_ = reach(pts, level), cheapest(pts, level)
                    # never: the smallest error that holds from some setting on (that of the costliest setting)
                    cell[name] = ({"seconds": hit[0], "mb": hit[1], "at_first_setting": hit[2] == "≤"} if hit else
                                  {"never": True, "holds_pct": max(p[2] for p in pts if p[0] == max(q[0] for q in pts)),
                                   "best_pct": min(p[2] for p in pts), "max_seconds": max(p[0] for p in pts)})
                    if any_:
                        cell[name]["cheapest_within"] = {"seconds": any_[0], "mb": any_[1], "error_pct": any_[2]}
                    if level == 5.0 and target != "coupons" and "small" not in cls:   # the plots: refs within 5 %
                        lab = row["target"] + (cls[1:] if cls != "C" else "")
                        plots.setdefault(cls[0], {}).setdefault((lab, name), sorted((p[0], p[2]) for p in pts))
                ref_tool = "FastCap" if cls.startswith("C") else "FastHenry"
                for k in ("kisi 1t", "kisi all"):
                    a, b = cell.get(k), cell.get(ref_tool)
                    if a and b and "seconds" in a and "seconds" in b:   # kisi ÷ the reference solver
                        cell[f"ratio {k}"] = {"time": max(a["seconds"], 0.01) / max(b["seconds"], 0.01),
                                              "memory": a["mb"] / b["mb"]}
                    a, b = (a or {}).get("cheapest_within"), (b or {}).get("cheapest_within")
                    if a and b:         # the same for the cheapest measured setting within the level
                        cell[f"cheapest ratio {k}"] = {"time": max(a["seconds"], 0.01) / max(b["seconds"], 0.01),
                                                       "memory": a["mb"] / b["mb"]}
                unjudged = [q for q in qs if ref[q][1] > level]
                if unjudged:
                    cell["not_judged"] = len(unjudged)
                row["levels"][f"{level:g}"] = cell
            full.append(row)
    res["evaluation"] = {"levels_pct": LEVELS, "rows": full, "systems": list(systems)}
    windows.store(res, RESULTS)
    text = report(full, systems)
    if md:
        open(md, "w", encoding="utf-8", newline="\n").write(text + "\n" + compact(full))
    print(compact(full))
    if svg_dir:
        svgs(plots, svg_dir)
    return 0


def fmt_cell(c):
    if c is None:
        return "–"
    if c.get("never"):
        return f"✗ ({c['holds_pct']:.1f} %)" if c["holds_pct"] != math.inf else "✗"
    t = c["seconds"]
    ts = "<0.01" if t < 0.01 else f"{t:.2g}" if t < 10 else f"{t:.0f}"
    return f"{'≤' if c.get('at_first_setting') else ''}{ts} s / {c['mb']:.0f} MB"


def short(c):
    """A compact cell: time and memory, ✗ or –."""
    if c is None:
        return "–"
    if c.get("never"):
        return f"✗ {c['holds_pct']:.0f} %" if c["holds_pct"] != math.inf else "✗"
    t = c["seconds"]
    ts = "<0.01" if t < 0.01 else f"{t:.2g}" if t < 100 else f"{t:.0f}"
    mb = f"{c['mb'] / 1024:.1f} GB" if c["mb"] >= 1000 else f"{c['mb']:.0f} MB"
    return f"{'≤' if c.get('at_first_setting') else ''}{ts} s, {mb}"


def compact(rows):
    """The table of validation/parasitics.md: the windows, kisi on one core against FastCap / FastHenry, the
    time ratios of these and of the cheapest settings within the level (all cores: `report`)."""
    out = ["| window | quantity (judged at 10 / 5 / 2 %) | 10 %: kisi · FastCap/-Henry | 5 % | 2 % | "
           "time ratio kisi ÷ FastCap/-Henry | the same, cheapest settings |", "|---|---|---|---|---|---|---|"]
    for r in rows:
        if r["target"].startswith("coupons"):
            continue
        lv = r["levels"]
        judged = " / ".join(str(r["quantities"] - lv[k].get("not_judged", 0)) for k in lv)
        cells, rat = [], {"ratio": [], "cheapest ratio": []}
        for k, c in lv.items():
            ref = c.get("FastCap") or c.get("FastHenry")
            cells.append(f"{short(c.get('kisi 1t'))} · {short(ref)}" if (c.get("kisi 1t") or ref) else "–")
            for m in rat:
                x = c.get(f"{m} kisi 1t")
                rat[m].append(f"{x['time']:.2g}" if x else "–")
        out.append(f"| {r['target']} | {r['class']} ({judged}) | " + " | ".join(cells) + " | "
                   + " / ".join(rat["ratio"]) + " | " + " / ".join(rat["cheapest ratio"]) + " |")
    return "\n".join(out) + "\n"


def report(rows, systems):
    out = ["Time and peak memory to reach 10 / 5 / 2 % against the fine reference (from that setting on, every "
           "costlier one stays within; interpolated between measured settings; ≤: the cheapest setting already; "
           "✗ (x %): not reached, x the error of the costliest setting; –: no quantity whose reference is that certain). "
           "Ratio: kisi on one core ÷ FastCap / FastHenry (time, memory).", "",
           "| window | quantity | level | kisi, 1 core | kisi, all cores | FastCap / FastHenry | ratio time / memory | "
           "ratio, all cores | cheapest setting within the level: kisi, 1 core | FastCap / FastHenry |",
           "|---|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        for lv, c in r["levels"].items():
            ref = c.get("FastCap") or c.get("FastHenry")
            ratio = c.get("ratio kisi 1t")
            rs = f"{ratio['time']:.2g} / {ratio['memory']:.2g}" if ratio else "–"
            ratio = c.get("ratio kisi all")
            ra = f"{ratio['time']:.2g} / {ratio['memory']:.2g}" if ratio else "–"
            one = [fmt_cell((x or {}).get("cheapest_within")) for x in (c.get("kisi 1t"), ref)]
            out.append(f"| {r['target']} | {r['class']} ({r['quantities']}) | {lv} % | {fmt_cell(c.get('kisi 1t'))} | "
                       f"{fmt_cell(c.get('kisi all'))} | {fmt_cell(ref)} | {rs} | {ra} | {one[0]} | {one[1]} |")
    out += ["", "kisi.mjs (WebAssembly, `standard`): "]
    mj = []
    for r in rows:
        c = r["levels"].get("10", {}).get("kisi.mjs")
        if c:
            mj.append(f"{r['target']} {r['class']}: {c['seconds']:.1f} s, {c['mb']:.0f} MB, {c['error_pct']:.1f} %")
    out[-1] += "; ".join(mj)
    out += ["", "Runners: " + "; ".join(systems)]
    return "\n".join(out) + "\n"


def svgs(plots, d):
    import matplotlib
    matplotlib.use("svg")
    import matplotlib.pyplot as plt
    matplotlib.rcParams["svg.hashsalt"] = "kisi-bench"     # the same file from the same results
    os.makedirs(d, exist_ok=True)
    colours = {"kisi 1t": "#1f77b4", "kisi all": "#9ecae1", "FastCap": "#d62728", "FastHenry": "#d62728",
               "kisi.mjs": "#2ca02c"}
    for cls, series in plots.items():
        fig, ax = plt.subplots(figsize=(7.2, 4.8))
        markers = {}
        for (target, tool), pts in sorted(series.items()):
            if tool == "kisi all":
                continue
            mk = markers.setdefault(target, "osD^v<>ph*"[len(markers) % 10])
            pts = sorted((t, max(e, 0.05)) for t, e in pts if e != math.inf)
            if not pts:
                continue
            env, worst = [], 0.0          # the criterion of `reach`: the worst of this and every costlier setting
            for t, e in reversed(pts):
                worst = max(worst, e)
                env.append((t, worst))
            env.reverse()
            c = colours.get(tool, "k")
            ax.scatter(*zip(*pts), marker=mk, s=14, color=c, alpha=0.55, lw=0)
            ax.step(*zip(*env), where="post", color=c, lw=0.9, ls="-" if tool.startswith("kisi") else "--",
                    marker=mk, ms=3.5, label=f"{target}: {tool.replace(' 1t', ', one core')}")
        for lv in LEVELS:
            ax.axhline(lv, color="0.7", lw=0.6, ls=":")
        ax.set_xscale("log")
        ax.set_yscale("log")
        ax.set_xlabel("wall time (s), one core. Points: settings; lines: the worst error of a setting and every costlier "
                      "one;\n0.05 %: the reference's own mesh", fontsize=8)
        ax.set_ylabel("largest |error| (%) against the fine reference\n(quantities whose reference is within ±5 %)",
                      fontsize=8)
        ax.set_title({"C": "Capacitance: kisi (solid), FastCap (dashed)", "R": "Resistance: kisi (solid), FastHenry "
                      "(dashed)", "L": "Inductance: kisi (solid), FastHenry (dashed)"}[cls], fontsize=10)
        ax.legend(fontsize=6, ncol=4, loc="upper center", bbox_to_anchor=(0.5, -0.2), frameon=False)
        fig.tight_layout()
        fn = os.path.join(d, "bench_" + re.sub(r"\W+", "_", cls).strip("_").lower() + ".svg")
        fig.savefig(fn, metadata={"Date": None})
        plt.close(fig)
        print("wrote", fn)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("target", choices=list(windows.WINDOWS) + ["coupons"])
    r.add_argument("--kisi", required=True)
    r.add_argument("--kisi-mjs", default="")
    r.add_argument("--fastcap", required=True)
    r.add_argument("--fasthenry", required=True)
    r.add_argument("--out", required=True)
    r.add_argument("--budget-min", type=float, default=290)
    r.add_argument("--kisi-share-min", type=float, default=100)
    d = sub.add_parser("dump")
    d.add_argument("file")
    d.add_argument("--summary", default=os.environ.get("GITHUB_STEP_SUMMARY", ""))
    m = sub.add_parser("merge")
    m.add_argument("logs", nargs="+")
    m.add_argument("--run-id", default="")
    e = sub.add_parser("evaluate")
    e.add_argument("--md", default="")
    e.add_argument("--svg-dir", default="")
    a = ap.parse_args()
    if a.cmd == "run":
        ab = lambda p: os.path.abspath(p) if p else ""
        return run(a.target, ab(a.kisi), ab(a.kisi_mjs), ab(a.fastcap), ab(a.fasthenry), a.out, a.budget_min,
                   a.kisi_share_min)
    if a.cmd == "dump":
        return dump(a.file, a.summary)
    if a.cmd == "merge":
        return merge(a.logs, a.run_id)
    return evaluate(a.md, a.svg_dir)


if __name__ == "__main__":
    sys.exit(main())
