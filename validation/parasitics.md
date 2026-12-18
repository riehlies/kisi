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
| air_plates | C11 / C12 | +2.0 / +2.5 | −4.9 / −4.8 | −1.7 / −1.4 |
| fr4_plates | C11 / C12 | +2.1 / +2.3 | −5.6 / −5.5 | −2.1 / −2.0 |
| air_guard | C11 | −14.2 | −4.8 | −6.1 |
| air_guard | C13 guard grounded / floating | −18.0 / −22.4 | −5.7 / −6.4 | −7.5 / −8.0 |
| fr4_guard | C11 | −16.6 | −7.8 | −8.8 |
| fr4_guard | C13 guard grounded / floating | −16.9 / −22.9 | −7.5 / −8.8 | −8.9 / −9.8 |
| plated_via | R barrel | 0.0 | 0.0 | 0.0 |
| strips | R11 DC | 0.0 | 0.0 | −3.2 |
| strips | L11 / L12 at 1 MHz | −5.4 / +1.0 | −2.6 / +0.3 | −1.3 / +0.2 |
| strips | R11 at 10 MHz | −32.7 ¹ | −24.3 ¹ | −13.8 ¹ |
| buck_loop | R DC | +2.0 | +2.0 | +14.1 |
| buck_loop | L at 1 MHz / 100 MHz | −19.1 / −15.3 | −16.1 / −13.1 | −0.4 / +2.5 |
| buck_loop | R at 10 / 100 MHz | −26.9 ¹ / −57.4 ¹ | −22.7 ¹ / −45.3 ¹ | −6.2 ¹ / −33.6 ¹ |

The skin depth is resolved up to 62–70 kHz at `fast`, 250–280 kHz at `standard` and 2.2–2.5 MHz at `fine` on these
coupons; where it is, R is within 3.5 % (strips) and 12.5 % (buck loop at `fine`, 1 MHz).

What the coupons show:
* **Capacitance comes out low** at `standard` and `fine`, by 5–10 % on every coupon; unrefined (`--refine-xy 0`),
  copper whose edges do not fall on the raster's lines was up to 17 % high. Refining a third level does not remove
  the bias (the air guard at level 3: −6 / −7 %). The cause is open.
* **The outer boundary matters most for small couplings:** a grounded box (`--boundary grounded`, ¼ of the window
  around it) gives the drive–sense coupling 84–85 % too low with the guard grounded and 57–67 % with it floating,
  the self capacitances 25–31 % high; the open boundary is the default.
* **Loop inductance depends on how the copper falls on the raster** when the copper is only 2–4 cells wide: the
  buck loop at cells of 0.25 / 0.125 mm (on the copper's edges) −2 / −4 %, at 0.13–0.27 mm off them −17 … −7 %, and
  `fine` lands within 2.5 % by its cell of 0.18 mm. Every preset therefore carries 20 % for L.
* **DC resistance** is exact where the current path is the raster's (strips, barrel); the buck loop's +2 … +14 % is
  the via junction, which FastHenry models as bars.
* **AC resistance** needs filaments finer than the skin depth across the width as well as through the thickness;
  the criterion kisi reports is conservative (R was within 2 % at 3.6 times the frequency it names on the strips).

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
