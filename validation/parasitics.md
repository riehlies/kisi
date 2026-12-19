# Parasitic extraction: coupons, board windows, robustness

`kisi parasitics` (crate `kisi-parasitics`; the model: [docs/models.md](../docs/models.md#parasitic-extraction), the
command: [docs/cli.md](../docs/cli.md#parasitics)) is checked in three layers: coupons with independent references,
windows of the example boards, and a smoke run on the corpus. The accuracy every result carries
(`data/accuracy.json`, section `parasitics`) comes from these numbers.

| Layer | What | State |
|---|---|---|
| Coupons | seven coupons against MIT FastCap 2.0, FastHenry 3.0.1 and analytic values, every accuracy preset | below; in CI |
| Board windows | windows of ThunderScope and LibreVNA against decks built from the board geometry, kisi's DC IR drop and 2D cross-sections, and their own convergence | to come |
| Robustness | `--stage geometry` and `ms` on windows of the corpus boards | to come |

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
| air_plates | C11 / C12 | −4.7 / −4.8 | +0.3 / +0.5 | −0.6 / −0.5 |
| fr4_plates | C11 / C12 | −5.6 / −5.6 | −0.4 / −0.2 | −1.2 / −1.1 |
| air_guard | C11 | −3.7 | −4.4 | −2.4 |
| air_guard | C13 guard grounded / floating | −3.8 / −5.3 | −5.3 / −6.3 | −2.8 / −3.2 |
| fr4_guard | C11 | −7.2 | −7.8 | −5.7 |
| fr4_guard | C13 guard grounded / floating | −6.0 / −8.5 | −7.3 / −9.0 | −5.1 / −6.0 |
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
* **Capacitance comes out low**, by up to 9 %, and converges from below: on raster-aligned plates the finite volumes
  give −4.2 / −2.4 / −1.1 % (C12) at cells of 0.25 / 0.125 / 0.0625 mm, a rate of about h^0.6, the charge at the copper's
  edges that the grid does not resolve. Three causes were found and removed: the open boundary's air above and
  below the board grew by a factor of about 3 per cell (now 1.5: +1.5–2 % on the strips), the electric grid
  over-conducted at 2:1 faces (above), and the cell of the copper edges was set by the window (now down to an
  eighth (`standard`) or a sixteenth (`fine`) of the base cell). Left are the edge charge and the rasterised copper
  edge (a cell is copper when it is half filled: ±½ finest cell per edge). The outer boundary is not a cause: the
  air around the window from 6 to 48 mm moves the guard coupon's C by less than 1 %. The FR4 guard comes out 2–3 %
  below the air guard, within its reference's uncertainty (1.5–2 %).
* **The outer boundary matters most for small couplings:** a grounded box (`--boundary grounded`, ¼ of the window
  around it) gives the drive–sense coupling 84–85 % too low with the guard grounded and 57–67 % with it floating,
  the self capacitances 25–31 % high; the open boundary is the default.
* **DC resistance** is exact where the current path is the raster's (strips, barrel); the buck loop's +9 … +11 % is
  the via junction: refined further, kisi converges to +8.5 % (4.05 against 3.73 mΩ) – its plated annulus joins pad
  and strip, FastHenry's bars join the strips' centre lines.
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

To come: four to six windows of ThunderScope and LibreVNA (`tools/fetch_examples.sh`), each against reference decks
built from the board geometry by a separate script, against kisi's own independent paths (DC IR drop, 2D
cross-sections, εA/d of plane pairs) and with its convergence in cell, margin and boundary; results in
`validation/golden/` (`tools/golden.py parasitics`).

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

An intended change of kisi's results: `compare … --update`, commit `parasitics/results/coupons.json` and, where the
numbers move beyond them, `data/accuracy.json`.
