"""The ThunderScope board without the C41/C40 stub of lane M2_PER0, for kisi: removes C41/C40, the MGT_TX3 copper
on B.Cu and the two MGT_TX3 vias; the vias also join the F.Cu trace from C43/C42 to the F.Cu trace to U18, so each
is replaced by a short F.Cu track between the same trace ends (the 3D case keeps the overlapping trace ends).
Usage: python3 nostub_board.py examples/Thunderscope_Rev5.3.kicad_pcb out.kicad_pcb"""
import re, sys


def items(s):
    """(start, end) of the top-level items of a .kicad_pcb (children of (kicad_pcb ...))."""
    out, depth, start, i, n, instr = [], 0, None, 0, len(s), False
    while i < n:
        ch = s[i]
        if instr:
            if ch == '\\':
                i += 2
                continue
            if ch == '"':
                instr = False
        elif ch == '"':
            instr = True
        elif ch == '(':
            depth += 1
            if depth == 2:
                start = i
        elif ch == ')':
            if depth == 2:
                out.append((start, i + 1))
            depth -= 1
        i += 1
    return out


BRIDGE = {'12': '(segment (start 160.635 127.1963) (end 160.7459 127.0479) (width 0.19079) (layer "F.Cu") (net 12) '
                '(uuid "00000000-0000-4000-8000-000000000012"))',
          '13': '(segment (start 160.3172 127.1963) (end 160.2125 127.0479) (width 0.19079) (layer "F.Cu") (net 13) '
                '(uuid "00000000-0000-4000-8000-000000000013"))'}
s = open(sys.argv[1]).read()
drop = []
for a, b in items(s):
    t = s[a:b]
    if t.startswith('(via') and re.search(r'\(net 1[23]\)', t) and '"B.Cu"' in t:
        drop.append((a, b, BRIDGE[re.search(r'\(net (1[23])\)', t).group(1)]))
    elif t.startswith(('(segment', '(arc')) and re.search(r'\(net 1[23]\)', t) and '(layer "B.Cu")' in t:
        drop.append((a, b, ''))
    elif t.startswith('(footprint') and re.search(r'\(property "Reference" "C4[01]"\)', t):
        drop.append((a, b, ''))
assert len(drop) == 8, len(drop)
out, last = [], 0
for a, b, new in sorted(drop):
    out += [s[last:a], new]
    last = b
open(sys.argv[2], 'w').write(''.join(out) + s[last:])
