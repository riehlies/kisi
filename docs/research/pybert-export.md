# PyBERT export – what PyBERT does with kisi's files, and the check

Status: implemented (24 December 2026) – `kisi export --format pybert`, the viewer's export settings,
`kisi_si::export::pybert`, start values in `data/pybert.json`, checked with `validation/channel_export/pybert_check.py`
(also in CI). kisi simulates no equaliser and does not contain PyBERT; it writes files that the user runs in it.

## 1. PyBERT 11.2.0, from its source
The PyPI package is **`PipBERT`** (11.2.0, Python 3.10–3.13, licence BSD-like, `import pybert`); the PyPI package named
`PyBERT` is another project. File names below are in the package's `pybert/` folder. Everything here is bound to this
version; `data/pybert.json` names it, and the check script stops with another one.

| Fact | Where |
|---|---|
| `pybert sim CONFIG` runs without a window and writes `CONFIG.pybert_data`; without a display Qt needs `QT_QPA_PLATFORM=offscreen` (the plots are built all the same) | `cli.py`; tried |
| A configuration is a YAML dump of the Python class `PyBertCfg` (tag `!!python/object:pybert.configuration.PyBertCfg`), or a pickle (deprecated). Each key present is set, the others keep their value; `version` is stored and never checked | `configuration.py`, `load_from_file` |
| `ch_file` is opened as it is written: relative to the working directory, not to the configuration | `utility/sparam.py`, `import_channel`; `examples/mcp_client.py` |
| A 4-port is single-ended with the lines **1 → 2 and 3 → 4** (P at 1, 2); with `renumber: true` PyBERT guesses 1 → 3 / 2 → 4 from the magnitudes. Of the mixed-mode matrix only the differential 2-port is kept. A 2-port is used as it is | `utility/sparam.py`, `se2mm`, `import_freq` |
| Interpolated onto 0 … `f_max` in steps of `f_step`; **outside the file's frequencies S21 is 0, at 0 Hz too** | `utility/sparam.py`, `interp_s2p` |
| The ends are applied on top of the file: `rs`, `rin` between the lines, `cout`, `cin` per line and two in series between them. The formula is that of a **matched line** with the file's reference impedance as its characteristic impedance: S21 is its transfer function, **S11 and S22 of the file are not used** | `utility/channel.py`, `calc_G`; `pybert.py`, `calc_chnl_h` |
| `cac` (the AC-coupling capacitance) is not used | `pybert.py` |
| The source is ±`vod` behind `rs`, with vertical edges; the bit rate is 0.1 to 250 Gbit/s; NRZ, duo-binary and PAM-4 | `pybert.py`, `models/bert.py` |
| The impulse response is kept for 20 to 100 unit intervals | `pybert.py`, `calc_chnl_h` |
| It stops with an error when `f_max` exceeds half its sampling rate (`nspui`/2 × bit rate), and when `sum_bw` (12 GHz by default) does, even with the ideal summing node that does not use it | `utility/sigproc.py`, `calc_resps`; `models/dfe.py` |
| DFE tap weights and their limits are relative to the cursor, not in volts | `models/dfe.py` |
| The clock recovery samples in the middle between the crossings, not at the best phase | `models/dfe.py`, `models/cdr.py` |

## 2. What kisi writes
Per lane `<lane>_pybert.s4p` (single-ended `.s2p`), `<lane>_pybert.yaml` with every equaliser off and, where
`data/pybert.json` has public start values, `<lane>_pybert_eq.yaml`; the README has a section on them.

- **The channel alone:** the profile's ends are in the configuration only. Resistances between the lines are twice the
  profile's per-line values, capacitances per line as they are; a single-ended lane gets twice the pin capacitance,
  because PyBERT puts two in series. The source is scaled as in the SPICE benches (± the profile's swing at the
  receiver at DC). AC-coupling capacitors are in the channel.
- **Reference impedance:** the receiver's termination. In PyBERT's formula resistive ends equal to the reference are
  exact.
- **0 Hz:** the network's DC point as kisi's eye takes it – a coupling capacitor passes. Its corner (some 10 kHz) lies
  far below PyBERT's frequency step; S21(0) = 0 would not give the slow droop but subtract the mean over the 100 ns window.
- **Grid:** 10 MHz steps (finer below 2 Gbit/s: a window of at least 200 unit intervals) to 40 GHz, or 5 × Nyquist if
  higher, or just below half PyBERT's sampling rate if lower. A lower top frequency cuts the impulse response of a
  short lane at time 0: LibreVNA's 9 mm USB pair was 8 % off with 4.8 GHz, 1.5 % with 7.7 GHz. `--fmin` and `--fmax` do not
  change this grid.
- **Left out:** noise and jitter (kisi knows none, so they are 0 instead of PyBERT's defaults), the profile's edge
  (PyBERT has none), package inductances (none in kisi's profiles today; the file says so if there are).
- **Refused:** the PCIe reference clock (no data), 1000BASE-T (PAM-5, both directions at once), bit rates outside
  PyBERT's range. The generic profiles are written with a note that their rate is a guide value.
- **Equaliser start values** (PCIe 1–5, USB 3.2 Gen 1 and 2): transmitter taps, a CTLE where the standard's reference
  CTLE has PyBERT's form (one zero, two poles), the number of DFE taps; every value with its public source, nothing from
  a PCI-SIG document. Everywhere else the equaliser is off and the file says why.

## 3. Check
`pybert_check.py` (formula impedances, native CLI) on ThunderScope and LibreVNA:

1. **File:** PyBERT's own import gives the Sdd21 and Sdd11 of kisi's ordinary Touchstone file on the same grid (to
   2 × 10⁻⁷). Sdd11 also shows the direction; Sdd21 cannot, a passive channel is reciprocal. With the N line made longer and
   lossier the import gives the Sdd21 computed from the four lines; kisi's own port order (P, N | P, N) or exchanged far ends
   give errors of 0.7 and more.
2. **Pulse response:** PyBERT's against the network solution (S-parameters with the ends, all reflections). With the ends as
   files in cascade with the channel, where PyBERT needs no approximation, the cursors agree within 1.5 % of the main
   cursor: grid, DC point, scaling and port order are right. As exported they differ by up to 6.4 % – that is
   PyBERT's matched-line formula.
3. **Eye:** the network solution with kisi's edge gives kisi's eye height within 0.012.

| Lane | loss at Nyquist with the ends: network / PyBERT / PyBERT, ends in cascade (dB) | largest cursor difference: PyBERT / ends in cascade |
|---|---|---|
| SYNC_OUT_P (LVDS, 1 Gbit/s) | +0.58 / +0.40 / +0.58 | 2.2 % / 0.7 % |
| PCIe_PET1_P (16 Gbit/s) | −7.48 / −4.82 / −7.48 | 6.4 % / 0.6 % |
| PCIe_PER0_P (16 Gbit/s) | −1.50 / −3.09 / −1.50 | 4.8 % / 0.6 % |
| REFINOUT2 (single-ended, 1 Gbit/s) | −0.33 / −0.18 / −0.33 | 5.0 % / 0.3 % |
| MCU_USB_DP (LibreVNA, 480 Mbit/s) | −0.06 / −0.05 / −0.06 | 1.6 % / 1.5 % |

Eye height without equaliser, as a fraction of the swing (loss and eye relative to the value at DC and to the swing):

| Lane | kisi | network, kisi's edge | network, vertical edges | PyBERT, ends in cascade | PyBERT, best phase | PyBERT, at its clock |
|---|---|---|---|---|---|---|
| SYNC_OUT_P | 0.890 | 0.889 | 0.965 | 0.967 | 0.955 | 0.763 |
| PCIe_PET1_P | 0.468 | 0.480 | 0.508 | 0.508 | 0.632 | 0.616 |
| PCIe_PER0_P | 0.726 | 0.720 | 0.752 | 0.754 | 0.700 | 0.669 |
| REFINOUT2 | 0.663 | 0.663 | 0.663 | 0.662 | 0.661 | 0.647 |
| MCU_USB_DP | – | 0.817 | 0.820 | 0.807 | 0.803 | 0.801 |

So PyBERT's eye differs from kisi's for three reasons: vertical edges (+0.03 to +0.08), the missing reflections between the
channel and the pin capacitances (+0.12 on PCIe_PET1_P, −0.05 on PCIe_PER0_P), and the sampling instant (up to −0.19 on the
LVDS lane, whose level still rises through the bit).

PyBERT's own results (no noise, no jitter, eye at a bit error rate of 10⁻¹²):

| Configuration | bit errors | eye width (UI) | eye height (V) |
|---|---|---|---|
| SYNC_OUT_P | 0 | 0.938 | 0.510 |
| PCIe_PET1_P / with start values | 0 / 0 | 0.812 / 0.594 | 1.176 / 0.688 |
| PCIe_PER0_P / with start values | 0 / 0 | 0.844 / 0.625 | 1.290 / 0.647 |
| REFINOUT2 | 0 | 0.969 | 1.279 |
| MCU_USB_DP | 0 | 0.969 | 0.637 |

The start values close the eyes of these 40 mm lanes: they are made for channels with 20 dB of loss and more, and here
the loss behind the connector is missing.

**Not checked:** PyBERT's window (GUI) with the files, Windows and macOS, PAM-4 (no profile), IBIS-AMI models.

## 4. PyBERT's MCP server
`pip install "PipBERT[mcp]==11.2.0"`, `pybert mcp` (stdio). Tried with an exported PCIe lane and the package's own client
library: `get_config` reads kisi's file, `run_simulation` (with `target_ber`) returns bit errors, eye width and heights,
`optimize_eq` returns taps, CTLE and a configuration to run again. Three things to know: `ch_file` is relative to the
server's working directory (set it to an absolute path); a failed call says only "Error executing tool", the reason is
on the server's stderr; `optimize_eq` maximises a figure of merit of the pulse response – on PCIe_PET1_P its result has a
higher but narrower eye (1.57 V, 0.375 UI) than no equaliser at all (1.18 V, 0.812 UI), so simulate both. The other tools:
`get_default_config`, `set_config`, `list_ami_params`, `inspect_results_file`, `list_ibis_models`, `inspect_ibis_model` (listed, not tried).

## 5. Open
- **The ends in cascade:** kisi could write the pin capacitances as two small Touchstone files next to the channel
  (`inter_sel: multiple`); PyBERT then gives the network solution's result. Against it: `cout` and `cin` can no longer be
  changed in PyBERT's window, and the source resistance needs a (possibly negative) series resistance in the file.
- **Amplitudes:** the SPICE benches and this export take a profile's `swing_mv` as ± at the receiver. PCIe
  and USB 3 transmitters are usually specified peak to peak (about 1 V differential), and then the amplitude here is twice a
  device's (not settled: the profiles do not say which is meant). Without noise nothing depends on it; with noise in volts it does.
