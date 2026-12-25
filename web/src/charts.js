"use strict";
// ---- charts: line chart with crosshair, eye density, log-log impedance plot
const fHz = (f) => fmtSI(f, "Hz");
const ohm = (z) => fmtSI(z, "Ω");

// mask: null, or the profile's eye mask with its margin (engine.eyeMask)
function drawEye(c, e, mask) {
  const d = window.devicePixelRatio || 1, r = c.getBoundingClientRect();
  c.width = r.width * d; c.height = r.height * d;
  const g = c.getContext("2d"); g.setTransform(d, 0, 0, d, 0, 0);
  const cs = getComputedStyle(document.documentElement);
  const muted = cs.getPropertyValue("--muted").trim(), line = cs.getPropertyValue("--line").trim();
  const padL = 42, padR = 10, padT = 8, padB = 20, W = r.width - padL - padR, H = r.height - padT - padB;
  // density image
  const off = document.createElement("canvas"); off.width = e.cols; off.height = e.rows;
  const og = off.getContext("2d"), img = og.createImageData(e.cols, e.rows);
  const max = Math.max(1, ...e.hist), lm = Math.log1p(max);
  const tmp = document.createElement("div"); tmp.style.color = cs.getPropertyValue("--pw-use"); document.body.appendChild(tmp);
  const rgb = getComputedStyle(tmp).color.match(/\d+/g).map(Number); tmp.remove();
  for (let i = 0; i < e.hist.length; i++) {
    const v = e.hist[i]; if (!v) continue;
    const a = 0.25 + 0.75 * Math.log1p(v) / lm;
    img.data[i * 4] = rgb[0]; img.data[i * 4 + 1] = rgb[1]; img.data[i * 4 + 2] = rgb[2]; img.data[i * 4 + 3] = Math.round(255 * a);
  }
  og.putImageData(img, 0, 0);
  g.clearRect(0, 0, r.width, r.height);
  const Y = (v) => padT + (e.v_hi - v) / (e.v_hi - e.v_lo) * H, X = (col) => padL + col / e.cols * W;
  g.font = "10.5px " + cs.getPropertyValue("--font-mono"); g.fillStyle = muted; g.strokeStyle = line; g.lineWidth = 1;
  const ys = niceStep((e.v_hi - e.v_lo) * 100 / 4);
  for (let v = Math.ceil(e.v_lo * 100 / ys) * ys; v <= e.v_hi * 100 + 1e-9; v += ys) {
    g.beginPath(); g.moveTo(padL, Y(v / 100)); g.lineTo(padL + W, Y(v / 100)); g.stroke();
    g.textAlign = "right"; g.textBaseline = "middle"; g.fillText(fmt(Math.abs(v) < 1e-9 ? 0 : v, 0), padL - 6, Y(v / 100));
  }
  g.textAlign = "center"; g.textBaseline = "top";
  for (const [col, lab] of [[0, "0"], [e.cols / 4, "½"], [e.cols / 2, "1"], [3 * e.cols / 4, "1½"], [e.cols, "2 UI"]]) g.fillText(lab, Math.min(X(col), padL + W - 14), padT + H + 5);
  g.textAlign = "left"; g.textBaseline = "top"; g.fillText("%", 2, 0);
  g.imageSmoothingEnabled = true;
  // the rows' middles lie on v_hi … v_lo
  const rh = H / (e.rows - 1);
  g.save(); g.beginPath(); g.rect(padL, padT, W, H); g.clip(); g.drawImage(off, padL, padT - rh / 2, W, H + rh); g.restore();
  if (mask) {
    const hit = mask.margin == null || mask.margin < 0;
    g.fillStyle = g.strokeStyle = hit ? S.colors.high2 : muted; g.lineWidth = 1;
    for (const u of [e.cols / 4, 3 * e.cols / 4]) {
      g.beginPath();
      for (const [t, v] of mask.points) g.lineTo(X(u + t * e.cols / 2), Y(e.threshold + v));
      g.closePath(); g.globalAlpha = 0.3; g.fill(); g.globalAlpha = 1; g.stroke();
    }
  }
  // the measurement: height at the sampling phase, width at the threshold
  if (e.height > 0) {
    g.strokeStyle = cs.getPropertyValue("--fg").trim(); g.lineWidth = 1.5;
    const bar = (x0, y0, x1, y1) => {
      const tx = x0 === x1 ? 4 : 0, ty = x0 === x1 ? 0 : 4;
      g.beginPath(); g.moveTo(x0, y0); g.lineTo(x1, y1);
      for (const [x, y] of [[x0, y0], [x1, y1]]) { g.moveTo(x - tx, y - ty); g.lineTo(x + tx, y + ty); }
      g.stroke();
    };
    for (const u of [0, e.cols / 2]) {
      bar(X(u + e.best_col), Y(e.levels[0]), X(u + e.best_col), Y(e.levels[1]));
      if (e.width_ps > 0) bar(X(u + e.open_cols[0]), Y(e.threshold), X(u + e.open_cols[1]), Y(e.threshold));
    }
  }
}

function drawLines(c, o) {
  const d = window.devicePixelRatio || 1, r = c.getBoundingClientRect();
  c.width = r.width * d; c.height = r.height * d;
  const g = c.getContext("2d");
  // the canvas's own style: the colour tokens where it is (kisi.html's root, the field page's 3D view)
  const cs = getComputedStyle(c);
  const col = (v) => v.startsWith("--") ? cs.getPropertyValue(v).trim() : v;
  const muted = cs.getPropertyValue("--muted").trim(), line = cs.getPropertyValue("--line").trim();
  const xs = o.x, n = xs.length;
  const xMax = o.xMax ? Math.min(o.xMax, xs[n - 1]) : xs[n - 1], xMin = o.xMin ?? 0;
  let lo = o.yMin, hi = o.yMax;
  if (lo == null || hi == null) {
    let a = Infinity, b = -Infinity;
    for (const s of o.series) s.y.forEach((v, i) => { if (xs[i] <= xMax) { a = Math.min(a, v); b = Math.max(b, v); } });
    if (o.band) { a = Math.min(a, o.band[0]); b = Math.max(b, o.band[1]); }
    const m = (b - a) * 0.1 || 1; lo = lo ?? a - m; hi = hi ?? b + m;
  }
  const padL = 42, padR = 10, padT = 8, padB = o.ends ? 34 : 20, W = r.width - padL - padR, H = r.height - padT - padB;
  const X = (v) => padL + (v - xMin) / (xMax - xMin || 1) * W, Y = (v) => padT + (1 - (v - lo) / (hi - lo || 1)) * H;
  const paint = (hi_i) => {
    g.setTransform(d, 0, 0, d, 0, 0); g.clearRect(0, 0, r.width, r.height);
    g.font = "10.5px " + cs.getPropertyValue("--font-mono"); g.fillStyle = muted; g.strokeStyle = line; g.lineWidth = 1;
    const ys = niceStep((hi - lo) / 4);
    for (let v = Math.ceil(lo / ys) * ys; v <= hi + 1e-9; v += ys) {
      g.beginPath(); g.moveTo(padL, Y(v)); g.lineTo(padL + W, Y(v)); g.stroke();
      g.textAlign = "right"; g.textBaseline = "middle"; g.fillText(fmt(Math.abs(v) < 1e-9 ? 0 : v, ys < 1 ? 1 : 0), padL - 6, Y(v));
    }
    const xsS = niceStep((xMax - xMin) / 5);
    g.textAlign = "center"; g.textBaseline = "top";
    for (let v = Math.ceil(xMin / xsS) * xsS; v <= xMax + 1e-9; v += xsS) g.fillText(fmt(v, xsS < 1 ? 1 : 0), X(v), padT + H + 5);
    g.textAlign = "right"; g.fillText(o.xUnit, padL + W, padT + H + 5 - 12);
    g.textAlign = "left"; g.textBaseline = "top"; g.fillText(o.yUnit, 2, 0);
    if (o.band) {
      g.fillStyle = S.colors.ok; g.globalAlpha = 0.14; g.fillRect(padL, Y(o.band[1]), W, Y(o.band[0]) - Y(o.band[1])); g.globalAlpha = 1;
    }
    g.save(); g.beginPath(); g.rect(padL, padT, W, H); g.clip();
    if (o.shadeFrom != null && o.shadeFrom.x < xMax) {
      const x0 = X(Math.max(o.shadeFrom.x, xMin));
      g.fillStyle = muted; g.globalAlpha = 0.1; g.fillRect(x0, padT, padL + W - x0, H); g.globalAlpha = 1;
    }
    for (const s of o.series) {
      g.setLineDash(s.dash || []);
      g.strokeStyle = col(s.color); g.lineWidth = 2; g.lineJoin = "round"; g.beginPath();
      let started = false;
      for (let i = 0; i < n; i++) { if (xs[i] > xMax * 1.001) break; const px = X(xs[i]), py = Y(s.y[i]); if (!started) { g.moveTo(px, py); started = true; } else g.lineTo(px, py); }
      g.stroke();
    }
    g.setLineDash([]);
    if (o.shadeFrom != null && o.shadeFrom.x < xMax && o.shadeFrom.label) {
      const x0 = X(Math.max(o.shadeFrom.x, xMin));
      g.fillStyle = muted; g.textAlign = "center"; g.textBaseline = "bottom";
      g.fillText(o.shadeFrom.label, (x0 + padL + W) / 2, padT + H - 4);
    }
    g.restore();
    pathDecor(g, o, { X, padL, padT, W, H, muted, xMin, xMax, cs });
    if (hi_i != null) {
      g.strokeStyle = muted; g.setLineDash([3, 3]); g.beginPath(); g.moveTo(X(xs[hi_i]), padT); g.lineTo(X(xs[hi_i]), padT + H); g.stroke(); g.setLineDash([]);
      for (const s of o.series) { g.fillStyle = col(s.color); g.strokeStyle = cs.getPropertyValue("--panel").trim(); g.lineWidth = 2; g.beginPath(); g.arc(X(xs[hi_i]), Y(s.y[hi_i]), 4, 0, Math.PI * 2); g.fill(); g.stroke(); }
    }
  };
  paint(null);
  const host = c.parentElement;
  let tip = host.querySelector(".ctip");
  if (!tip) { tip = document.createElement("div"); tip.className = "ctip"; tip.hidden = true; host.appendChild(tip); }
  c.onpointermove = (e) => {
    const px = e.offsetX; if (px < padL || px > padL + W) { tip.hidden = true; paint(null); return; }
    const xv = xMin + (px - padL) / W * (xMax - xMin);
    let bi = 0, bd = Infinity;
    for (let i = 0; i < n; i++) { const dd = Math.abs(xs[i] - xv); if (dd < bd) { bd = dd; bi = i; } if (xs[i] > xMax) break; }
    paint(bi);
    if (o.onHover) o.onHover(xs[bi]);
    tip.innerHTML = `${fmt(xs[bi], 2)} ${o.xUnit}<br>` + o.series.map((s) => `${esc(s.name)} ${fmt(s.y[bi], 2)} ${o.yUnit}`).join("<br>") + (o.tipExtra ? o.tipExtra(xs[bi]) : "");
    tip.hidden = false;
    const tx = X(xs[bi]) + 10;
    tip.style.left = Math.min(tx, r.width - tip.offsetWidth - 4) + "px"; tip.style.top = "6px";
  };
  c.onpointerleave = () => { tip.hidden = true; paint(null); if (o.onHover) o.onHover(null); };
}

// start / end of a path under the x axis, branch marks and the end of the line (impedance
// profile and TDR): o.ends = {a, b, at}, o.marks = [{x, label}], o.vline = {x, label}
function pathDecor(g, o, k) {
  const cs = k.cs || getComputedStyle(document.documentElement);
  const acc = cs.getPropertyValue("--accent").trim(), fg = cs.getPropertyValue("--fg").trim();
  g.save();
  g.font = "10.5px " + cs.getPropertyValue("--font-mono");
  if (o.vline && o.vline.x >= k.xMin && o.vline.x <= k.xMax) {
    const x = k.X(o.vline.x);
    g.strokeStyle = fg; g.globalAlpha = 0.6; g.setLineDash([2, 3]); g.beginPath(); g.moveTo(x, k.padT); g.lineTo(x, k.padT + k.H); g.stroke(); g.setLineDash([]); g.globalAlpha = 1;
    g.fillStyle = fg; g.textBaseline = "top"; g.textAlign = x > k.padL + k.W - 90 ? "right" : "left";
    g.fillText(o.vline.label, x + (g.textAlign === "right" ? -4 : 4), k.padT + 2);
  }
  const vx = o.vline ? k.X(o.vline.x) : null;
  let prevX = -1e9, row = 0;
  for (const m of (o.marks || []).filter((m) => m.kind === "via")) {
    if (m.x < k.xMin || m.x > k.xMax) continue;
    const x = k.X(m.x);
    g.fillStyle = k.muted; g.beginPath(); g.moveTo(x - 3, k.padT + k.H); g.lineTo(x + 3, k.padT + k.H); g.lineTo(x, k.padT + k.H - 5); g.closePath(); g.fill();
  }
  for (const m of (o.marks || []).filter((m) => m.kind !== "via").sort((a, b) => a.x - b.x)) {
    if (m.x < k.xMin || m.x > k.xMax) continue;
    const x = k.X(m.x);
    // keep labels apart: next row when close to the previous mark or the end line
    row = x - prevX < 120 ? row + 1 : (vx != null && Math.abs(x - vx) < 110 ? 1 : 0);
    prevX = x;
    g.fillStyle = acc; g.beginPath(); g.moveTo(x - 4, k.padT); g.lineTo(x + 4, k.padT); g.lineTo(x, k.padT + 6); g.closePath(); g.fill();
    g.strokeStyle = acc; g.globalAlpha = 0.35; g.beginPath(); g.moveTo(x, k.padT + 6); g.lineTo(x, k.padT + k.H); g.stroke(); g.globalAlpha = 1;
    g.fillStyle = acc; g.textBaseline = "top"; g.textAlign = x > k.padL + k.W - 110 ? "right" : "left";
    g.fillText(m.label, x + (g.textAlign === "right" ? -6 : 6), k.padT + 8 + 13 * (row % 4));
  }
  if (o.ends) {
    const y = k.padT + k.H + 19;
    // A: dot at the start, name to its right; B: dot at the end, name to its left
    const dot = (cx, letter) => {
      g.fillStyle = acc; g.beginPath(); g.arc(cx, y + 6, 6, 0, Math.PI * 2); g.fill();
      g.fillStyle = cs.getPropertyValue("--panel").trim(); g.textAlign = "center"; g.textBaseline = "top"; g.font = "600 9px " + cs.getPropertyValue("--font-mono"); g.fillText(letter, cx, y + 1.5);
      g.font = "10.5px " + cs.getPropertyValue("--font-mono"); g.fillStyle = fg;
    };
    const xa = k.padL + 6;
    dot(xa, "A"); g.textAlign = "left"; g.fillText(o.ends.a, xa + 9, y + 1);
    const xb = Math.max(o.ends.at != null ? Math.min(k.X(o.ends.at), k.padL + k.W - 6) : k.padL + k.W - 6, xa + 20);
    dot(xb, "B"); g.textAlign = "right"; g.fillText(o.ends.b, xb - 9, y + 1);
  }
  g.restore();
}

function niceStep(x) { const p = Math.pow(10, Math.floor(Math.log10(x || 1))); const m = x / p; return (m < 1.5 ? 1 : m < 3.5 ? 2 : m < 7.5 ? 5 : 10) * p; }

// |Z| over frequency, log-log: series [{f?, z, color, dash?, name, bound?}], target, fEval, marks [{f, label}],
// lines [{f, label}] (vertical), zones [{f0, f1, label, color}] (tinted, named at the bottom); `db`: the values are dB on a linear axis. `bound[i]`: the value is only an upper
// bound (pale, "≤")
function drawZf(c, o) {
  const d = window.devicePixelRatio || 1, rc = c.getBoundingClientRect();
  c.width = rc.width * d; c.height = rc.height * d;
  const g = c.getContext("2d");
  const cs = getComputedStyle(document.documentElement);
  const col = (v) => v.startsWith("--") ? cs.getPropertyValue(v).trim() : v;
  const muted = cs.getPropertyValue("--muted").trim(), line = cs.getPropertyValue("--line").trim();
  const ser = o.series.map((s) => ({ ...s, lf: (s.f || o.freq).map(Math.log10), lz: o.db ? s.z : s.z.map((z) => Math.log10(Math.max(z, 1e-6))) }));
  const show = o.db ? (v) => `${fmt(v, 1)} dB` : ohm;
  const fmin = Math.log10(o.freq[0]), fmax = Math.log10(o.freq[o.freq.length - 1]);
  const inBand = (s) => s.lz.filter((_, i) => s.lf[i] <= Math.log10((o.fEval || 1e12) * (o.db ? 1.001 : 3)) && s.lf[i] >= fmin);
  let lo = Math.min(...ser.flatMap(inBand)), hi = Math.max(...ser.flatMap(inBand));
  if (o.target) { lo = Math.min(lo, Math.log10(o.target)); hi = Math.max(hi, Math.log10(o.target)); }
  // dB: 0 dB always in view, a line every 20 dB
  const st = o.db ? 20 : 1;
  if (o.db) { lo = st * Math.floor((Math.min(lo, 0) - 1) / st); hi = st * Math.ceil((Math.max(hi, 0) + 1) / st); } else { lo = Math.floor(lo - 0.2); hi = Math.ceil(hi + 0.2); }
  const padL = 50, padR = 10, padT = 8, padB = 20, W = rc.width - padL - padR, H = rc.height - padT - padB;
  const X = (v) => padL + (v - fmin) / (fmax - fmin) * W, Y = (v) => padT + (1 - (v - lo) / (hi - lo)) * H;
  const main = ser[0];
  const paint = (hi_i) => {
    g.setTransform(d, 0, 0, d, 0, 0); g.clearRect(0, 0, rc.width, rc.height);
    g.font = "10.5px " + cs.getPropertyValue("--font-mono"); g.fillStyle = muted; g.strokeStyle = line; g.lineWidth = 1;
    for (let v = lo; v <= hi; v += st) { g.beginPath(); g.moveTo(padL, Y(v)); g.lineTo(padL + W, Y(v)); g.stroke(); g.textAlign = "right"; g.textBaseline = "middle"; g.fillText(o.db ? `${v} dB` : ohm(10 ** v), padL - 6, Y(v)); }
    const dec = W / (fmax - fmin) < 56 ? 2 : 1; // a narrow plot: every second decade named
    g.textAlign = "center"; g.textBaseline = "top";
    for (let v = Math.ceil(fmin); v <= fmax; v++) { g.beginPath(); g.moveTo(X(v), padT); g.lineTo(X(v), padT + H); g.stroke(); if (dec > 1 && (v - Math.ceil(fmin)) % dec) continue; g.fillText(fHz(10 ** v), Math.min(Math.max(X(v), padL + 18), padL + W - 22), padT + H + 5); }
    if (o.db) { g.strokeStyle = muted; g.beginPath(); g.moveTo(padL, Y(0)); g.lineTo(padL + W, Y(0)); g.stroke(); }
    for (const z of o.zones || []) {
      const x0 = Math.max(X(Math.log10(z.f0)), padL), x1 = Math.min(X(Math.log10(z.f1)), padL + W); if (x1 <= x0) continue;
      g.fillStyle = col(z.color); g.globalAlpha = 0.13; g.fillRect(x0, padT, x1 - x0, H); g.globalAlpha = 1;
      g.fillStyle = muted; g.textAlign = "center"; g.textBaseline = "bottom";
      const t = z.label.find((s) => g.measureText(s).width < x1 - x0 - 6); if (t) g.fillText(t, (x0 + x1) / 2, padT + H - 3);
    }
    for (const l of o.lines || []) {
      const x = X(Math.log10(l.f)); if (x < padL || x > padL + W) continue;
      g.strokeStyle = g.fillStyle = muted; g.setLineDash([2, 3]); g.beginPath(); g.moveTo(x, padT); g.lineTo(x, padT + H); g.stroke(); g.setLineDash([]);
      const right = x > padL + 0.7 * W; g.textAlign = right ? "right" : "left"; g.textBaseline = "top"; g.fillText(l.label, x + (right ? -4 : 4), padT + 2);
    }
    if (o.fEval) { const xe = X(Math.log10(o.fEval)); if (xe < padL + W) { g.fillStyle = muted; g.globalAlpha = 0.1; g.fillRect(xe, padT, padL + W - xe, H); g.globalAlpha = 1; } }
    g.save(); g.beginPath(); g.rect(padL, padT, W, H); g.clip();
    if (o.target) { g.strokeStyle = S.colors.high2; g.setLineDash([5, 4]); g.lineWidth = 1.5; g.beginPath(); g.moveTo(padL, Y(Math.log10(o.target))); g.lineTo(padL + W, Y(Math.log10(o.target))); g.stroke(); g.setLineDash([]); }
    for (const s of ser.slice().reverse()) {
      g.strokeStyle = col(s.color); g.lineWidth = s === main ? 2 : 1.5; g.setLineDash(s.dash || []); g.beginPath();
      const pale = (i) => !!s.bound && s.bound[i];
      s.lz.forEach((v, i) => {
        const px = X(s.lf[i]), py = Y(v);
        if (!i) { g.moveTo(px, py); return; }
        g.lineTo(px, py);
        if (i + 1 < s.lz.length && pale(i) !== pale(i + 1)) { g.globalAlpha = pale(i) ? 0.55 : 1; g.stroke(); g.beginPath(); g.moveTo(px, py); }
      });
      g.globalAlpha = pale(s.lz.length - 1) ? 0.55 : 1; g.stroke(); g.globalAlpha = 1; g.setLineDash([]);
    }
    g.restore();
    g.fillStyle = col(main.color);
    for (const m of o.marks || []) {
      const lfm = Math.log10(m.f); let k = 0; for (let i = 0; i < main.lf.length; i++) if (Math.abs(main.lf[i] - lfm) < Math.abs(main.lf[k] - lfm)) k = i;
      const x = X(main.lf[k]), y = Y(main.lz[k]) - 6;
      g.beginPath(); g.moveTo(x - 4, y - 6); g.lineTo(x + 4, y - 6); g.lineTo(x, y); g.closePath(); g.fill();
    }
    if (hi_i != null) {
      g.strokeStyle = muted; g.setLineDash([3, 3]); g.beginPath(); g.moveTo(X(main.lf[hi_i]), padT); g.lineTo(X(main.lf[hi_i]), padT + H); g.stroke(); g.setLineDash([]);
      g.fillStyle = col(main.color); g.strokeStyle = cs.getPropertyValue("--panel").trim(); g.lineWidth = 2; g.beginPath(); g.arc(X(main.lf[hi_i]), Y(main.lz[hi_i]), 4, 0, Math.PI * 2); g.fill(); g.stroke();
    }
  };
  paint(null);
  const host = c.parentElement;
  let tip = host.querySelector(".ctip");
  if (!tip) { tip = document.createElement("div"); tip.className = "ctip"; tip.hidden = true; host.appendChild(tip); }
  c.onpointermove = (e) => {
    const px = e.offsetX; if (px < padL || px > padL + W) { tip.hidden = true; paint(null); return; }
    const lv = fmin + (px - padL) / W * (fmax - fmin);
    let bi = 0; for (let i = 0; i < main.lf.length; i++) if (Math.abs(main.lf[i] - lv) < Math.abs(main.lf[bi] - lv)) bi = i;
    paint(bi);
    const others = ser.slice(1).map((s) => { let k = 0; for (let i = 0; i < s.lf.length; i++) if (Math.abs(s.lf[i] - lv) < Math.abs(s.lf[k] - lv)) k = i; return `<br>${esc(s.name)} ${s.bound && s.bound[k] ? "≤ " : ""}${show(s.z[k])}`; }).join("");
    tip.innerHTML = `${fHz(10 ** main.lf[bi])}<br>${esc(main.name)} ${main.bound && main.bound[bi] ? "≤ " : ""}${show(main.z[bi])}${others}`;
    tip.hidden = false;
    tip.style.left = Math.min(X(main.lf[bi]) + 10, rc.width - tip.offsetWidth - 4) + "px"; tip.style.top = "6px";
  };
  c.onpointerleave = () => { tip.hidden = true; paint(null); };
}

function drawPdn(c, r) {
  const d = window.devicePixelRatio || 1, rc = c.getBoundingClientRect();
  c.width = rc.width * d; c.height = rc.height * d;
  const g = c.getContext("2d");
  const cs = getComputedStyle(document.documentElement);
  const muted = cs.getPropertyValue("--muted").trim(), line = cs.getPropertyValue("--line").trim(), use = cs.getPropertyValue("--pw-use").trim();
  const lf = r.freq.map(Math.log10), lz = r.z.map((z) => Math.log10(Math.max(z, 1e-6))), lb = r.z_bare.map((z) => Math.log10(Math.max(z, 1e-6)));
  const cf = r.cav_freq.map(Math.log10), cz = r.cav_z.map((z) => Math.log10(Math.max(z, 1e-6))), loss = cs.getPropertyValue("--pw-loss").trim();
  const fmin = lf[0], fmax = lf[lf.length - 1];
  let lo = Math.min(...lz), hi = Math.max(...lz.filter((_, i) => r.freq[i] <= r.f_eval * 3), ...cz.filter((_, i) => r.cav_freq[i] <= r.f_eval * 3));
  if (r.target_ohm) { lo = Math.min(lo, Math.log10(r.target_ohm)); hi = Math.max(hi, Math.log10(r.target_ohm)); }
  lo = Math.floor(lo - 0.2); hi = Math.ceil(hi + 0.2);
  const padL = 50, padR = 10, padT = 8, padB = 20, W = rc.width - padL - padR, H = rc.height - padT - padB;
  const X = (v) => padL + (v - fmin) / (fmax - fmin) * W, Y = (v) => padT + (1 - (v - lo) / (hi - lo)) * H;
  const paint = (hi_i) => {
    g.setTransform(d, 0, 0, d, 0, 0); g.clearRect(0, 0, rc.width, rc.height);
    g.font = "10.5px " + cs.getPropertyValue("--font-mono"); g.fillStyle = muted; g.strokeStyle = line; g.lineWidth = 1;
    for (let v = lo; v <= hi; v++) { g.beginPath(); g.moveTo(padL, Y(v)); g.lineTo(padL + W, Y(v)); g.stroke(); g.textAlign = "right"; g.textBaseline = "middle"; g.fillText(ohm(10 ** v), padL - 6, Y(v)); }
    g.textAlign = "center"; g.textBaseline = "top";
    for (let v = Math.ceil(fmin); v <= fmax; v++) { g.beginPath(); g.moveTo(X(v), padT); g.lineTo(X(v), padT + H); g.stroke(); g.fillText(fHz(10 ** v), Math.min(Math.max(X(v), padL + 18), padL + W - 22), padT + H + 5); }
    // not evaluated above f_eval
    const xe = X(Math.log10(r.f_eval));
    if (xe < padL + W) { g.fillStyle = muted; g.globalAlpha = 0.1; g.fillRect(xe, padT, padL + W - xe, H); g.globalAlpha = 1; }
    g.save(); g.beginPath(); g.rect(padL, padT, W, H); g.clip();
    if (r.target_ohm) { g.strokeStyle = S.colors.high2; g.setLineDash([5, 4]); g.lineWidth = 1.5; g.beginPath(); g.moveTo(padL, Y(Math.log10(r.target_ohm))); g.lineTo(padL + W, Y(Math.log10(r.target_ohm))); g.stroke(); g.setLineDash([]); }
    for (const [xa, arr, colr, wdt] of [[lf, lb, muted, 1.5], [lf, lz, use, 2], [cf, cz, loss, 2]]) {
      g.strokeStyle = colr; g.lineWidth = wdt; g.beginPath();
      arr.forEach((v, i) => { const px = X(xa[i]), py = Y(v); if (i) g.lineTo(px, py); else g.moveTo(px, py); });
      g.stroke();
    }
    g.restore();
    if (hi_i != null) {
      g.strokeStyle = muted; g.setLineDash([3, 3]); g.beginPath(); g.moveTo(X(lf[hi_i]), padT); g.lineTo(X(lf[hi_i]), padT + H); g.stroke(); g.setLineDash([]);
      g.fillStyle = use; g.strokeStyle = cs.getPropertyValue("--panel").trim(); g.lineWidth = 2; g.beginPath(); g.arc(X(lf[hi_i]), Y(lz[hi_i]), 4, 0, Math.PI * 2); g.fill(); g.stroke();
    }
  };
  paint(null);
  const host = c.parentElement;
  let tip = host.querySelector(".ctip");
  if (!tip) { tip = document.createElement("div"); tip.className = "ctip"; tip.hidden = true; host.appendChild(tip); }
  c.onpointermove = (e) => {
    const px = e.offsetX; if (px < padL || px > padL + W) { tip.hidden = true; paint(null); return; }
    const lv = fmin + (px - padL) / W * (fmax - fmin);
    let bi = 0; for (let i = 0; i < lf.length; i++) if (Math.abs(lf[i] - lv) < Math.abs(lf[bi] - lv)) bi = i;
    paint(bi);
    let ci = -1; for (let i = 0; i < cf.length; i++) if (ci < 0 || Math.abs(cf[i] - lv) < Math.abs(cf[ci] - lv)) ci = i;
    const cav = ci >= 0 && Math.abs(cf[ci] - lv) < 0.06 ? `<br>plane model ${ohm(r.cav_z[ci])}` : "";
    tip.innerHTML = `${fHz(r.freq[bi])}<br>lumped ${ohm(r.z[bi])}${cav}<br>without C ${ohm(r.z_bare[bi])}`;
    tip.hidden = false;
    tip.style.left = Math.min(X(lf[bi]) + 10, rc.width - tip.offsetWidth - 4) + "px"; tip.style.top = "6px";
  };
  c.onpointerleave = () => { tip.hidden = true; paint(null); };
}
