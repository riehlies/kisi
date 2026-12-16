#!/usr/bin/env python3
"""Compare Kisi extraction against analytic, FastCap and FastHenry references."""

import argparse
import json
import math
from pathlib import Path

from compare_spice import extract


HERE = Path(__file__).resolve().parent
REFS = HERE / "references"
PADS = ["--pad", "P1.1", "--pad", "P1.2"]
PORTS = ["--port", "P1.1,P1.2", "--port", "P1.4,P1.3"]
PLATE_GRID = ["--bounds", "0,0,6,6", "--cell-mm", "0.25", "--air-mm", "1.4"]
TRACK_GRID = ["--bounds", "0,0,4,4", "--cell-mm", "0.25"]
EPS0 = 8.8541878128e-12
RHO = 1.72e-8
MU0 = 4e-7 * math.pi


def run(kisi, references, refinement):
    results = []

    def record(case, quantity, observed, reference, unit, source):
        if not math.isfinite(observed) or not math.isfinite(reference) or reference == 0:
            raise RuntimeError(f"invalid value for {case} {quantity}")
        results.append({
            "case": case, "quantity": quantity, "unit": unit, "reference_source": source,
            "kisi": observed, "reference": reference, "signed_error_percent": 100 * (observed / reference - 1),
        })

    cap = references["fastcap"]
    air = extract(kisi, REFS / "air_plates.kicad_pcb", *PLATE_GRID, *PADS, "--stage", "es")
    c = air["c_maxwell_f"]
    grid = refinement["plates"][0]["c_f"]
    record("air plates", "mutual C", -c[0][1], -grid[0][1], "F", "independent finite volume, identical grid")
    record("air plates", "driving-point C", c[0][0], grid[0][0], "F", "independent finite volume, identical grid")
    for field in ("open_plates_f", "boxed_plates_f"):
        key = "0.0625" if field == "open_plates_f" else "0.0625/0.25"
        reference = cap[field][key]
        bc = "free space" if field == "open_plates_f" else "matched grounded enclosure"
        record("air plates", "mutual C", -c[0][1], -reference[0][1], "F", f"FastCap, {bc}")
        record("air plates", "driving-point C", c[0][0], reference[0][0], "F", f"FastCap, {bc}")

    fr4 = HERE / "parallel_plates.kicad_pcb"
    layered = extract(kisi, fr4, *PLATE_GRID, *PADS, "--stage", "es")
    factor = 16e-6 / 0.2e-3
    record("FR4 plates", "mutual C", -layered["c_maxwell_f"][0][1], 4 * EPS0 * factor, "F", "ideal parallel plates")
    leaking = extract(kisi, fr4, *PLATE_GRID, *PADS, "--stage", "eqs", "--sigma-sm", "1e-6", "--frequencies", "0")
    record("FR4 plates", "mutual G at DC", -leaking["y_e_s"][0][0][1][0], 1e-6 * factor, "S", "ideal parallel plates")

    guard = REFS / "air_guard.kicad_pcb"
    free = extract(kisi, guard, *PLATE_GRID, "--pad", "P1.1", "--pad", "P1.3", "--stage", "es")
    held = extract(kisi, guard, *PLATE_GRID, *PADS, "--pad", "P1.3", "--stage", "es")
    for matrix, source in [
        (refinement["guard"][0]["c_f"], "independent finite volume, identical grid"),
        (cap["open_guard_f"]["0.0625"], "FastCap, free space"),
        (cap["boxed_guard_f"]["0.0625/0.25"], "FastCap, matched grounded enclosure"),
    ]:
        c01, c02, c11, c12 = matrix[0][1], matrix[0][2], matrix[1][1], matrix[1][2]
        record("coplanar guard", "mutual C with floating guard", -free["c_maxwell_f"][0][1],
               -(c02 - c01 * c12 / c11), "F", source)
        record("coplanar guard", "mutual C with grounded guard", -held["c_maxwell_f"][0][2],
               -c02, "F", source)

    via = extract(
        kisi, REFS / "plated_via.kicad_pcb", "--bounds", "0,0,2.25,2.25", "--cell-mm", "0.25",
        "--port", "P1.1,P1.2", "--plating-um", "25", "--stage", "ms",
    )
    area = math.pi * 25e-6 * (0.25e-3 + 25e-6)
    record("plated via", "Rdc", via["r_dc_ohm"][0][0], RHO * 0.535e-3 / area, "Ω", "uniform annular barrel")

    tracks = HERE / "coupled_tracks.kicad_pcb"
    ms = extract(kisi, tracks, *TRACK_GRID, *PORTS, "--stage", "ms")
    record("coupled tracks", "Rdc", ms["r_dc_ohm"][0][0], RHO * 2e-3 / (0.5e-3 * 35e-6),
           "Ω", "uniform rectangular strip without pads")
    length, space = 2e-3, 1e-3
    mutual = MU0 / math.tau * (length * math.asinh(length / space) + space - math.hypot(length, space))
    record("coupled tracks", "low-frequency |M|", -ms["l_dc_h"][0][1], mutual, "H", "parallel thin filaments")

    ref = references["fasthenry"]["tracks_ohm_re_im"]["11x7"]
    frequencies = sorted(map(int, ref))
    ac = extract(kisi, tracks, *TRACK_GRID, *PORTS, "--stage", "mqs", "--filaments", "3",
                 "--frequencies", ",".join(map(str, frequencies)))
    for f, matrix in zip(frequencies, ac["z_rl_ohm"]):
        expected = ref[str(f)]
        for quantity, i, j, part in [("R11", 0, 0, 0), ("X11", 0, 0, 1), ("X12", 0, 1, 1)]:
            record("coupled tracks", f"{quantity} at {f:g} Hz", matrix[i][j][part], expected[i][j][part],
                   "Ω", "FastHenry rectangular strips without pads, 11×7 cross-section filaments")
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kisi", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--max-error-percent", type=float, help="fail if any comparison exceeds this tolerance")
    args = parser.parse_args()
    data = json.loads((REFS / "solver_matrices.json").read_text(encoding="utf-8"))
    refinement = json.loads((REFS / "boxed_refinement.json").read_text(encoding="utf-8"))
    results = run(args.kisi.resolve(), data, refinement)
    for result in results:
        print(f"{result['case']:17} {result['quantity']:33} {result['signed_error_percent']:+8.2f}%  {result['reference_source']}")
    if args.out:
        args.out.write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    same_grid = [r for r in results if r["reference_source"] == "independent finite volume, identical grid"]
    if any(abs(r["signed_error_percent"]) > 1e-5 for r in same_grid):
        raise SystemExit("Kisi disagrees with the independent solver on the identical grid")
    if args.max_error_percent is not None and any(abs(r["signed_error_percent"]) > args.max_error_percent for r in results):
        raise SystemExit(f"Reference agreement exceeds the {args.max_error_percent:g}% limit")


if __name__ == "__main__":
    main()
