"use strict";
// ---- alternative sources of a rail: USB or battery, two regulators (Rust kisi_pi::supply)
//
// Data:   S.treeRes.supply = [{rail, active, alternatives: [{id, kind, part, from, voltage}], chosen_by ("viewer" |
//         "kisi.json" | null: the highest voltage)}]. Precedence: kisi.json ("supply") < the choice here, stored per
//         board in this browser (supplyKey()), like the assembly variant (variants.js).
// Rule:   one source feeds the rail, the others are off; a choice computes the tree again and what was computed
//         from it (voltage drop, temperature, Z(f)).

const supplyKey = (name) => "kisi.supply.v1." + (name ?? S.name);
const supplyRails = () => (S.treeRes && S.treeRes.supply) || [];
// what <board>.kisi.json chooses for a rail (its key may be the short form)
function cfgSupply(rail) {
  const t = S.lastFiles && S.lastFiles.cfg && S.lastFiles.cfg.text;
  if (!t) return null;
  let c = {};
  try { c = JSON.parse(t).supply || {}; } catch (e) { return null; }
  return c[rail] || c[netShort(rail)] || null;
}
const supplyText = (o) => `${o.id} – ${KIND_NAME[o.kind] || o.kind}${o.from ? ` from ${netShort(o.from)}` : ""}${o.voltage ? `, ${fmtSI(o.voltage, "V")}` : ""}${o.part ? ` (${o.part})` : ""}`;

// side card of the power view; hidden when no rail has alternatives
function renderSupplyCard() {
  const card = $("supply-card"), box = $("supply-body"), rails = supplyRails();
  card.classList.toggle("off", !rails.length);
  if (!rails.length) { box.innerHTML = ""; return; }
  const open = rails.filter((r) => !r.chosen_by);
  $("supply-name").textContent = open.length ? "not chosen" : rails.map((r) => r.active).join(", ");
  box.innerHTML = `${open.length ? `<p class="var-ask">${open.map((r) => esc(netShort(r.rail))).join(", ")} can be fed from several sources. Until you choose, the one with the highest voltage feeds it.</p>` : ""}
    ${rails.map((r, i) => {
      const cv = cfgSupply(r.rail), mine = r.chosen_by === "viewer";
      const by = mine ? "Your choice, stored in this browser." : r.chosen_by === "kisi.json" ? `From ${esc(S.config ? S.config.name : "kisi.json")}.` : "Highest voltage – not chosen.";
      return `<label class="opt" for="supply-sel-${i}"><span title="${esc(r.rail)}">${esc(netShort(r.rail))}</span><select id="supply-sel-${i}" data-supply="${i}" aria-label="Source of ${esc(netShort(r.rail))}">${r.alternatives.map((o) => `<option value="${esc(o.id)}" ${o.id === r.active ? "selected" : ""}>${esc(supplyText(o))}</option>`).join("")}</select></label>
      <div class="fs-row"><span class="note">${by}</span>${mine ? `<button class="btn small" data-supply-reset="${i}" title="${cv ? "Use the source of the board configuration" : "Back to the highest voltage"}">${cv ? `kisi.json: ${esc(cv)}` : "Reset"}</button>` : `<button class="btn small" data-supply-keep="${i}" ${r.chosen_by ? "hidden" : ""} title="Keep ${esc(r.active)} as your choice">Keep ${esc(r.active)}</button>`}</div>`;
    }).join("")}
    <p class="note">One source feeds the rail, the others are off: no current, no loss. “supply” in &lt;board&gt;.kisi.json sets it for everyone.</p>`;
  box.querySelectorAll("[data-supply]").forEach((s) => s.onchange = () => setSupply(rails[+s.dataset.supply].rail, s.value));
  box.querySelectorAll("[data-supply-reset]").forEach((b) => b.onclick = () => setSupply(rails[+b.dataset.supplyReset].rail, null));
  box.querySelectorAll("[data-supply-keep]").forEach((b) => b.onclick = () => { const r = rails[+b.dataset.supplyKeep]; setSupply(r.rail, r.active); });
}

// choose the source of a rail (null: the board configuration's, else the highest voltage): the tree again, and
// the results that were there
async function setSupply(rail, id) {
  const c = { ...(lsGet(supplyKey()) || {}) };
  if (id) c[rail] = id; else delete c[rail];
  lsSet(supplyKey(), Object.keys(c).length ? c : null);
  const had = { temp: thermOk(), z: S.pdnSolved, mode: S.piMode, tab: S.piTab, board: S.boardKey };
  S.engine.supply(c);
  pdnStale();
  showBusy("Applying the supply…");
  await frame();
  try { refreshTree(); } finally { hideBusy(); }
  if (had.temp && S.piSolved) await solveThermal();
  if (had.z && S.boardKey === had.board) await solveAllPdn();
  if (S.boardKey !== had.board) return;
  S.piTab = had.tab;
  setPiMode(had.mode);
}
