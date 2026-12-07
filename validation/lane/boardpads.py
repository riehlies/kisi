"""Absolute pad positions and sizes of footprints in a .kicad_pcb (for the lane study's ports and lumped parts)."""
import re, math, sys, json

def blocks(s, head):
    i = 0
    while True:
        i = s.find(head, i)
        if i < 0:
            return
        d = 0
        for j in range(i, len(s)):
            if s[j] == '(':
                d += 1
            elif s[j] == ')':
                d -= 1
                if d == 0:
                    break
        yield s[i:j + 1]
        i = j + 1

def pads(pcb):
    s = open(pcb).read()
    out = []
    for fp in blocks(s, '(footprint '):
        rm = re.search(r'\(property "Reference" "([^"]+)"', fp) or re.search(r'\(fp_text reference "?([^"\s)]+)', fp)
        if not rm:
            continue
        ref = rm.group(1)
        head = fp[:fp.find('(property') if '(property' in fp else 400]
        at = re.search(r"\(at ([-\d.]+) ([-\d.]+)(?: ([-\d.]+))?\)", head)
        X, Y, th = float(at.group(1)), float(at.group(2)), float(at.group(3) or 0)
        side = re.search(r'\(layer "([^"]+)"\)', fp).group(1)
        for pd in blocks(fp, '(pad '):
            m = re.match(r'\(pad "([^"]*)" (\w+) (\w+)', pd)
            pa = re.search(r'\(at ([-\d.]+) ([-\d.]+)(?: ([-\d.]+))?\)', pd)
            sz = re.search(r'\(size ([-\d.]+) ([-\d.]+)\)', pd)
            net = re.search(r'\(net (?:\d+ )?"([^"]+)"\)', pd)
            x, y = float(pa.group(1)), float(pa.group(2))
            c, sn = math.cos(math.radians(th)), math.sin(math.radians(th))
            ax, ay = X + x * c + y * sn, Y - x * sn + y * c
            prot = float(pa.group(3) or th)
            out.append({"ref": ref, "pad": m.group(1), "type": m.group(2), "shape": m.group(3), "x": round(ax, 4), "y": round(ay, 4),
                        "rot": prot, "w": float(sz.group(1)), "h": float(sz.group(2)), "net": net.group(1) if net else "", "side": side})
    return out

if __name__ == "__main__":
    ps = pads(sys.argv[1])
    want = sys.argv[2:]
    for p in ps:
        if any(w in (p["ref"] + "." + p["pad"]) or w in p["net"] for w in want):
            print(json.dumps(p))
