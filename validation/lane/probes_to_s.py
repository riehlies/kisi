"""S-parameters of the whole-lane openEMS runs from the port probes, truncated before the late growth.

The full run's energy fell to about -32 dB near time step 88000 and then grew again; the S-parameters written by
openems_lane.py integrate the probes to the end (110000 steps) and so contain the growth. Here every probe is
integrated up to T_CUT with a cosine taper over the last TAPER seconds, using the same wave definition as
openems_lane.py: a = (U + Z I)/2, b = (U - Z I)/2, I positive from the port into the structure.

usage: python3 probes_to_s.py RUN_DIR OUT.json [--t-cut 4.7e-9] [--taper 0.3e-9] [--z0 42.5] [--nf 400 --fmax 20e9]
RUN_DIR holds sim/ex<j>/port_ut_<k>, port_it_<k> (j = 0..5 excited port, k = 1..6).
"""
import json, os, sys
import numpy as np


def arg(name, default):
    return float(sys.argv[sys.argv.index(name) + 1]) if name in sys.argv else default


run_dir, out = sys.argv[1], sys.argv[2]
T_CUT, TAPER, Z0 = arg("--t-cut", 4.7e-9), arg("--taper", 0.3e-9), arg("--z0", 42.5)
NF, FMAX = int(arg("--nf", 400)), arg("--fmax", 20e9)
freq = FMAX * np.arange(1, NF + 1) / NF


def probe(path):
    d = np.loadtxt(path, comments="%")
    t, x = d[:, 0], d[:, 1]
    w = np.ones_like(t)
    ramp = (t > T_CUT - TAPER) & (t <= T_CUT)
    w[ramp] = 0.5 * (1 + np.cos(np.pi * (t[ramp] - (T_CUT - TAPER)) / TAPER))
    w[t > T_CUT] = 0.0
    return t, x * w


def dft(t, x):
    return np.array([np.trapezoid(x * np.exp(-2j * np.pi * fk * t), t) for fk in freq])


exc = sorted(int(d[2:]) for d in os.listdir(os.path.join(run_dir, "sim")) if d.startswith("ex"))
n_ports = len([f for f in os.listdir(os.path.join(run_dir, "sim", f"ex{exc[0]}")) if f.startswith("port_ut_")])
S = np.full((NF, n_ports, n_ports), np.nan + 0j)
t_end = {}
for j in exc:
    d = os.path.join(run_dir, "sim", f"ex{j}")
    waves = []
    for k in range(1, n_ports + 1):
        tu, u = probe(os.path.join(d, f"port_ut_{k}"))
        ti, i = probe(os.path.join(d, f"port_it_{k}"))
        t_end[j] = float(tu[-1])
        U, I = dft(tu, u), dft(ti, i)
        waves.append(((U + Z0 * I) / 2, (U - Z0 * I) / 2))
    inc = waves[j][0]
    for k in range(n_ports):
        S[:, k, j] = waves[k][1] / inc
json.dump({"t_cut": T_CUT, "taper": TAPER, "z0": Z0, "excited": exc, "t_end": t_end, "freq": freq.tolist(),
           "S_re": S.real.tolist(), "S_im": S.imag.tolist()}, open(out, "w"))
print(f"{out}: excited {exc}, {n_ports} ports, cut at {T_CUT*1e9:.2f} ns (probes end at "
      f"{min(t_end.values())*1e9:.2f}-{max(t_end.values())*1e9:.2f} ns)")
