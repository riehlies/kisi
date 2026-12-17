#!/usr/bin/env python3
"""Measure parasitics CLI wall time, process peak RSS and WASM linear memory on Linux."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import gzip
import json
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import tempfile
import time

from mqs_stages import options as mqs_options
from mqs_strands import CONFIGURATIONS, setup as strand_options


HERE = Path(__file__).resolve().parent
PORTS = ["--port", "P1.1,P1.2", "--port", "P1.4,P1.3"]
PADS = ["--pad", "P1.1", "--pad", "P1.2"]
PLATE_GRID = ["--bounds", "0,0,6,6", "--cell-mm", "0.25", "--air-mm", "1.4"]
TRACK_GRID = ["--bounds", "0,0,4,4", "--cell-mm", "0.25"]
FREQUENCIES = ",".join(str(1000 * 2**i) for i in range(16))
PRELOAD = """const sizes = [];
const Instance = WebAssembly.Instance;
WebAssembly.Instance = new Proxy(Instance, {
  construct(target, args) {
    const instance = Reflect.construct(target, args);
    if (instance.exports.memory) sizes.push(instance.exports.memory);
    return instance;
  },
});
process.on('exit', () => {
  const size = sizes.reduce((n, memory) => n + memory.buffer.byteLength, 0);
  process.stderr.write('WASM_LINEAR_BYTES=' + size + '\\n');
});
"""


def cli_args(board, grid, *args):
    return ["parasitics", str(board), "--no-config", *grid, *args]


def workloads():
    plates = HERE / "references" / "air_plates.kicad_pcb"
    guard = HERE / "references" / "air_guard.kicad_pcb"
    buck = HERE / "references" / "buck_loop.kicad_pcb"
    tracks = HERE / "coupled_tracks.kicad_pcb"
    return {
        "help": ["help"],
        "es_air_small": cli_args(plates, ["--bounds", "0,0,6,6", "--cell-mm", "0.5", "--air-mm", "1.4"], *PADS, "--stage", "es"),
        "es_air": cli_args(plates, PLATE_GRID, *PADS, "--stage", "es"),
        "es_air_large": cli_args(plates, ["--bounds", "0,0,6,6", "--cell-mm", "0.25", "--air-mm", "1.8"], *PADS, "--stage", "es"),
        "es_air_open_refined": cli_args(
            plates, ["--bounds", "0,0,6,6", "--cell-mm", "0.125", "--boundary", "open"], *PADS, "--stage", "es",
        ),
        "es_guard_local_xy": cli_args(
            guard, ["--bounds", "0,0,6,6", "--cell-mm", "0.25", "--boundary", "open"],
            *PADS, "--pad", "P1.3", "--stage", "es", "--refine-xy", "2",
        ),
        "es_guard_uniform_xy": cli_args(
            guard, ["--bounds", "0,0,6,6", "--cell-mm", "0.0625", "--boundary", "open"],
            *PADS, "--pad", "P1.3", "--stage", "es",
        ),
        "eqs_16_sigma_zero": cli_args(
            plates, PLATE_GRID, *PADS, "--stage", "eqs", "--frequencies", FREQUENCIES,
        ),
        "eqs_16_conductive": cli_args(
            HERE / "parallel_plates.kicad_pcb", PLATE_GRID,
            *PADS, "--stage", "eqs", "--frequencies", FREQUENCIES, "--sigma-sm", "1e-6",
        ),
        **{
            f"eqs_4_conductive_workers_{n}": cli_args(
                HERE / "parallel_plates.kicad_pcb", PLATE_GRID,
                *PADS, "--stage", "eqs", "--frequencies", "1e3,1e4,1e5,1e6", "--sigma-sm", "1e-6", "--workers", str(n),
            ) for n in (1, 2)
        },
        "mqs_fine_width_compressed": cli_args(
            buck, mqs_options(True, .125, ('--spread-vias', '--mqs-solver', 'compressed'), 4),
        ),
        **{
            f"mqs_strands_{name}": cli_args(buck, strand_options(True, CONFIGURATIONS[name]))
            for name in ("shared_fine", "cross_section")
        },
        "mqs_strands_two_workers": cli_args(
            buck, strand_options(True, CONFIGURATIONS["cross_section"]), "--workers", "2", "--ram-budget-mib", "640",
        ),
        "ms_tracks": cli_args(tracks, TRACK_GRID, *PORTS, "--stage", "ms"),
        "mqs_7_tracks": cli_args(
            tracks, TRACK_GRID, *PORTS, "--stage", "mqs",
            "--frequencies", "0,1e4,1e5,1e6,1e7,1e8,1e9",
        ),
        "mqs_buck_volume": cli_args(
            buck, TRACK_GRID, *PORTS, "--stage", "mqs", "--port-contact", "area", "--width-filaments", "2",
            "--volume-inductance", "--frequencies", "0,1e3,1e5,1e6,1e7,1e8",
        ),
        **{
            name: cli_args(buck, mqs_options(True, pitch, ('--spread-vias', *flags)))
            for name, pitch, flags in [
                ('mqs_small_dense', .25, ('--mqs-solver', 'dense')),
                ('mqs_small_compressed', .25, ('--mqs-solver', 'compressed')),
                ('mqs_large_exact', .125, ('--mqs-solver', 'compressed', '--mqs-far-angle', '0')),
                ('mqs_large_compressed', .125, ('--mqs-solver', 'compressed')),
            ]
        },
        "combined_export": cli_args(
            tracks, TRACK_GRID, *PORTS, "--pad", "P1.1", "--pad", "P1.4",
            "--stage", "export", "--format", "mqs-spice",
            "--frequencies", "1e4,1e6,1e8,1e9", "--eqs-at", "1e9",
        ),
    }


def measure(command, scratch):
    # wait4 gives each child's peak independently, including while profiling a concurrent batch.
    with tempfile.TemporaryFile(dir=scratch) as out, tempfile.TemporaryFile(dir=scratch) as err:
        started = time.perf_counter()
        proc = subprocess.Popen(command, stdout=out, stderr=err)
        _, status, usage = os.wait4(proc.pid, 0)
        elapsed = time.perf_counter() - started
        proc.returncode = os.waitstatus_to_exitcode(status)
        err.seek(0)
        stderr = err.read().decode(errors="replace")
        if proc.returncode:
            out.seek(0)
            raise RuntimeError(f"{command}: {stderr}\n{out.read().decode(errors='replace')[:1000]}")
        # Node keeps linear memories in separate instances for parallel sweeps. RSS includes all workers.
        match = re.search(r"^WASM_LINEAR_BYTES=(\d+)$", stderr, re.M)
        if "--workers" in command and command[command.index("--workers") + 1] != "1":
            match = None
        return {
            "wall_s": elapsed,
            "cpu_s": usage.ru_utime + usage.ru_stime,
            "peak_rss_mib": usage.ru_maxrss / 1024,
            "wasm_linear_mib": int(match[1]) / 2**20 if match else None,
        }


def median(samples):
    return {k: statistics.median(v[k] for v in samples) if samples[0][k] is not None else None for k in samples[0]}


def bundle_sizes(path):
    raw = path.read_bytes()
    engine = re.search(rb'^const WASM_GZ = "([A-Za-z0-9+/=]+)";', raw, re.M)
    if engine is None:
        raise RuntimeError(f"missing WASM_GZ in {path}")
    compressed = base64.b64decode(engine[1])
    return {"bytes": len(raw), "engine_gzip_bytes": len(compressed), "engine_wasm_bytes": len(gzip.decompress(compressed))}


def batch(command, scratch, workers, jobs):
    started = time.perf_counter()
    with ThreadPoolExecutor(max_workers=workers) as pool:
        samples = list(pool.map(lambda _: measure(command, scratch), range(jobs)))
    wall = time.perf_counter() - started
    return {
        "workers": workers,
        "jobs": jobs,
        "wall_s": wall,
        "jobs_per_s": jobs / wall,
        # Individual peaks can occur at different times. This is a conservative budget.
        "concurrent_rss_upper_mib": sum(sorted((s["peak_rss_mib"] for s in samples), reverse=True)[:workers]),
    }


def repeated_batch(command, scratch, workers, jobs, repeats):
    runs = [batch(command, scratch, workers, jobs) for _ in range(repeats)]
    summary = median(runs)
    summary["concurrent_rss_upper_mib"] = max(run["concurrent_rss_upper_mib"] for run in runs)
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", type=Path, required=True)
    parser.add_argument("--mjs", type=Path, required=True)
    parser.add_argument("--baseline-mjs", type=Path, action="append", default=[])
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--only", help="comma-separated workload names")
    parser.add_argument("--batch-jobs", type=int, default=8, help="independent ES jobs in each batch, or 0 to skip")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    if platform.system() != "Linux" or args.repeats < 1 or args.batch_jobs < 0:
        parser.error("Linux is required. Repeats must be at least one and batch jobs must be nonnegative.")
    benches = workloads()
    if args.only:
        names = args.only.split(",")
        if any(name not in benches for name in names):
            parser.error(f"workloads are {', '.join(benches)}")
        benches = {name: benches[name] for name in names}
    host = {
        "system": platform.platform(),
        "logical_cpus_available": len(os.sched_getaffinity(0)),
        "node_version": subprocess.check_output(["node", "--version"], text=True).strip(),
    }
    result = {"host": host, "repeats": args.repeats, "measurements": {}, "baselines": [], "parallel_es": {}}
    with tempfile.TemporaryDirectory(prefix="kisi-parasitics-benchmark-") as directory:
        probe = Path(directory) / "wasm-memory.cjs"
        probe.write_text(PRELOAD, encoding="utf-8")
        node = ["node", "--require", str(probe)]
        for label, runner in [("native", [str(args.native.resolve())]), ("node", [*node, str(args.mjs.resolve())])]:
            result["measurements"][label] = {}
            for name, options in benches.items():
                samples = [measure([*runner, *options], directory) for _ in range(args.repeats)]
                stats = median(samples)
                result["measurements"][label][name] = stats
                print(f"{label:6} {name:23} {stats['wall_s']:8.3f} s  {stats['peak_rss_mib']:8.1f} MiB", flush=True)
            if args.batch_jobs:
                result["parallel_es"][label] = [
                    repeated_batch([*runner, *workloads()["es_air"]], directory, n, args.batch_jobs, args.repeats)
                    for n in (1, 2, 4)
                ]
        for baseline in [*args.baseline_mjs, args.mjs]:
            stats = median([measure([*node, str(baseline.resolve()), "help"], directory) for _ in range(args.repeats)])
            result["baselines"].append({"bundle": baseline.name, **bundle_sizes(baseline), "help": stats})
    if args.out:
        args.out.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"baselines": result["baselines"], "parallel_es": result["parallel_es"]}, indent=2))


if __name__ == "__main__":
    main()
