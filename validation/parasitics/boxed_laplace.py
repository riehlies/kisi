#!/usr/bin/env python3
"""Independent finite-volume refinement of the homogeneous boxed coupons."""

import argparse
import json
from pathlib import Path

import numpy as np
import pyamg
from scipy import sparse

from generate_references import AIR_BOX, AIR_PLATES, GUARD


EPS0 = 8.8541878128e-12
REFINEMENTS = [(0.25, 6, 1), (0.25, 6, 4), (0.25, 12, 1), (0.25, 12, 4),
               (0.125, 6, 1), (0.125, 12, 2), (0.125, 20, 8), (0.0625, 22, 4), (0.0625, 30, 8)]


def capacitance(metals, pitch, air_layers, gap_layers):
    """Return the Maxwell matrix in F and the grid shape with the outer faces grounded."""
    lower, upper = AIR_BOX
    xy = np.linspace(lower[0], upper[0], round((upper[0] - lower[0]) / pitch) + 1)
    z = np.concatenate([
        np.linspace(lower[2], 0, air_layers + 1),
        np.linspace(0.035, 0.235, gap_layers + 1),
        np.linspace(0.270, upper[2], air_layers + 1),
    ])
    widths = [np.diff(edges) for edges in (xy, xy, z)]
    centres = [(edges[1:] + edges[:-1]) * 0.5 for edges in (xy, xy, z)]
    shape = tuple(len(delta) for delta in widths)
    indices = np.arange(np.prod(shape)).reshape(shape)
    coords = np.meshgrid(*centres, indexing="ij", sparse=True)
    owners = np.full(shape, -1, dtype=int)
    for i, (start, end) in enumerate(metals):
        interior = [(v > a) & (v < b) for v, a, b in zip(coords, start, end)]
        owners[interior[0] & interior[1] & interior[2]] = i
    owners = owners.ravel()
    free = owners < 0

    diag = np.zeros(indices.size)
    rows, cols, coeffs = [], [], []
    for axis, delta in enumerate(widths):
        along = np.moveaxis(indices, axis, 0)
        a, b = along[:-1], along[1:]
        side1, side2 = (widths[i] for i in range(3) if i != axis)
        area = side1[:, None] * side2[None, :] * 1e-3
        distance = np.where(free[a], delta[:-1, None, None] * 0.5, 0)
        distance += np.where(free[b], delta[1:, None, None] * 0.5, 0)
        coeffs_ab = np.divide(area, distance, out=np.zeros_like(distance), where=distance > 0)
        a, b, coeffs_ab = a.ravel(), b.ravel(), coeffs_ab.ravel()
        rows.extend((a, b))
        cols.extend((b, a))
        coeffs.extend((-coeffs_ab, -coeffs_ab))
        diag[a] += coeffs_ab
        diag[b] += coeffs_ab
        diag[along[0].ravel()] += area.ravel() / (delta[0] * 0.5)
        diag[along[-1].ravel()] += area.ravel() / (delta[-1] * 0.5)
    ids = np.arange(indices.size)
    rows.append(ids)
    cols.append(ids)
    coeffs.append(diag)
    entries = (np.concatenate(coeffs), (np.concatenate(rows), np.concatenate(cols)))
    laplace = sparse.coo_matrix(entries, shape=(ids.size, ids.size)).tocsr()
    laplace.eliminate_zeros()
    amg = pyamg.smoothed_aggregation_solver(laplace[free, :][:, free], symmetry="symmetric")
    matrix = []
    for j in range(len(metals)):
        voltage = (owners == j).astype(float)
        rhs = -(laplace @ voltage)[free]
        voltage[free] = amg.solve(rhs, tol=1e-10, maxiter=300, accel="cg")
        flux = laplace @ voltage
        residual = np.linalg.norm(flux[free]) / np.linalg.norm(rhs)
        if residual > 1e-8:
            raise RuntimeError(f"AMG relative residual {residual}")
        matrix.append([EPS0 * flux[owners == i].sum() for i in range(len(metals))])
    return np.array(matrix).T, shape


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    data = {"versions": {"numpy": np.__version__, "pyamg": pyamg.__version__}}
    for name, metals, steps in [
        ("plates", AIR_PLATES, REFINEMENTS),
        ("guard", GUARD, [REFINEMENTS[i] for i in (0, 3, 6, 8)]),
    ]:
        data[name] = []
        for pitch, air, gap in steps:
            matrix, shape = capacitance(metals, pitch, air, gap)
            result = {"pitch_mm": pitch, "air_layers_per_side": air, "gap_layers": gap,
                      "shape": shape, "c_f": matrix.tolist()}
            data[name].append(result)
            print(name, pitch, air, gap, shape, (matrix * 1e12).tolist(), flush=True)
    if args.out:
        args.out.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
