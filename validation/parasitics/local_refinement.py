#!/usr/bin/env python3
"""Check graded MQS channels, annular transitions and the open layered guard deck."""

import argparse
import json
from pathlib import Path
import tempfile

from compare_spice import extract, require
from generate_references import fastcap_matrix
from mqs_stages import CASES, FREQUENCIES, REF, coupon, henry_stage, options, totals
from mqs_strands import spice_check


REFERENCE = REF.with_name('local_refinement.json')
MAGNETIC = ('strip', 'one_via', 'buck_loop')


def guard_couplings(matrix):
    drive_sense = matrix[0][2]
    through_guard = matrix[0][1] * matrix[1][2] / matrix[1][1]
    return [-drive_sense * 1e15, -(drive_sense - through_guard) * 1e15]


def electric_cases(kisi, fastcap, directory, references):
    if fastcap:
        references = {}
    results = {}
    for lam in ('air', 'fr4'):
        board = REF.with_name(f'{lam}_guard.kicad_pcb')
        rows = []
        for level in range(3):
            args = ['--bounds', '0,0,6,6', '--cell-mm', '0.25', '--pad', 'P1.1', '--pad', 'P1.2', '--pad', 'P1.3']
            if level:
                args.extend(['--refine-xy', str(level)])
            out = directory / f'{lam}-{level}'
            deck = extract(kisi, board, *args, '--stage', 'export', '--format', 'fastercap-layered', '--out', str(out))
            require(deck['conductor_order'] == [1, 2, 3], 'Incorrect guard conductor order')
            require((deck['model']['electric']['dielectric_panels'] > 0) == (lam == 'fr4'), 'Incorrect interfaces')
            if fastcap:
                references.setdefault(lam, {})[str(level)] = fastcap_matrix(fastcap, out, ['-lstackup.lst'], 3)
            es = extract(kisi, board, *args, '--stage', 'es', '--boundary', 'open')
            finite_volume = guard_couplings(es['c_maxwell_f'])
            panel = guard_couplings(references[lam][str(level)])
            row = {'level': level, 'finite_volume_ff': finite_volume, 'bem_ff': panel,
                   'delta_ff': [a - b for a, b in zip(finite_volume, panel)],
                   'panels': deck['model']['electric']['conductor_panels'] + deck['model']['electric']['dielectric_panels']}
            if rows:
                row['finite_volume_step_ff'] = [a - b for a, b in zip(finite_volume, rows[-1]['finite_volume_ff'])]
                row['bem_step_ff'] = [a - b for a, b in zip(panel, rows[-1]['bem_ff'])]
            rows.append(row)
        require(abs(rows[-1]['delta_ff'][0]) < 2.0,
                'Guard feedthrough deviates by more than 2 fF at the checked resolution')
        results[lam] = rows
    return results, references


def magnetic_cases(kisi, directory, annular_reference, ngspice=None):
    square_refs = json.loads(REF.read_text())['cases']
    results = {}
    for case in MAGNETIC:
        paired, vias = CASES[case]
        board = directory / f'{case}.kicad_pcb'
        board.write_text(coupon(paired, vias, .25), encoding='utf-8')
        modes = [('baseline', False, 0), ('edges', True, 0)]
        if vias:
            modes.extend([('sectors_one_band', True, 1), ('sectors_two_bands', True, 2)])
        ref = square_refs[case]['fine']
        rings = annular_reference.get(case, ref)
        rows = {}
        for name, edges, bands in modes:
            opts = ['--mqs-solver', 'compressed', '--surface-filaments', '--separate-filaments', '--filaments', '3']
            if edges:
                opts.append('--edge-filaments')
            if bands:
                opts.extend(['--via-filaments', str(bands)])
            elif vias:
                opts.append('--spread-vias')
            settings = options(paired, .25, opts, 6)
            result = extract(kisi, board, *settings)
            samples = []
            for f, matrix in zip(FREQUENCIES, result['z_rl_ohm']):
                k = str(int(f))
                r, l = totals(matrix, f)
                r_ref, l_ref = totals(ref[k], f)
                r_ann, l_ann = totals(rings[k], f)
                samples.append({'frequency_hz': f, 'r_ohm': r, 'l_h': l, 'r_square_ohm': r_ref, 'l_square_h': l_ref,
                                'r_annular_ohm': r_ann, 'l_annular_h': l_ann})
            rows[name] = {'filaments': result['model']['mqs_coupling']['filaments'], 'samples': samples}
            if paired and bands == 2 and ngspice:
                rows[name]['spice'] = spice_check(kisi, ngspice, board, directory, rings, settings,
                                                  'FastHenry2 R3.0.1, annular Buck loop, direct LU')
        results[case] = rows
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kisi', type=Path)
    parser.add_argument('--fastcap', type=Path, help='regenerate the independent open BEM matrices')
    parser.add_argument('--fasthenry', type=Path, help='regenerate the independent annular MQS matrices')
    parser.add_argument('--ngspice', type=Path, help='read back the refined Buck SPICE subcircuit')
    parser.add_argument('--write-references', action='store_true', help='save the generated external matrices')
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    if args.write_references and not (args.fastcap and args.fasthenry):
        parser.error('--write-references requires both independent solvers')
    ref = {} if args.write_references else json.loads(REFERENCE.read_text())
    with tempfile.TemporaryDirectory(prefix='kisi-parasitics-local-') as name:
        directory = Path(name)
        ref.setdefault('annular_mqs', {})
        if args.fasthenry:
            for case in MAGNETIC[1:]:
                paired, vias = CASES[case]
                ref['annular_mqs'][case] = henry_stage(args.fasthenry.resolve(), directory, paired, vias, 16, 11, 7,
                                                      annulus=(16, 2))
        kisi = args.kisi.resolve()
        es, ref['electric'] = electric_cases(kisi, args.fastcap.resolve() if args.fastcap else None, directory,
                                             ref.get('electric'))
        mqs = magnetic_cases(kisi, directory, ref['annular_mqs'], args.ngspice.resolve() if args.ngspice else None)
    if args.write_references:
        metadata = {'fastcap': 'MIT FastCap 2.0 (18Sep92), -t0.000001',
                    'fasthenry': 'FastHenry2 R3.0.1 direct LU, 16 sectors x 2 bands, equivalent square channels'}
        REFERENCE.write_text(json.dumps({'solvers': metadata, **ref}, indent=2) + '\n', encoding='utf-8')
    text = json.dumps({'electric': es, 'mqs': mqs}, indent=2) + '\n'
    if args.out:
        args.out.write_text(text, encoding='utf-8')
    else:
        print(text, end='')


if __name__ == '__main__':
    main()
