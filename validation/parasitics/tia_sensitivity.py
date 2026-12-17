#!/usr/bin/env python3
"""Compare extracted and reference guard capacitances in a two-pole TIA model."""

import argparse
import bisect
import json
import math
from pathlib import Path
import shutil
import tempfile

from compare_spice import extract, simulate


REFS = Path(__file__).resolve().parent / "references"
RF = 100_000.0


def response(ngspice, directory, coupling, stimulus):
    # Ideal voltage-buffered amplifier. The main pole gives a nominal 100 MHz
    # gain-bandwidth product, and the second pole is at 40 MHz.
    circuit = f"""Iin 0 in AC {int(stimulus == 'input')}
Vaggr aggr 0 AC {int(stimulus == 'aggressor')}
Vinjection out driver AC {int(stimulus == 'loop')}
Gamp 0 pole 0 in 1
Rpole pole 0 100k
Cpole pole 0 1.5915494309n
Epole p2 0 pole 0 1
Rsecond p2 second 1k
Csecond second 0 3.9788735773p
Ebuffer driver 0 second 0 1
Rf out in {RF:g}
Cf out in 120f
Cin in 0 2p
Ccoupling in aggr {coupling:.16g}"""
    simulate(
        ngspice, directory, circuit,
        "set wr_singlescale\nac dec 180 1k 500Meg\nwrdata tia.dat v(out) v(driver)", [],
    )
    table = [list(map(float, row.split())) for row in (directory / "tia.dat").read_text().splitlines()]
    return [(hz, complex(re, im), complex(dr, di)) for hz, re, im, dr, di in table]


def crossing(pairs, level):
    for (f1, v1), (f2, v2) in zip(pairs, pairs[1:]):
        if v1 >= level > v2:
            t = (level - v1) / (v2 - v1)
            return f1 * (f2 / f1) ** t
    raise SystemExit(f"No response crossing of {level:g} found")


def metrics(ngspice, directory, coupling):
    z = response(ngspice, directory, coupling, "input")
    magnitude = [(f, 20 * math.log10(abs(out) / RF)) for f, out, _ in z]
    loop = [(f, -driver / out) for f, out, driver in response(ngspice, directory, coupling, "loop")]
    unity = crossing([(f, abs(value)) for f, value in loop], 1)
    i = bisect.bisect_left([f for f, _ in loop], unity)
    low, high = loop[i - 1], loop[i]
    t = math.log(unity / low[0]) / math.log(high[0] / low[0])
    phases = []
    for _, value in loop[:i + 1]:
        angle = math.degrees(math.atan2(value.imag, value.real))
        if phases:
            angle = phases[-1] + (angle - phases[-1] + 180) % 360 - 180
        phases.append(angle)
    a, b = phases[-2:]
    at_1mhz = bisect.bisect_left([f for f, *_ in z], 1e6 * (1 - 1e-9))
    f, aggr, _ = response(ngspice, directory, coupling, "aggressor")[at_1mhz]
    return {
        "coupling_f": coupling, "bandwidth_hz": crossing(magnitude, magnitude[0][1] - 3.0103),
        "peak_db": max(v for _, v in magnitude), "loop_unity_hz": unity,
        "phase_margin_deg": 180 + a + t * (b - a),
        "aggressor_sample_hz": f, "aggressor_transfer_v_per_v": abs(aggr),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kisi", type=Path)
    parser.add_argument("--ngspice", default=shutil.which("ngspice"), type=Path)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    if not args.ngspice:
        parser.error("ngspice executable is required")
    guard = extract(
        args.kisi.resolve(), REFS / "air_guard.kicad_pcb", "--bounds", "0,0,6,6", "--cell-mm", "0.25",
        "--boundary", "open", "--refine-xy", "2", "--stage", "es", "--pad", "P1.1", "--pad", "P1.2", "--pad", "P1.3",
    )
    cap = json.loads((REFS / "solver_matrices.json").read_text())["fastcap"]["open_guard_f"]["0.0625"]
    with tempfile.TemporaryDirectory(prefix="kisi-tia-") as temp:
        path = Path(temp)
        ng = args.ngspice.resolve()
        report = {
            name: metrics(ng, path, abs(mutual))
            for name, mutual in [("kisi", guard["c_maxwell_f"][0][2]), ("fastcap", cap[0][2])]
        }
    text = json.dumps(report, indent=2) + "\n"
    if args.out:
        args.out.write_text(text)
    print(text, end="")


if __name__ == "__main__":
    main()
