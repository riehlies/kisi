# Local PCB parasitics validation

The coupons in this directory cover two classes of PCB problems. The air and FR4 plates and the coplanar guard exercise the capacitance matrix for small, high-impedance nodes. The plated via and coupled tracks exercise DC resistance, magnetic coupling and frequency-dependent impedance. All coordinates in the KiCad fixtures and deck generator are in mm. The reference matrices are in F and Ω, with impedance stored as `[real, imaginary]` pairs.

## Run the comparisons

For new comparisons use [JKU FasterCap](https://github.com/iic-jku/FasterCap/releases/tag/v6.4.0)
and [2AMLogic fasterhenry](https://github.com/2AMLogic/fasterhenry). This runs the actual CLI backends,
checks the FR4 guard and Buck loop, and can write the impedance sweep for a broadband SPICE
reference check. The original FastCap and FastHenry matrices below document earlier comparisons.

```sh
export KISI_FASTERCAP=/path/to/FasterCap KISI_FASTERHENRY=/path/to/fasterhenry
OMP_NUM_THREADS=2 OPENBLAS_NUM_THREADS=1 \
  python3 validation/parasitics/upstream_solvers.py target/release/kisi \
  --ngspice /path/to/ngspice --reference-out buck-reference.json --out upstream.json
```

Native Kisi and `kisi.mjs` returned identical upstream results with JKU FasterCap 6.4.0 and
Rust fasterhenry 0.2.0. `--guard-level 3` increases the FR4 guard panel resolution.

| Coupon | Setting | Upstream result |
|---|---|---|
| FR4 guard | Level 2, grounded / floating guard | 8.038 / 18.768 fF |
| FR4 guard | Level 3, grounded / floating guard | 8.334 / 19.492 fF |
| Buck loop | 100 MHz, eight width and four depth filaments | 14.643 mΩ, 1.343 nH |

The Buck solve used 2,146 filaments and took about 9.7 s for five frequencies with two
threads on the validation machine. It uses Kisi's sheet-branch geometry. The historical
FastHenry2 reference uses an explicitly annular via. For the level 1 floating guard, ngspice
read back 17.959420 fF at 1 MHz from the exported circuit versus 17.959425 fF from the matrix.

```sh
cargo build --release
python3 validation/parasitics/validate_references.py target/release/kisi --out comparison.json
python3 validation/parasitics/compare_spice.py target/release/kisi
```

[The stored FastCap and FastHenry matrices](references/solver_matrices.json) and [the independent finite-volume refinement](references/boxed_refinement.json) make `validate_references.py` runnable with standard Python and a built CLI. The comparison prints signed errors relative to the reference. It checks agreement with the independent solver on the identical grid. `--max-error-percent 2` additionally enforces an engineering tolerance across every case, and currently exits with an error. `compare_spice.py` uses ngspice for DC, AC and transient checks of the exported circuit against the extracted port responses. Reference agreement and circuit readback exercise different parts of the implementation.

| Coupon | Geometry and observable | Reference |
|---|---|---|
| `references/air_plates.kicad_pcb` | Two 4 × 4 mm copper plates, 0.2 mm air gap, 35 µm copper. Driving-point and mutual C | FastCap in free space and with a grounded enclosure. Independent finite-volume refinement in the enclosure |
| `parallel_plates.kicad_pcb` | Same plate area and gap, εr = 4. Mutual C and DC leakage | Ideal parallel plates, `C = εA/d` and `G = σA/d`. The C formula omits fringing |
| `references/air_guard.kicad_pcb` | Three 0.75 × 2 mm coplanar strips with 0.75 mm gaps. Drive-to-sense C with floating or grounded guard | FastCap in free space and in the enclosure. Independent finite-volume refinement. Floating guard eliminated by zero net charge |
| `references/plated_via.kicad_pcb` | A 0.25 mm drill, 25 µm plating and 0.535 mm current path. DC R | Uniform annular barrel, `R = ρl/A` |
| `coupled_tracks.kicad_pcb` | Two 2 mm long, 0.50 mm wide traces with 1 mm centre spacing and opposite port orientations. DC R, low-frequency mutual L and complex Z from 1 kHz to 1 GHz | Analytic straight rectangular strip and thin parallel filaments. FastHenry2 strips with the same port orientations and without the coupon's PCB pads, which changes the current injection geometries |

Regenerate the references with the original [MIT FastCap 2.0](https://www.rle.mit.edu/cpg/codes/fastcap-2.0-18Sep92.tgz) and [FastHenry2 R3.0.1](https://github.com/ediloren/FastHenry2/tree/R3.0.1). The generator makes independent analytic conductor surfaces and rectangular volumes. It uses no Kisi data as input. For the finite-volume comparison install NumPy, SciPy and PyAMG. The finest refinement has 1.45 million cells and can take substantially more memory than the CLI cases.

```sh
python3 validation/parasitics/generate_references.py --fastcap /path/to/fastcap \
  --fasthenry /path/to/fasthenry --out validation/parasitics/references/solver_matrices.json
python3 validation/parasitics/boxed_laplace.py --out validation/parasitics/references/boxed_refinement.json
```

## Electric model and discretisation error

For the air plate example, the original CLI used `--bounds 0,0,6,6 --cell-mm 0.25 --air-mm 1.4`. It grounds the field box at x and y = −1.5 to 7.5 mm and z = −1.4 to 1.67 mm. To match that boundary in FastCap, add the same box as a conductor and hold it at 0 V by taking the plate submatrix of the full Maxwell C matrix. The original 8.18% difference decomposes as follows at the original 0.25 mm plate panel pitch. Percentages use the original open result as denominator.

| Air plates | Mutual C | Step from previous row |
|---|---:|---:|
| FastCap, open | 0.792222 pF | |
| FastCap with grounded box, 0.5 mm box panels | 0.763222 pF | −3.66 percentage points |
| Kisi (36 × 36 × 15 cells) | 0.727381 pF | −4.52 percentage points |
| Independent finite volume, identical grid | 0.727381 pF | within 0.000001 percentage points |

Fine FastCap panels give 0.798517 pF open and 0.770758 pF boxed. Relative to these runs the original Kisi grid gives −8.91% and −5.63%, respectively. Last refinements still shift the BEM result by 0.2% open and 0.4% boxed, so the finest values have residual discretisation error. For the fixed box, subdividing the gap from one to four cells at 0.25 mm XY pitch raises the independent result to 0.733049 pF. Refining both XY and the vertical air and gap gives 0.758157 pF (−1.64% versus fine boxed FastCap) on 144 × 144 × 70 cells. The default grounded mode has a 32,000-cell limit. The driving-point and mutual terms move differently, so a uniform multiplier would distort the Maxwell matrix.

The guard is more sensitive to the box. Grounded and floating guard cases use the same conductor geometries. For the floating case the grounded-box potential is held fixed and the guard's zero-charge equation is eliminated from the matrix.

| Coplanar guard | Grounded guard, mutual C (fF) | Floating guard, mutual C (fF) |
|---|---:|---:|
| FastCap, fine open | 5.035 | 9.425 |
| FastCap, fine boxed | 0.554 | 2.014 |
| Kisi, 19,440 cells | 0.493 | 1.407 |
| Independent finite volume, 1.45 million cells, boxed | 0.554 | 1.918 |

The coarse-grid result agrees with the independent same-grid solve. A close grounded box intercepts most of the fringing coupling on this coupon. Refinement recovers much of the remaining boxed difference. The data support solving the appropriate outer boundary first, then refining near conductor edges, at thin gaps and across dielectric interfaces.

## Resistance and magnetic coupling

The analytic via DC comparison agrees to the printed precision. The FR4 example gives +0.42% for mutual C versus the ideal plate formula, and its DC leakage agrees to the printed precision. For the coupled tracks at 1 kHz, the Kisi result differs from the fine FastHenry reference by +6.43% in `R11`, −9.41% in `X11` and +0.97% in `X12`. The different current injection regions affect the comparison, especially the self terms. With the current three through-thickness subdivisions and 0.25 mm XY pitch the 650-filament limit blocks finer runs on this coupon at either 6 subdivisions or 0.125 mm XY pitch. The model still needs a converged, geometry-matched test of current crowding.

At 10 MHz Kisi and the 11 × 7 FastHenry reference differ by −21.2% in `R11`. The two FastHenry runs (7 × 3 and 11 × 7) still differ by 1.6% there, growing to 24% at 100 MHz and 62% at 1 GHz. Treat the two highest-frequency `R11` comparisons as convergence diagnostics. The range for `X12` is +0.7% to +1.1% over this sweep, and it changes by less than 0.2% between the two FastHenry discretisations. A good mutual reactance comparison alone leaves the AC loss unresolved.

## Runtime, memory and parallel jobs

```sh
python3 validation/parasitics/benchmark.py --native target/release/kisi --mjs dist/kisi.mjs \
  --baseline-mjs /path/to/previous/kisi.mjs --out benchmark.json
```

The benchmark starts a fresh process for each sample. It uses Linux `wait4` for peak resident memory (RSS) and reports the final allocated WASM linear-memory capacity separately. The OS can leave linear-memory pages nonresident, so the two metrics can differ. `--only` selects cases. `--batch-jobs 0` skips the parallel batch. Listed times include startup and are medians of three runs unless stated otherwise. The host used an AMD EPYC 9V74, nine logical CPUs available to the process, Node 24.24.0 and the pinned Rust 1.99.1 toolchain. Absolute times vary with machine load.

| `kisi.mjs` build | Bundle (bytes) | Compressed embedded engine (bytes) | `help` peak RSS (MiB) | `help` WASM capacity (MiB) |
|---|---:|---:|---:|---:|
| `5c1daf8`, before the parasitics CLI | 2,843,988 | 1,861,998 | 70.7 | 1.375 |
| `8ca10cc`, complex LU for electric grids | 2,940,888 | 1,934,671 | 71.8 | 1.4375 |
| Real Cholesky for real or purely imaginary electric grids | 2,984,876 | 1,967,661 | 72.2 | 1.4375 |

The bundle grows by 140,888 bytes (+4.95%) versus the build before the parasitics CLI. Of this, 43,988 bytes are added by the reusable real Cholesky path. The factorisation is shared across terminal excitations. A purely imaginary EQS system has a common `j` factor, which cancels out of the system for the unknown voltages. The new path preserves the field discretisation and its accuracy. A nonzero loss tangent or added leakage can make AC systems genuinely complex, so these still use sparse complex LU. A zero-conductivity sweep with constant loss tangent reuses a single numerical result via linear frequency scaling.

| Case | Native s | Native RSS (MiB) | Node s | Node RSS (MiB) | WASM capacity (MiB) |
|---|---:|---:|---:|---:|---:|
| ES, 2,916 cells | 0.015 | 13.6 | 0.214 | 97 | 6.1 |
| ES, 19,440 cells, previous build | 1.27 | 356 | 4.34 | 508 | 457.1 |
| ES, 19,440 cells | 0.17 | 46.6 | 0.74 | 128 | 48.1 |
| ES, 30,400 cells, previous build | 4.01 | 803 | 16.21 | 1,093 | 1,202.3 |
| ES, 30,400 cells | 0.46 | 87 | 1.66 | 169 | 95.8 |
| EQS, 19,440 cells, zero conductivity and loss, 16 frequencies | 0.15 | 46.6 | 0.71 | 128 | 48.1 |
| EQS, 19,440 cells, laminate conductivity 1 µS/m, 16 frequencies (one run) | 18.47 | 357 | 66.72 | 511 | 457.1 |
| MS, two tracks | 0.003 | 13.6 | 0.21 | 79 | 1.6 |
| MQS, two tracks, seven frequencies | 0.057 | 15.0 | 0.38 | 104 | 11.7 |
| Combined MQS/EQS SPICE export, two tracks | 0.79 | 197 | 3.37 | 359 | 365.8 |

Independent region or board jobs parallelise without changing the model. Eight 19,440-cell ES jobs gave the following throughput. The memory column is a conservative budget obtained by summing the largest individual RSS peaks in each concurrent batch. Real simultaneous totals can be lower.

| Processes | Native jobs/s | Native RSS budget (MiB) | Node jobs/s | Node RSS budget (MiB) |
|---:|---:|---:|---:|---:|
| 1 | 6.44 | 47 | 1.59 | 131 |
| 2 | 12.92 | 94 | 3.29 | 261 |
| 4 | 18.03 | 187 | 5.51 | 523 |

One extraction still runs its field factorisation on one thread. In ES the main cost is the factorisation, which can fill in far beyond the original sparse stencil. Independent terminal excitations share that factorisation, so batching the right-hand sides would reuse it and requires memory for each extra column. Conductive EQS and MQS have independent per-frequency numerical factorizations. A bounded worker pool can parallelise these and should account for one numerical factor per active frequency and retain symbolic reuse within a worker. For MQS, the dense filament coupling matrix costs O(F²) storage and assembly, and a dense factorisation costs up to O(F³). Parallel assembly can distribute disjoint blocks of the symmetric matrix. Krylov iteration with a matrix-free or compressed coupling operator would address the present size limit before increasing the filament count substantially. Partitioning the board into separate jobs is appropriate when cross-region coupling is negligible for the requested outputs.

## Open boundary and refined copper

`--boundary open` uses a graded exterior air mesh with a monopole Robin condition on the outer faces. In the exterior approximation, the potential satisfies `∂V/∂n = −(n · r)/|r|² V` for radius vector `r` from the centre of the field box. The finite-volume face includes the half-cell distance in series with the Robin term. The open grid also refines thin dielectric layers and the nearby air in the vertical direction. The default grounded mode remains available for a matched enclosure. For open calculations, vary the air padding and the copper pitch independently. In particular, changing the pitch can move a voxelised copper boundary when an edge falls between cell faces.

Small real grids use the direct sparse factor. Above 32,000 real unknowns the open grid switches to conjugate gradients with incomplete Cholesky on the original sparse graph. It verifies the actual linear-system residual before accepting a result. The open grid is limited to 400,000 voxels. Lossless EQS shares this path and complex EQS still uses direct sparse LU within the 32,000-unknown budget.

`rectangular_tracks.kicad_pcb` adds two rectangular strips with a full-width contact in the first and last column of each strip. With the documented raster origin the distributed terminal source is uniform across the end cross section, closer to the ideal FastHenry deck than a single pad-centre contact. Test the coupon with `--bounds 0,-0.125,4,3.875 --cell-mm 0.25 --port P1.1,P1.2 --port P1.4,P1.3 --port-contact area`. The analytic DC result is 1.965714 mΩ. The point contact on the same board gives 2.145584 mΩ. Area injection reaches the analytic DC result, and the same weights enter the reported terminal voltage, preserving reciprocity. The separate `--width-filaments` and `--surface-filaments` options vary the representation of the branch cross section. The branch endpoints still share raster nodes, and the total MQS budget remains 650 filaments.

`--workers N` explicitly bounds the concurrency of MQS and conductive EQS frequency batches. Frequencies are returned in request order. Within each batch the solver reuses symbolic analysis. Native MQS workers share the assembled coupling and sparse pattern. Node workers share the compiled module, each with a separate WASM instance and factorisation. Lossless EQS still computes a single frequency and scales it, so it avoids creating workers. The combined SPICE reduction remains serial.

| Open ES case, 12 mm air padding | XY pitch (mm) | Voxels | Plates mutual C (pF) | Guard mutual C at fixed guard voltage (fF) |
|---|---:|---:|---:|---:|
| Direct | 0.25 | 31,768 | 0.762612 | 4.310 |
| Iterative | 0.125 | 96,100 | 0.777054 | 4.628 |
| Iterative | 0.0625 | 375,100 | 0.786638 | 4.773 |
| Fine FastCap, free space | | | 0.798517 | 5.035 |

At the finest Kisi pitch the differences are −1.49% for plate mutual C and −5.21% for guarded coupling. Varying air padding from 6 to 24 mm at 0.25 mm pitch changes the guard result from 4.266 to 4.333 fF. Further improvement on this coupon depends mostly on the near-copper discretisation. Use `validate_references.py --open-cell-mm 0.0625` to rerun the fine comparison.

For the rectangular tracks at 10 MHz, area injection and five depth filaments give about −32.6% error in `R11` versus FastHenry. Five surface-graded layers and two width channels improve this to −24.6%, with −0.61% in `X11` and −0.75% in `X12`. A two-depth, six-width run gives −15.6% in `R11` at 10 MHz. Errors vary with frequency and subdivision. AC resistance remains unconverged across these runs. The regularised near-field integral and the shared nodes within a branch still limit accuracy.

Follow-up resource measurements on the same host are single runs. RSS for Node includes all active worker threads.

| Workload | Native s | Native RSS (MiB) | Node s | Node RSS (MiB) |
|---|---:|---:|---:|---:|
| Open air plates, 96,100 cells | 1.30 | 45 | 2.29 | 121 |
| Open air plates, 375,100 cells | 7.96 | 159 | 13.33 | 219 |
| Conductive EQS, four frequencies, one worker | 4.48 | 355 | 16.06 | 513 |
| Conductive EQS, four frequencies, two workers | 2.46 | 702 | 8.60 | 982 |

The follow-up `kisi.mjs` measures 3,008,317 bytes, up 23,441 bytes from the real Cholesky build and up 164,329 bytes relative to the build before the parasitics CLI. The standard reference test and ngspice readback use serial execution by default. Pass `--workers 2` to `validate_references.py` to also run its MQS sweeps with two requested workers.

## Local electric refinement and inductance volume integration

The open solver can refine the base 0.25 mm raster around copper edges with `--refine-xy 2`. The algorithm subdivides the two tensor-grid intervals adjoining each resolved edge, re-evaluates copper occupancy in partially covered cells from the original polygon union, and reduces vertical spacing near the board. The base raster still defines conductor connectivity and barrel footprints. For ES, `--check-convergence` returns the signed change of each Maxwell entry relative to the preceding level. This change tracks sensitivity to refinement. The independent FastCap comparison also includes the remaining modelling and boundary errors.

```sh
python3 validation/parasitics/validate_references.py target/release/kisi --refine-xy 2
```

| Open ES at 12 mm air padding | Plate cells | Plate mutual C (pF) | Guard cells | Fixed-guard mutual C (fF) | Floating-guard mutual C (fF) |
|---|---:|---:|---:|---:|---:|
| Base 0.25 mm | 31,768 | 0.762612 | 31,768 | 4.310 | 7.580 |
| Local level 1 | 44,100 | 0.776528 | 52,500 | 4.584 | 8.364 |
| Local level 2 | 77,500 | 0.785843 | 114,700 | 4.703 | 8.761 |
| Local level 3 | 191,664 | 0.790221 | 354,288 | 4.727 | 8.901 |
| Uniform XY at 0.0625 mm | 375,100 | 0.786638 | 375,100 | 4.773 | 8.889 |
| Fine FastCap | | 0.798517 | | 5.035 | 9.425 |

For MS, MQS and SPICE export, `--volume-inductance` integrates the longitudinal Neumann kernel analytically over nearby parallel branches. It uses quadrature over the difference distributions of the transverse rectangular cross sections, including self terms. Distant channel pairs use unsoftened centreline quadrature. A via is represented by a square cross section of the same plated area for this integral. The original softened line kernel remains the default. The branch endpoints and current continuity are shared by both kernels.

The `buck_loop.kicad_pcb` coupon contains a 2 mm forward strip, a wider bottom return strip and two plated through connections. The two ports both follow the current around the external loop, so the scalar loop impedance is the sum of all four matrix entries. [The FastHenry generator](generate_references.py) represents the same strip lengths and layer separation with solid square via bars of the same conducting area. The reference samples the loop at 1 kHz to 100 MHz. `11x7` and `7x3` denote the strip cross-section subdivisions used by FastHenry. The reference approximates the pad transitions as strip and bar junctions. At 1 kHz the DC-equivalent loop resistance is 3.734 mΩ in FastHenry and 3.906 mΩ in Kisi. The resistance reference changes by 33% at 100 MHz between the two FastHenry meshes, so the highest-frequency values are convergence diagnostics.

| Case at 10 MHz | `R` error vs 11×7 FastHenry | `L` error vs 11×7 FastHenry |
|---|---:|---:|
| Straight strips, 2 depth × 6 width, softened kernel (`R11`, `X11/ω`) | −15.6% | +1.5% |
| Straight strips, same subdivisions, volume kernel (`R11`, `X11/ω`) | −7.7% | +0.2% |
| Buck loop, 3 depth × 2 width, softened kernel | −22.9% | +0.3% |
| Buck loop, same subdivisions, volume kernel | −18.8% | +3.8% |
| Buck loop, 2 depth × 4 width, volume kernel | −10.9% | +2.5% |

The volume option improves the straight-strip and loop resistance comparisons at 10 MHz. Loop inductance and higher-frequency resistance still depend on the port transitions and the width and thickness discretisation. The dense MQS solve remains limited to 650 filaments.

| Guard extraction | Native s | Native RSS (MiB) | Node s | Node RSS (MiB) |
|---|---:|---:|---:|---:|
| Local XY level 2 | 2.34 | 53 | 4.71 | 123 |
| Uniform XY at 0.0625 mm | 14.05 | 160 | 24.07 | 220 |

These are single process runs on the benchmark host described above. The Buck sweep with volume integration at six frequencies took 0.14 s and 17 MiB natively, or 0.79 s and 106 MiB in Node. The `kisi.mjs` bundle measures 3,021,157 bytes, 12,840 bytes above the preceding build. Native and Node comparisons agreed for all 188 recorded quantities, and ngspice reproduced the locally refined guard capacitance and the volume-integrated Buck subcircuit.

## Staged MQS diagnostics, compression and TIA sensitivity

```sh
python3 validation/parasitics/mqs_stages.py target/release/kisi --compare-operators
python3 validation/parasitics/tia_sensitivity.py target/release/kisi
```

[The staged FastHenry matrices](references/mqs_stages.json) cover one rectangular strip, the same strip with one then two plated transitions, and the two-port Buck loop. FastHenry uses 11 × 7 cross-section filaments for both its 8- and 16-segment longitudinal discretisations. The bar has the plated barrel's conducting area. In Kisi the ports distribute the injection over the end cells. The 0.25 mm and 0.125 mm runs keep the same transverse channel width on the axial strips. The finer raster also changes the sheet junctions and the contacts that the annulus resolves.

| Staged result | 0.25 mm, centre via | 0.125 mm, centre via | 0.125 mm, distributed via |
|---|---:|---:|---:|
| Straight strip, 10 MHz R vs reference | −11.2% | −11.4% | |
| One transition, 1 kHz R vs reference | +5.6% | +19.4% | +4.0% |
| Two transitions, 1 kHz R vs reference | +9.8% | +33.8% | +7.0% |
| Buck loop, 1 kHz R vs reference | +4.6% | +16.0% | +3.3% |
| Buck loop, 10 MHz R vs reference | −10.9% | −3.8% | −11.3% |

The apparent 10 MHz agreement with a single via contact is coupled to the excess low-frequency resistance. For the fine Buck loop, the 10 MHz increase above 1 kHz is 1.37 mΩ with centre injection and 1.39 mΩ with annular injection, versus 2.19 mΩ in FastHenry. The annular change addresses the low-frequency spreading artefact. The high-frequency increment stays sensitive to the transverse filament resolution. With four width channels, two depth channels and the distributed vias, the same 0.125 mm loop reaches **5.591 mΩ and 1.327 nH at 10 MHz**. The FastHenry result is **5.920 mΩ and 1.349 nH**. Verify loss separately at the upper end of the band. At 100 MHz this setup gives 6.950 mΩ versus 14.33 mΩ.

`--mqs-solver compressed` uses second-order symmetric far blocks and exact near entries. GMRES works in a resistance-scaled current-conserving subspace and checks the residual for the selected operator. Filament, near-pair and far-block counts are in the extraction metadata. Use `--mqs-far-angle 0` to check the iterative solve against exact pair interactions within its memory budget. At 538 filaments, the observed compressed-vs-dense port-scaled error across the sweep is 0.00010%. At 1,276 filaments, the compressed operator reduces 403,270 explicit pair entries to 309,345 near entries and 668 far blocks. The error against exact iterative pair interactions is 0.00054%. The 650-filament dense limit prevents that fine loop from running on the direct path. At 2,540 filaments, changing the far-angle ratio from 0.20 to 0.25 changes the ports by at most 0.00027% and reduces the near-pair count from 1,138,486 to 844,082.

| Six-frequency Buck workload (one run) | Native wall s | Native peak RSS (MiB) | Node wall s | Node peak RSS (MiB) |
|---|---:|---:|---:|---:|
| 538 filaments, dense | 0.31 | 25 | 1.31 | 114 |
| 538 filaments, compressed | 0.24 | 14 | 1.08 | 87 |
| 1,276 filaments, iterative exact pairs | 0.99 | 14 | 2.89 | 103 |
| 1,276 filaments, compressed | 0.94 | 14 | 2.82 | 103 |
| 2,540 filaments, compressed | 3.71 | 23 | 8.83 | 119 |

The solver change reduces memory substantially on the small dense comparison. The hierarchical compression further reduces pair storage on the finer loop, with a small difference in end-to-end memory and time on this case. `--ram-budget-mib` adds a planning allowance for the process and each worker. For the compressed sweep, 380 MiB selects one worker and 640 MiB selects at most two workers. Changing the worker allowance gave identical outputs within each engine for the checked sweep. Across 180 staged resistance and inductance values, the largest relative native/WASM difference was 1.6e-10. ngspice reproduced the exported 1,276-filament model's ports from DC through 10 MHz with a worst port-scaled difference of 0.000029%. The `kisi.mjs` bundle measures 3,044,387 bytes, up 23,230 bytes.

The TIA example uses a two-pole behavioural amplifier, 100 kΩ feedback, 120 fF feedback capacitance and 2 pF input capacitance. It replaces only the drive-to-sense coupling from the grounded-guard coupon. Changing 4.703 fF (Kisi) to 5.035 fF (FastCap) changes the bandwidth by about 0.008% and the phase margin by 0.002°. The 1 MHz aggressor transfer magnitude drops by 6.6% for the Kisi value. In this example the extraction tolerance therefore matters most for feedthrough. The script reports all metrics so other feedback and input assumptions can be checked independently.

## Separate MQS filament nodes

Run the A/B comparison with the same raster, port polarity, volume-integrated coupling and via contact model.
The script creates the straight strip and the two-via Buck coupon at a 0.25 mm pitch. It compares loop resistance
and inductance against the independent FastHenry sweep, sums the branch current magnitudes over the width and
depth of the straight strip at midspan, and can read the fitted Buck subcircuit back with ngspice.

```sh
python3 validation/parasitics/mqs_strands.py target/release/kisi --ngspice /path/to/ngspice --out strands.json
python3 validation/parasitics/mqs_strands.py --fasthenry /path/to/fasthenry \
  --out validation/parasitics/references/mqs_strip_profiles.json
```

[The stored FastHenry profiles](references/mqs_strip_profiles.json) use the built-in current-density dump at
1, 10 and 100 MHz. Fractions are integrated from the box-averaged current magnitudes in the outer third at
both edges of each axis. The file also includes a FastHenry sweep with eight length segments and a uniform
18 × 3 cross section, comparable to the uniform Kisi grid with six width cells per raster cell and three
through the thickness. The fine FastHenry reference has 16 longitudinal segments and graded 11 × 7 cross sections.
For the via coupon its square bars have the same area as the plated annulus. Kisi places separate strands
inside the planar copper and joins the strands locally at a terminal or a barrel contact.

| Configuration | Strip R error at 10 MHz | Strip R error at 100 MHz | Buck loop R error at 10 MHz | Buck loop R error at 100 MHz |
|---|---:|---:|---:|---:|
| Shared, 4 width × 2 depth | −11.2% | −63.3% | −10.9% | −60.9% |
| Separate, same cross section | −11.1% | −63.3% | −11.8% | −57.5% |
| Separate, twice the length resolution | −11.0% | −63.3% | −9.9% | −56.6% |
| Separate, 6 × 2 | −7.2% | −59.3% | −8.0% | −51.5% |
| Separate, 4 × 3 | −9.9% | −37.8% | −10.6% | −34.4% |
| Shared, 6 × 3 | −6.1% | −34.8% | −5.7% | −33.8% |
| Separate, 6 × 3 | −6.0% | −34.8% | −6.7% | −29.5% |
| Separate, 6 × 3, graded at copper surfaces | −5.5% | −28.2% | −6.3% | −22.4% |
| Separate, 9 × 3 | −3.6% | −30.3% | −3.9% | −22.7% |

Width refinement has more effect at 10 MHz and depth refinement has more effect at 100 MHz. At 100 MHz,
Kisi gives 3.315 mΩ for the uniform strip and FastHenry on the comparable uniform grid gives 3.300 mΩ.
The fine graded FastHenry grid gives 5.086 mΩ. The large gap between the uniform and graded results shows
why fine cross-section cells near the copper faces and edges matter. At 100 MHz the outer depth thirds carry
66.7% of the summed current magnitude with two depth channels, 76.0% with three uniform channels and 80.7%
with three graded channels. The fine FastHenry reference gives 82.5%. In the Buck loop, separate nodes reduce
part of the loss error at 100 MHz. With a graded 6 × 3 cross section, the loop inductance error is +2.2% at
10 MHz and +3.0% at 100 MHz. The loop retains an unresolved high-frequency resistance error.

The 6 × 3 uniform Buck export uses an external tolerance of 8%. The six FastHenry samples span 1 kHz to
100 MHz. The five samples through 10 MHz pass, and the 100 MHz sample has a maximum port-scaled resistance
error of 36.6%. This metric includes the individual ports and transfers. The loop resistance in the table
uses the sum of all matrix entries for the specified port orientations. The internal SPICE reduction had
0.00037% worst port-scaled fit error at its check frequencies. ngspice readback had 0.000028% worst
port-scaled error at the tested DC and AC points through 100 MHz.

The six-frequency Buck workload without branch-current output used the following resources in a three-run
median. Native frequency workers share the coupling operator. Each Node worker builds its own operator
and keeps its own WASM memory. The two-worker setting gave little speedup on this small sweep.

| 6 × 3 Buck workload | Native wall s | Native peak RSS (MiB) | Node wall s | Node peak RSS (MiB) |
|---|---:|---:|---:|---:|
| Shared nodes, one worker | 1.22 | 14.0 | 3.47 | 97.4 |
| Separate nodes, one worker | 2.08 | 15.3 | 6.20 | 113.8 |
| Separate nodes, two workers | 1.83 | 15.5 | 6.01 | 186.1 |

Final WASM linear memory in the serial Node runs was 17.9 MiB for shared nodes and 34.4 MiB for separate
nodes. The Node CLI bundle measures 3,071,882 bytes, up 27,495 bytes. The benchmark workloads are
`mqs_strands_shared_fine`, `mqs_strands_cross_section` and `mqs_strands_two_workers`.

## Local MQS refinement and layered BEM comparison

Use the same geometry, port polarities and materials in the CLI and the independent solvers. The stored
reference matrices support routine checks with Python and the built CLI. Pass the original MIT FastCap and
FastHenry2 binaries to regenerate them. `--ngspice` reads back the refined Buck subcircuit.

```sh
python3 validation/parasitics/local_refinement.py target/release/kisi --out local.json
python3 validation/parasitics/local_refinement.py target/release/kisi \
  --fastcap /path/to/fastcap --fasthenry /path/to/fasthenry --write-references
```

[The new reference matrices](references/local_refinement.json) contain annular variants of the one-via and
Buck benchmarks and the open Maxwell matrices for the guard coupons. The straight strip and the earlier
square-bar geometry use the [staged reference matrices](references/mqs_stages.json). The annular deck uses two equal-area radial bands and
16 sectors in each band. Each sector is a straight, equal-area square current channel and FastHenry ties
its mouth to the corresponding ideal strip or port endpoint. Kisi makes the connection to individual
sheet strands near the mouth. The rectangular approximation preserves the barrel area and baseline DC
conductance. The finite sheet mesh and the port/strip junctions still influence the comparison.

`--edge-filaments` spends the existing width channels near exposed copper edges, keeping the filament
count unchanged. The 100 MHz straight strip improved from 3.653 mΩ to 4.762 mΩ, against 5.086 mΩ in
FastHenry. For the Buck loop, the same change gave 13.767 mΩ, up from 11.121 mΩ, against 14.33 mΩ in
the previous square-bar reference. `--via-filaments 2` additionally changes the contact and the local
magnetic coupling. The comparison reports both reference geometries and the separately reduced SPICE fit.

| 100 MHz with edge grading and two radial bands | Kisi R (mΩ) | FastHenry R (mΩ) | Kisi L (nH) | FastHenry L (nH) |
|---|---:|---:|---:|---:|
| One via and strip | 5.366 | 5.541 | 0.907 | 0.896 |
| Buck loop, two vias | 13.722 | 14.328 | 1.307 | 1.282 |

The Buck resistance is 4.2% below the annular reference and its inductance is 2.0% above it. Resolving
the sectors has a clearer influence on the loop inductance than on the remaining loss error in this
comparison. The baseline uses 1,856 filaments and the sector model uses 1,972.

The BEM export uses the electric solver's raster geometry and emits both conductor faces and exposed
interfaces between dielectric materials. The independent solver imposes open space at infinity. The
FR4 coupon is [the same guard geometry over a finite FR4 slab](references/fr4_guard.kicad_pcb). The
reported quantities are the drive-to-sense mutual capacitance with the guard held at zero potential and
with the guard left at zero net charge. The report lists the ES–BEM difference and the change between
successive refinements in fF.

| Guard and refinement level | Kisi fixed guard (fF) | FastCap fixed guard (fF) | Kisi floating guard (fF) | FastCap floating guard (fF) |
|---|---:|---:|---:|---:|
| Air, 0 | 4.310 | 4.958 | 7.580 | 9.209 |
| Air, 2 | 4.703 | 5.035 | 8.761 | 9.428 |
| FR4, 0 | 7.195 | 6.647 | 15.683 | 15.753 |
| FR4, 2 | 7.666 | 7.215 | 18.008 | 17.850 |

At level 2 the signed fixed-guard differences are −0.332 fF in air and +0.450 fF on FR4. From level 1
to level 2 FastCap's FR4 result moves by 0.210 fF with a fixed guard and 0.928 fF with a floating guard.
The FR4 numbers have residual mesh sensitivity. The layered deck includes the finite laminate boundary;
its dimensions and the neighboring conductors can affect these small couplings.
