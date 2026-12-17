#!/usr/bin/env python3
"""Compare shared and separate MQS filament nodes on a strip and a plated Buck return."""

import argparse
import json
import math
from pathlib import Path
import tempfile

from compare_spice import error, extract, frequencies, read_back, require
from mqs_stages import CASES, FREQUENCIES, REF, coupon, henry_stage, options, totals


PROFILES = REF.with_name('mqs_strip_profiles.json')
PROFILE_HZ = [1e6, 1e7, 1e8]
STRIP_CENTRE = [2.125, 0.235]
STRIP_SIZE = [.75, .035]
WIDTH, DEPTH = 11, 7
CONFIGURATIONS = {
    'shared': (4, 2, 0, False),
    'separate': (4, 2, 1, False),
    'longitudinal': (4, 2, 2, False),
    'width': (6, 2, 1, False),
    'depth': (4, 3, 1, False),
    'shared_fine': (6, 3, 0, False),
    'cross_section': (6, 3, 1, False),
    'surface': (6, 3, 1, True),
    'cross_section_wide': (9, 3, 1, False),
}


def edge_share(channels, axis):
    """Fraction of the summed |I| in the outer third on both edges of an axis."""
    split = STRIP_SIZE[axis] / 6
    weighted = total = 0.0
    for point, size, magnitude in channels:
        p = point[axis] - STRIP_CENTRE[axis]
        half = size[axis] / 2
        inside = max(0.0, min(p + half, split) - max(p - half, -split))
        weighted += magnitude * (1 - inside / size[axis])
        total += magnitude
    return weighted / total


def profile(channels):
    return {'width_outer_thirds': edge_share(channels, 0), 'depth_outer_thirds': edge_share(channels, 1)}


def grid_sizes(span, count):
    # FastHenry2's default geometric ratio rw=rh=2, with equal widths on both sides.
    steps = [2**min(i, count - i - 1) for i in range(count)]
    sizes = [span * s / sum(steps) for s in steps]
    centres = [sum(sizes[:i]) + 0.5 * size - span / 2 for i, size in enumerate(sizes)]
    return dict(zip(centres, sizes))


def henry_profiles(exe, directory):
    sizes = [grid_sizes(span, n) for span, n in zip(STRIP_SIZE, [WIDTH, DEPTH])]
    result = {}
    for f in PROFILE_HZ:
        henry_stage(exe, directory, False, (), 16, WIDTH, DEPTH, frequency=f)
        currents = []
        for line in (directory / 'Jmag.mat').read_text().splitlines():
            x, y, z, jx, _, _ = map(float, line.split())
            if abs(x * 1e3 - 2.125) > 1e-6:
                continue
            point = [y * 1e3, z * 1e3]
            size = []
            for value, origin, bins in zip(point, STRIP_CENTRE, sizes):
                position = value - origin
                nearest = min(bins, key=lambda a: abs(a - position))
                require(abs(nearest - position) < 1e-5, 'FastHenry slice centres do not match the reference grid')
                size.append(bins[nearest])
            currents.append((point, size, abs(jx) * math.prod(size) * 1e-6))
        require(len(currents) == WIDTH * DEPTH, 'FastHenry strip profile is missing channels')
        result[str(int(f))] = profile(currents)
    # Match the uniform 6-by-3 Kisi case across all three 0.25 mm cells in the strip.
    matched = henry_stage(exe, directory, False, (), 8, 18, 3, grading=(1, 1))
    return {'source': 'FastHenry2 R3.0.1, direct LU, Jmag.mat', 'x_mm': 2.125,
            'longitudinal_segments': 16, 'cross_section_filaments': [WIDTH, DEPTH], 'profiles': result,
            'uniform': {'longitudinal_segments': 8, 'cross_section_filaments': [18, 3], 'z_rl_ohm': matched}}


def kisi_profiles(extraction):
    trace = extraction['mqs_currents']
    # Use the section immediately downstream of the centre station for every axial mesh.
    cut = 2.125 + 1e-6
    # FastHenry measures depth from the top conductor centre, Kisi from its top face.
    dz = extraction['stackup']['copper'][0]['thickness'] / 2
    indices = [
        (i, [a[1], a[2] - dz], row['size_mm'][1:]) for i, row in enumerate(trace['branches'])
        if (a := row['a_mm'])[0] < cut < row['b_mm'][0]
    ]
    return {
        str(int(f)): profile([(point, size, abs(complex(*currents[i]))) for i, point, size in indices])
        for f, currents in zip(extraction['frequencies_hz'], trace['currents_a']) if f in PROFILE_HZ
    }


def setup(paired, configuration):
    width, depth, length, surface = configuration
    flags = ['--mqs-solver', 'compressed', '--filaments', str(depth)]
    if paired:
        flags.append('--spread-vias')
    if length:
        flags.extend(['--separate-filaments', '--length-filaments', str(length)])
    if surface:
        flags.append('--surface-filaments')
    return options(paired, .25, flags, width)


def spice_check(kisi, ngspice, board, directory, reference, settings=None,
                source='FastHenry2 R3.0.1, staged Buck loop, direct LU'):
    if settings is None:
        settings = setup(True, CONFIGURATIONS['cross_section'])
    payload = {'source': source,
               'ports': [['P1.1', 'P1.2'], ['P1.4', 'P1.3']], 'relative_tolerance': .08,
               'frequencies_hz': FREQUENCIES, 'z_rl_ohm': [reference[str(int(f))] for f in FREQUENCIES]}
    field_file = directory / 'field.json'
    field_file.write_text(json.dumps(payload), encoding='utf-8')
    result = extract(kisi, board, *settings, '--stage', 'export', '--format', 'mqs-spice',
                     '--frequencies', '1e4,1e6,1e7,1e8', '--mqs-reference', str(field_file),
                     '--out', str(directory / 'strands.lib'))
    field = result['model']['mqs_reference']
    require(any(s['within_tolerance'] for s in field['samples']), 'Independent reference has no passing samples')
    require(len(field['samples']) == len(FREQUENCIES), 'Independent sample frequencies were dropped')
    samples = [0.0, 1e5, 1e6, 1e7, 1e8]
    raw = extract(kisi, board, *settings, '--frequencies', frequencies(samples))
    worst = 0.0
    for f, matrix in zip(samples, raw['z_rl_ohm']):
        columns = [read_back(
            ngspice, directory, f'.include strands.lib\nXpcb a 0 b 0 kisi_parasitics\nItest 0 {port} DC {int(not f)} AC 1',
            ['v(a)', 'v(b)'], f,
        ) for port in ('a', 'b')]
        worst = max(worst, error(list(zip(*columns)), [[complex(*z) for z in row] for row in matrix]))
    require(worst < .01, f'SPICE reduction exceeds 1% at a readback frequency: {worst:.3%}')
    return {'reference': field, 'mqs_reduction': result['model']['mqs_reduction'],
            'ngspice_max_port_scaled_error': worst}


def compare(kisi, ngspice, directory, reference_profiles):
    stages = json.loads(REF.read_text())['cases']
    result = {'runs': {}, 'strip_profiles_reference': reference_profiles['profiles'],
              'strip_uniform_reference': reference_profiles['uniform']}
    for case in ('strip', 'buck_loop'):
        paired, vias = CASES[case]
        board = directory / f'{case}.kicad_pcb'
        board.write_text(coupon(paired, vias, .25), encoding='utf-8')
        ref = stages[case]['fine']
        runs = {}
        for name, configuration in CONFIGURATIONS.items():
            extra = ['--mqs-current-port', '1'] if case == 'strip' else []
            out = extract(kisi, board, *setup(paired, configuration), *extra)
            samples = []
            for f, z in zip(FREQUENCIES, out['z_rl_ohm']):
                r, l = totals(z, f)
                rr, ll = totals(ref[str(int(f))], f)
                samples.append({'frequency_hz': f, 'r_ohm': r, 'l_h': l, 'r_ref_ohm': rr, 'l_ref_h': ll,
                                'r_relative_error': r / rr - 1, 'l_relative_error': l / ll - 1})
            run = {'coupling': out['model']['mqs_coupling'], 'samples': samples}
            if case == 'strip':
                run['profiles'] = kisi_profiles(out)
            runs[name] = run
        result['runs'][case] = runs
        if paired and ngspice:
            result['spice'] = spice_check(kisi, ngspice, board, directory, ref)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kisi', nargs='?', type=Path)
    parser.add_argument('--fasthenry', type=Path, help='regenerate the independent straight-strip current profiles')
    parser.add_argument('--ngspice', type=Path, help='also validate the Buck SPICE subcircuit')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    if not (args.kisi or args.fasthenry):
        parser.error('pass the Kisi CLI or an independent FastHenry executable')
    with tempfile.TemporaryDirectory(prefix='kisi-mqs-strands-') as name:
        directory = Path(name)
        profiles = henry_profiles(args.fasthenry.resolve(), directory) if args.fasthenry else json.loads(PROFILES.read_text())
        result = compare(args.kisi.resolve(), args.ngspice.resolve() if args.ngspice else None, directory,
                         profiles) if args.kisi else profiles
    text = json.dumps(result, indent=2) + '\n'
    if args.out:
        args.out.write_text(text, encoding='utf-8')
    else:
        print(text, end='')


if __name__ == '__main__':
    main()
