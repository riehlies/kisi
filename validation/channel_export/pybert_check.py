#!/usr/bin/env python3
"""PyBERT runs kisi's PyBERT export (`kisi export --format pybert`): do its files say what kisi computes?

Usage: QT_QPA_PLATFORM=offscreen python pybert_check.py <kisi> <board.kicad_pcb> --lane NAME [--lane NAME …]
           [--config FILE] [--out DIR] [--report FILE.md] [--strict]

Needs Python 3.10–3.13 with the version of PyBERT the export is written for: pip install "PipBERT==11.2.0"
(the PyPI package named PyBERT is another project). Per lane, on kisi's formula impedances (native CLI):

  1 file     PyBERT's own import of the Touchstone file against kisi's ordinary Touchstone file: Sdd21 and Sdd11
             (Sdd11 also says which end is the transmitter's); an artificially unequal pair (its N line longer and
             lossier) gives the Sdd21 computed here from the four lines, and another one in wrong port orders
  2 run      `pybert sim` runs each configuration as a user does; the eye PyBERT reports (every configuration)
  3 pulse    the pulse response PyBERT computes, against the network solution (kisi's S-parameters with the profile's
             ends, vertical edges as PyBERT's): once as exported, once with the ends as files in cascade with the
             channel, where PyBERT needs no approximation. The first difference is PyBERT's treatment of the ends,
             the second one its numerics and kisi's frequency grid
  4 eye      kisi's eye (`kisi check`), the network solution with kisi's edge (must be kisi's eye) and with vertical
             edges, and PyBERT's without equaliser, as fractions of the swing

--strict fails when the file, the run or the numerics are off (limits: LIMITS); the differences that PyBERT's
treatment of the ends makes are reported, not judged.
"""
import argparse, json, os, subprocess, sys

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")  # PyBERT's plots need Qt, not a screen
import numpy as np

LIMITS = {
    "import": 1e-5,     # |S| difference of PyBERT's import to kisi's Touchstone file
    "order": 0.05,      # a wrong port order must change Sdd21 by at least this
    "numerics": 0.02,   # cursors of the pulse response with the ends in cascade, of the main cursor
    "eye_kisi": 0.02,   # kisi's eye height against the network solution with kisi's edge
    "eye_pybert": 0.04, # the opening of PyBERT's simulated samples against the eye of its own pulse response
}
SPU = 32
BER = 1e-12


def renorm(s, z0, z1):
    """S-matrices with the same reference at every port, from z0 to z1."""
    n = s.shape[1]
    g, i = (z1 - z0) / (z1 + z0), np.eye(n)
    return (s - g * i) @ np.linalg.inv(i - g * s)


def mixed(s, p, n):
    """Differential 2-port of a 4-port; p, n: the P and N ports at the two ends."""
    m = np.zeros((2, 4))
    for k in range(2):
        m[k, p[k]], m[k, n[k]] = 2**-0.5, -(2**-0.5)
    return np.einsum("ij,kjl,ml->kim", m, s, m)


def transfer(f, s, z, rs, cs, rl, cl):
    """V(receiver) / emf of a 2-port (reference z) between a source rs with cs across it and a load rl with cl."""
    s11, s12, s21, s22 = s[:, 0, 0], s[:, 0, 1], s[:, 1, 0], s[:, 1, 1]
    d, w = 2 * s21, 2j * np.pi * f
    a = ((1 + s11) * (1 - s22) + s12 * s21) / d
    b = z * ((1 + s11) * (1 + s22) - s12 * s21) / d
    c = ((1 - s11) * (1 - s22) - s12 * s21) / d / z
    e = ((1 - s11) * (1 + s22) + s12 * s21) / d
    y = 1 / rl + w * cl
    v1, i1 = a + b * y, c + e * y
    return 1 / (v1 * (1 + rs * w * cs) + rs * i1)


def pulse(f, h, ui, t, rise=0.0):
    """Response to one bit at times t from the transfer h on the grid f (f[0] = 0); rise: Gaussian 10–90 % edge."""
    x = h * np.sinc(f * ui) * np.exp(-1j * np.pi * f * ui) * ui * (f[1] - f[0])
    if rise:
        x = x * np.exp(-(np.log(2) / 2) * (f * rise / 0.3394) ** 2)
    return x[0].real + 2 * (np.exp(2j * np.pi * np.outer(t, f[1:])) @ x[1:]).real


def prbs7():
    s, out = 0x7F, []
    for _ in range(127):
        b = ((s >> 6) ^ (s >> 5)) & 1
        s = ((s << 1) | b) & 0x7F
        out.append(b)
    return np.array(out)


def eye(p):
    """Height at the best phase for PRBS7 from a pulse response with SPU samples per bit (kisi's eye: bits 0 and 1)."""
    bits, n = prbs7(), len(p) // SPU
    p = p[: n * SPU].reshape(n, SPU)
    v = sum(np.outer(np.roll(bits, k), p[k]) for k in range(n))  # [bit, phase]: bit j - k with cursor k
    best = -np.inf
    for ph in range(SPU):
        k = int(np.argmax(p[:, ph]))
        b = np.roll(bits, k)
        best = max(best, v[b == 1, ph].min() - v[b == 0, ph].max())
    return best


def cursors(p, pre=2, post=20):
    """The pulse response at bit spacing around its main cursor (the middle of the top, as kisi's eye takes it)."""
    i0 = int(np.argmax(p))
    a = b = i0
    while a > 0 and p[a - 1] >= 0.95 * p[i0]:
        a -= 1
    while b + 1 < len(p) and p[b + 1] >= 0.95 * p[i0]:
        b += 1
    k = (a + b) // 2 + SPU * np.arange(-pre, post + 1)
    return np.where((k >= 0) & (k < len(p)), p[np.clip(k, 0, len(p) - 1)], 0.0)


def cursor_diff(a, b):
    """Largest difference of two pulse responses' cursors, of the main cursor. (The edges are vertical: a comparison
    of all samples would show how each side samples the edge, not the channel.)"""
    a, b = cursors(a), cursors(b)
    return float(np.abs(a - b).max() / b.max())


def kisi_json(exe, args):
    r = subprocess.run([exe, *args], capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"kisi {' '.join(args)}: {r.stderr.strip() or r.stdout.strip()}")
    return json.loads(r.stdout)


def two_port(path, f, s, z):
    with open(path, "w") as h:
        h.write(f"# HZ S RI R {z}\n")
        for k, x in enumerate(f):
            m = s[k]
            h.write(f"{x:.9e} " + " ".join(f"{v.real:.9e} {v.imag:.9e}" for v in (m[0, 0], m[1, 0], m[0, 1], m[1, 1])) + "\n")


def end_file(path, f, r, c, z, tx):
    """An end as a 2-port: the resistance beyond z in series, then c in parallel (receiver: c alone)."""
    out = np.zeros((len(f), 2, 2), complex)
    for k, w in enumerate(2j * np.pi * f):
        m = np.array([[1, 0], [w * c, 1]])
        if tx:
            m = np.array([[1, r - z], [0, 1]]) @ m
        a, b, cc, d = m[0, 0], m[0, 1] / z, m[1, 0] * z, m[1, 1]
        q = a + b + cc + d
        out[k] = np.array([[a + b - cc - d, 2 * (a * d - b * cc)], [2, -a + b - cc + d]]) / q
    two_port(path, f, out, z)


def check_order(s, f, z, pair, ui):
    """An unequal pair through PyBERT's import: the right order gives the known Sdd21, others do not. (One line
    turned round, or the whole pair, leaves Sdd21 as it is: the channel is reciprocal. Sdd11 shows the direction.)"""
    import tempfile
    from skrf import Network
    from pybert.utility.sparam import import_freq

    # the N line (ports 3 → 4 of the file) longer by 0.1 UI at its far end, and lossier
    t = s.copy()
    x = 0.8 * np.exp(-2j * np.pi * f * 0.1 * ui)
    t[:, 3, :] *= x[:, None]
    t[:, :, 3] *= x[:, None]
    want = 0.5 * (t[:, 1, 0] - t[:, 1, 2] - t[:, 3, 0] + t[:, 3, 2])
    res = {}
    with tempfile.TemporaryDirectory() as d:
        for name, o in {"as exported": [0, 1, 2, 3], "kisi's other files (P, N | P, N)": [0, 2, 1, 3],
                        "far ends of P and N exchanged": [0, 3, 2, 1]}.items():
            p = os.path.join(d, "x.s4p")
            Network(f=f, f_unit="Hz", s=t[:, o][:, :, o], z0=z).write_touchstone(p, form="ri")
            res[name] = float(np.abs(import_freq(p).s[:, 1, 0] - want).max())
    return res


def lane(a, name):
    import warnings
    warnings.filterwarnings("ignore")
    from skrf import Network
    import pybert
    from pybert.mcp.server import get_config, _apply_config, _eye_width_ui, _vert_eye_heights_v
    from pybert.pybert import PyBERT
    from pybert.utility.sparam import import_freq

    cfg_args = (["--config", os.path.abspath(a.config)] if a.config else [])
    out = os.path.abspath(os.path.join(a.out, name.replace("/", "_")))
    board = os.path.abspath(a.board)
    ex = kisi_json(a.kisi, ["export", board, *cfg_args, "--lane", name, "--format", "pybert", "--out", out])["lanes"][0]
    pb = ex["pybert"]
    r = {"lane": ex["lane"], "profile": ex["profile"], "rate": pb["bit_rate_gbps"], "bad": []}
    if pybert.__version__ != pb["pybert_version"]:
        sys.exit(f"PyBERT {pybert.__version__} is installed, kisi writes for {pb['pybert_version']}")
    bad = lambda ok, what: ok or r["bad"].append(what)
    os.chdir(out)

    # 1: the file
    pair, e = pb["touchstone"].endswith(".s4p"), pb["ends"]
    mine = Network(pb["touchstone"])
    z = float(mine.z0[0, 0].real)
    dd = import_freq(pb["touchstone"])                     # what PyBERT makes of it
    f, s, zd = dd.f, dd.s, float(dd.z0[0, 0].real)
    # kisi's ordinary file on the same grid (its microstrip dispersion depends a little on the top frequency)
    kisi_json(a.kisi, ["export", board, *cfg_args, "--lane", name, "--format", "touchstone", "--out", os.path.join(out, "same_grid"),
                       "--fmax", repr(pb["f_max_hz"] / 1e9), "--fmin", repr(pb["f_step_hz"] / 1e9)])
    ref = Network(os.path.join("same_grid", pb["touchstone"].replace("_pybert", "")))
    sr = renorm(ref.s, float(ref.z0[0, 0].real), z)
    sr = mixed(sr, (0, 2), (1, 3)) if pair else sr
    assert len(ref.f) == len(f) - 1 and np.allclose(ref.f, f[1:]), "different grids"
    r["import"] = [float(np.abs(s[1:, m, 0] - sr[:, m, 0]).max()) for m in (1, 0)]
    bad(max(r["import"]) < LIMITS["import"], f"PyBERT's import differs from kisi's Touchstone file: {r['import']}")
    ui = 1e-9 / pb["bit_rate_gbps"]
    if pair:
        r["order"] = check_order(mine.s, f, z, pair, ui)
        right = r["order"].pop("as exported")
        bad(right < 1e-6, f"unequal pair: Sdd21 off by {right}")
        bad(min(r["order"].values()) > LIMITS["order"], f"a wrong port order does not show: {r['order']}")

    # 2: the runs
    r["runs"] = []
    for c in pb["configurations"]:
        p = subprocess.run([os.path.join(os.path.dirname(sys.executable), "pybert"), "sim", c], capture_output=True, text=True)
        data = c.replace(".yaml", ".pybert_data")
        bad(p.returncode == 0 and os.path.exists(data), f"pybert sim {c}: exit {p.returncode} {p.stderr[-300:]}")
        if os.path.exists(data):
            os.remove(data)
        q = PyBERT(run_simulation=False, gui=False)
        _apply_config(q, get_config(c))
        q.simulate(initial_run=True, update_plots=True)
        bad(q.status == "Ready." and (q.n_errs_dfe == 0 or "_eq" in c), f"{c}: {q.status}, {q.n_errs_dfe} errors")
        # the opening of the simulated signal: at PyBERT's recovered clock (the middle between the crossings), and at the
        # best phase, which is where kisi's eye height is taken
        y, d = np.asarray(q.dfe_out), np.asarray(q.dfe_slicer_decisions)
        ck = np.where(np.asarray(q.clocks))[0][-len(d):]

        def opening(o):
            v = y[np.clip(ck + o, 0, len(y) - 1)]
            return float(v[d > 0].min() - v[d < 0].max()) / (2 * ex["bench_ends"]["swing_v"])
        r["runs"].append({"config": c, "errors": int(q.n_errs_dfe), "width_ui": _eye_width_ui(q, BER), "height_v": _vert_eye_heights_v(q, BER)[0],
                          "clock": opening(0), "best": max(opening(o) for o in range(-SPU // 2, SPU // 2)), "isi_ps": q.isi_dfe * 1e12,
                          "warning": q.dfe_warning})

    # 3: the pulse responses (per volt of the source; the network solution on the file's own grid)
    diff = pb["differential"]
    cs, cl = e["cout_pf"] * 0.5e-12, e["cin_pf"] * 0.5e-12  # two in series, as PyBERT takes them
    h = transfer(f, s, zd, e["rs_ohm"], cs, e["rin_ohm"], cl)
    ts = ui / SPU

    def chnl(over):
        p = PyBERT(run_simulation=False, gui=False)
        _apply_config(p, {**get_config(pb["configurations"][0]), **over})
        p.calc_chnl_h()
        return p
    got = chnl({})
    end_file("tx_end.s2p", f, e["rs_ohm"], cs, zd, True)
    end_file("rx_end.s2p", f, e["rin_ohm"], cl, zd, False)
    exact = chnl({"inter_sel": "multiple", "ch_files": ["tx_end.s2p", pb["touchstone"], "rx_end.s2p"], "rs": zd, "cout": 0.001, "cin": 0.0}) \
        if abs(e["rin_ohm"] - zd) < 1e-6 * zd else None
    n = np.arange(min(200, int(1 / f[1] / ui) - 1) * SPU) * ts
    net = pulse(f, h, ui, n)
    r["pulse"] = cursor_diff(got.chnl_p, net)
    nyq = 0.5 / ui
    lvl = lambda H: 20 * np.log10(abs(np.interp(nyq, f, np.abs(H))) / abs(H[0]))
    r["loss_nyq"] = {"channel, Sdd21": 20 * float(np.log10(np.interp(nyq, f, np.abs(s[:, 1, 0])))),
                     "network solution with the ends": float(lvl(h)), "PyBERT": float(lvl(got.chnl_H))}
    if exact is not None:
        r["loss_nyq"]["PyBERT, ends in cascade"] = float(lvl(exact.chnl_H))
        r["pulse_cascade"] = cursor_diff(exact.chnl_p, net)
        bad(r["pulse_cascade"] < LIMITS["numerics"], f"pulse response with the ends in cascade: {r['pulse_cascade']:.4f} of the main cursor")

    # 4: the eyes, as fractions of the swing
    scale = (e["rs_ohm"] + e["rin_ohm"]) / e["rin_ohm"]  # 1 at DC for a lossless channel, as kisi's eye
    row = [x for x in kisi_json(a.kisi, ["check", board, *cfg_args, "--all", "--nets", ex["lane"].split("/")[-1]])["rows"] if x["lane"] == ex["lane"]]
    # a lane to a connector has the eye of the board share, for information
    k = {**row[0]["metrics"]} if row else {}
    if k and k.get("eye_h") is None and row[0].get("eye_board_share"):
        k = {"eye_h": row[0]["eye_board_share"]["height"], "eye_w_ui": row[0]["eye_board_share"]["width_ui"]}
    own = lambda p: float(eye(p * scale))
    r["eye"] = {"kisi": k.get("eye_h"), "kisi_width": k.get("eye_w_ui"),
                "network, kisi's edge": own(pulse(f, h, ui, n, ex["bench_ends"]["rise_ps"] * 1e-12)),
                "network, vertical edges": own(net), "PyBERT's pulse response": own(got.chnl_p),
                "PyBERT, simulated": r["runs"][0]["best"], "PyBERT, at its clock": r["runs"][0]["clock"]}
    if exact is not None:
        r["eye"]["PyBERT, ends in cascade"] = own(exact.chnl_p)
    if k.get("eye_h") is not None:
        bad(abs(k["eye_h"] - r["eye"]["network, kisi's edge"]) < LIMITS["eye_kisi"], f"kisi's eye {k['eye_h']:.3f}, network solution {r['eye']['network, kisi' + chr(39) + 's edge']:.3f}")
    bad(abs(r["eye"]["PyBERT, simulated"] - r["eye"]["PyBERT's pulse response"]) < LIMITS["eye_pybert"], f"PyBERT's eye against its pulse response: {r['eye']}")
    return r


def report(rows):
    o = ["| Lane | profile | import: max \\|ΔSdd21\\|, \\|ΔSdd11\\| | wrong port order: \\|ΔSdd21\\| ≥ | loss at Nyquist: Sdd21 / with ends (from the value at DC), network / PyBERT / PyBERT, ends in cascade (dB) | pulse response, largest cursor difference to the network solution: PyBERT / ends in cascade (% of the main cursor) |", "|---|---|---|---|---|---|"]
    for r in rows:
        l = r["loss_nyq"]
        cas = r.get("pulse_cascade")
        o.append(f"| {r['lane']} | {r['profile']}, {r['rate']:g} Gbit/s | {r['import'][0]:.1e}, {r['import'][1]:.1e} | {f"{min(r['order'].values()):.2f}" if 'order' in r else '–'} | "
                 + " / ".join(f"{l[k]:.2f}" if k in l else "–" for k in ("channel, Sdd21", "network solution with the ends", "PyBERT", "PyBERT, ends in cascade"))
                 + f" | {100 * r['pulse']:.1f} / {f'{100 * cas:.1f}' if cas is not None else '–'} |")
    keys = ["kisi", "network, kisi's edge", "network, vertical edges", "PyBERT, ends in cascade", "PyBERT's pulse response", "PyBERT, simulated", "PyBERT, at its clock"]
    o += ["", "Eye height without equaliser, no noise (fraction of the swing; at the best phase but for the last column):", "", "| Lane | " + " | ".join(keys) + " |", "|---" * (len(keys) + 1) + "|"]
    for r in rows:
        o.append(f"| {r['lane']} | " + " | ".join(f"{r['eye'][k]:.3f}" if r["eye"].get(k) is not None else "–" for k in keys) + " |")
    o += ["", f"PyBERT's results (no noise, no jitter; eye at BER {BER:g}):", "", "| Configuration | bit errors | eye width (UI) | eye height (V) | ISI jitter (ps) | kisi's width (UI) |", "|---|---|---|---|---|---|"]
    for r in rows:
        for c in r["runs"]:
            w, h = c["width_ui"], c["height_v"]
            o.append(f"| {c['config']} | {c['errors']} | {'closed' if w is None else f'{w:.3f}'} | {'closed' if h is None else f'{h:.3f}'} | {c['isi_ps']:.2f} | "
                     + (f"{r['eye']['kisi_width']:.3f}" if r["eye"].get("kisi_width") is not None and "_eq" not in c["config"] else "–") + " |")
    return "\n".join(o) + "\n"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("kisi"); p.add_argument("board"); p.add_argument("--lane", action="append", required=True)
    p.add_argument("--config"); p.add_argument("--out", default="pybert_check"); p.add_argument("--report")
    p.add_argument("--strict", action="store_true")
    a = p.parse_args()
    a.kisi = os.path.abspath(a.kisi)
    a.board, a.out, rep = os.path.abspath(a.board), os.path.abspath(a.out), a.report and os.path.abspath(a.report)
    a.config = a.config and os.path.abspath(a.config)
    rows = [lane(a, n) for n in a.lane]
    text = report(rows)
    print(text)
    if rep:
        with open(rep, "a", encoding="utf-8") as h:
            h.write(text + "\n")
    bad = [f"{r['lane']}: {b}" for r in rows for b in r["bad"]]
    for b in bad:
        print("PROBLEM:", b)
    print("ok" if not bad else f"{len(bad)} problem(s)")
    return 1 if bad and a.strict else 0


if __name__ == "__main__":
    sys.exit(main())
