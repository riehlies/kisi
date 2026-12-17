#!/usr/bin/env python3
"""Validate the preferred JKU FasterCap and Rust fasterhenry CLI backends."""

import argparse
import json
import math
from pathlib import Path
import tempfile

from compare_spice import extract, read_back, require
from local_refinement import guard_couplings, REFERENCE
from mqs_stages import options, totals


GUARD = REFERENCE.with_name('fr4_guard.kicad_pcb')
BUCK = REFERENCE.with_name('buck_loop.kicad_pcb')
GUARD_GRID = ['--bounds', '0,0,6,6', '--cell-mm', '0.25']
GUARD_PORTS = ['--pad', 'P1.1', '--pad', 'P1.2', '--pad', 'P1.3']


def guard(kisi, level):
    settings = [*GUARD_GRID, *GUARD_PORTS, '--refine-xy', str(level)]
    ref = extract(kisi, GUARD, *settings, '--stage', 'es', '--electric-solver', 'fastercap')
    model = extract(kisi, GUARD, *settings, '--stage', 'es', '--boundary', 'open')
    expected = guard_couplings(ref['c_maxwell_f'])
    calculated = guard_couplings(model['c_maxwell_f'])
    require(ref['model']['electric']['solver'] == 'fastercap', 'The FasterCap backend did not run')
    require(all(v > 0.0 for v in expected), 'The guard mutual capacitance must be positive')
    return {'level': level, 'fastercap_ff': expected, 'kisi_ff': calculated,
            'delta_ff': [a - b for a, b in zip(calculated, expected)],
            'upstream': ref['model']['electric']['upstream']}


def buck(kisi):
    grid = options(True, .25, (), 6)
    # Use the same board, port weights and sweep for the internal reference and the external solver.
    grid.remove('--volume-inductance')
    result = extract(kisi, BUCK, *grid, '--mqs-solver', 'fasterhenry', '--surface-filaments', '--edge-filaments',
                     '--spread-vias', '--width-filaments', '8', '--filaments', '4',
                     '--workers', '2', '--frequencies', '0,1e3,1e6,1e7,1e8')
    ref = extract(kisi, BUCK, *grid, '--mqs-solver', 'compressed', '--volume-inductance', '--separate-filaments',
                  '--surface-filaments', '--edge-filaments', '--via-filaments', '2', '--filaments', '3',
                  '--frequencies', '0,1e3,1e6,1e7,1e8')
    require(result['model']['mqs_solver'] == 'fasterhenry', 'The fasterhenry backend did not run')
    dc = sum(row[0] for entries in result['z_rl_ohm'][0] for row in entries)
    require(abs(dc - 0.003906477859325) < 1e-10, 'The area-weighted Buck DC resistance changed')
    records = []
    for f, z, k in zip(result['frequencies_hz'][1:], result['z_rl_ohm'][1:], ref['z_rl_ohm'][1:]):
        upstream_r, upstream_l = totals(z, f)
        kisi_r, kisi_l = totals(k, f)
        records.append({'frequency_hz': f, 'fasterhenry_r_ohm': upstream_r, 'fasterhenry_l_h': upstream_l,
                        'kisi_r_ohm': kisi_r, 'kisi_l_h': kisi_l})
    upstream = result['model']['mqs_upstream']
    reference = {'source': f"2AMLogic fasterhenry {upstream['fasterhenry_version']}, Kisi sheet geometry",
                 'ports': result['ports'], 'relative_tolerance': .08,
                 'frequencies_hz': result['frequencies_hz'], 'z_rl_ohm': result['z_rl_ohm']}
    return {'samples': records, 'upstream': upstream}, reference


def spice(kisi, ngspice):
    # Omit the middle electrode to exercise the zero-total-charge reduction.
    result = extract(kisi, GUARD, *GUARD_GRID, '--pad', 'P1.1', '--pad', 'P1.3', '--refine-xy', '1',
                     '--stage', 'export', '--format', 'spice', '--electric-solver', 'fastercap')
    cap = -result['c_maxwell_f'][0][1]
    with tempfile.TemporaryDirectory(prefix='kisi-upstream-spice-') as name:
        circuit = result['netlist'] + '\nXguard in out 0 kisi_parasitics\nVin in 0 AC 1\nVout out 0 0'
        current = read_back(ngspice, Path(name), circuit, ['i(vout)'], 1e6)[0]
    measured = abs(current.imag) / (math.tau * 1e6)
    require(abs(measured / cap - 1.0) < 1e-5, 'ngspice did not reproduce the imported capacitance')
    return {'extracted_f': cap, 'spice_f': measured}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kisi', type=Path)
    parser.add_argument('--ngspice', type=Path, help='validate an external-capacitance SPICE export')
    parser.add_argument('--guard-level', type=int, choices=(1, 2, 3), default=2)
    parser.add_argument('--reference-out', type=Path, help='save the sweep for Kisi --mqs-reference')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    kisi = args.kisi.resolve()
    data = {'electric': guard(kisi, args.guard_level)}
    data['mqs'], reference = buck(kisi)
    if args.ngspice:
        data['spice'] = spice(kisi, args.ngspice.resolve())
    if args.reference_out:
        args.reference_out.write_text(json.dumps(reference, indent=2) + '\n', encoding='utf-8')
    text = json.dumps(data, indent=2) + '\n'
    if args.out:
        args.out.write_text(text, encoding='utf-8')
    else:
        print(text, end='')


if __name__ == '__main__':
    main()
