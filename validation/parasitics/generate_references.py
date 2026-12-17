#!/usr/bin/env python3
"""Regenerate external references without reading Kisi's raster or exported matrices."""

import argparse
import json
import math
from pathlib import Path
import re
import subprocess
import tempfile


AIR_PLATES = [((1, 1, 0), (5, 5, .035)), ((1, 1, .235), (5, 5, .270))]
AIR_BOX = ((-1.5, -1.5, -1.4), (7.5, 7.5, 1.67))
GUARD = [((x, 2, 0), (x + .75, 4, .035)) for x in (1, 2.5, 4)]
RHO = 1.72e-8


def box(stream, conductor, lower, upper, pitch):
    for axis in range(3):
        u, v = (axis + 1) % 3, (axis + 2) % 3
        nu, nv = (math.ceil((upper[j] - lower[j]) / pitch - 1e-10) for j in (u, v))
        for high in (False, True):
            for i in range(nu):
                for j in range(nv):
                    corners = [(0, 0), (1, 0), (1, 1), (0, 1)]
                    if not high:
                        corners.reverse()
                    vertices = []
                    for x, y in corners:
                        p = [0.0] * 3
                        p[axis] = upper[axis] if high else lower[axis]
                        p[u] = lower[u] + (i + x) * (upper[u] - lower[u]) / nu
                        p[v] = lower[v] + (j + y) * (upper[v] - lower[v]) / nv
                        vertices.extend(p)
                    stream.write(f"Q {conductor} " + " ".join(f"{p * 1e-3:.12e}" for p in vertices) + "\n")


def fastcap(exe, directory, metals, pitch, enclosure_pitch=None):
    deck = directory / "coupon.qui"
    with deck.open("w", encoding="ascii") as f:
        f.write("0 Analytic rectangular conductors and optional enclosure in metres\n")
        for i, shape in enumerate(metals, 1):
            box(f, i, *shape, pitch)
        if enclosure_pitch is not None:
            box(f, len(metals) + 1, *AIR_BOX, enclosure_pitch)
    n = len(metals) + (enclosure_pitch is not None)
    return fastcap_matrix(exe, directory, [deck], n)


def fastcap_matrix(exe, directory, args, n):
    proc = subprocess.run([exe, *args, "-t0.000001"], cwd=directory, text=True, capture_output=True)
    # This FastCap release can return the last printf's status on success. Require a complete matrix.
    match = re.search(r"CAPACITANCE MATRIX, (femtofarads|picofarads|nanofarads)", proc.stdout)
    if not match:
        raise RuntimeError(proc.stderr or proc.stdout[-2000:])
    scale = {"femtofarads": 1e-15, "picofarads": 1e-12, "nanofarads": 1e-9}[match[1]]
    tail = proc.stdout[match.end():]
    result = [
        [float(v) * scale for v in m.split()[2:]]
        for m in tail.splitlines() if re.match(r"^\s*\d+%GROUP\d+\s+\d+\s+", m)
    ]
    if len(result) != n or any(len(row) != n for row in result):
        raise RuntimeError(f"incomplete {n} × {n} FastCap matrix")
    return result


def fasthenry(exe, directory, width_elements, thickness_elements):
    lines = ["* Two 2 mm by 0.50 mm by 35 um rectangular strips", ".units mm", f".default sigma={1e-3 / RHO:.16g}"]
    for row, y in [(1, 1.125), (2, 2.125)]:
        for i in range(9):
            lines.append(f"N{row}_{i} x={1.125 + i * .25} y={y} z=0")
        for i in range(8):
            lines.append(
                f"E{row}_{i} N{row}_{i} N{row}_{i+1} w=0.5 h=0.035 nwinc={width_elements} nhinc={thickness_elements}"
            )
    lines.extend([".external N1_0 N1_8", ".external N2_8 N2_0", ".freq fmin=1e3 fmax=1e9 ndec=1", ".end"])
    return henry_matrix(exe, directory, "coupled_tracks", lines, 7)


def henry_buck(exe, directory, width_elements, thickness_elements):
    lines = ["* Two-layer loop with lower return strip and equivalent square via bars", ".units mm",
             f".default sigma={1e-3 / RHO:.16g}"]
    for row, y, z, width in [(1, 1, 0, 0.5), (2, 2.125, 0.235, 0.75)]:
        for i in range(9):
            lines.append(f"N{row}_{i} x={1.125 + i * .25} y={y} z={z}")
        for i in range(8):
            lines.append(f"E{row}_{i} N{row}_{i} N{row}_{i+1} w={width} h=0.035 nwinc={width_elements} nhinc={thickness_elements}")
    side = math.sqrt(math.pi * 0.025 * (0.2 + 0.025))
    for i in (0, 8):
        lines.append(f"Nvia_{i} x={1.125 + i * .25} y=2.125 z=0")
        lines.append(f"Evia_{i} Nvia_{i} N2_{i} w={side:.12g} h={side:.12g} nwinc=3 nhinc=3")
    lines.extend([".external N1_0 N1_8", ".external Nvia_8 Nvia_0", ".freq fmin=1e3 fmax=1e8 ndec=1", ".end"])
    return henry_matrix(exe, directory, "buck_loop", lines, 6)


def henry_matrix(exe, directory, name, lines, count, ports=2, switches=()):
    deck = directory / f"{name}.inp"
    deck.write_text("\n".join(lines) + "\n", encoding="ascii")
    proc = subprocess.run([exe, deck, "-s", "ludecomp", "-m", "direct", *switches],
                          cwd=directory, text=True, capture_output=True)
    if proc.returncode:
        raise RuntimeError(proc.stdout[-2000:] + proc.stderr[-2000:])
    raw = (directory / "Zc.mat").read_text(encoding="ascii")
    result = {}
    for part in raw.split("Impedance matrix for frequency = ")[1:]:
        head, *rows = part.splitlines()
        f = int(float(head.split()[0]))
        z = [[float(v.replace("j", "")) for v in row.split()] for row in rows[:ports]]
        if len(z) != ports or any(len(row) != 2 * ports for row in z):
            raise RuntimeError(f"incomplete FastHenry matrix at {f} Hz")
        result[str(f)] = [[row[i:i + 2] for i in range(0, 2 * ports, 2)] for row in z]
    if len(result) != count:
        raise RuntimeError(f"incomplete FastHenry sweep, found {list(result)}")
    return result


def generate(fastcap_exe, fasthenry_exe, directory):
    plates = {str(h): fastcap(fastcap_exe, directory, AIR_PLATES, h) for h in (.5, .25, .125, .0625)}
    boxed = {
        f"{h}/{b}": fastcap(fastcap_exe, directory, AIR_PLATES, h, b)
        for h, b in ((.25, .5), (.125, .5), (.125, .25), (.0625, .25))
    }
    guard = {str(h): fastcap(fastcap_exe, directory, GUARD, h) for h in (.25, .125, .0625)}
    boxed_guard = {
        f"{h}/{b}": fastcap(fastcap_exe, directory, GUARD, h, b)
        for h, b in ((.25, .5), (.125, .25), (.0625, .25))
    }
    tracks = {
        f"{w}x{h}": fasthenry(fasthenry_exe, directory, w, h)
        for w, h in ((7, 3), (11, 7))
    }
    return {
        "fastcap": {
            "version": "MIT FastCap 2.0 (18Sep92), -t0.000001",
            "source": "https://www.rle.mit.edu/cpg/codes/fastcap-2.0-18Sep92.tgz",
            "open_plates_f": plates,
            "boxed_plates_f": boxed,
            "open_guard_f": guard,
            "boxed_guard_f": boxed_guard,
            "grounded_box_terminal": "last",
        },
        "fasthenry": {
            "version": "FastHenry2 R3.0.1, direct LU, 8 segments per strip",
            "source": "https://github.com/ediloren/FastHenry2/tree/R3.0.1",
            "tracks_ohm_re_im": tracks,
            "buck_loop_ohm_re_im": {f"{w}x{h}": henry_buck(fasthenry_exe, directory, w, h) for w, h in ((7, 3), (11, 7))},
        },
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fastcap", required=True, type=Path)
    parser.add_argument("--fasthenry", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="kisi-parasitics-references-") as directory:
        result = generate(args.fastcap.resolve(), args.fasthenry.resolve(), Path(directory))
    args.out.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
