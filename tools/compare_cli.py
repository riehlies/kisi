#!/usr/bin/env python3
"""Compare the Node CLI (dist/kisi.mjs, formula mode) with the native kisi on the example boards.

Usage: compare_cli.py <kisi native binary> <kisi.mjs> <examples dir>
                      [--commands check,gaps,thermal,check-cavity,export,stackups,overview-preset,parasitics]

Runs every command on ThunderScope and LibreVNA with their configs (web/samples/{ts,vna}.kisi.json) and compares
the JSON outputs. Numbers are compared after rounding to 6 significant digits; keys that differ by design
(field solver status, config echo, timings) are ignored. `check` computes its rows in parallel (native: threads,
Node: worker threads); each CLI's output must be byte-identical to a run on one thread (KISI_THREADS=1). The
timings of both runs are printed (in GitHub Actions also as a notice in the run's summary).
`check-cavity` is `check --all --via-cavity` on LibreVNA only (the cavity grids in WebAssembly; a clock call there
once trapped). `stackups` lists the fab stackup templates with their fit and kisi.json entries; `overview-preset` is
`overview --stackup-preset … --tol …` (a JLCPCB template laid over the board, with its tolerance band); the LibreVNA
export writes the tolerance corners too (`--corners`). `parasitics` runs the stages of `kisi parasitics` on its coupons
(validation/parasitics/coupons; kisi.mjs has its own engine with the command), also with frequency workers. Exit
code 1 on any difference.
"""
import json, os, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BOARDS = [("ts", "Thunderscope_Rev5.3"), ("vna", "VNA")]
IGNORE = {"field_solver", "field_solver_note", "config", "timing_ms", "file"}
ARGS = {"check": ["--all"], "gaps": [], "check-cavity": ["--all", "--via-cavity"],
        "stackups": ["--preset", "jlc6_3313,jlc6_7628,jlc4_7628", "--tolerance"],
        "overview-preset": ["--stackup-preset", "jlc6_3313", "--tol", "thickness=8,width=15%"]}
# pseudo commands: (command, boards)
ALIAS = {"check-cavity": ("check", {"vna"}), "overview-preset": ("overview", None)}
# `parasitics`: coupon, then the options (the stages, an export, frequency workers in both CLIs)
PARASITICS = [
    ("air_guard", ["--bounds", "0,0,6,6", "--stage", "es", "--pad", "P1.1", "--pad", "P1.2", "--pad", "P1.3"]),
    ("fr4_plates", ["--bounds", "0,0,6,6", "--stage", "eqs", "--pad", "P1.1", "--pad", "P1.2", "--frequencies", "0,1e6"]),
    ("buck_loop", ["--bounds", "0,0,4.25,3.25", "--stage", "ms", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3"]),
    ("buck_loop", ["--bounds", "0,0,4.25,3.25", "--stage", "mqs", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3",
                   "--frequencies", "0,1e6,1e7,1e8", "--workers", "2"]),
    ("strips", ["--bounds", "0,-0.125,4,3.875", "--stage", "export", "--pad", "P1.1", "--pad", "P1.3", "--port", "P1.1,P1.2",
                "--accuracy", "fast"]),
    ("pair_2layer", ["--stage", "es", "--net", "NODE"]),
    ("pair_2layer", ["--stage", "es", "--net", "NODE", "--accuracy", "fast", "--adaptive", "3"]),
    # the window chosen from the terminals, two frequencies at a time
    ("buck_loop", ["--stage", "mqs", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3", "--frequencies", "1e6,1e7", "--workers", "2"]),
]
# `export`: one lane per board (the ladder on ThunderScope, the compact model with the tolerance corners on
# LibreVNA), the written files must be identical too
EXPORT = {"ts": ["--lane", "SYNC_OUT_P", "--format", "all,pybert"], "vna": ["--lane", "SRC_REF_IN", "--format", "spice,touchstone,pybert", "--pybert-ends", "config", "--model", "compact", "--corners"]}


def norm(x):
    if isinstance(x, dict):
        return {k: norm(v) for k, v in x.items() if k not in IGNORE}
    if isinstance(x, list):
        return [norm(v) for v in x]
    if isinstance(x, bool) or x is None or isinstance(x, str):
        return x
    if isinstance(x, (int, float)):
        return float(f"{float(x):.6g}")
    return x


def first_diff(a, b, path="$"):
    if type(a) != type(b):
        return f"{path}: {json.dumps(a)[:120]} != {json.dumps(b)[:120]}"
    if isinstance(a, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a or k not in b:
                return f"{path}.{k}: only in {'native' if k in a else 'node'}"
            d = first_diff(a[k], b[k], f"{path}.{k}")
            if d:
                return d
        return None
    if isinstance(a, list):
        if len(a) != len(b):
            return f"{path}: {len(a)} != {len(b)} entries"
        for i, (x, y) in enumerate(zip(a, b)):
            d = first_diff(x, y, f"{path}[{i}]")
            if d:
                return d
        return None
    return None if a == b else f"{path}: {a!r} != {b!r}"


def run(cmd, threads=None, raw=False):
    env = dict(os.environ, KISI_THREADS=str(threads)) if threads else None
    r = subprocess.run(cmd, capture_output=True, text=True, cwd=ROOT, env=env)
    if r.returncode != 0:
        raise SystemExit(f"failed ({r.returncode}): {' '.join(cmd)}\n{r.stderr[-2000:]}")
    return r.stdout if raw else json.loads(r.stdout)


def main():
    if len(sys.argv) < 4:
        raise SystemExit(__doc__)
    native, mjs, ex = sys.argv[1:4]
    cmds = ["check", "gaps", "thermal", "check-cavity", "export", "stackups", "overview-preset", "parasitics"]
    if "--commands" in sys.argv:
        cmds = sys.argv[sys.argv.index("--commands") + 1].split(",")
    bad = 0
    if "parasitics" in cmds:
        for coupon, extra in PARASITICS:
            pcb = os.path.join(ROOT, "validation", "parasitics", "coupons", coupon + ".kicad_pcb")
            a, b = ([run(cmd + ["parasitics", pcb] + extra, threads=n, raw=True) for n in (1, 3)] for cmd in ([native], ["node", mjs]))
            for who, (one, three) in (("native", a), ("node", b)):
                if one != three:
                    print(f"{coupon} parasitics {who}: 3 threads DIFFER from one")
                    bad += 1
            d = first_diff(norm(json.loads(a[1])), norm(json.loads(b[1])))
            print(f"{coupon} parasitics {extra[extra.index('--stage') + 1]}: {'identical' if d is None else 'DIFFERENT – ' + d}")
            bad += d is not None
    for key, stem in BOARDS:
        pcb = os.path.join(ex, stem + ".kicad_pcb")
        cfg = os.path.join(ROOT, "web", "samples", key + ".kisi.json")
        for c in cmds:
            if c == "parasitics":
                continue
            cmd, only = ALIAS.get(c, (c, None))
            if only and key not in only:
                continue
            extra = ARGS.get(c, [])
            if c == "export":
                import tempfile
                tmp = tempfile.mkdtemp(prefix="kisi-export-")
                extra = EXPORT[key] + ["--out", os.path.join(tmp, "x")]
            na = [native, cmd, pcb, "--config", cfg] + extra
            nb = ["node", mjs, cmd, pcb, "--config", cfg, "--formula"] + extra
            t0 = time.time(); ta = run(na, raw=True); t1 = time.time(); tb = run(nb, raw=True); t2 = time.time()
            secs = {"native": t1 - t0, "node": t2 - t1}
            d = first_diff(norm(json.loads(ta)), norm(json.loads(tb)))
            if c == "export" and d is None:
                # both wrote into the same folder: write once more with the native CLI and compare the files
                out = json.loads(ta)["written"]
                files_node = {f: open(os.path.join(out, f), "rb").read() for f in json.loads(tb)["files"]}
                run(na, raw=True)
                for f, data in files_node.items():
                    if open(os.path.join(out, f), "rb").read() != data:
                        d = f"written file {f} differs"
                        break
            print(f"{stem} {c}: {'identical' if d is None else 'DIFFERENT – ' + d}")
            bad += d is not None
            if c == "check":
                timing = []
                for name, cmd, text in (("native", na, ta), ("node", nb, tb)):
                    t0 = time.time(); same = run(cmd, threads=1, raw=True) == text; one = time.time() - t0
                    print(f"{stem} {c} {name}: parallel {'byte-identical to one thread' if same else 'DIFFERENT from one thread'}")
                    bad += not same
                    timing.append(f"{name} {secs[name]:.1f} s parallel, {one:.1f} s on one thread")
                msg = f"{stem} check --all ({os.cpu_count()} cores): " + "; ".join(timing)
                print("timing:", msg)
                if os.environ.get("GITHUB_ACTIONS"):
                    print(f"::notice title=check timing::{msg}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
