# Advanced solvers: field views of a segment

Design note for the ROADMAP item "Field views of a selected segment or via", 2D part (the 3D part:
[fdtd-field-view.md](fdtd-field-view.md)). What was decided and
built for showing the field views of the fork [riehlies/js_2d_fields](https://github.com/riehlies/js_2d_fields)
(`FORK.md` there) for a clicked line segment. The prototype before it measured three ways of delivery (a second file, a
copy inside the viewer, a link to a hosted page); its numbers are in the git history
(`git show v0.3.5:docs/research/advanced-solvers.md`).
How it works now, for users: [`docs/reference.md`, "Field views"](../reference.md#field-views).

## Decisions (2026-11-17) and what production made of them

The prototype's open questions, answered by the user, and where each answer went (`feat/advanced-solvers-v2`):

1. **Delivery: variant 1 only**, the second file. Variant 3 (the hosted page) is gone completely – no URL in the
   code, the docs or the pin file, no fallback; variant 2 (`bundle.py --advanced-inline`) and the prototype's
   measuring script are gone too (numbers: git history). The option is part of every `kisi.html`
   (`web/src/field-views.js`, the row in `net-detail.js`, the clicked segment in `interaction.js`); +11.6 kB.
2. *(superseded on 2026-11-19, below)* **The release carries both builds**: `kisi-advanced.html` (full-wave) and `kisi-advanced-lite.html`
   (quasi-static; its tab bar says what it lacks), on the release and on GitHub Pages. "Fields…" opens
   `kisi-advanced.html` next to the viewer, else the lite page; the page announces itself and its build to the viewer
   (`postMessage` as its first script), over http(s) a HEAD request finds it first; neither there: one line with the
   files to download. The release builds the full-wave modules itself (job `fullwave`, cached as in `fullwave-xs`),
   both pages twice (reproducible) with their SHA-256 in `kisi-advanced.build-info.json`; CI builds and checks the
   lite page (`tools/check_advanced.py`), the full one in the release and the `fullwave-xs` workflow.
3. **The KiCad plugin carries `kisi-advanced.html`**: written next to the offline page in `analysis/` (only when
   missing or another version), served by `kisi_server.py` at `/open/kisi-advanced.html` under the host's
   Content-Security-Policy (the page starts its modules from a `blob:` URL, no `eval`).
4. **The fork is not changed automatically**: kisi keeps its changes as patches (`web/advanced/fork-patches/`,
   README there), applied by `tools/fetch_fork.sh` to the pinned commit: the plot API (`forkPlot.setView`, `fit`),
   the hand-over `src/fork/handover.js` (on that API: no Plotly menu event, no deleted axis ranges), the theme.
5. Moving kisi's vendored upstream to b5ea9eb is another agent's work package; the WASM modules are built from
   `third_party/UPSTREAM_REV` and follow it (the build cache's key contains it).
6. **Light theme: yes**, as fork patch 0003 – the page follows kisi's theme (handed over) or the browser's.
7. **Hand-over defaults**: the lane's Nyquist frequency from its profile (1 GHz without one, stated), a pair 1 V
   between the conductors (±0.5 V) or 1 V common mode, a single trace 1 V; kisi's conductivity and roughness preset
   (as the page's RMS roughness, an estimate), the what-if stackup through the geometry and in the title
   (`data/field_views.json`).
8. **No configurable URL.**
9. The 3D part of the ROADMAP item (a via in kisi-fdtd with field output) is a work package of its own;
   `kisi-advanced.html` does not stand in its way.

## Decisions (2026-11-19) and the page as built

What the user decided after `feat/advanced-solvers-v2` and the 3D prototype, and what `feat/advanced-solvers-v3` made of
it ([`docs/reference.md`, "Field views"](../reference.md#field-views) for users):

1. **One page for 2D and 3D.** `kisi-advanced.html` holds the fork's 2D page and kisi's 3D via view
   (`web/advanced/fdtd/`, [fdtd-field-view.md](fdtd-field-view.md)), one click apart: a button *3D via ▸* in the fork's
   tab bar, *2D cross-section / 3D via* at the top of the 3D view; a 2D hand-over shows the 2D page, a 3D one the 3D
   view. Nothing of the 3D view is in `kisi.html` – only the entry points ("Fields…" on a segment and on a via, about
   12 kB with the exporter's binding in JavaScript; the exporter itself, `kisi_via_case`, adds 36 kB gzip to the
   viewer's WebAssembly module). How the page is split later is open.
2. **No lite page in the release or the plugin.** "Fields…" looks for `kisi-advanced.html` only. The bundler's build
   without the full-wave modules stays, as the *quasi-static build* (its tab bar says what it lacks): only GitHub
   Actions can build the full-wave modules (emsdk, OCCT), so CI and local work check the page with it.
3. **kisi's adaptive mesh goes along.** The hand-over carries kisi's tolerance (1 %, energy and parameter), initial
   grid (10 cells per axis), node cap (60 k), one converged pass and the error certificate (`data/field_views.json`
   "adaptive"). The page had a fixed parameter tolerance (5 %) and initial grid (30 cells); kisi's patch 0004 makes both
   settings. Measured (`tools/check_advanced.py`, ThunderScope microstrip 213 µm on F.Cu, quasi-static, 1 GHz): kisi
   50.474 Ω; the page with its own settings 50.59 Ω (+0.23 %), with kisi's 50.47 Ω (−0.01 %, the page's 0.01 Ω
   rounding). The page solves at the hand-over frequency (the lane's Nyquist frequency), kisi at 1 GHz: with the
   causal (Djordjevic–Sarkar) dielectrics the same line is 50.37 Ω at 500 MHz – that difference is the material's
   dispersion, not the mesh. The full-wave solve differs from the quasi-static one by its physics.
4. Still as decided on 2026-11-17: no link-out or hosted URL, no configurable URL; the fork is not changed
   automatically (kisi keeps four patches, `web/advanced/fork-patches/`); light theme; the hand-over's defaults from
   `data/field_views.json`; the release and the KiCad plugin carry `kisi-advanced.html` (served at
   `/open/kisi-advanced.html` by the plugin's host).

5. **The 2D entry works like the 3D one** (after a first review of v3): no row with two dropdowns above the tabs, but a
   "Fields…" per cross-section in the *Impedance* tab (the clicked segment's marked and always listed) and per line
   row in a path table, beside the via buttons; the page opens on the power flow and its own view tabs switch views.

6. **"Fields…" loads, it does not solve** (2026-11-20): the field page opens with the case and its settings in place
   and waits for Solve (2D) or Run (3D); the viewer no longer sends `solve=1` or `run`.

Patch 0002 gained one rule for the quasi-static build: a view the solver does not offer (|H|, J, S, losses) is shown
as |E| after a short wait, instead of an error.
