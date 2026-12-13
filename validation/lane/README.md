# Whole-lane check in openEMS (paper study, not part of kisi)

A study branch for the SPI 2027 paper: one complete lane of the ThunderScope Rev5.3 (variant TS-USB4) in openEMS
against kisi's channel model. Not meant to be merged; nothing here changes kisi.

* Lane: `/TS-USB4 Components/M2_PER0_P/N` with `/FPGA/MGT_TX3_P/N`, from the M.2 socket pads J8.44/J8.42 (B.Cu)
  to the FPGA balls U18.B2/B1 (F.Cu), through the AC-coupling capacitors C43/C42 (220 nF, 0402); C41/C40 (sheet
  TS-PCIe) not fitted, their pads stay as copper. Ports in the order of kisi's Touchstone export:
  1 J8.44, 2 J8.42, 3 U18.B2, 4 U18.B1, each 42.5 Ω.
* `lane_M2_PER0.json`: the 3D case, made by `kisi-validate via-case` with the lane mode of `viacase-lane.patch`
  (window 158.5,121.7–187.5,137.3 mm, all copper on all layers, the lane's tracks, pads and vias), then
  `make_lane_case.py` (ports from pad to the nearest plane, C43/C42 as lumped series R–L–C with kisi's 0402
  parasitics from `data/components.json`). `lane_M2_PER0.mesh.json`: kisi-fdtd's mesher (`--mesh-only`),
  10.96 M cells, smallest cell 25 µm.
* `openems_lane.py`: `validation/fdtd/openems_case.py` with lossy copper (conducting sheets, 5.8e7 S/m, the
  stackup's copper thickness), the dielectrics from kisi's Djordjevic–Sarkar model at 8 GHz, horizontal lumped parts,
  one excited port per run.
* `kisi_M2_PER0_smooth.s4p` / `_default.s4p`: `kisi export --lane "/TS-USB4 Components/M2_PER0_P" --variant
  TS-USB4 --format touchstone --fmax 20 --fmin 0.05` with `--roughness smooth` (as openEMS) and with the default.

Run: the workflow `openems-refs` on this branch (its file is replaced here by the lane run); results are artifacts.
First full run (4 ports, Rennings_2 time step, conducting sheets, series R-L-C caps): energy grew exponentially from
about time step 40000 on (unstable), no result. Now a diagnosis: port 1 only, 60000 steps, variants a) CFL time step,
b) PEC copper, c) caps without C, d) b+c; the port probes (`--sim-dir`) go into the artifacts.
Round 1 (run 47835983207): all four variants grew from about time step 40000 on, also PEC copper without the 220 nF
(b, d identical); the CFL time step grew earlier. Round 2: on PEC copper, e) no lumped elements, f) MUR instead of
PML, g) lossless dielectrics, h) all three; results are also printed into the job log (base64 tar.gz).
Round 2 (run 47868020972): e) without lumped elements stays stable (energy falls to -26 dB at 60000 steps), as does
h); f) MUR alone still grows. Cause: openEMS's series lumped R-L(-C) element over 180 cells.
Full run: `lane_M2_PER0_capports.json` (`make_lane_case.py --cap-ports`): C43/C42 as horizontal lumped ports 5/6 across
the gap between their pads; the 6-port result is reduced to the lane's 4-port by terminating ports 5/6 with the
capacitor (kisi's 0402 model, or any other) afterwards. Lossy copper, Rennings_2, up to 110000 time steps.
Full run (run 47893891052, 6 ports, lossy copper, 110000 steps, 3.6-4.6 h per job): energy falls to about -32 dB near
step 88000 (4.9 ns), then grows again (slower than before; cause not isolated). `probes_to_s.py` integrates the probes
to 4.7 ns with a 0.3 ns taper (changes S by at most 0.008 against the full integration); reciprocity within 0.014,
largest singular value 0.986. `compare_lane.py` inserts C43/C42 (kisi's 0402 model) into ports 5/6.
Result against kisi (smooth copper), mixed mode: Sdd21 at 4/8/12 GHz -1.7/-6.8/-22.1 dB (kisi -1.0/-3.0/-11.4);
Sdd11 at 8 GHz -2.2 dB (kisi -10.6); delay 310 ps (kisi 270 ps); differential TDR along the In3 stripline about
103 ohm (kisi about 108 ohm). About half of the lane (21 of 41 mm) runs at 45 degrees and is staircased in openEMS,
which lengthens the path; not separated yet.
Staircase check (kisi-fdtd): `fdtd_conformal.json` / `fdtd_staircase.json` (`make_fdtd_case.py`): the same window and
mesh in kisi-fdtd with conformal (Dey-Mittra) or staircased metal; copper PEC, C43/C42 as flat copper bridges (kisi-fdtd's
lumped parts stand only along z), dielectrics as in openEMS (Djordjevic-Sarkar at 8 GHz), 4 ports, up to 95000 steps
(about 4.7-4.9 ns). Measured on 2 cores here: about 0.18 s per step for either variant, setup 5 min conformal.
kisi-fdtd run 48513739152: the energy grows again late, conformal from about step 50000 (back to -4 dB at 90000),
staircase slowly from about 70000 (-30 -> -26 dB). Diagnosis on port 1: Courant 0.6 (160000 steps) or lossless
dielectrics, each conformal and staircase.
Results (2026-12-10). kisi-fdtd diagnosis (run 48530777610, port 1): the late growth stays with Courant 0.6
(staircase: minimum -25.7 dB near step 90000, then up to -6 dB) and with lossless dielectrics (conformal back to
-1.9 dB, staircase -23.6 -> -19 dB); neither time step nor dielectric loss is the cause. In run 48513739152 the
staircase runs excited at U18 (ports 3, 4) stay stable to the end (-31 dB); those excited at J8 grow slowly
(-30 -> -26 dB); all conformal runs grow from about step 50000-60000 (to -4...-13 dB).
Mixed mode (kisi-fdtd PEC copper, openEMS lossy copper; C43/C42 shorted in the 3D runs):
  delay (phase slope 0.5-8 GHz): kisi-fdtd staircase 302 ps, openEMS 303 ps, kisi-fdtd conformal 288 ps (growing
  run, indicative), kisi 269 ps (with its 0402 model; openEMS with that model 310 ps)
  Sdd21 4/8/12 GHz: staircase -1.68/-5.80/-19.58, openEMS -2.04/-6.24/-20.14, conformal -1.94/-4.35/-12.73,
  kisi -1.01/-2.95/-11.38 dB; Sdd11 8 GHz: -2.1, -2.4, -4.0, -10.6 dB
  TDR from J8: stripline mean 101.9 / 103.7 / 103.1 / 108.6 ohm; deepest dip 508 / 510 / 488 / 464 ps.
So the two staircased solvers agree (1 ps, 0.4 dB at 8 GHz, the copper loss); staircasing accounts for roughly
10-15 ps of the 34 ps and for part of the extra loss, the rest stays between kisi and the 3D runs. The conformal
numbers need a run that stays stable.
kisi-fdtd diagnosis round 2 (port 1): conformal only on round metal (polygons staircased), MUR or PEC boundary,
and a window 4 mm larger on the J8 side (`fdtd_big_*.json`, `lane_M2_PER0_big.mesh.json`, 11.6 M cells).
Stub test: `fdtd_staircase_nostub.json` (MGT_TX3 vias to B.Cu and MGT copper on B.Cu removed), ports 3 and 4.
kisi with the field solver for every cross-section (`kisi.mjs export ... --field-all`, `kisi_M2_PER0_smooth_field.s4p`,
15 min): stripline 106.3 ohm (formula 108.6), delay 270 ps (269), Sdd21 at 8 GHz -2.81 dB (-2.95), Sdd11 -11.2 dB
(-10.6); the cross-section model is not the main cause of the difference to the 3D runs.
Results (2026-12-12). Round 2 (run 48588621709, port 1, energy at the last steps): conformal with MUR -31.3 dB at
70000 and still falling, staircase with MUR -34.3 dB at 90000, conformal/staircase with PEC walls -24.5/-25.8 dB and
falling slowly (closed box); conformal only on round metal -26.1 -> -22.8 dB (grows from about 55000), the larger
window conformal -24.9 -> -16.8 dB, staircase -28.3 -> -24.0 dB (both grow). The late growth comes from the CPML:
with MUR or PEC walls it is gone for both metal models; neither the polygon conformal edges nor the window size is
the cause. MUR changes S of port 1 against the CPML runs by at most 0.009 (staircase) and 0.025 (conformal, whose
CPML run already grew); conformal with MUR: S31 delay 293.8 ps (CPML run 293.9), staircase 305.8 ps.
Stub test (run 48590315671, staircase, excited at U18, Sdd21 from S[0:2,2:4] by reciprocity; energy -32 / -34 dB at
the end): with the C41/C40 stub, without it, kisi formula, kisi field solver:
  Sdd21 4/8/12/16 GHz: -1.68/-5.80/-19.58/-11.96, -0.77/-0.84/-2.62/-4.20, -1.01/-2.95/-11.38/-12.71,
  -1.06/-2.81/-12.43/-13.45 dB; deepest Sdd21 notch 13.2 GHz (3D) and 13.6 GHz (kisi)
  Sdd22 4/8/12 GHz: -6.8/-1.8/-0.4, -14.3/-17.8/-5.9, -12.4/-7.4/-1.9, -12.0/-7.8/-1.9 dB
  delay (0.5-8 GHz): 302, 286, 269, 270 ps
  differential TDR from U18 (35 ps edge): first 50 ps 98-103 ohm in both 3D runs, 79-87 ohm in kisi; dip 46.5 ohm at
  95 ps, 74 ohm at 144 ps, 49.9 ohm at 83 ps, 49.6 ohm at 83 ps; 250-400 ps mean 82.3, 82.9, 81.8, 81.8 ohm.
The stub causes the deep dip and nearly all of the reflection and loss above 5 GHz in the 3D runs; kisi models it
(dip depth from U18 within 3.4 ohm, notch within 3 %), but sees it 12 ps earlier and behind a lower-impedance BGA
breakout, and reflects less above 5 GHz (Sdd22 at 8 GHz -7.4 against -1.8 dB). Seen from J8 the same dip stays
shallower in kisi (80.8 against 62.9 ohm); not explained yet. Without the stub, 16 ps of the 33 ps delay difference
are gone.
Conformal reference with MUR walls (2026-12-12): `fdtd_conformal.json` and `fdtd_staircase_nostub.json` with conformal
metal switched on, both with `boundary: mur`, all four ports, 95000 steps (8 jobs).
Results (2026-12-12, run 48974522360, 8 jobs, 74-116 min each): all conformal MUR runs decay to the end (-33 to -41 dB
at step 90000); reciprocity within 1e-4, largest singular value 1.0001. The conformal run with the CPML (48513739152)
gives the same mixed-mode numbers to 0.01 dB / 0.1 ps, so its growth came after the part that sets S.
kisi without the stub: `nostub_board.py` (C41/C40, MGT_TX3 copper on B.Cu and the two vias removed; each via is
replaced by a short F.Cu track, since the via also joins the F.Cu trace from C43/C42 to the one to U18 - without it
kisi's lane ends open after C43), then the same `kisi export` -> `kisi_M2_PER0_smooth_nostub.s4p` (39.98 mm, path
without branches; with the stub 39.58 mm and one modelled branch of 0.74 mm to C41.2).
Mixed mode, with stub / without stub:
  delay (0.5-8 GHz): 3D conformal 288.4 / 274.8 ps, kisi 269.5 / 260.5 ps, staircase 301.8 ps, openEMS 302.5 ps
  Sdd21 4/8/12/16 GHz: 3D -1.94/-4.35/-12.73/-4.31 and -1.12/-1.43/-2.16/-5.83 dB,
    kisi -1.01/-2.95/-11.38/-12.71 and -0.75/-2.21/-4.60/-8.92 dB; notch 13.75 GHz (3D) and 13.60 GHz (kisi)
  Sdd11 4/8 GHz: 3D -8.0/-4.0 and -17.2/-13.8 dB, kisi -12.2/-10.6 and -25.9/-9.0 dB
  Sdd22 4/8 GHz: 3D -9.0/-2.9 and -22.6/-16.0 dB, kisi -12.4/-7.4 and -25.4/-13.1 dB
  TDR from J8: line mean (150-350 ps) 103.1 ohm in 3D, 108.6 ohm in kisi (both cases); dip 66.7 ohm at 488 ps /
    91.3 ohm at 425 ps (3D), 80.8 ohm at 464 ps / 105.0 ohm at 400 ps (kisi)
  TDR from U18: first 50 ps up to 102.5 / 103.7 ohm (3D), 87.1 / 88.4 ohm (kisi); dip 50.3 ohm at 90 ps / 78.2 ohm at
    139 ps (3D), 49.9 ohm at 83 ps / 77.2 ohm at 127 ps (kisi)
Conformal metal removes 13 ps of the staircase delay and most of the staircase loss at 12 GHz (-12.7 against
-19.6 dB). Against kisi: delay +19 ps with the stub, +14 ps without; Sdd21 with the stub 0.9-1.4 dB lower at 4-12 GHz;
the stub's notch within 1 %, its dip from U18 within 0.4 ohm. Left between kisi and 3D: the line impedance (103 against
109 ohm, about 5 %), the BGA breakout at U18 (about 103 against 88 ohm) and Sdd11 at 8 GHz. The 3D runs show -1.0 dB
Sdd21 already at 50 MHz (power sum of column 1: 0.79): the dielectric loss is a conductivity fitted at 8 GHz, which
gives a loss independent of frequency - too high below 8 GHz, too low above; with about 1 dB at 8 GHz, 3D Sdd21 at
4 GHz reads roughly 0.5 dB too low (estimate, not computed).
Dielectric loss check (2026-12-12, no new 3D runs): kisi's dielectric loss of the lane, Sdd21 with the config's tanδ
minus Sdd21 with tanδ 0 (`kisi export ... --config` with every `loss_tangent` 0), is 0.13/0.25/0.53/1.92/2.13 dB at
2/4/8/12/16 GHz with the stub and 0.13/0.25/0.48/0.60/1.03 dB without. The 3D runs hold the loss of 8 GHz at every
frequency; their Sdd21 below 0.3 GHz: staircase 0.52 / 0.49 dB, openEMS 0.67 dB (with copper) - the same as kisi's
0.53 / 0.48 dB at 8 GHz, so the 3D dielectrics match kisi's. The conformal runs show 1.04 / 1.01 dB: about 0.5 dB more
than the dielectric explains. The conformal run with lossless dielectric (round-1 diagnosis, port 1) keeps only 0.80
of the power at 50 MHz (staircase lossless: 1.00); only round metal conformal (round 2): 0.90, as the staircase with
loss. Two small kisi-fdtd tests (a 45-degree microstrip, lossless and lossy, rectangular and rounded polygon pads,
conformal against staircase) conserve power to 0.001 - the conformal loss in the lane is not reproduced there; open.
Each 3D Sdd21 with its flat low-frequency loss replaced by kisi's dielectric loss, minus kisi (dB, 2/4/8/12 GHz):
  with stub: openEMS -0.03/-0.61/-3.14/-10.01, staircase +0.05/-0.40/-2.86/-9.60, conformal +0.13/-0.14/-0.89/-2.23
  without stub: staircase +0.14/+0.21/+1.38/+1.87, conformal +0.20/+0.38/+1.31/+2.85 (3D with PEC copper)
Without the stub the 3D lane loses less than kisi from 8 GHz on (about 1.3 dB at 8 GHz, of which the copper loss -
openEMS against kisi-fdtd staircase about 0.4 dB - accounts for a part); with the stub the 3D stub costs more, so
the two partly cancel in the full lane. Delay: tanδ 0 in kisi changes the delay by 1.8 ps (271.3 against 269.5 ps);
the 3D's εr at 8 GHz is below Djordjevic-Sarkar's εr at lower frequencies, so it shortens the 3D delay - the
dielectric model does not explain the 14-19 ps.
Delay difference (2026-12-12; kisi 260.5 ps against 3D conformal 274.8 ps without the stub, 14.3 ps; with the stub 19 ps).
Matched TDR features (peaks and dips of the same ripple in both): from J8 the first features sit 11 ps (round trip)
later in 3D and the offset grows to about 17 ps along the In3 stripline (fit t_3D = 10.7 ps + 1.0178 t_kisi without,
11.1 ps + 1.0146 t_kisi with the stub, rms 2.3 ps); from U18 the stripline ripple starts 12 ps later, and the
capacitive dip of the In3-F.Cu via sits at 127 (kisi) / 139 ps (3D). One way: J8 end about 5.5 ps, stripline 0-3.5 ps
(peaks and dips disagree), U18 end up to the In3-F.Cu via about 6 ps.
* J8 end: the 3D port sits at the pad centre (`make_lane_case.py`), kisi's lane starts at the pad's edge - removing
  the 0.62 mm of track inside J8.44/42 from the board leaves kisi's export unchanged (39.979 mm, 260.79 ps). The pad
  half (0.775 mm, odd mode from a 2D Laplace solve: eps_eff 2.38 with the 3D's thin copper, 2.33 with kisi's) is 4.0 ps.
  A reference-plane difference, not a model error; the U18 ball pad half adds about 0.9 ps in the same way.
* Not the cause: the dielectric (tanδ 0 in kisi: 1.8 ps; the 3D's εr at 8 GHz shortens), the drawn In3 length (29.70 mm
  drawn, 29.27 mm in kisi's sections; the rest is in the via models, centre to centre), 45-degree traces with conformal
  metal (a 45-degree microstrip in kisi-fdtd against a straight one of the same length: no extra delay; staircased
  +0.75 ps on 5.7 mm), the F.Cu pair's velocity (2D: 5.14 ps/mm for kisi's geometry with mask - kisi's lane gives
  5.12 -, 5.00 ps/mm for the 3D's zero-thickness copper at the copper mid-plane without mask: the 3D is faster there).
* Open: about 10 ps (without the stub) between the stripline and the U18 end - candidates the BGA breakout over the
  perforated In1 plane (3D 103 against 87 ohm), C43/C42 (3D: flat copper bridges, kisi: 0402 model with 0.35 nH) and
  the In3-F.Cu via. By the 2D solve the 3D's F.Cu pair has Zdiff 117 ohm (zero-thickness copper at the mid-plane,
  141 um above In1, no mask) against 86 ohm in kisi's geometry: the 3D case's copper approximation changes the
  microstrip parts noticeably.
Copper and solder mask as built (2026-12-12): `make_thick_case.py` makes `fdtd_thick.json` / `fdtd_thick_nostub.json`
from the conformal and the stub-free case: copper with its thickness (F/B 43.2 um, inner 17.5 um) around kisi's
mid-plane heights, via barrels to the outer copper faces, dielectrics between the copper faces (inner copper in the
prepreg), solder mask 15.2 um / er 3.3 / tanδ 0.025 as a film plus a 15.2 um coat around the outer copper with the
pad openings (`boardpads.py`), C43/C42 as metal 0402 bodies (1.0 x 0.5 x 0.5 mm), J8 ports at the pad edge where the
track enters (0.05 mm inside), U18 ports at the ball pad centre; conformal metal, MUR walls, copper PEC (lossless).
kisi-fdtd needs `fdtd-thick.patch` for this (sheet thickness `t`, dielectric `blocks` with even-odd polygons and their
own z cell); the workflow applies it before the build, kisi itself stays unchanged. Mesh 586 x 321 x 73 = 13.7 M cells,
smallest 24.8 / 24.9 / 11.7 um; the conformal time-step guard gives x0.824, so 180000 steps are about 4.6 ns. Local
smoke run (400 steps): setup 17 min on one core, then about 0.15 s per step on 2 cores.
Results of run 49008342363 (2026-12-12): all 8 jobs unstable - the energy falls to -1 to -5 dB by step 10000-12000
and is back at its maximum (0 dB) from about step 14000; kisi-fdtd stopped them at 34000-37000 steps (45-70 min).
The S-parameters are unusable. Diagnosis run (port 1, 40000 steps): Courant 0.5 and 0.7, no mask blocks, conformal
only on round metal, staircased metal.
Diagnosis (run 49039206367, port 1): every variant grew - Courant 0.5 and 0.7, no mask, round-only conformal,
staircased metal. A local staircased run that logs the largest field: the explosive growth (x10 per 200 steps from
step 6000) starts at the x-min Mur wall (E_z next to the wall in the prepreg below In3); the same run with CPML walls
stays bounded (energy 4.6 at step 7800, where the Mur run is at 1e12). A small case (a B.Cu pad under In4, board
inside the domain) also grows with Mur walls, thin copper included, and is stable with CPML walls or with the board
filling the domain. Mur's first-order condition in kisi-fdtd writes the boundary edges without regard to the
geometry; with thick copper it is unstable here. Next run (8 + 8 jobs): CPML walls, 180000 steps (about 4.6 ns) and,
since the CPML grew late in the thin conformal runs, 90000 steps (about 2.3 ns).
Results of run 49048585035 (2026-12-13): with CPML walls all 16 jobs grew as well (energy at its maximum from about
step 6000-12000, stopped at step 22000) - the CPML only delays it. So the thick-copper case itself is unstable in
kisi-fdtd with this patch, not only the Mur wall. Diagnosis 2 (port 1, 40000 steps, CPML): staircased metal, no part
bodies, no mask, round-only conformal.
Diagnosis 2 (run 49063820002, CPML, port 1, energy every 4000 steps): staircased metal -1.4 -2.2 -4.5 -5.9 -9.0 -9.9
-11.1 -12.2 dB up to step 36000, still falling - stable; round-only conformal grows from step 20000; no part bodies
and no mask grow as well (12000-22000). So the instability comes from the conformal update together with the thick
copper (circles alone are enough), and, independently, from the Mur wall (the staircased run grew with Mur).
A stable route with the patch as it is: staircased metal with CPML walls - and the thickness effect taken as the
difference to the zero-thickness staircased run (same metal treatment), added to the conformal zero-thickness result.
Run (2026-12-13): `fdtd_thick.json` / `fdtd_thick_nostub.json` staircased with CPML walls, all four ports, 145000 steps
(about 4.6 ns at the staircase time step). Compared with the zero-thickness staircased runs (with the stub:
res/log_1490386767xx; without: r2 stair-nostub, columns 3 and 4) to get the effect of copper thickness, mask, part
bodies and the J8 port position with the same metal treatment.
Results of run 49094864186 (2026-12-13): stable to about step 40000 (energy at step 40000: -14 to -25 dB), then all 8
jobs grow and sit at their maximum from step 60000 to the end (144000) - the late CPML growth with metal running into
the PML. S unusable. A kisi-fdtd branch (feature/fdtd-thick-copper) is being prepared that addresses the CPML and the
Mur wall at their causes; the lane will be rerun with it.
kisi-fdtd fix (2026-12-13): branch feature/fdtd-thick-copper, commit 6ba130b, draft PR #2 - thick copper and blocks as
a documented feature; CPML growth from metal continuing through the PML (backward waveguide modes far above fmax)
damped by `pml_loss` (default 0.1, no change in band); Mur replaced by a matched resistive-sheet first-order boundary
(key `"mur"` kept); conformal faces on a domain face fixed. `fdtd-thick-v2.patch` is its source diff, applied by the
workflow instead of `fdtd-thick.patch`. Run: `fdtd_thick*.json` conformal with CPML (pml_loss default), all four
ports, 150000 steps (about 4.6 ns).
Results of run 49128930748 (2026-12-13, kisi-fdtd 6ba130b, conformal, CPML with pml_loss 0.1): all 8 jobs grew again -
energy -0.8 to -5 dB around step 10000-12000, back at 0 dB from step 14000, stopped (non-finite) at about step 40000.
The fix held on a 2.4 M-cell window of the lane but not on the whole case; the work on feature/fdtd-thick-copper goes on.
Status (2026-12-13): the stabilisation of kisi-fdtd with thick copper is put on hold. Draft PR #2
(feature/fdtd-thick-copper, 6ba130b) stays open as the starting point; the whole lane with thick copper is not
stable with it yet. The study's usable 3D results remain the zero-thickness runs (conformal with MUR, staircased,
openEMS) and the comparisons recorded above.
Palace FEM test (2026-12-13): `palace_case.py` turns a kisi-fdtd case into a gmsh mesh and a Palace driven config
(the same model as kisi-fdtd/openEMS/CST: constant-sigma dielectric loss at f_loss, PEC sheets and via barrels,
lumped ports from z0 to z1; first-order absorbing outer faces). The workflow now builds Palace (awslabs/palace
913745a, SuperLU_DIST, cached) and runs A_s4_d200_ap600 (direct and AMS), T_ts6_sl_10 and BV_ts_m2_per0 up to 20 GHz,
to compare with the stored CST, kisi-fdtd and openEMS results in validation/via_ref. The lane workflow of the earlier
steps is kept as `openems-refs.lane.yml`.
Palace results (2026-12-13, GitHub ubuntu-24.04, 4 vCPU, 16 GB; Palace 913745a, order 2, adaptive fast sweep
0.1-20 GHz, AdaptiveTol 1e-3). Build: about 24 min once (cached), `palace-x86_64.bin` 41,021,408 bytes (static).
* T_ts6_sl_10 (run 49162551186, 208,374 tets, 1.40 M unknowns at p = 2): 1155 s wall, 11 greedy samples. S21
  -0.77/-0.76/-0.80/-0.81/-0.88 dB at 2/5/10/15/20 GHz, delay 67.1 ps; cst_fine -0.70/-0.75/-0.78/-0.82/-0.84 dB,
  67.0 ps. Max/mean |dS| against Palace: kisi 0.021/0.010, openEMS 0.020/0.010, cst_fine 0.126/0.044, cst 0.199/0.071
  (`palace_compare.py`).
* A_s4_d200_ap600, first converter (barrels cut out as solids, run 49162551186, 124,083 tets, 0.81 M unknowns):
  1078 s, coarse-solve memory high-water mark 6.8 GB in total. S21 -62 dB at 2 GHz, S11 about 0 dB: the via came out
  open - a converter fault, not a solver result.
* Converter changed (this commit): via barrels as PEC wall faces, all faces fragmented among themselves before they
  are fragmented into the volumes. A_s4_d200_ap600 then has 363,060 tets; both jobs of run 49166000399 (direct and AMS)
  were shut down by the runner (after 3.5 and 23 min, no Palace output) - most likely out of memory.
* BV_ts_m2_per0 does not mesh yet: OpenCASCADE's fragment leaves the In1/In4 planes unembedded as soon as a stitching
  via's wall crosses them inside the plane (isolated: one wall is enough; tiling the plane moves the fault to one tile).
Conclusion so far: Palace agrees with the other solvers where the model meshes (the trace case), but even the small
via cases are at the limit of a GitHub runner; the whole lane (four ports, about 50 mm) is beyond it.
Status (2026-12-13): Palace put on hold. For the paper the existing 3D comparisons and the Palace trace case are
enough; Palace is to move later to a machine with 128 GB RAM (open first: the plane embedding of BV_ts_m2_per0).
