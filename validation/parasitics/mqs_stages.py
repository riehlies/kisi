#!/usr/bin/env python3
"""Isolate the strip, plated transition and return-path contributions to MQS error."""

import argparse
import json
import math
from pathlib import Path
import tempfile
from time import perf_counter

from compare_spice import extract, frequencies
from generate_references import RHO, henry_matrix


CASES = {"strip": (False, ()), "one_via": (False, (0,)), "two_vias": (False, (0, 1)), "buck_loop": (True, (0, 1))}
FREQUENCIES = [10.0**i for i in range(3, 9)]
REF = Path(__file__).parent / "references" / "mqs_stages.json"


def coupon(paired, vias, pitch, length=2.0):
    start = 1.125
    end = start + length
    forward = '\n'.join(
        f'  (pad "{i}" smd rect (at {x} 1) (size {pitch} 0.5) (layers "F.Cu") (net 1 "FORWARD"))'
        for i, x in enumerate((start, end), 1)
    ) if paired else ""
    pads = []
    for i, x in enumerate((start, end)):
        contact = 'thru_hole circle (size 0.25 0.25) (drill 0.20) (layers "*.Cu")' if i in vias else (
            f'smd rect (size {pitch} 0.75) (layers "B.Cu")'
        )
        pads.append(f'  (pad "{3 + i}" {contact} (at {x} 2.125) (net 2 "PGND"))')
    x0, x1 = start - pitch / 2, end + pitch / 2
    zones = []
    for net, name, layer, y0, y1 in [(1, 'FORWARD', 'F.Cu', 0.75, 1.25), (2, 'PGND', 'B.Cu', 1.75, 2.5)]:
        if net == 1 and not paired:
            continue
        zones.append(f''' (zone (net {net}) (net_name "{name}") (layer "{layer}")
  (filled_polygon (layer "{layer}") (pts (xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1}))))''')
    return '\n'.join([
        '(kicad_pcb (version 20241229) (generator "pcbnew")',
        ' (layers (0 "F.Cu" signal) (2 "B.Cu" signal))',
        ' (setup (stackup (layer "F.Cu" (type "copper") (thickness 0.035))',
        '  (layer "dielectric 1" (type "core") (thickness 0.2) (material "FR4") (epsilon_r 4) (loss_tangent 0))',
        '  (layer "B.Cu" (type "copper") (thickness 0.035))))',
        ' (net 0 "") (net 1 "FORWARD") (net 2 "PGND")',
        ' (footprint "MQS end contacts" (layer "F.Cu") (at 0 0) (property "Reference" "P1")',
        forward, *pads, ' )', *zones, ')', '',
    ])


def henry_stage(exe, directory, paired, vias, segments, width, thickness, frequency=None, grading=(2, 2), annulus=None):
    lines = ['* MQS staged benchmark, rectangular strips and plated transitions', '.units mm',
             f'.default sigma={1e-3 / RHO:.16g} rw={grading[0]} rh={grading[1]}']
    for i, (y, z, w) in enumerate([(1, 0, 0.5), (2.125, 0.235, 0.75)], 1):
        if i == 1 and not paired:
            continue
        for j in range(segments + 1):
            lines.append(f'N{i}_{j} x={1.125 + j * 2 / segments} y={y} z={z}')
        for j in range(segments):
            lines.append(f'E{i}_{j} N{i}_{j} N{i}_{j + 1} w={w} h=0.035 nwinc={width} nhinc={thickness}')
    end = ['N2_0', f'N2_{segments}']
    side = math.sqrt(math.pi * 0.025 * (0.20 + 0.025))
    for i in vias:
        v = f'Nvia_{i}'
        x, y = 1.125 + 2 * i, 2.125
        lines.append(f'{v} x={x} y={y} z=0')
        if annulus is None:
            lines.append(f'Evia_{i} {v} {end[i]} w={side:.12g} h={side:.12g} nwinc=3 nhinc=3')
        else:
            sectors, bands = annulus
            width_mm = side / math.sqrt(sectors * bands)
            for j in range(bands):
                radius = math.sqrt(.10**2 + (j + .5) / bands * (.125**2 - .10**2))
                for k in range(sectors):
                    theta = math.tau * (k + .5) / sectors
                    dx, dy = radius * math.cos(theta), radius * math.sin(theta)
                    node = f'Nv_{i}_{j}_{k}'
                    lines.extend([
                        f'{node}a x={x + dx:.12g} y={y + dy:.12g} z=0',
                        f'{node}b x={x + dx:.12g} y={y + dy:.12g} z=0.235',
                        f'Ev_{i}_{j}_{k} {node}a {node}b w={width_mm:.12g} h={width_mm:.12g}',
                        f'.equiv {v} {node}a', f'.equiv {end[i]} {node}b',
                    ])
        end[i] = v
    if paired:
        lines.append(f'.external N1_0 N1_{segments}')
    sweep = '.freq fmin=1e3 fmax=1e8 ndec=1' if frequency is None else f'.freq fmin={frequency} fmax={frequency} ndec=1'
    lines.extend([f'.external {end[1]} {end[0]}', sweep, '.end'])
    switches = () if frequency is None else ('-d', 'grids')
    return henry_matrix(exe, directory, 'stage', lines, len(FREQUENCIES) if frequency is None else 1,
                        ports=2 if paired else 1, switches=switches)


def options(paired, pitch, extra=(), width=None):
    # Align the terminal centre x=1.125 with both meshes, and keep the strip widths on y grid lines.
    x0 = 0 if pitch == .25 else .0625
    ports = ['--port', 'P1.1,P1.2'] if paired else []
    return [
        '--bounds', f'{x0},0,{4 + x0},4', '--cell-mm', str(pitch),
        '--stage', 'mqs', '--port-contact', 'area', '--volume-inductance', '--filaments', '2',
        '--width-filaments', str(width or (4 if pitch == .25 else 2)), *ports, '--port', 'P1.4,P1.3',
        '--frequencies', frequencies(FREQUENCIES), *extra,
    ]


def totals(matrix, f):
    z = sum(complex(*v) for row in matrix for v in row)
    return z.real, z.imag / (math.tau * f)


def run(kisi, folder, references):
    records = []
    for name, (paired, vias) in CASES.items():
        fine_ref = references[name]['fine']
        for pitch in (.25, .125):
            board = folder / f'{name}-{pitch}.kicad_pcb'
            board.write_text(coupon(paired, vias, pitch))
            settings = [(False, 4 if pitch == .25 else 2)]
            if vias:
                settings.append((True, settings[0][1]))
            if paired and pitch == .125:
                settings.append((True, 4))
            for spread, width in settings:
                # Use the same compressed solver on both grids and vary the annulus contact separately.
                flags = ['--mqs-solver', 'compressed'] + (['--spread-vias'] if spread else [])
                q = extract(kisi, board, *options(paired, pitch, flags, width))
                for f, m in zip(FREQUENCIES, q['z_rl_ohm']):
                    resistance, inductance = totals(m, f)
                    r_ref, l_ref = totals(fine_ref[str(int(f))], f)
                    records.append({
                        'case': name, 'pitch_mm': pitch, 'spread_vias': spread, 'width_filaments': width, 'frequency_hz': f,
                        'r_ohm': resistance, 'l_h': inductance, 'r_ref_ohm': r_ref, 'l_ref_h': l_ref,
                    })
    return records


def compare_operators(kisi, folder):
    report = []
    for pitch, width, baseline, label in [
        (0.25, 4, ('--mqs-solver', 'dense'), 'dense'),
        (0.125, 2, ('--mqs-solver', 'compressed', '--mqs-far-angle', '0'), 'iterative with exact pair interactions'),
        (0.125, 4, ('--mqs-solver', 'compressed', '--mqs-far-angle', '0.2'), 'compressed with tighter acceptance'),
    ]:
        board = folder / f'comparison-{pitch}.kicad_pcb'
        board.write_text(coupon(True, (0, 1), pitch))
        samples = []
        for flags in [baseline, ('--mqs-solver', 'compressed')]:
            start = perf_counter()
            q = extract(kisi, board, *options(True, pitch, (*flags, '--spread-vias'), width))
            samples.append((q, perf_counter() - start))
        (reference, base_s), (compressed, compressed_s) = samples
        worst = 0.0
        for a, b in zip(reference['z_rl_ohm'], compressed['z_rl_ohm']):
            for i in range(len(a)):
                for j in range(len(a)):
                    scale = math.sqrt(abs(complex(*a[i][i])) * abs(complex(*a[j][j])))
                    worst = max(worst, abs(complex(*a[i][j]) - complex(*b[i][j])) / scale)
        if worst > 0.005:
            raise SystemExit(f'Compressed MQS comparison exceeds 0.5% at pitch {pitch}: {worst:.5%}')
        report.append({
            'pitch_mm': pitch, 'width_filaments': width, 'baseline': label,
            'max_port_scaled_error': worst, 'baseline_s': base_s, 'compressed_s': compressed_s,
            'baseline_coupling': reference['model']['mqs_coupling'],
            'compressed_coupling': compressed['model']['mqs_coupling'],
        })
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kisi', nargs='?', type=Path)
    parser.add_argument('--fasthenry', type=Path, help='regenerate the independent matrices')
    parser.add_argument('--compare-operators', action='store_true', help='also check compressed coupling against exact pair interactions')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    if not (args.kisi or args.fasthenry):
        parser.error('pass the Kisi CLI or an independent FastHenry executable')
    with tempfile.TemporaryDirectory(prefix='kisi-mqs-stages-') as name:
        directory = Path(name)
        if args.fasthenry:
            exe = args.fasthenry.resolve()
            ref = {
                case: {
                    'coarse': henry_stage(exe, directory, paired, vias, 8, 11, 7),
                    'fine': henry_stage(exe, directory, paired, vias, 16, 11, 7),
                }
                for case, (paired, vias) in CASES.items()
            }
            result = {'source': 'FastHenry2 R3.0.1, direct LU', 'longitudinal_segments': [8, 16],
                      'cross_section_filaments': [11, 7], 'cases': ref}
        else:
            result = run(args.kisi.resolve(), directory, json.loads(REF.read_text())['cases'])
            if args.compare_operators:
                result = {'stages': result, 'operators': compare_operators(args.kisi.resolve(), directory)}
    text = json.dumps(result, indent=2) + '\n'
    if args.out:
        args.out.write_text(text)
    else:
        print(text, end='')


if __name__ == '__main__':
    main()
