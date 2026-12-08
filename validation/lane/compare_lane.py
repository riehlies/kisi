"""Whole-lane study: openEMS (4 runs, one excited port each) against kisi's Touchstone export of the same lane.

usage: python3 compare_lane.py RESULTS_DIR KISI_SMOOTH.s4p KISI_DEFAULT.s4p OUT_PREFIX

RESULTS_DIR holds lane_ex0.json … lane_ex3.json (openems_lane.py). Port order (both): 1 J8.44 P, 2 J8.42 N,
3 U18.B2 P, 4 U18.B1 N; reference 42.5 ohm per port. Writes OUT_PREFIX.json (numbers) and OUT_PREFIX.csv (curves).
"""
import json, sys, os
import numpy as np


def read_s4p(p):
    rows = [l for l in open(p) if l.strip() and not l.startswith(("!", "#"))]
    v = np.array(" ".join(rows).split(), float).reshape(-1, 33)
    return v[:, 0], (v[:, 1::2] + 1j * v[:, 2::2]).reshape(-1, 4, 4)


def reduce_parts(S, f, z0, parts):
    """terminate the gap ports (indices 4.. of S) with the series parts: Z = R + jwL + 1/(jwC); returns the 4-port"""
    a, b = [0, 1, 2, 3], list(range(4, S.shape[1]))
    out = np.empty((len(f), 4, 4), complex)
    for k, fk in enumerate(f):
        w = 2 * np.pi * fk
        z = np.array([p["r"] + 1j * w * p["l"] + (1 / (1j * w * p["c"]) if p["c"] else 0) for p in parts])
        G = np.diag((z - z0) / (z + z0))
        Sk = S[k]
        out[k] = Sk[np.ix_(a, a)] + Sk[np.ix_(a, b)] @ G @ np.linalg.solve(np.eye(len(b)) - Sk[np.ix_(b, b)] @ G, Sk[np.ix_(b, a)])
    return out


def read_oems(d, n_ports=4, prefix="lane_ex"):
    S, f = None, None
    for j in range(n_ports):
        r = json.load(open(os.path.join(d, f"{prefix}{j}.json")))
        run = r["runs"][0]
        f = np.array(run["freq"])
        if S is None:
            S = np.zeros((len(f), n_ports, n_ports), complex)
        col = np.array([[complex(*x) for x in row] for row in run["s"]])  # [port][freq]
        S[:, :, run["excited"]] = col.T
    return f, S


def mixed(S):
    """differential port 1 = (1 - 2)/sqrt 2, port 2 = (3 - 4)/sqrt 2 (kisi's order)"""
    M = np.array([[1, -1, 0, 0], [0, 0, 1, -1], [1, 1, 0, 0], [0, 0, 1, 1]]) / np.sqrt(2)
    return np.einsum("ij,fjk,kl->fil", M, S, M.T)


def tdr(f, s11, z0, rise=35e-12, n=8192):
    """differential TDR (step response of S11 with a Gaussian edge, 10-90 % rise), impedance over time"""
    df = f[1] - f[0]
    fg = np.arange(0, f[-1] + df / 2, df)
    s = np.interp(fg, f, s11.real) + 1j * np.interp(fg, f, s11.imag)
    s[0] = s[1].real  # DC: the lowest point
    sig = rise / 2.563
    s = s * np.exp(-2 * (np.pi * fg * sig) ** 2)
    h = np.fft.irfft(s, n)
    step = np.cumsum(h)
    t = np.arange(n) / (n * df)
    return t, z0 * (1 + step) / (1 - step)


def main():
    d, ks, kd, outp = sys.argv[1:5]
    if os.path.exists(os.path.join(d, "lane_full_ex5.json")):  # 6-port run: C43/C42 as gap ports 5/6
        fo, S6 = read_oems(d, 6, "lane_full_ex")
        part = {"r": 0.03, "l": 0.35e-9, "c": 220e-9}  # kisi's 0402 model (data/components.json)
        if "--cap-short" in sys.argv:
            part = {"r": 0.0, "l": 0.0, "c": 0.0}
        So = reduce_parts(S6, fo, 42.5, [part, part])
    else:
        fo, So = read_oems(d)
    fk, Sk = read_s4p(ks)
    _, Sd = read_s4p(kd)
    # openEMS on kisi's grid (both start near 0; interpolate the complex S)
    Soi = np.empty_like(Sk)
    for i in range(4):
        for j in range(4):
            Soi[:, i, j] = np.interp(fk, fo, So[:, i, j].real) + 1j * np.interp(fk, fo, So[:, i, j].imag)
    Mo, Mk, Md = mixed(Soi), mixed(Sk), mixed(Sd)
    db = lambda x: 20 * np.log10(np.abs(x))
    res = {"f_hz": [float(fk[0]), float(fk[-1])], "points": int(len(fk))}
    for fq in (4e9, 8e9, 12e9, 16e9, 20e9):
        i = int(np.argmin(abs(fk - fq)))
        res[f"{fq/1e9:.0f}GHz"] = {
            "sdd21_db": {"openems": round(float(db(Mo[i, 1, 0])), 3), "kisi_smooth": round(float(db(Mk[i, 1, 0])), 3), "kisi_default": round(float(db(Md[i, 1, 0])), 3)},
            "sdd11_db": {"openems": round(float(db(Mo[i, 0, 0])), 2), "kisi_smooth": round(float(db(Mk[i, 0, 0])), 2)},
            "scd21_db": {"openems": round(float(db(Mo[i, 3, 0])), 2), "kisi_smooth": round(float(db(Mk[i, 3, 0])), 2)},
        }
    # delay: unwrapped phase slope of Sdd21 below 8 GHz
    band = (fk > 0.5e9) & (fk < 8e9)
    for k, M in (("openems", Mo), ("kisi_smooth", Mk)):
        ph = np.unwrap(np.angle(M[:, 1, 0]))
        res.setdefault("delay_ps", {})[k] = round(float(-np.polyfit(2 * np.pi * fk[band], ph[band], 1)[0] * 1e12), 1)
    # passivity / reciprocity of the openEMS matrix
    sv = np.linalg.svd(So, compute_uv=False).max(axis=1)
    res["openems_max_singular_value"] = round(float(sv[fo < 20e9].max()), 4)
    res["openems_reciprocity_max_abs"] = round(float(np.abs(So - So.transpose(0, 2, 1))[fo < 20e9].max()), 4)
    t, zo = tdr(fk, Mo[:, 0, 0], 85.0)
    _, zk = tdr(fk, Mk[:, 0, 0], 85.0)
    win = t < 600e-12
    res["tdr_min_ohm"] = {"openems": round(float(zo[win].min()), 1), "kisi_smooth": round(float(zk[win].min()), 1)}
    res["tdr_max_ohm"] = {"openems": round(float(zo[win].max()), 1), "kisi_smooth": round(float(zk[win].max()), 1)}
    res["tdr_rms_diff_ohm_0_600ps"] = round(float(np.sqrt(np.mean((zo[win] - zk[win]) ** 2))), 2)
    json.dump(res, open(outp + ".json", "w"), indent=1)
    np.savetxt(outp + "_freq.csv", np.column_stack([fk, db(Mo[:, 1, 0]), db(Mk[:, 1, 0]), db(Md[:, 1, 0]), db(Mo[:, 0, 0]), db(Mk[:, 0, 0])]),
               delimiter=",", header="f_hz,sdd21_db_openems,sdd21_db_kisi_smooth,sdd21_db_kisi_default,sdd11_db_openems,sdd11_db_kisi_smooth", comments="")
    np.savetxt(outp + "_tdr.csv", np.column_stack([t[win], zo[win], zk[win]]), delimiter=",", header="t_s,zdiff_openems,zdiff_kisi_smooth", comments="")
    print(json.dumps(res, indent=1))


if __name__ == "__main__":
    main()
