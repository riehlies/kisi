# Parasitic extraction: coupons, board windows, robustness

`kisi parasitics` (crate `kisi-parasitics`; the model: [docs/parasitics.md](../docs/parasitics.md#how-it-computes), the
command: [docs/parasitics.md](../docs/parasitics.md)) is checked in three layers: coupons with independent references,
windows of the example boards, and a smoke run on the corpus. The accuracy every result carries
(`data/accuracy.json`, section `parasitics`) comes from these numbers.

| Layer | What | State |
|---|---|---|
| Coupons | seven coupons against MIT FastCap 2.0, FastHenry 3.0.1 and analytic values, every accuracy preset | below; in CI |
| Board windows | six windows of ThunderScope and LibreVNA against FastCap and FastHenry decks from a separate reader of the board, kisi's DC IR drop and via ladder, and their own convergence | below; kisi's results in CI (`tools/golden.py parasitics`) |
| Robustness | `--stage geometry` and `ms` on 95 windows of the 32 corpus boards | below |

**Not covered:** the admittance with laminate loss (`--stage eqs`) is compared with no independent solver; it is
experimental ([docs/parasitics.md](../docs/parasitics.md#how-it-computes)). R(f) and L(f) of a board window are compared
at one frequency on one window only (`ts_u20_buck`, 1 MHz).

## Coupons

Every coupon is defined once, as rectangles, in `parasitics/coupons.py`; the script writes the KiCad board kisi
reads (`parasitics/coupons/`) and, from the same definition and not from kisi's raster, the reference decks.

| Coupon | Geometry | Quantities | Reference |
|---|---|---|---|
| `air_plates` | two 4 × 4 mm plates, 0.2 mm air between them, 35 µm copper | C11, C12 | FastCap |
| `fr4_plates` | the same with εr 4 between them; the laminate is the window (6 × 6 mm), air around it | C11, C12 | FastCap (dielectric interfaces); εA/d for orientation |
| `air_guard` | drive, guard and sense strips 0.75 × 2 mm, 0.75 mm apart | C11; drive–sense coupling with the guard grounded (C13) and floating (zero charge) | FastCap |
| `fr4_guard` | the strips on a 0.2 mm FR4 slab of the window's size | as `air_guard` | FastCap (dielectric interfaces) |
| `plated_via` | drill 0.25 mm, 25 µm plating, 0.5 mm laminate | R of the barrel (centre contacts) | ρ l / A |
| `strips` | two strips 2 × 0.5 mm, 1 mm apart, contacts over their ends, opposite ports | R11, L11, L12 at 1 kHz – 100 MHz | FastHenry; R at DC ρ l / A |
| `buck_loop` | a switching loop: 2 mm forward strip on top, 0.75 mm return strip below, two plated vias | loop R, L (sum of the 2 × 2 matrix) at 1 kHz – 100 MHz | FastHenry (vias as square bars of the annulus' area) |

**Reference solvers.** Built from source in CI at pinned commits by `parasitics/build_solvers.sh` (cached):
FastCap 2.0 (ediloren/FastCap2 `ec3479e`) and FastHenry 3.0.1 (ediloren/FastHenry2 `363e43e`), both under MIT's
licence; on 64-bit systems FastCap needs its allocator's prototype, and the build says how it adapts the 1992 C.
FastCap: open space, panels graded towards every conductor edge (down to an eighth of the pitch), multipole
order 4 – at the default order 2 the dielectric coupons came out 2 % low –, four pitches from 0.5 to 0.0625 mm; the
air coupons move by less than 0.1 % in the last halving, the FR4 ones by 1–1.5 % (the edge where copper, laminate
and air meet), so the comparison takes the Richardson extrapolation of the last three and its step as the
reference's uncertainty (0.3 % for the FR4 plates, 1.5–2 % for the FR4 guard). FastHenry: segments between the
contact centres, 11 × 7 and 17 × 9 filaments graded towards the copper faces (ratio 2); the two agree within 1.5 %
up to 100 MHz. The matrices are stored in `parasitics/references.json`; CI recomputes them and requires the same
numbers.

**Results** (`parasitics/results/coupons.json`; deviation of kisi from the reference in %, ¹ above the frequency
up to which kisi's filaments resolve the skin depth, which the result flags):

| Coupon | Quantity | fast | standard | fine |
|---|---|---|---|---|
| air_plates | C11 / C12 | −1.1 / −1.0 | −0.4 / −0.2 | −0.6 / −0.5 |
| fr4_plates | C11 / C12 | −1.5 / −1.4 | −0.8 / −0.7 | −1.2 / −1.1 |
| air_guard | C11 | −2.0 | −2.4 | −2.4 |
| air_guard | C13 guard grounded / floating | −2.2 / −2.0 | −2.8 / −2.8 | −2.8 / −3.2 |
| fr4_guard | C11 | −5.0 | −5.4 | −5.7 |
| fr4_guard | C13 guard grounded / floating | −4.5 / −4.4 | −5.0 / −5.2 | −5.1 / −6.0 |
| plated_via | R barrel | 0.0 | 0.0 | 0.0 |
| strips | R11 DC | 0.0 | 0.0 | −3.7 |
| strips | L11 / L12 at 1 MHz | −3.6 / +0.4 | 0.0 / 0.0 | −1.7 / +1.4 |
| strips | R11 at 10 / 100 MHz | −23.5 ¹ / −61.8 ¹ | −1.1 / −0.6 ¹ | −4.1 / +0.2 |
| buck_loop | R DC | +11.0 | +9.3 | +9.2 |
| buck_loop | L at 1 MHz / 100 MHz | −8.8 / −5.9 | −1.4 / −0.4 | −1.4 / −1.3 |
| buck_loop | R at 1 / 10 / 100 MHz | +8.0 ¹ / −8.5 ¹ / −49.5 ¹ | +8.1 / +0.2 / +2.7 | +7.9 / +5.9 / +12.6 |

The skin depth is resolved up to 0.7–0.8 MHz at `fast`, 60–110 MHz at `standard` and 105–108 MHz at `fine` on these
coupons (the filaments are graded from it at 100 MHz); where it is, R is within 8.1 % at `standard` (the buck
loop's +8 % at 1 MHz is its DC junction, below) and 12.6 % at `fine`.

**The raster.** Since phase 2 the copper lies on an adaptive raster (docs/models.md): base cells of a sixteenth of
the window, split where two nets share a cell, along the edges of the copper that carries port current and around
its barrels (`--raster-levels`), and the electric grid's columns split at every copper edge (`--refine-xy`). Two
details of that raster matter for the numbers above:
* **Where a cell meets two of half its size**, two-point branches to both would let a current along that side
  cross the large cell without a filament (a straight strip refined at its edges came out 5–11 % low in R and in
  its mutual inductance). The magnetic raster puts a node in the middle of such a side instead, the electric grid
  takes the conductance of that path off the face between the two small cells; both are then exact for a uniform
  field along the side, and the strip converges (R 2.01 / 1.92 / 1.91 mΩ at 1 / 2 / 3 levels, 1.89 mΩ on a uniform
  0.0625 mm raster; L12 within 1.7 % of it at every level).
* **Every branch lies at its copper's centroid** across the shared side, so copper that falls between raster lines
  keeps its position: the buck loop on uniform rasters of 0.125–0.3 mm is −9.9 … +1.7 % (−17 … +3 % before).

What the coupons show:
* **Capacitance comes out low**, by up to 6 %: the grid does not resolve the charge at the copper's edges. Before the
  edges had their true place it was up to 9 %. Causes found and removed: the open boundary's air above and below the
  board grew by a factor of about 3 per cell (now 1.5: +1.5–2 % on the strips), the electric grid over-conducted at
  2:1 faces (above), the cell of the copper edges was set by the window (now down to an eighth (`standard`) or a
  sixteenth (`fine`) of the base cell), and a cell was copper when it was half filled (±½ finest cell per edge; now
  [the edges' true place](#copper-edges-and-adaptive-refinement)). The outer boundary is not a cause: the air around
  the window from 6 to 48 mm moves the guard coupon's C by less than 1 %. The FR4 guard comes out 2–3 % below the air
  guard, within its reference's uncertainty (1.5–2 %).
* **The outer boundary matters most for small couplings:** a grounded box (`--boundary grounded`, ¼ of the window
  around it) gives the drive–sense coupling 85–87 % too low with the guard grounded and 71–81 % with it floating,
  the self capacitances 3–5 % high (`standard`); the open boundary is the default.
* **DC resistance** is exact where the current path is the raster's (strips, barrel). The buck loop's +9 … +11 %
  is not FastHenry's bar vias: a deck of the coupon's own raster with ring vias (eight plated segments around the
  drill, joined by a ring and spokes to pad and strip at every layer, `parasitics/ref_decks.py`) and kisi's
  contact (the current spread over the SMD pads by area, the drilled pads at the barrel) gives 3.70 mΩ at 0.05 and
  0.025 mm, the bar deck 3.73 mΩ. Port by port, the forward strip agrees (kisi 1.88–1.92, FastHenry 1.87–1.89
  mΩ); the excess is all in the return through the two plated pads (kisi 2.16–2.22, FastHenry 1.82–1.84 mΩ,
  +19 %), whose annulus (25 µm) is far below kisi's finest cell: where kisi's port current and barrel meet the
  drilled pad. Not resolved in this phase. Where the port current enters matters as much as the via: the same
  ring deck gives 3.61 mΩ with the SMD pads as soldered (equipotential) terminals and 4.13–4.26 mΩ with point
  contacts at their centres.
* **Loop inductance** of the buck loop with the line kernel converges to −5 % of FastHenry's (1.35 nH at DC on a
  0.03 mm raster); with the volume kernel (`standard`, `fine`) it is −1.4 % at 1 MHz.
* **AC resistance** needs two things. Filaments finer than the skin depth at the copper's faces and edges: kisi
  grades them from the skin depth at the highest frequency, through the thickness towards both faces and across a
  branch towards an exposed copper edge (`fast` at most 3 and 2, `standard` 6 and 6, `fine` 8 and 8; one across a
  branch away from edges). And partial inductances that tell neighbouring filaments apart: the regularised line
  kernel of phase 1 softens the coupling of filaments closer than their own size, which hid most of the skin and
  proximity effect – the strips at `standard` came out −24 / −53 % at 10 / 100 MHz with the old filaments, −15 /
  −40 % with the graded ones, and −1.1 / −0.6 % with the volume kernel (the partial inductance of two bars
  integrated over their cross-sections, now the default at `standard` and `fine`; it also moves the buck loop's L
  from −4.7 to −1.4 %). `fast` keeps the line kernel and three filaments. The criterion kisi reports is the largest
  outer filament against the skin depth. On real windows the graded filaments can exceed the MQS budget (40
  million near pairs): the counts are then capped (3 and 2) with a warning, and the resolved frequency drops – the
  ThunderScope U20 window at `standard` (6 × 8 mm, planes of both port nets on four layers) solves in 5 min and
  580 MB, resolved to 0.2 MHz.

Not carried over from the prototype: its studies of single options (separate filaments, edge grading, volume
kernel, via sectors, resource benchmarks) – the options stay, their numbers are in the branch `codex/parasitics-es` –
and its finite-volume check on the same grid (agreement 1e-6 %), which showed that the remaining deviations come
from the model and the discretisation, not from the solver.

## Board windows

Six windows of ThunderScope Rev5.3 and LibreVNA (`tools/fetch_examples.sh`), defined once in
`parasitics/windows.py`: two hot loops (the U20 buck's input loop, the U14 LDO's output loop), an LDO's supply path
to its filter (LibreVNA LO1), two high-impedance analog nodes (the CH1 attenuator, the CH1 buffer input) and an RF
via with its return vias (the 3D reference case `BV_vna_rf_hblb1` of [vias.md](vias.md)). The U20 window is drawn
tight (3 × 3.4 mm) around C9 and U20; the LO1 window starts at C82, since IC19's output pin is two pad instances (pin
and tab), which kisi refuses as a port.

**References.** A separate reader of the board (`parasitics/kicad_window.py`: its own s-expression parser, pad
shapes, zones' fills and a raster of cell centres with its own copper islands; nothing of kisi's parser or raster)
writes the decks (`parasitics/ref_decks.py`):
* **FastCap 2.0** – the conductors' surfaces on rasters of 0.05 and 0.035 mm (the attenuator 0.05 / 0.025, the
  buffer 0.07 / 0.05: 0.035 mm needs about 5 GB), panels merged up to 0.1 mm away from edges, the dielectric
  interfaces of kisi's model (laminates and masks only inside the window, air around; permittivities within 1 %
  merged), barrels as solid cylinders of the drill; the islands not selected float (eliminated from the full
  matrix with zero charge). The value is extrapolated to first order in the raster; the step is the reference's
  uncertainty (±). FastCap puts a panel into the cube of its centroid: panels larger than the finest cube gave
  wrong couplings (two 4 mm plates 0.2 mm apart, panels up to 0.4 mm: −62 % at its automatic six levels, −1.3 %
  at four), so panels stay below 0.1 mm and the depth keeps the cubes larger. On the coupons the deck is within
  0.5 % in air, −1.0 / −0.3 % (FR4 plates) and −6.0 / −2.8 % (FR4 guard) at 0.05 / 0.025 mm (extrapolated +0.4 %).
* **FastHenry 3.0.1** – the copper of the port islands as square blocks (0.05 mm at copper edges, pads and barrels,
  up to 0.8 mm inside planes; LO1 0.07 mm), a segment between two blocks that share a side, as wide as that side;
  vias as eight plated segments around the drill, joined at every layer by a ring and spokes to pad and sheet; one
  filament through the copper. Three port contacts: kisi's (`area`: the current spread over an SMD pad by area,
  emulated by 1 µm arms of a conductance proportional to the area whose resistance is subtracted; a drilled pad at
  its barrel), `pad` (the pad's copper one node: a soldered terminal) and `centre` (a point at the pad's centre).
  At 1 kHz (DC), the U20 loop also at 1 MHz; no preconditioner (the same matrices to 1e-6 on the buck coupon, 4 ×
  faster). The blocks against a uniform 0.025 mm mesh on the buck coupon: R −1.0 %, L within 0.1 %.
* **kisi's IR-drop solver** (`kisi-validate pi-dc --port PLUS,MINUS`: 1 A between the two pads) on the board cut to
  the window by the same reader (tracks and fills clipped, the vias and pads whose centres lie inside), at its own
  cell and refined twice (`--fine 2`, the value given). Its contacts lie between `pad` and `area`.
* The RF via also against **kisi's other models**: the via ladder's Laplace capacitances
  (`kisi-validate via-geom` on `via_ref/BV_vna_rf_hblb1/ladder_geom.json`: 416 fF) plus C′ × length of the traces in
  the window from the line model of the same case (F.Cu 48.7 Ω, εeff 3.23, 1.57 mm; In2.Cu 50.0 Ω, εeff 4.47,
  2.22 mm: 193 + 313 fF), together 922 fF.

kisi at every preset; its convergence: the base cell ×0.7 and ×1.4 (`--cell-mm`), the window 0.5 mm larger on each
side, the outer boundary (`--air-mm` doubled, `--boundary grounded`). Results: `parasitics/results/
windows_references.json`, `windows_kisi.json`; tables: `windows.py report`; kisi's results at `standard` are also
stored results (`validation/golden/parasitics.json`, `tools/golden.py parasitics`, in CI). R and L below are against
FastHenry with kisi's `area` contact (the `pad` and `centre` values in brackets); capacitances against FastCap.

### `ts_u20_buck`

ThunderScope U20 (TPS62A02 buck, +VUSB to +1V0): the input loop C9 – U20 VIN/PGND, drawn tight (3 × 3.4 mm) around C9 and U20 pins 1–3; the switch node's capacitance; window 180.5, 117.7, 183.5, 121.1.

| quantity | reference | fast | standard | fine | cell ×0.7 / ×1.4 |
|---|---|---|---|---|---|
| C U20.2 | 236 fF ±0.6 % | +3.3 % | +2.8 % | +3.7 % | +1.0 % / +1.6 % |
| C C9.2 | 4394 fF ±0.3 % | -1.1 % | -0.9 % | -0.8 % | +0.5 % / +1.0 % |
| C U20.2–C9.2 | 26.49 fF ±14.0 % | -7.4 % | -2.2 % | -5.5 % | -2.7 % / +2.2 % |
| C U20.2–U20.1 | 205 fF ±1.4 % | +5.0 % | +3.8 % | +5.2 % | +1.5 % / +1.6 % |
| C C9.2–U20.1 | 4329 fF ±0.3 % | -1.3 % | -1.1 % | -0.9 % | +0.5 % / +1.0 % |
| R C9.2,U20.3 (DC) | 0.4362 mΩ (pad 0.3139, centre 0.7488); IR drop 0.4246 | -1.1 % | -0.5 % | -1.1 % | -0.3 % / +5.3 % |
| L C9.2,U20.3 (DC) | 0.4046 nH (pad 0.2075, centre 0.4359) | -10.9 % | -5.0 % | -3.4 % | +1.3 % / +0.2 % |
| R U20.1,C9.1 (DC) | 1.212 mΩ (pad 1.061, centre 1.536); IR drop 1.056 | +2.1 % | +2.9 % | -0.5 % | -2.9 % / -0.1 % |
| L U20.1,C9.1 (DC) | 1.129 nH (pad 0.841, centre 1.145) | -4.6 % | -0.0 % | -0.2 % | -0.1 % / +0.1 % |
| R loop (DC) | 1.648 mΩ (pad 1.375, centre 2.285) | +1.2 % | +2.0 % | -0.7 % | -2.2 % / +1.3 % |
| L loop (DC) | 1.004 nH (pad 0.7612, centre 1.083) | -6.9 % | -0.5 % | -0.1 % | +0.3 % / +0.5 % |
| L C9.2,U20.3 (1e6) | 0.3408 nH | – | -5.1 % | – | – |
| L U20.1,C9.1 (1e6) | 0.9882 nH | – | -0.3 % | – | – |
| L loop (1e6) | 0.7476 nH | – | -0.2 % | – | – |

### `ts_u14_ldo`

ThunderScope U14 (LDO, +2V5_R_ACQ to +1V8_ACQ): output pin to the output capacitor C117 and back on GND, with C118 beside it; window 150, 96.1, 156, 99.2.

| quantity | reference | fast | standard | fine | cell ×0.7 / ×1.4 |
|---|---|---|---|---|---|
| R U14.1,C117.2 (DC) | 1.167 mΩ (pad 0.7921, centre 1.634); IR drop 1.177 | -9.1 % | +5.8 % | +0.8 % | -5.3 % / -4.6 % |
| L U14.1,C117.2 (DC) | 0.7493 nH (pad 0.4367, centre 0.8273) | -12.2 % | -0.5 % | -1.4 % | -0.5 % / +0.4 % |
| R C117.1,U14.4 (DC) | 0.9626 mΩ (pad 0.8046, centre 1.327); IR drop 0.8266 | +2.4 % | +5.6 % | +6.8 % | -0.7 % / +0.6 % |
| L C117.1,U14.4 (DC) | 0.9956 nH (pad 0.859, centre 1.042) | -3.4 % | +3.6 % | +3.6 % | -0.2 % / +0.2 % |
| R loop (DC) | 2.129 mΩ (pad 1.597, centre 2.961) | -3.9 % | +5.7 % | +3.5 % | -3.2 % / -2.3 % |
| L loop (DC) | 1.362 nH (pad 1.048, centre 1.503) | -8.6 % | +2.6 % | +2.1 % | -0.2 % / +0.4 % |

### `ts_atten`

ThunderScope CH1 50× compensated attenuator (R1024, C1024, C1021, R1026, C1023): its three nodes; window 112, 61.5, 117.5, 67.5.

| quantity | reference | fast | standard | fine | cell ×0.7 / ×1.4 |
|---|---|---|---|---|---|
| C R1024_1.1 | 539.4 fF ±1.6 % | -1.7 % | +0.9 % | +1.4 % | +1.0 % / -0.5 % |
| C R1024_1.2 | 816.6 fF ±1.3 % | -1.9 % | -1.0 % | -1.2 % | +0.2 % / -0.7 % |
| C C1024_1.2 | 636 fF ±2.4 % | -6.4 % | -6.1 % | -5.2 % | +1.2 % / -0.1 % |
| C R1024_1.1–R1024_1.2 (small) | 7.447 fF ±3.6 % | -2.5 % | +1.8 % | +1.5 % | +1.6 % / -4.0 % |
| C R1024_1.1–C1024_1.2 (small) | 11.9 fF ±11.4 % | -14.2 % | -16.3 % | -17.4 % | -1.6 % / -2.0 % |
| C R1024_1.1–R1026_1.1 | 513.8 fF ±2.1 % | -1.6 % | +1.1 % | +1.6 % | +1.1 % / -0.4 % |
| C R1024_1.2–C1024_1.2 (small) | 11.17 fF ±4.2 % | -11.7 % | -9.1 % | -7.6 % | +2.6 % / +1.5 % |
| C R1024_1.2–R1026_1.1 | 796.9 fF ±1.3 % | -2.7 % | -1.9 % | -2.1 % | +0.2 % / -0.7 % |
| C C1024_1.2–R1026_1.1 | 605.4 fF ±2.1 % | -5.9 % | -5.5 % | -4.6 % | +1.2 % / -0.1 % |

### `ts_bufin`

ThunderScope CH1 buffer U1009: BUF_IN (C1030, R1038, U1009 pin 2) and its small couplings to BUF_OUT and the ±5 V supplies; window 120.5, 62.5, 127.5, 69.

| quantity | reference | fast | standard | fine | cell ×0.7 / ×1.4 |
|---|---|---|---|---|---|
| C U1009_1.2 | 791.1 fF ±5.1 % | -1.2 % | -0.5 % | -0.4 % | +0.4 % / +0.0 % |
| C U1009_1.11 | 105.2 fF ±9.5 % | +5.4 % | +4.5 % | +6.4 % | +2.6 % / +0.2 % |
| C U1009_1.1 | 371.6 fF ±8.3 % | +1.9 % | +3.8 % | +5.2 % | +1.2 % / +0.8 % |
| C U1009_1.5 | 1.274e+04 fF ±1.9 % | +0.8 % | +1.3 % | +1.6 % | +0.7 % / -0.7 % |
| C U1009_1.2–U1009_1.11 (small) | 0.04196 fF ±22.9 % | +13.9 % | +11.3 % | +12.6 % | +0.8 % / +0.3 % |
| C U1009_1.2–U1009_1.1 (small) | 3.257 fF ±255.3 % | +223.6 % | +226.0 % | +233.1 % | +1.8 % / +2.2 % |
| C U1009_1.2–U1009_1.5 (small) | 1.682 fF ±9.3 % | +3.0 % | +2.1 % | +1.0 % | +1.6 % / -0.9 % |
| C U1009_1.2–U1009_1.17 | 798.9 fF ±1.5 % | -4.9 % | -4.2 % | -4.1 % | +0.3 % / -0.0 % |
| C U1009_1.11–U1009_1.1 (small) | 0.03241 fF ±18.1 % | +11.5 % | +11.9 % | +15.4 % | +2.6 % / +1.5 % |
| C U1009_1.11–U1009_1.5 (small) | 0.9196 fF ±2.8 % | -11.0 % | -12.9 % | -12.1 % | +8.3 % / +0.4 % |
| C U1009_1.11–U1009_1.17 | 104.7 fF ±7.7 % | +3.6 % | +2.8 % | +4.7 % | +2.6 % / +0.2 % |
| C U1009_1.1–U1009_1.5 (small) | 0.8965 fF ±13.9 % | +16.5 % | +19.5 % | +23.2 % | +3.4 % / +0.3 % |
| C U1009_1.1–U1009_1.17 | 367.8 fF ±4.9 % | -1.1 % | +0.7 % | +2.0 % | +1.1 % / +0.8 % |
| C U1009_1.5–U1009_1.17 | 1.271e+04 fF ±1.7 % | +0.6 % | +1.1 % | +1.4 % | +0.7 % / -0.7 % |

### `vna_lo1`

LibreVNA LO1 supply filter: from the output capacitor C82 of IC19 (LDO) to the filter inductor L28 (towards IC21), and C82's GND back to IC19 (IC19's output pin cannot be a port: it is two pad instances, pin and tab); window 159.5, 108.6, 168.5, 113.2.

| quantity | reference | fast | standard | fine | cell ×0.7 / ×1.4 |
|---|---|---|---|---|---|
| R C82.1,L28.1 (DC) | 1.689 mΩ (pad 1.224, centre 2.15); IR drop 1.469 | +12.2 % | +8.2 % | +11.8 % | +3.6 % / +0.0 % |
| L C82.1,L28.1 (DC) | 1.002 nH (pad 0.5812, centre 1.088) | -7.5 % | -0.1 % | +1.0 % | +0.2 % / +0.0 % |
| R C82.2,IC19.1 (DC) | 0.3911 mΩ (pad 0.2619, centre 0.8707); IR drop 0.3453 | -2.0 % | +1.1 % | +1.2 % | -1.4 % / +0.0 % |
| L C82.2,IC19.1 (DC) | 0.8229 nH (pad 0.413, centre 1.059) | -8.6 % | -2.5 % | -1.1 % | +0.6 % / +0.0 % |

### `vna_rf_via`

LibreVNA RF_HBLB_PORT1: IC16 pin 13, the F.Cu trace, the via to In2.Cu with its stub and twelve GND vias around it (the 3D reference case BV_vna_rf_hblb1, validation/vias.md); window 143, 130, 147, 133.2.

| quantity | reference | fast | standard | fine | cell ×0.7 / ×1.4 |
|---|---|---|---|---|---|
| C IC16.13 | 943.2 fF ±1.9 % | +0.4 % | +1.0 % | +1.1 % | -0.2 % / -0.0 % |
| C IC16.13–IC16.12 | 938.5 fF ±1.9 % | +0.3 % | +1.0 % | +1.1 % | -0.2 % / -0.0 % |

**Verdicts.**
* `ts_u20_buck`: capacitances within 4 % at `standard` (the switch node 236 fF, +2.8 %), the SW–VIN coupling −2 %
  against a reference of ±14 %. R within 3 %, L within 5 % at `standard` and `fine` (the loop within 2 %); `fast`
  5–11 % low in L. L at 1 MHz (MQS; the planes' eddy currents take a quarter off the DC value) within 5.1 %. The IR-drop solver agrees
  with kisi on the VIN side (+2 %) and is 15 % lower on the ground return, as its contacts are nearer `pad` there.
  The contact is the largest uncertainty of this loop: `pad` and `centre` span 0.31–0.75 mΩ on the VIN side.
* `ts_u14_ldo`: R within 6 %, L within 4 % at `standard` (loop +5.7 % / +2.6 %); `fast` up to 12 % off. The IR-drop
  solver confirms the output side (1.18 against 1.17 mΩ).
* `ts_atten`: self capacitances −6.1 … +0.9 % at `standard`, −5.2 … +1.4 % at `fine`; the couplings between the three
  nodes (7–12 fF) within 10 %, except input–middle node (11.9 fF, −16 %, reference ±11 %).
* `ts_bufin`: BUF_IN 791 fF within 0.5 %, its couplings to −5 V (1.7 fF) within 3 %; BUF_OUT and +5 V within 5 %.
  The couplings of BUF_IN to BUF_OUT (0.04 fF) and +5 V (3 fF) are resolved by neither solver: FastCap's two
  rasters differ by 23 % and 255 %. Not usable.
* `vna_lo1`: L within 2.5 % at `standard`. Its R (+8 % from C82 to L28, +1 % back) is **no verdict**: a finer
  FastHenry mesh moves the reference itself by up to 22 % ([Performance](#performance)).
* `vna_rf_via`: 943 fF; kisi +1.0 % at `standard`, the ladder with the line model −2.2 %. Its L needs a terminal at
  the via or a track end, which `--port` (pads only) does not have.

**What the windows show.**
* **Reference resistances carry a few percent of their own:** a finer FastHenry mesh (0.035 mm) moved R by up to
  4.5 % (`ts_u20_buck`) and 6.3 % (`ts_u14_ldo`), L by at most 3.3 %.
* **The window is the problem.** The window 0.5 mm larger moved what it cuts and left the rest: the capacitance of
  cut nodes by 8–89 % (the +5 V node in the buffer window 40-fold, where its plane came in), the DC resistance of
  cut ground returns by 13–38 % and their L by 5–24 %; nodes and paths wholly inside (the attenuator's middle node,
  BUF_IN, the LO1 supply path) by less than 1 %. kisi now warns where the window cuts a terminal's copper.
* **The contact decides short paths.** Between kisi's area contact and a soldered terminal R differs by 12–33 %, L
  by 14–50 %; a point contact adds 27–123 % to R. kisi's numbers are for the current spread over the pads.
* **Discretisation** is not the limit: ×0.7 / ×1.4 of the cell moves capacitances by up to 4 % (a 0.9 fF coupling
  by 8 %), R by up to 5 %, L by up to 1.3 %; doubling the air changes nothing (below 0.5 %).
* **The grounded box** (`--boundary grounded`) takes 4–18 % off self capacitances on the board windows.

## Copper edges and adaptive refinement

The electric grid's columns are square cells; copper covers those at its edge in part. Up to v0.3.5 a column counted as
copper when its centre lay in copper. Now each partly covered column passes on what is there: the path to the next
column starts at the edge, not at the column's side, and the faces above and below carry the covered share as copper.
Copper that ends before the middle of a column acts on the node above it over the slanted distance.

*Test:* the coupon `pair_2layer` (FastCap 322 fF) with the window's corner moved by ten irregular shifts of 0–0.4 mm,
so that the raster falls differently on the lines each time (mean ± standard deviation, range, in fF):

| Preset | Edges rounded to cells | Edges at their true place |
|---|---|---|
| `fast` | 293 ± 34 (258–326) | 307 ± 14 (288–325) |
| `standard` | 314 ± 12 (309–349) | 318 ± 9 (308–336) |

*Sweep inside the cell:* the same coupon with the window's corner moved in y in 41 steps of 3.1 µm over 0.125 mm, two
of the finest cells at `standard` (same layout of the table; median deviation, and the share of positions within 1 % of
the median):

| Preset | Edges rounded to cells | Edges at their true place |
|---|---|---|
| `standard` | 312 ± 9 (310–352), median −3.7 %, 95 % | 316 ± 8 (307–336), median −0.5 %, 41 % |
| `fine` | 318 ± 6 (308–326), median −1.4 %, 51 % | 320 ± 2 (313–323), median −0.6 %, 85 % |

At `standard` the old raster stays near −3.7 % at most positions and jumps to +9.2 % at a few; the new one is nearer
FastCap on the mean, by its spread and at the worst position, but alternates between about −0.5 % and −4.6 % with
where the edges fall inside the finest cell; the value changes in steps of a quarter of that cell (15.6 µm).
Which term of the edge treatment makes the two states was not found: changing the metal column's covered share above
and below, or its distance to the open neighbour, moves both states alike (by +0.4 … +1.2 %). At `fine` the new
raster is better on every measure.

What is left (at `standard` −4.8 … +4.4 %, at `fast` −11 … +1 %) is the field at the edges, and the gap of two cells
between the lines at `fast`. The windows kisi chooses itself put the raster's lines on the longest edges, which
avoids the worst cases. On the large capacitances of the board windows the median deviation at `standard` fell from 1.8 to
1.3 %, the largest from 7.7 to 6.1 %; at `fast` 3.2 → 1.9 % and 8.0 → 7.4 %. Single
values got worse: the switch node of the tight U20 window (+1.8 → +2.8 %) and the RF via (−0.2 → +1.0 %). Small
couplings on the board windows got worse at the largest: at `standard` up to 19.5 % (17.5 % before), at `fine` 23 %
(20 %); `data/accuracy.json` gives them as 25 % at `fine` (20 % before).

Where these come from: with the edges at their true place, capacitances rise by about 1–2 % on the whole (the
rounding to cells had made the copper act smaller). Where kisi was low before – most values – that is a gain; where it
was already high, it is a loss. Deviation from FastCap at `standard`, before → now:

| Window, quantity | before | now |
|---|---|---|
| `ts_bufin`, +5 V – −5 V (U1009 pins 1 and 5, 0.90 fF, reference ±13.9 %) | +16.2 % | +19.5 % |
| `ts_u20_buck`, switch node U20.2 | +1.8 % | +2.8 % |
| `vna_rf_via`, IC16.13 | −0.2 % | +1.0 % |
| `ts_atten`, R1024.2 | −5.1 % | −1.0 % |
| `ts_atten`, C1024.2 | −7.7 % | −6.1 % |
| `ts_u20_buck`, U20.2 – C9.2 (small) | −5.8 % | −2.2 % |

The largest small coupling at `standard` and `fine` is that one value, +5 V to −5 V on the buffer; the other small
couplings stayed or improved. Its reference is uncertain by ±13.9 % (FastCap's two panel refinements). Why kisi was
already high on it, and on the switch node, was not investigated: the field at the edges of small pads beside large
planes, or the reference's panels, are candidates. The coupling of 3.3 fF between BUF_IN and +5 V (+226 %) is not
counted: its reference is uncertain by ±255 %.

The test `capacitance_does_not_depend_on_where_the_raster_falls` (five shifts of the same kind at `standard`) allows ±5.5 %
around FastCap's value: it was written with ±4 % and failed at one shift (307.9 fF, −4.4 %), so the limit was set to
what the measurement above shows, not tightened by a model change. The old raster would have failed ±4 % as well,
at the few positions of the sweep where it reaches +9.2 %; the five shifts missed them.

**`--adaptive PERCENT`** starts from a coarse grid and splits the columns with the largest jump of the field (those
that hold 60 % of the sum), until no capacitance moves by more than the given part twice in a row. Against the plain
run at `standard` (native, two cores):

| Case | Plain | `--adaptive 2` | `--adaptive 1` | FastCap |
|---|---|---|---|---|
| `pair_2layer` | 313.5 fF, 0.9 s | 317.9 fF, 5.5 s | 318.8 fF, 8.2 s | 322 fF |
| Switch node | 1648 fF, 5.8 s | 1664 fF, 1.4 s | 1655 fF, 6.2 s | 1675 fF |
| BUF_IN | 800 fF, 12 s | 801 fF, 16 s | 801 fF, 16 s | 831 fF |

It confirms the plain run rather than correcting it: the two agree within 2 %, so the grid is not what separates BUF_IN
from its reference. That is why it is an option for checking one result and not the default. The change it reports is that between
passes, not the distance from the truth: the pair settles at 0.3 % and is 1 % below FastCap.

## Windows kisi chooses itself

Without `--bounds` kisi chooses the window (`--loop`, `--net`, or from `--port` and `--pad`;
[docs/parasitics.md](../docs/parasitics.md)). `parasitics/auto_windows.py` runs five such cases at `standard` and solves
the same window with FastHenry and FastCap (`parasitics/results/auto_windows.json`):

| Case | Window | kisi | Reference | Deviation |
|---|---|---|---|---|
| `--loop C9,U20` (ThunderScope buck, input loop) | 10.5 × 10.9 mm | 1.01 mΩ, 0.66 nH at DC | FastHenry 0.1 mm: 0.94 mΩ, 0.67 nH | R +7 %, L −0.5 % |
| `--loop U14,C117` (ThunderScope LDO, output loop) | 11.8 × 11.4 mm | 1.46 mΩ, 0.85 nH at DC | FastHenry 0.1 mm: 1.56 mΩ, 0.89 nH | R −6 %, L −4 % |
| `--net Net-(U20-SW)` (switch node) | 6.5 × 3.4 mm | 1.65 pF; to GND 1.59 pF, +VUSB 44 fF | FastCap 0.035 mm: 1.67 pF; 1.61 pF, 50 fF | −1.6 %; −1.3 %, −13 % |
| `--pad U1009_1.2` (BUF_IN) | 8.6 × 8.0 mm | 795 fF; to GND 751 fF, +5 V 12.2 fF, BUF_IN_BIAS 12.3 fF | FastCap 0.05 mm: 831 fF; 784, 13.7, 13.4 fF | −4.4 %; −4.2 %, −11 %, −8 % |
| `--net NODE` (coupon `pair_2layer`: two 5 × 0.3 mm lines 0.2 mm apart, 1.5 mm above the plane) | 11 × 6.6 mm | 313 fF; to GND 170 fF, to the other line 135 fF | FastCap 0.025 mm: 322 fF; 175, 138 fF | −2.7 %; −3.1 %, −2.6 % |

For capacitance every other net is held at 0 V in both solvers (`couplings`). BUF_IN's reference is solved in a smaller
window (1 mm around the node), as FastCap needs more than 8 GB for kisi's own.

* **What the window itself changes.** The U20 loop in the tight window above (3 × 3.4 mm) has 1.68 mΩ and 1.00 nH: the
  planes' copper outside is missing, R comes out 67 % and L 51 % higher than in the chosen window. Twice the
  chosen margin changes R and L by 0.1 % (U20) and 3.8 % (U14).
* **The margin for capacitance follows the plane's distance.** With 1 mm everywhere the capacitance to GND came out
  10–16 % low at 1.5 mm of laminate (the rest counted as environment), at 0.2 mm within 2 % (raster aside). With twice the plane's
  distance (1–3 mm), 5 mm more change the whole capacitance by at most 0.2 % on lines and pads of 1 to 5 mm at both
  heights and the part to GND by at most 3.5 % (2 % at 3 mm of 4 × 4 mm). What is missing is listed as environment.
* **The raster on the copper's edges.** A raster that followed only the window's size moved the same line by up to 8 %
  from one window to the next, as its edges were rounded. Lines on the longest edges and 8 cells across the narrowest
  track remove that; with 4 cells the pair of lines is 8 % low, with 6 cells 4 %, with 8 cells 2–3 %.
* **At high frequency** the same windows solve within the near-pair budget (100 million; 63 and 72 million here): at
  1 MHz the U20 loop has 1.38 mΩ and 0.47 nH, the U14 loop 1.98 mΩ and 0.57 nH. With the former 40 million both had to
  do with 2 mm of margin instead of 4 (1.40 mΩ and 0.49 nH, 2.01 mΩ and 0.59 nH). A window beyond the budget still
  shrinks, and the result says so.
* **The references' rasters are coarse here**, as the windows are large. The U20 loop's hardly moves from 0.15 to 0.1 mm
  (R 0.1 %, L 1 %); the U14 loop's still rises (R 1.30 → 1.56 mΩ, L 0.84 → 0.89 nH), so its deviation is known to
  about ±20 % in R and ±6 % in L only. At 0.2 mm both are far too low: the raster does not resolve the clearances.
* **Time and memory** (native, two cores): 1–9 s and at most 0.7 GB in these cases, the loops with 0 and 1 MHz
  31–36 s and 0.9–1.0 GB; `kisi.mjs` 2–19 s and 0.8 GB, the U20 loop with 1 MHz 39 s and 1.1 GB. Before the changes below BUF_IN took 93 s and 1.3 GB, the U20 loop
  with 1 MHz 61 s (187 s in `kisi.mjs`) in its smaller window, now 18 s (25 s).

### What made it faster
Each step was measured alone on these cases. All together move the coupons' results by at most 2e-4 (R at 100 MHz).

| Step | Effect |
|---|---|
| Electric grid: copper edges far from the electrodes' nets stay coarser (`REFINED_SIDES`) | BUF_IN 2.9 → 1.3 million voxels with 8 instead of 6 cells across the track; whole capacitance within 0.01 %, couplings within 0.1 % at the same cell |
| Conjugate gradients stop at a residual of 1e-7 instead of 1e-11 | about 40 % fewer steps, capacitances to 1e-5 |
| Modified instead of plain incomplete Cholesky | a fifth fewer steps |
| Speed-optimised build of `kisi-parasitics` (was size-optimised) | 15–30 % |
| Filament pairs: logarithms and square roots instead of `asinh` and `hypot`; two instead of four points for pairs two transverse sizes apart | U20 loop with 1 MHz 51 → 32 s; R and L within 2e-5 up to 1 MHz, 2e-4 at 100 MHz |
| Threads | 1.5–2 times on two cores |

The figures of the section Performance are from before these changes.

## Robustness

`parasitics/corpus_smoke.py` on the 32 boards of the weekly corpus (`tools/corpus.py fetch`), three windows each
(5 × 5 and 12 × 12 mm around the footprint with the most pads, 3 × 3 mm at the two-pad part nearest to it; 95
windows), `--stage geometry` and `--stage ms` with a port between two pads of the net with the most pads in the
window (`parasitics/results/corpus_smoke.json`, no board content stored):
* no crash, no panic, no output that is not JSON, no timeout; every window's geometry stage succeeds;
* `ms`: 53 solved (up to 22 s on a 12 × 12 mm window, at most 0.95 GB), 16 refused with "port … has no galvanic
  path inside --bounds" (the two pads are joined only outside the window: the expected, clear answer), 26 without a
  pad pair to try; no solver budget was exceeded.
* The corpus showed two weaknesses of the validation's own reader, fixed: KiCad 10's nets by name and boards
  without a stackup.

## Performance

Wall time and peak memory of kisi (one core), FastCap and FastHenry to come within 10, 5 and 2 % of the fine
references of the board windows (`parasitics/bench.py`; every run in `parasitics/results/bench.json`). Swept: kisi's
presets and cells of 0.35–2 × `standard`'s, FastCap's raster from 0.2 mm and FastHenry's mesh from 0.2 mm down to the
reference's.

| window | quantity (judged at 10 / 5 / 2 %) | 10 %: kisi · FastCap/-Henry | 5 % | 2 % | time ratio kisi ÷ FastCap/-Henry | the same, cheapest settings |
|---|---|---|---|---|---|---|
| ts_atten | C (6 / 6 / 3) | ≤3 s, 128 MB · 127 s, 1.6 GB | 127 s, 1.1 GB · 240 s, 2.4 GB | ✗ 2 % · 984 s, 3.6 GB | 0.023 / 0.53 / – | 0.19 / 0.58 / – |
| ts_atten | C small (2 / 2 / 0) | 78 s, 798 MB · 175 s, 2.8 GB | ✗ 6 % · 1050 s, 3.7 GB | – | 0.45 / – / – | 0.016 / – / – |
| ts_bufin | C (6 / 4 / 3) | ≤4 s, 136 MB · ✗ 12 % | 51 s, 539 MB · ✗ 7 % | ✗ 5 % · ✗ 3 % | – / – / – | 0.031 / 0.36 / – |
| ts_bufin | C small (2 / 1 / 0) | ✗ 12 % · ✗ 13 % | ✗ 12 % · 264 s, 2.0 GB | – | – / – / – | 0.36 / – / – |
| ts_u14_ldo | R DC (3 / 2 / 1) | ≤0.52 s, 67 MB · 36 s, 159 MB | 1.9 s, 67 MB · 43 s, 186 MB | 2.1 s, 67 MB · 126 s, 431 MB | 0.015 / 0.045 / 0.017 | 0.011 / 0.057 / 0.014 |
| ts_u14_ldo | L DC (3 / 3 / 3) | 0.58 s, 67 MB · 26 s, 124 MB | 0.86 s, 67 MB · 33 s, 150 MB | ✗ 4 % · 45 s, 192 MB | 0.022 / 0.026 / – | 0.053 / 0.019 / – |
| ts_u20_buck | C (4 / 4 / 4) | ≤2 s, 134 MB · 50 s, 863 MB | 10 s, 365 MB · 68 s, 1.0 GB | ✗ 4 % · 101 s, 1.2 GB | 0.04 / 0.15 / – | 0.73 / 0.15 / – |
| ts_u20_buck | R DC (3 / 3 / 1) | ≤0.38 s, 67 MB · ≤9.1 s, 41 MB | ≤0.38 s, 67 MB · 78 s, 280 MB | ✗ 3 % · 82 s, 298 MB | 0.042 / 0.0049 / – | 0.042 / 0.0031 / 0.0031 |
| ts_u20_buck | L DC (3 / 3 / 2) | 0.42 s, 67 MB · ≤9.1 s, 41 MB | 1.8 s, 67 MB · 78 s, 283 MB | 0.55 s, 67 MB · 21 s, 92 MB | 0.046 / 0.023 / 0.026 | 0.093 / 0.092 / 0.02 |
| ts_u20_buck | R 1 MHz (3 / 2 / 1) | ≤3.9 s, 403 MB · ≤7.2 s, 41 MB | ≤3.9 s, 403 MB · 81 s, 284 MB | ✗ 4 % · 85 s, 301 MB | 0.55 / 0.048 / – | 0.55 / 0.032 / 0.065 |
| ts_u20_buck | L 1 MHz (3 / 3 / 2) | 4 s, 400 MB · ≤7.2 s, 41 MB | 18 s, 528 MB · 81 s, 283 MB | 6.6 s, 343 MB · 11 s, 70 MB | 0.56 / 0.22 / 0.6 | 1.1 / 1.6 / 0.17 |
| vna_lo1 | R DC (0 / 0 / 0) | – | – | – | – / – / – | – / – / – |
| vna_lo1 | L DC (2 / 2 / 2) | ≤0.24 s, 44 MB · ≤51 s, 148 MB | 0.43 s, 44 MB · ≤51 s, 148 MB | 1.4 s, 44 MB · 175 s, 495 MB | 0.0047 / 0.0084 / 0.0079 | 0.0047 / 0.013 / 0.006 |
| vna_rf_via | C (2 / 2 / 2) | ≤1.6 s, 103 MB · 9.2 s, 231 MB | ≤1.6 s, 103 MB · 15 s, 397 MB | 2 s, 123 MB · 102 s, 1.5 GB | 0.17 / 0.1 / 0.02 | 0.11 / 0.098 / 0.04 |

How to read it:
* A cell is the time from which on **every costlier setting** of the tool stays within the level, interpolated between
  measured settings; ≤: the cheapest setting already does; ✗: never, with the costliest setting's error. The errors do
  not fall steadily with the cost, so the last column compares the cheapest single settings within the level instead
  (a lucky hit counts there); where the two ratios disagree, only their range means something.
* The largest error of the class counts, over the quantities whose reference is itself certain to that level (their
  number in brackets). That uncertainty is the larger of FastCap's extrapolation step and, where the solver also ran
  finer than the reference, what that changed.

![Capacitance: error against wall time](parasitics/results/bench_c.svg)
![Resistance: error against wall time](parasitics/results/bench_r.svg)
![Inductance: error against wall time](parasitics/results/bench_l.svg)

**What it says.** For DC resistance and inductance kisi needs 0.2–3 s where FastHenry needs 9 s to 3 min, 11 to 330
times less. For capacitance it is 1.4 to 50 times faster than FastCap, with less memory in all rows but one (down to a
thirteenth); the lead is large at 10 % and shrinks to 1.7–10 times at 5 %. At 1 MHz it is not secure: from 32 times
faster to 1.6 times slower than FastHenry, depending on level and measure, and against FastHenry's coarse meshes kisi
takes up to ten times the memory. kisi is not a dependable 2 % tool: six of the eleven classes that can be judged
there stay at 2–5 % however fine the cells, so a tighter check still needs the reference solvers.

**Caveats.**
* **The FastHenry references are less certain than one mesh suggests.** A finer mesh (0.035 mm) moved R by up to 4.5 %
  (`ts_u20_buck` DC, 6.2 % at 1 MHz), 6.3 % (`ts_u14_ldo`) and 22 % (`vna_lo1`), L by up to 3.3 %. `vna_lo1`'s R is
  therefore not judged here at all, and kisi's R deviations there (above) are within what the reference leaves open.
* The solvers are measured against references of their own kind: at the reference's mesh FastHenry's error is 0 by
  construction, and FastCap's is the extrapolation step. kisi's error also contains the difference of the models.
* `kisi parasitics` is single-threaded except for `mqs` over several frequencies (`--workers`); on all four cores these
  runs took the same time (within 10 %).
* kisi's time includes reading the board; writing the FastCap and FastHenry decks (Python) is not counted. FastHenry
  runs without a preconditioner, as for the references.
* `kisi.mjs` (WebAssembly) at `standard`: 23–66 s for the capacitances, 6–8 s for DC R and L, 89 s at 1 MHz; 2.1–2.7
  times the native time for `es`, 4.4–4.9 times for `ms` and `mqs`, up to 1.4 GB.
* On the coupons, a few plates or bars, the picture turns: FastCap and FastHenry solve most of them in well under a
  second and are often the faster ones.
* Runners: GitHub's `ubuntu-latest` (Ubuntu 26.04, 4 vCPUs, 16 GB), GCC 15.2, FastCap 2.0 and FastHenry 3.0.1 as
  above, kisi 0.3.4, each window on a machine of its own. **The CPUs differ** between windows, so compare times within
  a row, not between rows: Xeon 6975P-C (`ts_atten`, `ts_bufin`), EPYC 7763 (`ts_u14_ldo`, `vna_rf_via`), EPYC 9V45
  (`ts_u20_buck`), EPYC 9V74 (`vna_lo1`), Xeon 8573C (coupons). `ts_u20_buck`, `ts_u14_ldo` and `vna_lo1` are from run 50658558092, the
  others from 50652842330, which had those three too, on other CPUs: identical results, single times (runs above
  1 s) 0.4 to 2.1 times as long.

## Reproduce

Python 3 (standard library), a C compiler and git for the reference solvers. From the repository root:

```sh
cargo build --release -p kisi-cli
sh validation/parasitics/build_solvers.sh /tmp/solvers                        # FastCap, FastHenry from source
python3 validation/parasitics/coupons.py boards --check                       # the coupon boards match coupons.py
python3 validation/parasitics/coupons.py compare target/release/kisi --strict # kisi against the stored references
python3 validation/parasitics/coupons.py references --check \
  --fastcap /tmp/solvers/fastcap --fasthenry /tmp/solvers/fasthenry           # the references again (about 4 min)
```

The board windows (numpy, scipy and matplotlib; the example boards from `tools/fetch_examples.sh`):

```sh
cargo build --release -p kisi-cli
python3 validation/parasitics/windows.py kisi target/release/kisi               # kisi, presets and convergence (about 30 min)
python3 validation/parasitics/windows.py references --fastcap /tmp/solvers/fastcap \
  --fasthenry /tmp/solvers/fasthenry --kisi-validate target/release/kisi-validate  # the references (about 2.5 h, up to 4 GB)
python3 validation/parasitics/auto_windows.py target/release/kisi --fasthenry /tmp/solvers/fasthenry \
  --fastcap /tmp/solvers/fastcap                                                # the windows kisi chooses (about 2 h)
python3 validation/parasitics/windows.py report                                 # the tables above
python3 validation/parasitics/windows.py summary                                # per preset and quantity (data/accuracy.json)
python3 tools/golden.py parasitics target/release/kisi examples                 # kisi's stored results (in CI)
python3 tools/corpus.py fetch && python3 validation/parasitics/corpus_smoke.py target/release/kisi   # robustness
```

The benchmark (Performance) runs on GitHub (Actions → parasitics-bench, up to 1.5 h); its results come from the job logs:

```sh
python3 validation/parasitics/bench.py merge LOG... --run-id ID                 # job logs into results/bench.json
python3 validation/parasitics/bench.py evaluate --md /tmp/bench.md \
  --svg-dir validation/parasitics/results                                       # the table, the full tables, the plots
```

An intended change of kisi's results: `compare … --update` and `golden.py parasitics … --update`, commit
`parasitics/results/coupons.json`, `validation/golden/parasitics.json` and, where the numbers move beyond them,
`data/accuracy.json`.
