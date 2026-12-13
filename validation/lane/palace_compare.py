"""Palace's port-S.csv against the stored references of a via case (validation/via_ref/<case>/*.sNp).

usage: python3 palace_compare.py port-S.csv validation/via_ref/<case> [--fmax 20]
prints, per reference (cst, kisi = kisi-fdtd, openems), the largest and mean |dS| up to fmax, |S21| (or Sdd21 for
4 ports) at a few frequencies and the delay (phase slope of S21 / Sdd21, 0.5 GHz .. fmax/2)
"""
import argparse, csv, glob, os, re
import numpy as np

ap = argparse.ArgumentParser()
ap.add_argument("csv"); ap.add_argument("ref"); ap.add_argument("--fmax", type=float, default=20.0)
a = ap.parse_args()


def read_palace(fn):
    rows = list(csv.reader(open(fn)))
    head = [h.strip() for h in rows[0]]
    data = np.array([[float(x) for x in r] for r in rows[1:] if r])
    f = data[:, head.index("f (GHz)")] * 1e9
    idx = {}
    for k, h in enumerate(head):
        m = re.match(r"\|S\[(\d+)\]\[(\d+)\]\| \(dB\)", h)
        if m:
            idx[(int(m.group(1)), int(m.group(2)))] = k
    n = max(max(o, e) for o, e in idx)
    S = np.zeros((len(f), n, n), complex)
    for (o, e), k in idx.items():
        mag = 10 ** (data[:, k] / 20)
        ph = np.radians(data[:, head.index(f"arg(S[{o}][{e}]) (deg.)")])
        S[:, o - 1, e - 1] = mag * np.exp(1j * ph)
    return f, S


def read_touchstone(fn):
    n = int(re.search(r"\.s(\d+)p$", fn).group(1))
    unit, fmt = 1e9, "MA"
    vals = []
    for line in open(fn):
        line = line.split("!")[0].strip()
        if not line:
            continue
        if line.startswith("#"):
            t = line[1:].upper().split()
            unit = {"HZ": 1, "KHZ": 1e3, "MHZ": 1e6, "GHZ": 1e9}[t[0]]
            fmt = t[2]
            continue
        vals += [float(x) for x in line.split()]
    per = 1 + 2 * n * n
    v = np.array(vals).reshape(-1, per)
    f = v[:, 0] * unit
    p = v[:, 1:].reshape(len(f), n * n, 2)
    if fmt == "RI":
        z = p[..., 0] + 1j * p[..., 1]
    elif fmt == "MA":
        z = p[..., 0] * np.exp(1j * np.radians(p[..., 1]))
    else:
        z = 10 ** (p[..., 0] / 20) * np.exp(1j * np.radians(p[..., 1]))
    S = z.reshape(len(f), n, n)
    if n == 2:
        S = S.transpose(0, 2, 1)  # Touchstone 2-port order is S11 S21 S12 S22
    return f, S


def mixed(S):
    M = np.array([[1, -1, 0, 0], [0, 0, 1, -1], [1, 1, 0, 0], [0, 0, 1, 1]]) / np.sqrt(2)
    return M @ S @ M.T


fp, Sp = read_palace(a.csv)
n = Sp.shape[1]
t = lambda S: mixed(S)[:, 1, 0] if n == 4 else S[:, 1, 0]
r = lambda S: mixed(S)[:, 0, 0] if n == 4 else S[:, 0, 0]
db = lambda x: 20 * np.log10(np.abs(x))
band = (fp >= 0.5e9) & (fp <= a.fmax * 1e9 / 2)
dl = lambda f, s, b: -np.polyfit(2 * np.pi * f[b], np.unwrap(np.angle(s))[b], 1)[0] * 1e12
qs = [q for q in (2, 5, 10, 15, 20) if q <= a.fmax]
pick = lambda f, s: [s[np.argmin(abs(f - q * 1e9))] for q in qs]
lab = "Sdd21" if n == 4 else "S21"
print(f"{'':10s} {lab} dB at " + "/".join(map(str, qs)) + f" GHz | {'Sdd11' if n == 4 else 'S11'} dB | delay ps | max/mean |dS| vs Palace")
print(f"{'palace':10s} " + " ".join(f"{v:7.2f}" for v in db(np.array(pick(fp, t(Sp))))) + " | " +
      " ".join(f"{v:6.1f}" for v in db(np.array(pick(fp, r(Sp))))) + f" | {dl(fp, t(Sp), band):6.1f}")
lossless_sum = (np.abs(Sp) ** 2).sum(axis=1)
print(f"{'':10s} power sum of the columns (lossy dielectric, PEC copper): min {lossless_sum.min():.3f} max {lossless_sum.max():.3f}")
for name in ("cst", "cst_fine", "kisi", "openems"):
    fns = glob.glob(os.path.join(a.ref, f"{name}.s[24]p"))
    if not fns:
        continue
    fr, Sr = read_touchstone(fns[0])
    m = fr <= a.fmax * 1e9 + 1
    Sri = np.stack([np.stack([np.interp(fp, fr[m], Sr[m, i, j].real) + 1j * np.interp(fp, fr[m], Sr[m, i, j].imag)
                              for j in range(n)], -1) for i in range(n)], -2)
    ok = fp <= fr[m].max()
    d = np.abs(Sri - Sp)[ok]
    br = (fr >= 0.5e9) & (fr <= a.fmax * 1e9 / 2)
    print(f"{name:10s} " + " ".join(f"{v:7.2f}" for v in db(np.array(pick(fr, t(Sr))))) + " | " +
          " ".join(f"{v:6.1f}" for v in db(np.array(pick(fr, r(Sr))))) + f" | {dl(fr, t(Sr), br):6.1f} | {d.max():.3f} / {d.mean():.4f}")
