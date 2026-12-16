#!/usr/bin/env python3
"""Read back Kisi's parasitics subcircuits in ngspice (no Python packages required)."""

import argparse
import json
import math
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


FIXTURES = Path(__file__).resolve().parent
PORTS = ["--port", "P1.1,P1.2", "--port", "P1.4,P1.3"]
PADS = ["--pad", "P1.1", "--pad", "P1.2"]
TRACK_GRID = ["--bounds", "0,0,4,4", "--cell-mm", "0.25"]
PLATE_GRID = ["--bounds", "0,0,6,6", "--cell-mm", "0.3", "--air-mm", "0.9"]
ANCHORS = "1e4,1e6,1e8,1e9"
SAMPLE_HZ = [0.0, 5e3, 1e5, 1e6, 1e7, 1e8, math.sqrt(1e17), 1e9]
SIGMA = "1e-6"
EQS_HZ = 1e6


def extract(kisi, board, *args):
    run = subprocess.run(
        [kisi, "parasitics", board, "--no-config", *args],
        capture_output=True, text=True, check=True,
    )
    return json.loads(run.stdout)


def frequencies(values):
    return ",".join(format(f, ".17g") for f in values)


def simulate(ngspice, directory, circuit, commands, names):
    bench = directory / "validation.cir"
    bench.write_text(
        f"Kisi parasitics validation\n{circuit}\n.control\nset numdgt=12\n"
        f"{commands}\nquit\n.endc\n.end\n",
        encoding="utf-8",
    )
    run = subprocess.run([ngspice, "-n", "-b", bench.name], cwd=directory, capture_output=True, text=True)
    data = {
        k.lower(): float(v) for k, v in re.findall(
            r"^(\S+)\s*=\s*([-+e.0-9]+)\s*$", run.stdout, re.M | re.I
        )
    }
    if run.returncode or not all(n in data for n in names):
        raise SystemExit(f"ngspice readback failed\n{commands}\n{run.stdout[-3000:]}\n{run.stderr[-3000:]}")
    return data


def read_back(ngspice, directory, circuit, probes, f, currents=False):
    if f:
        analysis = f"ac lin 1 {f:.17g} {f:.17g}"
        names = [name for p in probes for name in (f"real({p})", f"imag({p})")]
    else:
        analysis = "op"
        names = probes
    data = simulate(ngspice, directory, circuit, f"{analysis}\nprint {' '.join(names)}", names)
    sign = -1 if currents else 1
    if f:
        return [sign * complex(data[names[i]], data[names[i + 1]]) for i in range(0, len(names), 2)]
    return [sign * complex(data[n]) for n in names]


def error(actual, reference):
    return max(
        abs(actual[i][j] - reference[i][j]) /
        max(abs(reference[i][i] * reference[j][j]) ** 0.5, 1e-30)
        for i in range(2) for j in range(2)
    )


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def compare_mqs(kisi, ngspice, directory):
    board = FIXTURES / "coupled_tracks.kicad_pcb"
    ref = extract(kisi, board, *TRACK_GRID, *PORTS, "--stage", "mqs", "--frequencies", frequencies(SAMPLE_HZ))
    export = extract(
        kisi, board, *TRACK_GRID, *PORTS, "--stage", "export", "--format", "mqs-spice",
        "--frequencies", ANCHORS, "--out", str(directory / "mqs.lib"),
    )
    require(export["pin_order"] == ["P1.1", "P1.2", "P1.4", "P1.3"], "Unexpected MQS pin order")
    require(export["model"]["mqs_reduction"]["loop_modes"] > 0, "MQS subcircuit has no internal current modes")
    worst = 0.0
    for f, matrix in zip(SAMPLE_HZ, ref["z_rl_ohm"]):
        columns = []
        for port in ("a", "b"):
            columns.append(read_back(
                ngspice, directory,
                f".include mqs.lib\nXpcb a 0 b 0 kisi_parasitics\nItest 0 {port} DC {int(not f)} AC 1",
                ["v(a)", "v(b)"], f,
            ))
        actual = list(zip(*columns))
        expected = [[complex(*z) for z in row] for row in matrix]
        worst = max(worst, error(actual, expected))
        require(actual[0][0].real > 0 and actual[1][1].real > 0, f"Negative port resistance at {f:g} Hz")
    first = ref["z_rl_ohm"][0][0][0][0]
    last = ref["z_rl_ohm"][-1][0][0][0]
    require(last > first, "MQS resistance did not increase with frequency")
    print(f"MQS ngspice vs extraction: {100 * worst:.4g}% worst port-scaled error (DC to 1 GHz)")
    require(worst < 0.01, "MQS SPICE readback exceeded 1% port-scaled error")


def compare_eqs(kisi, ngspice, directory):
    board = directory / "lossy_plates.kicad_pcb"
    source = (FIXTURES / "parallel_plates.kicad_pcb").read_text(encoding="utf-8")
    board.write_text(source.replace("(loss_tangent 0)", "(loss_tangent 0.025)"), encoding="utf-8")
    ref = extract(
        kisi, board, *PLATE_GRID, *PADS, "--stage", "eqs",
        "--frequencies", frequencies([0.0, EQS_HZ]), "--sigma-sm", SIGMA,
    )
    export = extract(
        kisi, board, *PLATE_GRID, *PADS, "--stage", "export", "--eqs-at", str(EQS_HZ),
        "--sigma-sm", SIGMA, "--out", str(directory / "eqs.lib"),
    )
    require(export["pin_order"] == ["P1.1", "P1.2", "env (outer electric reference)"], "Unexpected EQS pin order")
    for f, matrix in zip([0.0, EQS_HZ], ref["y_e_s"]):
        columns = []
        for driven in (0, 1):
            drives = [
                f"V{pin} {pin} 0 DC {int(not f and j == driven)} AC {int(j == driven)}"
                for j, pin in enumerate(("a", "b"))
            ]
            circuit = "\n".join([".include eqs.lib", "Xpcb a b 0 kisi_parasitics", *drives])
            columns.append(read_back(ngspice, directory, circuit, ["i(va)", "i(vb)"], f, currents=True))
        worst = error(list(zip(*columns)), [[complex(*y) for y in row] for row in matrix])
        print(f"EQS ngspice vs extraction at {f:g} Hz: {100 * worst:.5f}% worst port-scaled error")
        require(worst < 2e-5, f"EQS SPICE readback exceeded 0.002% port-scaled error at {f:g} Hz")


def compare_combined(kisi, ngspice, directory):
    board = FIXTURES / "coupled_tracks.kicad_pcb"
    f = 1e9
    freq = frequencies([f])
    pads = ["--pad", "P1.1", "--pad", "P1.4"]
    rl = extract(kisi, board, *TRACK_GRID, *PORTS, "--stage", "mqs", "--frequencies", freq)
    eqs = extract(
        kisi, board, *TRACK_GRID, *pads, "--stage", "eqs", "--frequencies", freq, "--sigma-sm", SIGMA,
    )
    export = extract(
        kisi, board, *TRACK_GRID, *PORTS, *pads, "--stage", "export", "--format", "mqs-spice",
        "--frequencies", ANCHORS, "--eqs-at", freq, "--sigma-sm", SIGMA,
        "--out", str(directory / "combined.lib"),
    )
    require(export["pin_order"][-1] == "env (outer electric reference)", "Combined export lacks the electric reference")
    z = [[complex(*v) for v in row] for row in rl["z_rl_ohm"][0]]
    y = [[complex(*v) for v in row] for row in eqs["y_e_s"][0]]
    # The testbench connects both negative RL terminals to the electric reference.
    # With the electric Y in shunt, the measured Z solves (I + Z_RL Y) Z = Z_RL.
    a, b = [int(j == 0) + sum(z[0][k] * y[k][j] for k in range(2)) for j in range(2)]
    c, d = [int(j == 1) + sum(z[1][k] * y[k][j] for k in range(2)) for j in range(2)]
    expected = [
        [(d * z[0][j] - b * z[1][j]) / (a * d - b * c) for j in range(2)],
        [(a * z[1][j] - c * z[0][j]) / (a * d - b * c) for j in range(2)],
    ]
    columns = [
        read_back(
            ngspice, directory,
            f".include combined.lib\nXpcb a 0 b 0 0 kisi_parasitics\nItest 0 {port} DC 0 AC 1",
            ["v(a)", "v(b)"], f,
        )
        for port in ("a", "b")
    ]
    worst = error(list(zip(*columns)), expected)
    print(f"Combined MQS + EQS ngspice vs extraction at {f:g} Hz: {100 * worst:.5f}% worst port-scaled error")
    require(worst < 1e-3, "Combined SPICE readback exceeded 0.1% port-scaled error")
    deck = ".include combined.lib\nXpcb a 0 b 0 0 kisi_parasitics"
    dc = read_back(ngspice, directory, f"{deck}\nItest 0 a DC 1", ["v(a)"], 0.0)[0].real
    transient = simulate(
        ngspice, directory, f"{deck}\nItest 0 a PULSE(0 1 5n 10n 10n 20u 40u)",
        "tran 10n 10u 0 20n\nmeas tran settled find v(a) at=8u\nmeas tran peak max v(a) from=5n to=30n\nprint settled peak",
        ["settled", "peak"],
    )
    require(transient["peak"] > dc, "Combined transient lacks the inductive step response")
    require(math.isclose(transient["settled"], dc, rel_tol=1e-3), "Combined transient did not settle to DC")
    print(f"Combined ngspice transient settles to {transient['settled'] * 1e3:.4f} mV at 1 A")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kisi", type=Path)
    parser.add_argument("--ngspice", default="ngspice")
    args = parser.parse_args()
    ngspice = str(Path(args.ngspice).resolve()) if Path(args.ngspice).is_file() else shutil.which(args.ngspice)
    require(ngspice is not None, f"Could not find ngspice: {args.ngspice}")
    with tempfile.TemporaryDirectory(prefix="kisi-parasitics-") as directory:
        compare_mqs(args.kisi.resolve(), ngspice, Path(directory))
        compare_eqs(args.kisi.resolve(), ngspice, Path(directory))
        compare_combined(args.kisi.resolve(), ngspice, Path(directory))


if __name__ == "__main__":
    main()
