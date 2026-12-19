#!/usr/bin/env python3
"""Robustness of `kisi parasitics` on the corpus boards (validation/parasitics.md, Robustness).

  corpus_smoke.py <kisi> [--set weekly] [--only NAME,…] [--cache DIR] [--timeout 300] [--out FILE]

Per board (fetched by `tools/corpus.py fetch`) three windows: 5 × 5 and 12 × 12 mm around the footprint with the most
pads, 3 × 3 mm around the two-pad part nearest to it. In each, `--stage geometry` and `--stage ms` with one port
between two pads of the net with the most pads in the window (pads that are one instance of their number). Recorded: exit status, crash or panic,
the error (pad and net names replaced by …), run time, peak memory, the raster and solver sizes. A clear error
(two pads on separate islands, a budget exceeded with what to reduce) is an expected outcome; a crash, a panic, output
that is not JSON or a run past the timeout is not. Board content is not stored (no names).

The windows are chosen with validation/parasitics/kicad_window.py (numpy, scipy, matplotlib).
"""
import argparse, collections, json, os, re, resource, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(ROOT, "tools"))


def windows_of(pcb):
    import kicad_window
    b = kicad_window.Board(pcb)
    fps = collections.defaultdict(list)
    for p in b.pads:
        if p["layers"] and p["net"]:
            fps[p["ref"]].append(p)
    if not fps:
        return b, []
    big = max(fps, key=lambda r: len(fps[r]))
    cx = sum(p["at"][0] for p in fps[big]) / len(fps[big])
    cy = sum(p["at"][1] for p in fps[big]) / len(fps[big])
    out = [[cx - 2.5, cy - 2.5, cx + 2.5, cy + 2.5], [cx - 6, cy - 6, cx + 6, cy + 6]]
    two = [r for r, ps in fps.items() if len(ps) == 2 and r != big]
    if two:
        near = min(two, key=lambda r: (fps[r][0]["at"][0] - cx) ** 2 + (fps[r][0]["at"][1] - cy) ** 2)
        x, y = fps[near][0]["at"]
        out.append([x - 1.5, y - 1.5, x + 1.5, y + 1.5])
    return b, out


def port_in(b, w):
    """The first and last of the pads of the net with the most named pads in the window, else None."""
    inside = [p for p in b.pads if p["layers"] and p["net"] and p["ref"] and p["number"]
              and w[0] < p["at"][0] < w[2] and w[1] < p["at"][1] < w[3]]
    by = collections.defaultdict(list)
    for p in inside:
        n = f"{p['ref']}.{p['number']}"
        if n not in by[p["net"]] and sum(1 for q in b.pads if q["ref"] == p["ref"] and q["number"] == p["number"]) == 1:
            by[p["net"]].append(n)
    names = max(by.values(), key=len, default=[])
    return f"{names[0]},{names[-1]}" if len(names) >= 2 else None


def redact(msg):
    """The message without names: quoted names and REF.PAD terminals become …"""
    msg = re.sub(r"'[^']*'", "'…'", msg or "")
    return re.sub(r"(?<![\w-])[A-Za-z_][\w/+-]*\.[\w-]+(?:,[A-Za-z_][\w/+-]*\.[\w-]+)?", "…", msg)[:300]


def run(kisi, pcb, args, timeout):
    t0 = time.time()
    before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    try:
        p = subprocess.run([kisi, "parasitics", pcb, "--no-config"] + args, capture_output=True, text=True,
                           timeout=timeout)
    except subprocess.TimeoutExpired:
        return {"status": "timeout", "seconds": timeout}
    secs = round(time.time() - t0, 2)
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    row = {"exit": p.returncode, "seconds": secs, "peak_mb_at_least": round(max(rss, before) / 1024)}
    if "panicked" in p.stderr or p.returncode < 0 or p.returncode > 2:
        row["status"] = "crash"
        row["stderr"] = redact(p.stderr[-300:])
        return row
    try:
        out = json.loads(p.stdout)
    except ValueError:
        row["status"] = "not json"
        return row
    if "error" in out:
        row["status"] = "error"
        row["error"] = redact(out["error"])
        return row
    row["status"] = "ok"
    m = out.get("model", {})
    row["model"] = {k: m.get(k) for k in ("cell_mm", "copper_cells", "islands", "raster_levels")}
    row["warnings"] = len(out.get("warnings", []))
    return row


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("kisi")
    ap.add_argument("--set", default="weekly")
    ap.add_argument("--only", default="")
    ap.add_argument("--cache", default=None)
    ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--out", default=os.path.join(HERE, "results", "corpus_smoke.json"))
    a = ap.parse_args()
    import corpus
    cache = corpus.cache_dir(a)
    sets = json.load(open(os.path.join(ROOT, "data", "corpus.json")))["sets"]
    boards = sets[a.set]["boards"] if isinstance(sets[a.set], dict) else sets[a.set]
    only = set(a.only.split(",")) - {""}
    res, bad = {}, 0
    for b in boards:
        if only and b["name"] not in only:
            continue
        pcb = os.path.join(cache, b["name"], b["pcb"])
        if not os.path.isfile(pcb):
            res[b["name"]] = {"status": "not fetched"}
            continue
        try:
            board, wins = windows_of(pcb)
        except Exception as e:   # the window finder's reader, not kisi
            res[b["name"]] = {"status": "windows not chosen", "why": type(e).__name__}
            continue
        rows = []
        for w in wins:
            bounds = ",".join(f"{v:.3f}" for v in w)
            row = {"size_mm": [round(w[2] - w[0], 2), round(w[3] - w[1], 2)],
                   "geometry": run(a.kisi, pcb, ["--bounds", bounds], a.timeout)}
            port = port_in(board, w)
            if port:
                row["ms"] = run(a.kisi, pcb, ["--bounds", bounds, "--stage", "ms", "--port", port], a.timeout)
            else:
                row["ms"] = {"status": "no port pair in the window"}
            for st in ("geometry", "ms"):
                if row[st].get("status") in ("crash", "not json", "timeout"):
                    bad += 1
            rows.append(row)
            print(f"{b['name']} {bounds}: geometry {row['geometry']['status']} {row['geometry'].get('seconds')} s, "
                  f"ms {row['ms']['status']} {row['ms'].get('seconds', '')} s {row['ms'].get('error', '')}", flush=True)
        res[b["name"]] = {"windows": rows}
    os.makedirs(os.path.dirname(a.out), exist_ok=True)
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        f.write(json.dumps(res, indent=1, ensure_ascii=False) + "\n")
    counts = collections.Counter(r[st]["status"] for v in res.values() for r in v.get("windows", []) for st in ("geometry", "ms"))
    print("runs:", dict(counts), "| crashes, non-JSON output or timeouts:", bad)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
