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
Per lane `<lane>_pybert.yaml` with every equaliser off and, where `data/pybert.json` has public start values,
`<lane>_pybert_eq.yaml`, and two Touchstone files (4-ports in PyBERT's order; single-ended lanes `.s2p`):

- **`<lane>_pybert_pins`, the file the configuration names:** the board channel with the profile's ends in cascade. Between a
  matched source and load PyBERT's formula is exact (its reflection terms are zero), so everything else goes into the file:
  the pins' capacitance (and package inductance), and what turns PyBERT's matched source into the profile's – a series
  resistance where the profile's is higher (LVDS: 5 kΩ), a resistance to ground and a larger amplitude where it is lower (DDR:
  34 Ω). Only positive elements, so the file is passive for every profile. An open receiver (RGMII) is 10 kΩ, of
  which PyBERT sees 1/200; the amplitude makes up for it. `rs` and `rin` are matched, `cin` is 0, `cout` PyBERT's smallest value (0.001 pF). One
  merged file does the same as three in `ch_files` and stays a single choice in PyBERT's window.
- **`<lane>_pybert_board`:** the board channel alone, for IBIS and IBIS-AMI models in PyBERT, which bring their own capacitance.
  `--pybert-ends config` writes the configuration for it: resistances between the lines twice the per-line values,
  capacitances per line as they are (a single-ended lane gets twice the pin's, because PyBERT puts two in series).
- **Amplitude:** as in the SPICE benches, ± half the profile's peak-to-peak swing at the receiver at DC.
- **AC-coupling capacitors** are in the channel. The files' reference is the receiver's termination.
- **0 Hz:** the network's DC point as kisi's eye takes it – a coupling capacitor passes. Its corner (some 10 kHz) lies
  far below PyBERT's frequency step; S21(0) = 0 would not give the slow droop but subtract the mean over the 100 ns window.
- **Grid:** 10 MHz steps (finer below 2 Gbit/s: a window of at least 200 unit intervals) to 40 GHz, or 5 × Nyquist if
  higher, or just below half PyBERT's sampling rate if lower. A lower top frequency cuts the impulse response of a
  short lane at time 0: LibreVNA's 9 mm USB pair was 8 % off with 4.8 GHz, 1.5 % with 7.7 GHz. `--fmin` and `--fmax` do not
  change this grid.
- **Left out:** noise and jitter (kisi knows none, so they are 0 instead of PyBERT's defaults) and the profile's edge
  (PyBERT has none).
- **Refused:** the PCIe reference clock (no data), 1000BASE-T (PAM-5, both directions at once), bit rates outside
  PyBERT's range. The generic profiles are written with a note that their rate is a guide value.
- **Equaliser start values** (PCIe 1–5, USB 3.2 Gen 1 and 2): transmitter taps, a CTLE where the standard's reference
  CTLE has PyBERT's form (one zero, two poles) and its values are confirmed, the number of DFE taps; every value with its public
  source, nothing from a PCI-SIG document. 8 GT/s: poles at 2 and 8 GHz in three sources (Siemens, Anritsu, the help text of js_2d_fields).
  16 GT/s: the sources agree on 16 GHz for the upper pole, but give 2 GHz (js_2d_fields) and 4 GHz (Anritsu) for the lower one, and the
  extracted text of Siemens' table is ambiguous – so the CTLE is off for PCIe 4. Everywhere else the equaliser is off and the file says why.

## 3. Check
`pybert_check.py` (formula impedances, native CLI) on ThunderScope and LibreVNA:

1. **File:** PyBERT's own import gives the Sdd21 and Sdd11 of kisi's ordinary Touchstone file on the same grid (to
   2 × 10⁻⁷). Sdd11 also shows the direction; Sdd21 cannot, a passive channel is reciprocal. With the N line made longer and
   lossier the import gives the Sdd21 computed from the four lines; kisi's own port order (P, N | P, N) or exchanged far ends
   give errors of 0.7 and more.
2. **Loss and pulse response:** PyBERT's against the network solution (kisi's S-parameters of the board with the ends, all
   reflections). A unit test (`pybert_pair_files`) also has PyBERT's formula on the file equal to kisi's own transfer to 2 × 10⁻⁵.
3. **Eye:** the network solution with kisi's edge gives kisi's eye height within 0.012; PyBERT's simulated eye at the best
   phase is the network solution's with vertical edges within 0.016.

| Lane | at Nyquist with the ends: network / PyBERT / `--pybert-ends config` (dB, 0 = the full swing) | largest cursor difference: PyBERT / `config` (% of the main cursor) |
|---|---|---|
| SYNC_OUT_P (LVDS, 1 Gbit/s) | 0.57 / 0.57 / 0.34 | 0.7 / 2.2 |
| PCIe_PET1_P (16 Gbit/s) | −7.49 / −7.50 / −4.83 | 1.1 / 6.4 |
| PCIe_PER0_P (16 Gbit/s) | −1.51 / −1.53 / −3.10 | 0.8 / 4.8 |
| REFINOUT2 (single-ended, 1 Gbit/s) | −3.86 / −3.86 / −3.71 | 0.3 / 5.0 |
| MCU_USB_DP (LibreVNA, 480 Mbit/s) | −1.80 / −1.80 / −1.79 | 1.4 / 1.6 |

Eye height without equaliser, as a fraction of the swing:

| Lane | kisi | network, kisi's edge | network, vertical edges | PyBERT, best phase | PyBERT, at its clock | `--pybert-ends config`, best phase |
|---|---|---|---|---|---|---|
| SYNC_OUT_P | 0.890 | 0.889 | 0.965 | 0.964 | 0.788 | 0.957 |
| PCIe_PET1_P | 0.468 | 0.480 | 0.508 | 0.501 | 0.501 | 0.628 |
| PCIe_PER0_P | 0.726 | 0.720 | 0.752 | 0.765 | 0.710 | 0.703 |
| REFINOUT2 | 0.663 | 0.663 | 0.663 | 0.660 | 0.650 | 0.665 |
| MCU_USB_DP | – | 0.817 | 0.820 | 0.804 | 0.803 | 0.804 |

So PyBERT's eye differs from kisi's for two reasons: vertical edges (up to +0.08) and the sampling instant (up to −0.18 on the LVDS
lane, whose level still rises through the bit). With the ends in the configuration a third one comes on top, the missing
reflections (+0.12 on PCIe_PET1_P, −0.05 on PCIe_PER0_P). The first version of this export worked that way.

PyBERT's own results (no noise, no jitter, eye at a bit error rate of 10⁻¹²):

| Configuration | bit errors | eye width (UI) | eye height (V) |
|---|---|---|---|
| SYNC_OUT_P | 0 | 0.938 | 0.548 |
| PCIe_PET1_P / with start values | 0 / 0 | 0.656 / 0.719 | 0.451 / 0.371 |
| PCIe_PER0_P / with start values | 0 / 0 | 0.812 / 0.688 | 0.665 / 0.339 |
| REFINOUT2 | 0 | 0.938 | 0.645 |
| MCU_USB_DP | 0 | 0.969 | 0.638 |

The start values make these eyes lower: they are made for long channels, and here the loss behind the connector is missing.

`pybert_check.py --strict` (CI) fails when PyBERT's loss at Nyquist leaves the network solution by 0.1 dB (measured: at most 0.02), its
pulse response by 2 % of the main cursor (1.4) or its best-phase eye by 0.025 of the swing (0.016).

**Not checked:** PyBERT's window (GUI) with the files, Windows and macOS, PAM-4 (no profile), IBIS-AMI models.

## 4. PyBERT's MCP server
`pip install "PipBERT[mcp]==11.2.0"`, `pybert mcp` (stdio). Tried with an exported PCIe lane and the package's own client
library: `get_config` reads kisi's file, `run_simulation` (with `target_ber`) returns bit errors, eye width and heights,
`optimize_eq` returns taps, CTLE and a configuration to run again. Three things to know: `ch_file` is relative to the
server's working directory (set it to an absolute path); a failed call says only "Error executing tool", the reason is
on the server's stderr; `optimize_eq` also returns a gain
as the receiver's cursor weight (`rx_weights`, 2.61 on PCIe_PET1_P) that multiplies the eye height of the next run – 1.58 V there are
0.61 V at the pin's scale, against 0.45 V without equaliser at the same width (0.656 UI) –, so divide by it before comparing. The other tools:
`get_default_config`, `set_config`, `list_ami_params`, `inspect_results_file`, `list_ibis_models`, `inspect_ibis_model` (listed, not tried).
