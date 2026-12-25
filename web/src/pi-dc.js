"use strict";
// ============================================================== supply (DC IR drop)
const PI_PARAMS = { cell: null, plating_um: 25, rho: 1.72e-8, max_cells: 250000 };
const piKey = () => "kisi.pi.v1." + S.name;
// the edits here are stored per board in this browser, with the board's values they were made on (KiCad fields,
// kisi.json, example): when those change later, the card says so and offers them (S.piStale)
// boards with a power tree: only the currents that differ, [{key, was, now}]; without: the rails, {base, setups}
const treeKey = () => "kisi.tree.v3." + S.name;
// loads or sources changed: Z(f), its targets and the PDN per IC are stale
function pdnStale() { S.pdnRes = new Map(); S.pdnIc = new Map(); S.pdnSolved = false; }
function piSave() {
  pdnStale();
  try {
    if (S.piTree) { lsSet(treeKey(), treeEdits()); lsSet("kisi.tree.v2." + S.name, null); }
    else lsSet(piKey(), { base: S.piBase, setups: [...S.piSetups.values()] });
  } catch (e) { /* storage blocked */ }
}
// the tree's loads by part, rail and load point (the n-th of equal ones)
function treeLoadKeys(t) {
  const n = new Map();
  return t.loads.map((l) => { const k = [l.refdes, l.net, l.at || ""].join("|"), i = n.get(k) || 0; n.set(k, i + 1); return k + "|" + i; });
}
const loadVal = (l) => (l.power != null ? { power: l.power } : { current: l.current });
const loadText = (v) => (v.power != null ? fmtSI(v.power, "W", 4) : fmtSI(v.current, "A", 4));
const sameVal = (a, b) => !!a && !!b && loadText(a) === loadText(b);
// what differs from the board's tree; null: nothing
function treeEdits() {
  const base = new Map(treeLoadKeys(S.piDefaults).map((k, i) => [k, S.piDefaults.loads[i]]));
  const out = treeLoadKeys(S.piTree).map((key, i) => ({ key, was: base.has(key) ? loadVal(base.get(key)) : null, now: loadVal(S.piTree.loads[i]) })).filter((e) => !sameVal(e.was, e.now));
  return out.length ? out : null;
}
// the stored edits on a copy of the board's tree; S.piStale: the edited values that the board changed since
function treeWithEdits(base) {
  const t = JSON.parse(JSON.stringify(base)), keys = treeLoadKeys(t);
  let saved = lsGet(treeKey());
  if (!saved) { // up to v0.3.4 the whole tree was stored: its edited currents
    const old = lsGet("kisi.tree.v2." + S.name);
    if (old && Array.isArray(old.loads)) saved = treeLoadKeys(old).map((key, i) => ({ key, was: null, now: loadVal(old.loads[i]), user: old.loads[i].basis === "user" })).filter((e) => e.user);
  }
  for (const e of Array.isArray(saved) ? saved : []) {
    const i = keys.indexOf(e.key), [ref, net] = e.key.split("|"), what = `${ref} on ${netName(net)}`;
    if (i < 0) { S.piStale.push(`${what}: no longer a load of the board (your ${loadText(e.now)} is not used)`); continue; }
    const l = t.loads[i], was = loadVal(l);
    if (sameVal(was, e.now)) continue;
    if (!sameVal(was, e.was)) S.piStale.push(`${what}: ${e.was ? loadText(e.was) + " → " : ""}${loadText(was)} on the board, your ${loadText(e.now)} is used`);
    delete l.power;
    Object.assign(l, e.now, { basis: "user" });
  }
  return t;
}
// the note about S.piStale, with the choice between the board's values and the edits
const piStaleHtml = () => !S.piStale.length ? "" : `<div class="warn">Your edits in this browser and the board's PI data differ. ${S.piStale.map(esc).join("; ")}. <button class="btn small" data-stale="board">Use the board's values</button> <button class="btn small" data-stale="mine">Keep my edits</button></div>`;
function wirePiStale(box) {
  box.querySelectorAll("[data-stale]").forEach((b) => b.onclick = () => {
    if (b.dataset.stale === "mine") { S.piStale = []; piSave(); renderPi(); return; }
    piDropEdits();
  });
}
function piDropEdits() {
  for (const k of [treeKey(), "kisi.tree.v2." + S.name, piKey()]) lsSet(k, null);
  const m = S.piMode;
  initPi(S.piDefaults);
  if (S.piTree) setPiMode(m);
}

// power tree: solve the chain, derive the IR-drop setups of every rail
function computeTree() {
  try {
    S.treeRes = S.engine.piTree(S.piTree);
    S.piSetups = new Map(S.treeRes.setups.map((r) => [r.net, r]));
    S.piWarn = S.piFieldWarn.concat(S.treeRes.warnings || []);
  } catch (e) {
    S.treeRes = null; S.piSetups = new Map(); S.piWarn = S.piFieldWarn.concat("Power tree: " + e.message);
  }
  computeLosses(); // power flow of the tree (copper losses join after step 2)
}

// ground return of all parts (needs the power tree), then losses and power flow
function solveGround() {
  for (const n of S.piGround.keys()) S.piRes.delete(n);
  S.piGround = new Map(); S.groundWarn = [];
  if (!S.piTree) return;
  try {
    const g = S.engine.piGround();
    S.groundWarn = g.warnings || [];
    for (const s of g.setups) {
      S.piGround.set(s.net, s);
      try { S.piRes.set(s.net, S.engine.piSolve(s, PI_PARAMS)); } catch (e) { S.piRes.set(s.net, { error: e.message }); }
    }
  } catch (e) { S.groundWarn = ["Ground return: " + e.message]; }
}
// The engine keeps the rails' DC results for the losses and the temperature (kisi_pi_losses,
// kisi_pi_thermal, kisi_pi_thermal_rail); the viewer keeps its own copy per board. Loading a board clears the
// engine's, so after a switch to another board and back they are missing there: the solved rails the engine
// does not hold (all of them if it holds others), to be solved into it again – the same inputs, the same result.
function piEngineMissing() {
  const want = [...S.piRes].filter(([, r]) => r.res).map(([n]) => n);
  let held;
  try { held = new Set(S.engine.piStored().rails); } catch (e) { held = new Set(); }
  if ([...held].some((n) => !want.includes(n))) { try { S.engine.piClear(); } catch (e) { /* nothing stored */ } held = new Set(); }
  return want.filter((n) => !held.has(n)).map(piSetupOf).filter(Boolean);
}
const piEnginePut = (setup) => { try { S.engine.piSolve(setup, PI_PARAMS); } catch (e) { /* its error is in S.piRes already */ } };
function computeLosses() {
  if (S.piSolved) for (const s of piEngineMissing()) piEnginePut(s);
  try { S.loss = S.engine.piLosses(null); } catch (e) { S.loss = { error: e.message }; }
  // supply path of every load (regulator → copper → pass elements → pins) over the solved rails
  try { S.piPaths = S.piTree ? S.engine.piPaths() : null; } catch (e) { S.piPaths = null; }
  S.lossImg = null;
  thermReset(); // the temperature follows from the losses
}
const piSetupOf = (net) => S.piSetups.get(net) || (S.piGround && S.piGround.get(net));
// a load's supply path (kisi_core::chain::LoadPath) and its parts as text, for titles
const piPathOf = (refdes, net) => S.piPaths && S.piPaths.loads.find((l) => l.refdes === refdes && l.net === net);
function piPathText(p) {
  if (!p || p.v_pins == null) return "";
  const parts = p.parts.map((x) => `${x.kind === "pass" ? x.name + " I·R" : netName(x.name) + " copper"} ${x.drop_v != null ? fmtSI(x.drop_v, "V") : "?"}`);
  return `${p.source || "source"} ${fmtSI(p.v_source, "V", 4)} − ${parts.join(" − ")} = ${fmtSI(p.v_pins, "V", 5)} at the pins (drop ${fmtSI(p.drop_v, "V")}; without the ground return)`;
}

function initPi(defaults) {
  S.piRes = new Map(); S.piSetups = new Map(); S.piImg = null; S.piWarn = []; S.piDefaults = defaults;
  S.piGround = new Map(); S.groundWarn = []; S.loss = null; S.lossImg = null; S.lossPlane = "total";
  S.piFieldWarn = []; S.piStale = []; // what the PI fields' reading says; edits over changed board data
  S.therm = null; S.thermImg = null; S.thermLayer = 0;
  try { S.engine.piClear(); } catch (e) { /* nothing stored */ }
  S.piTree = null; S.treeRes = null; $("pi-balance").scrollTop = 0;
  if (S.piIso == null) S.piIso = !!lsGet("kisi.pi.iso"); // isolines of the voltage drop (legend switch)
  if (S.piArrows == null) S.piArrows = !!lsGet("kisi.pi.arrows"); // current direction (legend switch)
  S.piSolved = false; // IR drop runs on request (button), it is the slowest part of loading
  S.piMode = "b"; // the power tree is the first view; drop / density after step 2
  pdnStale(); // Z(f) per rail, on request
  try { S.piNets = S.engine.piNets(); } catch (e) { S.piNets = []; }
  // regulator chain from PI_REG fields in the board wins over the example tree
  let tf = null;
  try { tf = S.engine.piTreeFields(); } catch (e) { tf = null; }
  if (tf && tf.spec && tf.spec.elements.length) { defaults = tf.spec; S.piDefaults = defaults; }
  if (defaults && !Array.isArray(defaults) && defaults.elements) {
    S.piFieldWarn = (tf && tf.warnings) || [];
    S.piTree = treeWithEdits(defaults);
    computeTree();
    $("pi-timing").textContent = "";
    S.piRail = [...S.piSetups.keys()][0] || null; S.piLayer = -1;
    renderPi();
    return;
  }
  let fromFields = { rails: [], warnings: [] };
  try { fromFields = S.engine.piFields(); } catch (e) { /* no fields */ }
  S.piWarn = S.piFieldWarn = fromFields.warnings || [];
  for (const r of defaults || []) S.piSetups.set(r.net, r);
  for (const r of fromFields.rails) S.piSetups.set(r.net, r); // fields win over examples
  const saved = lsGet(piKey());
  S.piBase = JSON.stringify([...S.piSetups.values()]);
  if (saved && saved.base !== S.piBase && S.piSetups.size) S.piStale.push("The board changed since; your stored rails, sources and loads are used");
  // (up to v0.3.4 a plain list, without the board's values)
  if (saved) S.piSetups = new Map((saved.setups || saved).map((r) => [r.net, r]));
  $("pi-timing").textContent = "";
  S.piRail = [...S.piSetups.keys()][0] || (S.piNets.find((n) => !n.ground) || {}).name || null;
  S.piLayer = -1;
  renderPi();
}

// Z(f) of all rails with a source (step 3)
// inline progress of a power step (bar and "i of n rails" below its Compute button)
const frame = () => new Promise((res) => requestAnimationFrame(() => setTimeout(res, 0)));
function stepProgress(key, i, n) {
  const run = i != null;
  $(key + "-barbox").hidden = !run; $(key + "-prog").hidden = !run;
  S[key + "Running"] = run;
  $(key + "-run").disabled = run;
  if (run) {
    $(key + "-bar").style.width = Math.round(100 * i / n) + "%";
    // temperature: the board first, then every rail again at its temperature
    $(key + "-prog").textContent = key === "therm" ? (i === 0 ? "board temperature" : `IR drop at temperature: ${i} of ${n - 1} rails`) : `${i} of ${n} rails`;
  }
}

async function solveAllPdn() {
  const rails = [...S.piSetups.values()].filter((r) => r.sources.length);
  const t0 = performance.now();
  S.pdnRes = new Map(); S.pdnIc = new Map();
  for (let i = 0; i < rails.length; i++) {
    stepProgress("pdn", i, rails.length);
    await frame();
    try { S.pdnRes.set(rails[i].net, S.engine.pdn({ setup: rails[i], params: {} })); } catch (e) { S.pdnRes.set(rails[i].net, { error: e.message }); }
  }
  stepProgress("pdn", null);
  S.pdnSolved = true; S.pdnMs = Math.round(performance.now() - t0);
  if (S.piRail && S.pdnRes.has(S.piRail) && S.piTab !== "iso") S.piTab = "z";
  renderPi();
}
$("pdn-run").onclick = () => solveAllPdn();

// IR drop of all configured rails (step 2)
async function solveAllRails() {
  const rails = [...S.piSetups.values()];
  const t0 = performance.now(), n = rails.length + (S.piTree ? 1 : 0);
  try { S.engine.piClear(); } catch (e) { /* nothing stored */ }
  for (let i = 0; i < rails.length; i++) {
    stepProgress("pi", i, n);
    await frame();
    try { solvePiRail(rails[i].net, false, true, false); } catch (e) { stepProgress("pi", null); S.piWarn = S.piFieldWarn.concat(e.message); renderPi(); return; }
  }
  if (S.piTree) { stepProgress("pi", rails.length, n); await frame(); solveGround(); }
  computeLosses();
  stepProgress("pi", null);
  S.piSolved = true; S.piMs = Math.round(performance.now() - t0);
  $("pi-timing").textContent = "";
  let best = null;
  for (const [net, r] of S.piRes) if (r.res && !r.res.ground && (!best || (r.res.max_drop_mv || 0) > (S.piRes.get(best).res.max_drop_mv || 0))) best = net;
  if (best) S.piRail = best;
  S.piLayer = -1; S.piImg = null; S.piMode = "v"; // show the result
  if (S.tab === "pi") fitRail();
  renderPi();
}

function solvePiRail(net, redraw = true, force = false, losses = true) {
  if (!force && !S.piSolved) { if (redraw) renderPi(); return; } // before step 2: only re-render
  const setup = S.piSetups.get(net);
  S.piImg = null;
  if (!setup || !setup.sources.length || !setup.loads.some((l) => l.current)) { S.piRes.delete(net); if (redraw) renderPi(); return; }
  try {
    const r = S.engine.piSolve(setup, PI_PARAMS);
    S.piRes.set(net, r);
  } catch (e) {
    S.piRes.set(net, { error: e.message });
  }
  if (losses) computeLosses();
  if (redraw) renderPi();
}

function piRailInfo(net) { return S.piNets.find((n) => n.name === net); }
function piSetup(net) {
  if (!S.piSetups.has(net)) {
    const info = piRailInfo(net);
    S.piSetups.set(net, { net, voltage: info && info.voltage != null ? info.voltage : 0, sources: [], loads: [] });
  }
  return S.piSetups.get(net);
}

function renderPi() {
  for (const k of ["v", "j", "l", "t", "b"]) $("pim-" + k).setAttribute("aria-pressed", String(k === S.piMode));
  for (const k of ["v", "j", "l"]) { $("pim-" + k).disabled = !S.piSolved; $("pim-" + k).title = S.piSolved ? "" : "after “Compute” in step 2"; }
  $("pim-t").disabled = !thermOk(); $("pim-t").title = thermOk() ? "estimate" : "after “Compute” in step 3";
  renderPiSide();
  renderSupplyCard();
  const bal = S.tab === "pi" && S.piMode === "b";
  $("pi-balance").hidden = !bal;
  $("legend").hidden = bal; $("layers").hidden = bal;
  if (S.tab !== "pi") return;
  if (bal) { $("pi-detail").hidden = true; renderBalance(); return; }
  if (S.piMode === "l") { renderLossDetail(); renderLayerChips(); renderLegend(); draw(); return; }
  if (S.piMode === "t") { renderThermDetail(); renderLayerChips(); renderLegend(); draw(); return; }
  renderPiDetail();
  renderLayerChips();
  renderLegend();
  draw();
}

function renderPiSide() {
  // KPIs
  let worst = null, maxJ = 0, n = 0;
  for (const [net, r] of S.piRes) {
    if (!r.res) continue;
    n++;
    if (r.res.ground) continue;
    const d = r.res.max_drop_mv;
    if (d != null && (!worst || d > worst.d)) worst = { d, net, pct: d / 10 / Math.abs(r.res.voltage) };
    maxJ = Math.max(maxJ, r.res.max_j);
  }
  const tile = (v, u) => { const [a, b] = siParts(v, u); return `${a}<small> ${b}</small>`; };
  $("pk-drop").innerHTML = worst ? tile(worst.d * 1e-3, "V") : "–";
  const nReady = [...S.piSetups.values()].filter((r) => r.sources.length && r.loads.some((l) => l.current)).length;
  $("pi-run").textContent = S.piSolved ? "Recompute" : "Compute";
  $("pi-run").disabled = !nReady || !!S.piRunning;
  $("ps2").classList.toggle("done", !!S.piSolved);
  renderThermStep();
  $("pi-step").textContent = S.piSolved
    ? `Done in ${S.piMs} ms for ${n} rail${n === 1 ? "" : "s"}. Voltage and current density per layer, drop at every load.` + (worst ? ` Largest drop: ${fmtSI(worst.d * 1e-3, "V")} on ${netLabel(worst.net)}.` : "")
    : nReady ? `DC voltage drop on the copper of ${nReady} rail${nReady === 1 ? "" : "s"}: zones, tracks and vias between sources and loads; a few seconds.`
    : "No rail has both a source and a load yet.";
  const nZ = [...S.piSetups.values()].filter((r) => r.sources.length).length;
  $("pdn-run").textContent = S.pdnSolved ? "Recompute" : "Compute";
  $("pdn-run").disabled = !nZ || !!S.pdnRunning;
  $("ps3").classList.toggle("done", !!S.pdnSolved);
  if (S.pdnSolved) {
    // by the model per IC where a rail's view has computed it, else by its lumped curve
    const ic = (net) => { const r = pdnIcOf(net); return r && !r.error && r.ports.length ? r : null; };
    const st = new Map([...S.pdnRes].filter(([, r]) => r).map(([net, r]) => {
      const m = ic(net), has = m ? m.ports.some((p) => p.target != null) : r.target_ohm != null, up = m ? m.ports.some((p) => p.above.length) : r.above_target && r.above_target.length > 0;
      return [net, r.error && !m ? "failed" : !has ? "none" : up ? "over" : "below"];
    }));
    const of = (k) => [...st].filter(([, v]) => v === k).map(([net]) => netName(net)), nIc = [...st.keys()].filter(ic).length;
    const names = (l) => l.slice(0, 5).join(", ") + (l.length > 5 ? ` and ${l.length - 5} more` : "");
    const failed = of("failed"), none = of("none"), over = of("over"), below = of("below").length;
    $("pdn-step").textContent = `Done in ${S.pdnMs} ms for ${S.pdnRes.size} rail${S.pdnRes.size === 1 ? "" : "s"}: ` + [
      over.length && `${over.length} above the target impedance (${names(over)})`, below && `${below} below`,
      none.length && `${none.length} without a target (no load current or voltage: ${names(none)})`, failed.length && `${failed.length} failed (${names(failed)})`,
    ].filter(Boolean).join(", ") + (!nIc ? " – by the lumped curve of each rail (one source, all capacitors together). Select a rail for its curve and the model per IC, which then counts."
      : nIc < st.size ? `. ${nIc} by the model per IC, the others by the lumped curve; select a rail for its model.` : ". By the model per IC.");
  } else {
    $("pdn-step").textContent = nZ ? `Impedance of ${nZ} rail${nZ === 1 ? "" : "s"} over frequency: regulator, plane capacitance and decoupling capacitors (ESR/ESL estimated by package), plus a plane model from 1 MHz.`
      : "No rail has a source yet.";
  }
  $("pk-rails").textContent = n;
  $("pk-j").innerHTML = n ? tile(maxJ, "A/mm²") : "–";
  const origins = {};
  for (const r of S.piSetups.values()) for (const l of r.loads) origins[l.origin || "user"] = (origins[l.origin || "user"] || 0) + 1;
  const o = Object.entries(origins).map(([k, v]) => `${v}× ${k === "example" ? "example value (assumption)" : k === "field" ? "KiCad field" : k}`).join(", ");
  if (S.treeRes) {
    const t = S.treeRes, cu = piCopperLoss();
    $("pi-origin").textContent = `Power tree ${t.name}: ${t.rails.length} rails, input ${fmtSI(t.p_input + cu, "W")}, of which ${fmtSI(t.p_losses + cu, "W")} losses${S.piSolved ? "" : " (copper losses after step 2)"}. Details in the “Power tree” view.`;
  } else $("pi-origin").textContent = S.piSetups.size
    ? `${S.piSetups.size} rail${S.piSetups.size === 1 ? "" : "s"} configured. Loads: ${o || "none"}. Each rail needs a source and a load.`
    : "No loads defined. Set PI_LOAD/PI_SOURCE (or PI_REG) fields in KiCad, add them to the board's .kisi.json or enter them in the rail editor.";
  $("pi-warn").innerHTML = S.piWarn.concat(S.groundWarn || [], S.piSolved && S.piPaths ? S.piPaths.warnings : []).map((w) => `<span class="err">${esc(w)}</span>`).join("<br>") + piStaleHtml();
  wirePiStale($("pi-warn"));
  // rails list
  const rank = (r) => (S.piRes.get(r.name) && S.piRes.get(r.name).res ? 0 : S.piSetups.has(r.name) ? 1 : r.ground ? 3 : 2);
  const known = new Set(S.piNets.map((r) => r.name));
  const extra = [...S.piSetups.keys()].filter((n) => !known.has(n)).map((n) => ({ name: n, voltage: S.piSetups.get(n).voltage, ground: false, components: [] }));
  const rails = S.piNets.concat(extra).sort((a, b) => rank(a) - rank(b));
  $("rail-count").textContent = `${rails.filter((r) => !r.ground).length} rails`;
  $("rails").innerHTML = rails.map((r) => {
    const res = S.piRes.get(r.name), st = S.piSetups.get(r.name);
    let status;
    if (r.ground && res && res.res) status = `return ${fmtSI(-res.res.total_load, "A")} · offset ${fmtSI(res.res.max_drop_mv * 1e-3, "V")} · ${fmtSI(res.res.power_loss_w, "W")}`;
    else if (r.ground && res && res.error) status = "ground return: " + res.error;
    else if (r.ground) status = S.piTree ? "ground return after step 2" : "ground";
    else if (res && res.error) status = "error: " + res.error;
    else if (res && res.res) status = `drop ${fmtSI(res.res.max_drop_mv * 1e-3, "V")} · ${fmtSI(res.res.total_load, "A")}`;
    else if (st && st.loads.length && !st.sources.length) status = "source missing";
    else if (st && st.loads.length && !S.piSolved) status = `${fmtSI(st.loads.reduce((a, l) => a + (l.current || 0), 0), "A")} · drop not computed yet`;
    else status = "no load";
    const v = st && st.voltage ? st.voltage : r.voltage;
    if (r.ground) return `<button class="rail" data-net="${esc(r.name)}" aria-current="${r.name === S.piRail}">
      <span class="rn">${esc(netLabel(r.name))}</span><span class="rv">0 V</span><span class="rs">${esc(status)}</span></button>`;
    return `<button class="rail" data-net="${esc(r.name)}" aria-current="${r.name === S.piRail}">
      <span class="rn">${esc(netLabel(r.name))}</span><span class="rv">${v != null && v !== 0 ? fmtSI(v, "V") : "? V"}</span>
      <span class="rs">${esc(status)}</span></button>`;
  }).join("");
  $("rails").querySelectorAll(".rail").forEach((b) => b.onclick = () => { S.piRail = b.dataset.net; S.piLayer = -1; S.piImg = null; fitRail(); renderPi(); renderRailEditor(); });
  renderRailEditor();
}

function renderRailEditor() {
  const net = S.piRail, box = $("rail-edit");
  $("rail-name").textContent = net ? netLabel(net) : "";
  if (!net) { box.innerHTML = `<p class="note">Select a rail in the list.</p>`; return; }
  const gs = S.piGround && S.piGround.get(net);
  if (gs) {
    const rows = gs.loads.slice().sort((a, b) => Math.abs(b.current) - Math.abs(a.current));
    box.innerHTML = `<div class="rail-edit">
      <p class="note">Ground return: every part returns the current it draws from the supply rails minus what it feeds into them (a buck converter takes current from ground). Reference 0 V: ${esc(gs.sources.map((x) => x.refdes).join(", "))} (supply input).</p>
      <div class="re-list"><span>Return currents (+ into ground)</span>${rows.map((l) => `<div class="re-load"><span>${esc(l.refdes)}</span><span class="mono">${fmtSI(-l.current, "A")}</span><span></span></div>`).join("")}</div></div>`;
    return;
  }
  if (S.piTree) {
    const st = S.piSetups.get(net);
    const rf = S.treeRes && S.treeRes.rails.find((r) => r.net === net);
    box.innerHTML = `<div class="rail-edit">
      <p class="note">Sources and loads come from the power tree. Change currents in the <button class="btn small" id="re-tobal">power tree</button>.</p>
      ${rf ? `<div class="re-row"><span>Voltage</span><span class="mono">${fmtSI(rf.voltage, "V")} · ${fmtSI(rf.i_total, "A")}</span></div>` : ""}
      ${st ? `<div class="re-row"><span>Source</span><span class="mono">${esc(st.sources.map((x) => x.refdes).join(", "))}${rf && rf.fed_by ? " (" + esc((rf.feeds || [rf.fed_by]).join(" + ")) + ")" : ""}</span></div>
      <div class="re-list"><span>Loads on the net</span>${st.loads.map((l) => `<div class="re-load"><span>${esc(l.refdes)} <span class="o">${esc(l.origin)}</span></span><span class="mono">${fmtSI(l.current, "A")}</span><span></span></div>`).join("")}</div>` : `<p class="note">No element feeds this rail.</p>`}
    </div>`;
    const b = $("re-tobal"); if (b) b.onclick = () => setPiMode("b");
    return;
  }
  const info = piRailInfo(net), st = piSetup(net);
  const comps = (info ? info.components : []).slice().sort((a, b) => a.localeCompare(b, "en", { numeric: true }));
  const srcSet = new Set(st.sources.map((x) => x.refdes)), loadSet = new Set(st.loads.map((x) => x.refdes));
  const opt = (list) => list.map((c) => `<option value="${esc(c)}">${esc(c)}</option>`).join("");
  box.innerHTML = `<div class="rail-edit">
    <div class="re-row"><label for="re-v">Nominal voltage</label><input id="re-v" type="number" step="0.01" value="${st.voltage || ""}" placeholder="V"></div>
    <div class="re-row"><span>Sources</span><div class="chips">${st.sources.map((x, i) => `<span class="chip">${esc(x.refdes)}<button class="xbtn" data-rs="${i}" aria-label="Remove source ${esc(x.refdes)}">×</button></span>`).join("")}
      <select id="re-addsrc" aria-label="Add source"><option value="">+ source</option>${opt(comps.filter((c) => !srcSet.has(c)))}</select></div></div>
    <div class="re-list"><span>Loads (current)</span>
      ${st.loads.map((l, i) => `<div class="re-load"><span>${esc(l.refdes)} <span class="o">${esc(l.origin === "example" ? "assumption" : l.origin || "")}</span></span>
        <input type="text" inputmode="decimal" class="si-in" value="${esc(fmtSI(l.current, "A", 4))}" data-li="${i}" title="Current, e.g. 12 mA, 12m, 0.012 or 1.2e-5 (A)" aria-label="Current ${esc(l.refdes)}"><button class="xbtn" data-rl="${i}" aria-label="Remove load ${esc(l.refdes)}">×</button></div>`).join("")}
      <select id="re-addload" aria-label="Add load"><option value="">+ load</option>${opt(comps.filter((c) => !loadSet.has(c)))}</select>
    </div>
    <div class="re-actions"><button class="btn small primary" id="re-all">Recompute all rails</button><button class="btn small" id="re-reset">Reset inputs</button></div>
    <details><summary>As KiCad fields</summary><pre class="fields" id="re-fields">${esc(fieldsText())}</pre><button class="btn small" id="re-copy">Copy</button></details>
  </div>`;
  const changed = () => { piSave(); solvePiRail(net); };
  $("re-v").onchange = (e) => { st.voltage = parseFloat(e.target.value) || 0; changed(); };
  $("re-addsrc").onchange = (e) => { if (e.target.value) { st.sources.push({ refdes: e.target.value, pads: [] }); changed(); } };
  $("re-addload").onchange = (e) => { if (e.target.value) { st.loads.push({ refdes: e.target.value, current: 0.1, pads: [], origin: "user" }); changed(); } };
  box.querySelectorAll("[data-rs]").forEach((b) => b.onclick = () => { st.sources.splice(+b.dataset.rs, 1); changed(); });
  box.querySelectorAll("[data-rl]").forEach((b) => b.onclick = () => { st.loads.splice(+b.dataset.rl, 1); changed(); });
  box.querySelectorAll("[data-li]").forEach((inp) => inp.onchange = () => {
    const v = parseSI(inp.value, "A"); // "12 mA", "12m", "0.012", "1.2e-5" (a plain number is A)
    if (!(v >= 0)) { inp.setAttribute("aria-invalid", "true"); return; }
    const l = st.loads[+inp.dataset.li]; l.current = v; l.origin = "user"; changed();
  });
  $("re-all").onclick = () => solveAllRails();
  $("re-reset").onclick = piDropEdits;
  $("re-copy").onclick = (e) => {
    const t = $("re-fields").textContent;
    navigator.clipboard.writeText(t).then(() => { e.target.textContent = "Copied"; }).catch(() => {
      const r = document.createRange(); r.selectNodeContents($("re-fields")); const sel = getSelection(); sel.removeAllRanges(); sel.addRange(r);
    });
  };
}

// current configuration as KiCad field values, per component
function fieldsText() {
  const by = new Map();
  const add = (ref, key, val) => { if (!by.has(ref)) by.set(ref, { PI_LOAD: [], PI_SOURCE: [] }); by.get(ref)[key].push(val); };
  for (const r of S.piSetups.values()) {
    for (const s of r.sources) add(s.refdes, "PI_SOURCE", `${fieldNet(r.net)}=${r.voltage}V`);
    for (const l of r.loads) if (l.current) add(l.refdes, "PI_LOAD", `${fieldNet(r.net)}=${fieldSI(l.current, "A")}`);
  }
  const lines = [];
  for (const [ref, f] of [...by.entries()].sort((a, b) => a[0].localeCompare(b[0], "en", { numeric: true }))) {
    if (f.PI_SOURCE.length) lines.push(`${ref}  PI_SOURCE = ${f.PI_SOURCE.join(", ")}`);
    if (f.PI_LOAD.length) lines.push(`${ref}  PI_LOAD = ${f.PI_LOAD.join(", ")}`);
  }
  return lines.join("\n") || "No sources or loads yet.";
}

function fitRail() {
  const r = piCurrent();
  if (!r) return;
  const g = r.res.layers[0], c = r.res.cell;
  fitView([g.x0, g.y0, g.x0 + g.nx * c, g.y0 + g.ny * c]);
}
function piCurrent() { const r = S.piRes.get(S.piRail); return r && r.res ? r : null; }
function piLayerIdx(r) {
  const ls = r.res.layers;
  if (S.piLayer >= 0) { const i = ls.findIndex((g) => g.layer === S.piLayer); if (i >= 0) return i; }
  // default: layer with most copper cells
  let best = 0, bestN = -1;
  ls.forEach((g, i) => { let c = 0; for (let k = g.offset; k < g.offset + g.nx * g.ny; k++) if (!isNaN(r.v[k])) c++; if (c > bestN) { bestN = c; best = i; } });
  S.piLayer = ls[best].layer;
  return best;
}
function piScale(r) {
  if (S.piMode === "v" && r.res.ground) {
    let mx = 0;
    for (let k = 0; k < r.v.length; k++) { const a = Math.abs(r.v[k]); if (a > mx) mx = a; }
    return { max: Math.max(mx * 1e3, 0.001), unit: "mV", val: (k) => Math.abs(r.v[k]) * 1e3 };
  }
  if (S.piMode === "v") {
    const v0 = Math.abs(r.res.voltage);
    let mn = Infinity;
    for (let k = 0; k < r.v.length; k++) { const a = Math.abs(r.v[k]); if (a < mn) mn = a; }
    return { max: Math.max((v0 - mn) * 1e3, 0.01), unit: "mV", val: (k) => (v0 - Math.abs(r.v[k])) * 1e3 };
  }
  let n = 0;
  for (let k = 0; k < r.j.length; k++) if (r.j[k] === r.j[k]) n++;
  const js = new Float32Array(n); // a typed array sorts numerically and fast
  n = 0;
  for (let k = 0; k < r.j.length; k++) if (r.j[k] === r.j[k]) js[n++] = r.j[k];
  js.sort();
  const p99 = js.length ? js[Math.floor(js.length * 0.99)] : 1;
  return { max: Math.max(p99, 1e-3), unit: "A/mm²", val: (k) => r.j[k] };
}
// the map of the shown layer (pi-map.js: values extended beyond the copper, interpolated, then coloured)
function piImage(r, li) {
  const key = `${S.piRail}|${li}|${S.piMode}`;
  if (S.piImg && S.piImg.key === key) return S.piImg;
  const g = r.res.layers[li], sc = piScale(r), per = g.nx * g.ny, val = new Float32Array(per);
  for (let k = 0; k < per; k++) val[k] = r.v[g.offset + k] === r.v[g.offset + k] ? sc.val(g.offset + k) : NaN;
  const map = mapImage(val, g.nx, g.ny, { x0: g.x0, y0: g.y0, cell: r.res.cell, lo: 0, hi: sc.max });
  S.piImg = { key, g, scale: sc, map, strokes: null, iso: null };
  return S.piImg;
}
// the rail's narrow tracks on the layer as coloured strokes, kept with the image
function piStrokes(im) {
  if (!im.strokes && im.map) im.strokes = mapStrokes(mapCopper([S.scene.nets.indexOf(S.piRail)], im.g.layer), im.map);
  return im.strokes;
}
// isolines of the voltage drop (or ground offset): on with the legend's switch, about 12 levels
function piIso(im) {
  if (!im.iso && im.map) im.iso = mapIso(im.map, mapIsoStep(im.scale.max));
  return im.iso;
}
const piIsoOn = () => S.piMode === "v" && !!S.piIso;
// current direction (current density, legend switch): small arrows on a grid of the screen along −∇V of
// the cell under each (fitted over the copper's own cells around it), where the density is at least
// 2 % of the scale; drawn only on the copper
const PI_ARROW_GAP = 28; // CSS px between arrows
function piArrows(r, g, px) {
  const v = S.view, d = window.devicePixelRatio || 1, cell = r.res.cell, V = r.v, J = r.j, sc = piImage(r, piLayerIdx(r)).scale;
  const W = cv.width / d, H = cv.height / d, p = new Path2D(), L = 5 * px, hd = 2.5 * px;
  const at = (i, j) => (i < 0 || j < 0 || i >= g.nx || j >= g.ny ? NaN : V[g.offset + j * g.nx + i]);
  for (let sy = PI_ARROW_GAP / 2; sy < H; sy += PI_ARROW_GAP) for (let sx = PI_ARROW_GAP / 2; sx < W; sx += PI_ARROW_GAP) {
    const x = (sx - v.x) / v.s, y = (sy - v.y) / v.s, i = Math.floor((x - g.x0) / cell), j = Math.floor((y - g.y0) / cell);
    const c0 = at(i, j);
    if (c0 !== c0 || !(J[g.offset + j * g.nx + i] >= 0.02 * sc.max)) continue;
    // least-squares gradient over the 5 × 5 cells around (the voltages are f32: neighbouring cells of a
    // plane differ by a few of its steps, two cells alone would give only a few directions)
    let sxx = 0, syy = 0, sxy = 0, sxv = 0, syv = 0;
    for (let dj = -2; dj <= 2; dj++) for (let di = -2; di <= 2; di++) {
      const q = at(i + di, j + dj); if (q !== q) continue;
      sxx += di * di; syy += dj * dj; sxy += di * dj; sxv += di * (q - c0); syv += dj * (q - c0);
    }
    const det = sxx * syy - sxy * sxy;
    let gx, gy; // a straight chain of cells (a line conductor along x or y): the gradient along it
    if (det > 1e-9) { gx = (syy * sxv - sxy * syv) / det; gy = (sxx * syv - sxy * sxv) / det; }
    else if (sxx > 0 && sxx >= syy) { gx = sxv / sxx; gy = 0; } else if (syy > 0) { gx = 0; gy = syv / syy; } else continue;
    const m = Math.hypot(gx, gy);
    if (!(m > 0)) continue;
    const ux = -gx / m, uy = -gy / m, tx = x + ux * L, ty = y + uy * L;
    p.moveTo(x - ux * L, y - uy * L); p.lineTo(tx, ty);
    p.moveTo(tx - ux * hd - uy * hd, ty - uy * hd + ux * hd); p.lineTo(tx, ty); p.lineTo(tx - ux * hd + uy * hd, ty - uy * hd - ux * hd);
  }
  return p;
}
const piArrowsOn = () => S.piMode === "j" && !!S.piArrows;

function drawPi() {
  const d = window.devicePixelRatio || 1, C = S.colors;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillStyle = C.canvas; ctx.fillRect(0, 0, cv.width, cv.height);
  if (!S.scene || !S.static) return;
  const v = S.view, n = S.scene.stackup.copper.length;
  ctx.setTransform(v.s * d, 0, 0, v.s * d, v.x * d, v.y * d);
  const px = 1 / v.s;
  ctx.strokeStyle = C.edge; ctx.lineWidth = 1.5 * px; ctx.stroke(S.static.outline);
  ctx.globalAlpha = 0.25;
  for (let l = n - 1; l >= 0; l--) { ctx.fillStyle = C.pad; ctx.fill(S.static.pads[l]); }
  ctx.globalAlpha = 1;
  if (S.piMode === "l") { drawLoss(px); return; }
  if (S.piMode === "t") { drawThermal(px); return; }
  const r = piCurrent(), labels = [];  // part labels, drawn last at a constant screen size
  let loadLabels = [];
  if (r) {
    const li = piLayerIdx(r), im = piImage(r, li);
    const cu = mapCopper([S.scene.nets.indexOf(S.piRail)], im.g.layer), iso = piIsoOn() ? piIso(im) : null;
    mapDraw({ clip: cu.clip, image: (c) => mapPaint(c, im.map), over: (c) => mapDrawStrokes(c, piStrokes(im), px),
      atop: iso ? (c) => mapDrawIso(c, iso, px) : piArrowsOn() ? (c) => { c.strokeStyle = "rgba(0,0,0,0.65)"; c.lineWidth = 1.2 * px; c.stroke(piArrows(r, im.g, px)); } : null });
    S.piIsoLabels = iso ? iso.labels : null;
    // sources and loads
    const net = S.scene.nets.indexOf(S.piRail), pads = S.scene.pads, setup = piSetupOf(S.piRail);
    const srcs = new Set(setup.sources.map((x) => x.refdes)), lds = new Set(setup.loads.map((x) => x.refdes));
    const at = new Map();  // reference → its pads on this rail (sum x, sum y, count) for the label
    for (let i = 0; i < pads.length / 8; i++) {
      if (pads[i * 8 + 7] !== net) continue;
      const ref = S.scene.fp_refs[S.scene.pad_fp[i]];
      const x = pads[i * 8], y = pads[i * 8 + 1];
      if (srcs.has(ref)) { marker(x, y, px, "src"); } else if (lds.has(ref)) { marker(x, y, px, "load"); } else continue;
      const a = at.get(ref) || [0, 0, 0]; a[0] += x; a[1] += y; a[2]++; at.set(ref, a);
    }
    loadLabels = piLoadLabels(r, at);
    // vias with the highest currents
    const vmax = r.res.vias.length ? r.res.vias[0].current : 0;
    ctx.strokeStyle = C.halo; ctx.lineWidth = 1.5 * px;
    for (const via of r.res.vias.slice(0, 10)) {
      const rad = (3 + 7 * Math.sqrt(via.current / (vmax || 1))) * px;
      ctx.beginPath(); ctx.arc(via.at[0], via.at[1], rad, 0, Math.PI * 2); ctx.stroke();
    }
  } else {
    // nothing solved: show the rail's copper zones on all layers lightly
    ctx.fillStyle = C.zone;
    const net = S.scene.nets.indexOf(S.piRail), idx = S.zones.idx, pts = S.zones.pts;
    ctx.beginPath();
    for (let i = 0; i < idx.length; i += 4) {
      if (idx[i + 1] !== net) continue;
      const st = idx[i + 2], c = idx[i + 3];
      ctx.moveTo(pts[st * 2], pts[st * 2 + 1]);
      for (let k = 1; k < c; k++) ctx.lineTo(pts[(st + k) * 2], pts[(st + k) * 2 + 1]);
      ctx.closePath();
    }
    ctx.fill("evenodd");
  }
  const pdn = drawPdnOverlay(px, labels);
  drawPiMark(px, labels);
  // sources and loads, except in the PDN view (its own parts) and for a part already outlined
  if (!pdn) { const own = new Set(labels.map((l) => l.text)); labels.push(...loadLabels.filter((l) => !own.has(l.ref))); }
  S.piLabels = drawPartLabels(labels);
  // isoline values: smaller, after the part labels and never over them, a few per screen (by its area,
  // at most as many as there are levels)
  if (r && S.piIsoLabels) {
    const st = piImage(r, piLayerIdx(r)).iso.step;
    const d = window.devicePixelRatio || 1, levels = new Set(S.piIsoLabels.map((c) => c.n)).size;
    const max = Math.min(levels, Math.round(Math.min(16, Math.max(3, cv.width * cv.height / (d * d) / 60000))));
    drawBoardLabels(S.piIsoLabels.map((c) => ({ x: c.x, y: c.y, text: fmtSI(c.n * st * 1e-3, "V", 3) })), { center: true, size: 9.5, max, avoid: S.piLabels });
  }
}
// labels of the rail's sources and loads: the sources, then the loads with the largest drop
// (voltage drop), ground offset (ground return) or current (current density); at most 12, the
// shared helper leaves out the ones that would overlap
function piLoadLabels(r, at) {
  const x = r.res, v0 = Math.abs(x.voltage), out = [];
  const pos = (ref) => { const a = at.get(ref); return a ? { x: a[0] / a[2], y: a[1] / a[2] } : null; };
  for (const s of x.sources || []) { const p = pos(s.refdes); if (p) out.push({ ...p, ref: s.refdes, text: S.piMode === "j" ? `${s.refdes} ${fmtSI(Math.abs(s.current), "A")}` : s.refdes }); }
  const val = (l) => S.piMode === "j" ? Math.abs(l.current) : x.ground ? (l.v_max != null ? Math.abs(l.v_max) : null) : (l.v_min != null ? v0 - Math.abs(l.v_min) : null);
  const loads = x.loads.map((l) => ({ l, v: val(l), p: pos(l.refdes) })).filter((e) => e.p && e.v != null).sort((a, b) => b.v - a.v);
  for (const e of loads) out.push({ ...e.p, ref: e.l.refdes, text: `${e.l.refdes} ${fmtSI(e.v, S.piMode === "j" ? "A" : "V")}` });
  return out.slice(0, 12);
}
function marker(x, y, px, kind) {
  const C = S.colors, s = 5 * px;
  ctx.lineWidth = 1.5 * px; ctx.strokeStyle = C.halo;
  ctx.beginPath();
  if (kind === "src") { ctx.moveTo(x, y - s); ctx.lineTo(x + s, y + s * 0.8); ctx.lineTo(x - s, y + s * 0.8); ctx.closePath(); ctx.fillStyle = C.ok; }
  else { ctx.arc(x, y, s * 0.7, 0, Math.PI * 2); ctx.fillStyle = C.canvas; }
  ctx.fill(); ctx.stroke();
}

function showPiTip(mx, my) {
  if (S.piMode === "l") { showLossTip(mx, my); return; }
  if (S.piMode === "t") { showThermTip(mx, my); return; }
  const tip = $("tip"), r = piCurrent();
  if (!r) { tip.hidden = true; return; }
  const li = piLayerIdx(r), g = r.res.layers[li], cell = r.res.cell;
  const x = (mx - S.view.x) / S.view.s, y = (my - S.view.y) / S.view.s;
  const i = Math.floor((x - g.x0) / cell), j = Math.floor((y - g.y0) / cell);
  if (i < 0 || j < 0 || i >= g.nx || j >= g.ny) { tip.hidden = true; return; }
  const k = g.offset + j * g.nx + i;
  if (isNaN(r.v[k])) { tip.hidden = true; return; }
  const L = S.scene.stackup.copper;
  const drop = (Math.abs(r.res.voltage) - Math.abs(r.v[k])) * 1e3;
  tip.innerHTML = `<div class="t1">${esc(netLabel(S.piRail))}${r.res.ground ? " · ground return" : ""}</div><div class="kv">
    <span>Layer</span><span>${esc(L[g.layer].name)}</span>
    ${r.res.ground ? `<span>Offset</span><span>${fmtSI(r.v[k], "V")} vs. supply input</span>` : `<span>Voltage</span><span>${fmtSI(r.v[k], "V", 5)}</span>
    <span>Drop</span><span>${fmtSI(drop * 1e-3, "V")}</span>`}
    <span>Current density</span><span>${fmtSI(r.j[k], "A/mm²")}</span></div>`;
  tip.hidden = false;
  const rs = $("stage").getBoundingClientRect(), tw = tip.offsetWidth, th = tip.offsetHeight;
  let tx = mx + 16, ty = my + 16;
  if (tx + tw > rs.width - 8) tx = mx - tw - 16;
  if (ty + th > rs.height - 8) ty = my - th - 16;
  tip.style.left = Math.max(8, tx) + "px"; tip.style.top = Math.max(8, ty) + "px";
}

// the tabs of a rail's detail: [key, name]; the impedance and the filters' isolation come from the same solution
const PDN_TABS = [["z", "Impedance Z(f)"], ["iso", "Isolation"]];
const piTabs = (list, on) => `<div class="tabs" role="tablist" aria-label="Rail view">${list.map(([k, n]) => `<button role="tab" data-pt="${k}" aria-selected="${on === k}">${n}</button>`).join("")}</div>`;
function renderPiTabBody() { (S.piTab === "iso" ? renderIso : renderPdn)($("pdn-body"), S.piSetups.get(S.piRail)); }
function renderPiDetail() {
  const box = $("pi-detail"), r = S.piRes.get(S.piRail);
  if (!r || !r.res) {
    if (S.pdnRes && S.pdnRes.has(S.piRail)) {
      // Z(f) computed, DC not (yet): impedance view only
      const st = S.piSetups.get(S.piRail);
      box.innerHTML = `<header><div><h3>${esc(netLabel(S.piRail))} · ${fmtSI(st ? st.voltage : 0, "V")}</h3><div class="muted">${r && r.error ? esc(r.error) : "DC voltage drop: step 2"}</div></div><button class="x" id="closePi" aria-label="Close">×</button></header>${piTabs(PDN_TABS, S.piTab === "iso" ? "iso" : "z")}<div id="pdn-body"></div>`;
      box.hidden = false; $("closePi").onclick = () => { box.hidden = true; };
      box.querySelectorAll("[data-pt]").forEach((b) => b.onclick = () => { S.piTab = b.dataset.pt; renderPiDetail(); draw(); });
      renderPiTabBody();
      return;
    }
    box.hidden = !(r && r.error);
    if (r && r.error) box.innerHTML = `<header><h3>${esc(netLabel(S.piRail))}</h3></header><p class="err">${esc(r.error)}</p>`;
    return;
  }
  const x = r.res, v0 = Math.abs(x.voltage);
  if (x.ground) { renderGroundDetail(box, x); return; }
  // with the ground between the regulator that sets the voltage and the part (kisi_core::chain, drop_gnd_v)
  const inclG = (r) => { const pp = S.piPaths, e = pp && (pp.loads.find((l) => l.refdes === r && l.net === x.net) || pp.elements.find((l) => l.in_at === r && l.rail === x.net)); return e ? e.drop_gnd_v : null; };
  const withG = x.loads.some((l) => inclG(l.refdes) != null);
  // loads behind pass elements: the drop over the whole path from the regulator (copper of every rail, I·R)
  const on = ((S.treeRes && S.treeRes.elements) || []).filter((e) => e.to === x.net && !e.off);
  const feeds = on.every((e) => e.kind === "pass") ? on : [], feed = feeds[0];
  const withP = !!feed;
  const loads = x.loads.map((l) => {
    const drop = l.v_min != null ? (v0 - Math.abs(l.v_min)) * 1e3 : null;
    const g = inclG(l.refdes), p = withP && piPathOf(l.refdes, x.net);
    const pc = withP ? `<td class="num" title="${esc(piPathText(p))}">${p && p.drop_v != null ? fmtSI(p.drop_v, "V") : "–"}</td>` : "";
    return `<tr><td>${esc(l.refdes)}</td><td class="num">${fmtSI(l.current, "A")}</td><td class="num">${l.v_min != null ? fmtSI(l.v_min, "V", 5) : "–"}</td><td class="num">${drop != null ? fmtSI(drop * 1e-3, "V") : "not connected"}</td><td class="num">${drop != null ? fmtSig(drop / 10 / v0) : "–"}</td>${pc}${withG ? `<td class="num">${g != null ? fmtSI(g, "V") : "–"}</td>` : ""}</tr>`;
  }).join("");
  const several = x.sources.length > 1;
  const fedNote = feed ? `<div class="dstats"><span>Starts at ${fmtSI(x.voltage, "V", 5)}: the voltage at ${esc(feeds.map((e) => e.in_at).join(" and "))}'s input pads on ${esc(netName(feed.from))} minus ${feeds.length > 1 ? "their" : "its"} I·R${several ? ` – links with ${feeds.map((e) => `${esc(e.id)} ${fmtSI(e.r, "Ω")}`).join(", ")}, solved together with the copper; the drops count from the highest of their pads` : ` ${fmtSI(feed.drop_v, "V")} (${esc(feed.id)}, ${fmtSI(feed.r, "Ω")})`}. Path: hover a load's path drop.</span></div>` : "";
  const srcs = x.sources.map((s) => `${esc(s.refdes)} ${fmtSI(s.current, "A")}${s.v != null ? ` at ${fmtSI(s.v, "V", 5)}` : ""}`).join(" · ");
  const vias = x.vias.slice(0, 3).map((v) => `${fmtSI(v.current, "A")} (drill ${fmt(v.drill, 2)} mm)`).join(" · ");
  const tabs = piTabs([["dc", "DC"], ...PDN_TABS], S.piTab || "dc");
  const head = `<header><div><h3>${esc(netLabel(x.net))} · ${fmtSI(x.voltage, "V")}</h3><div class="muted">grid ${fmtSI(x.cell * 1e-3, "m")} · ${x.nodes.toLocaleString("en-US")} nodes</div></div><button class="x" id="closePi" aria-label="Close">×</button></header>${tabs}`;
  const wire = () => {
    box.hidden = false;
    $("closePi").onclick = () => { box.hidden = true; renderLegend(); draw(); };
    box.querySelectorAll("[data-pt]").forEach((b) => b.onclick = () => { S.piTab = b.dataset.pt; renderPiDetail(); renderLegend(); draw(); });
  };
  if (S.piTab === "z" || S.piTab === "iso") { box.innerHTML = head + `<div id="pdn-body"></div>`; wire(); renderPiTabBody(); return; }
  box.innerHTML = head + `
    <div class="dstats"><span>Load <b>${fmtSI(x.total_load, "A")}</b></span><span>Loss <b>${fmtSI(x.power_loss_w, "W")}</b></span><span>max. current density <b>${fmtSI(x.max_j, "A/mm²")}</b></span></div>
    <div class="tablewrap"><table class="xs-table"><thead><tr><th>Load</th><th class="num">current</th><th class="num">V min</th><th class="num">drop</th><th class="num">%</th>${withP ? `<th class="num" title="drop from the regulator over the whole path: the copper of every rail on the way and the I·R of the pass elements (hover for the parts)">path</th>` : ""}${withG ? `<th class="num" title="the drop from the regulator over the whole path, with the ground between its ground pads and the part’s: what the part misses between its supply and ground pins">incl. GND</th>` : ""}</tr></thead><tbody>${loads}</tbody></table></div>
    ${fedNote}
    <div class="dstats"><span>Sources: ${srcs || "–"}</span></div>${x.split_note ? `<p class="note">${esc(x.split_note)}</p>` : ""}
    <div class="dstats"><span>Highest-current vias: ${vias || "–"}</span></div>
    ${x.warnings.length ? `<div>${x.warnings.map((w) => `<div class="warn">${esc(w)}</div>`).join("")}</div>` : ""}`;
  wire();
}

function renderGroundDetail(box, x) {
  const rows = x.loads.slice().sort((a, b) => Math.max(Math.abs(b.v_min || 0), Math.abs(b.v_max || 0)) - Math.max(Math.abs(a.v_min || 0), Math.abs(a.v_max || 0))).map((l) =>
    `<tr><td>${esc(l.refdes)}</td><td class="num">${fmtSI(-l.current, "A")}</td><td class="num">${l.v_max != null ? fmtSI(l.v_max, "V") : "not connected"}</td><td class="num">${l.v_min != null ? fmtSI(l.v_min, "V") : "–"}</td></tr>`).join("");
  const vias = x.vias.slice(0, 3).map((v) => `${fmtSI(v.current, "A")} (drill ${fmt(v.drill, 2)} mm)`).join(" · ");
  box.innerHTML = `<header><div><h3>${esc(netLabel(x.net))} · ground return</h3><div class="muted">grid ${fmtSI(x.cell * 1e-3, "m")} · ${x.nodes.toLocaleString("en-US")} nodes · reference 0 V: ${esc(x.sources.map((s) => s.refdes).join(", "))}</div></div><button class="x" id="closePi" aria-label="Close">×</button></header>
    <div class="dstats"><span>Return current <b>${fmtSI(-x.total_load, "A")}</b></span><span>Loss <b>${fmtSI(x.power_loss_w, "W")}</b></span><span>largest offset <b>${fmtSI(x.max_drop_mv * 1e-3, "V")}</b></span><span>max. current density <b>${fmtSI(x.max_j, "A/mm²")}</b></span></div>
    <div class="tablewrap"><table class="xs-table"><thead><tr><th>Part</th><th class="num">return</th><th class="num">offset max</th><th class="num">offset min</th></tr></thead><tbody>${rows}</tbody></table></div>
    <div class="dstats"><span>Highest-current vias: ${vias || "–"}</span></div>
    <p class="note">Every part returns the current it draws from the supply rails minus what it feeds into them; a negative return (buck converters) takes current from ground. The offset is the ground potential at the part relative to the supply input; for a load the difference to the offset at its regulator counts (column “incl. GND” of the rails).</p>
    ${x.warnings.length ? `<div>${x.warnings.map((w) => `<div class="warn">${esc(w)}</div>`).join("")}</div>` : ""}`;
  box.hidden = false;
  $("closePi").onclick = () => { box.hidden = true; };
}

$("pi-run").onclick = () => solveAllRails();
