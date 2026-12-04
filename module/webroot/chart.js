// SPDX-License-Identifier: GPL-2.0-or-later
// Hand-rolled SVG charts for the OUC WebUI: time-series line chart with a
// crosshair tooltip, and a step chart for the fallback curve. No dependencies.
"use strict";

const SVGNS = "http://www.w3.org/2000/svg";

function svgEl(tag, attrs, parent) {
  const el = document.createElementNS(SVGNS, tag);
  for (const k in attrs) el.setAttribute(k, attrs[k]);
  if (parent) parent.appendChild(el);
  return el;
}

function niceStep(span, count) {
  const raw = span / Math.max(1, count);
  const mag = Math.pow(10, Math.floor(Math.log10(raw)));
  const n = raw / mag;
  return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 2.5 ? 2.5 : n <= 5 ? 5 : 10) * mag;
}

function niceRange(lo, hi, count, pad) {
  if (!Number.isFinite(lo) || !Number.isFinite(hi)) return { lo: 0, hi: 1, step: 0.25 };
  if (hi - lo < pad) { const mid = (hi + lo) / 2; lo = mid - pad / 2; hi = mid + pad / 2; }
  const step = niceStep(hi - lo, count);
  return { lo: Math.floor(lo / step) * step, hi: Math.ceil(hi / step) * step, step };
}

function clock(ts) {
  const d = new Date(ts * 1000);
  return String(d.getHours()).padStart(2, "0") + ":" + String(d.getMinutes()).padStart(2, "0");
}

function clockSec(ts) {
  const d = new Date(ts * 1000);
  return clock(ts) + ":" + String(d.getSeconds()).padStart(2, "0");
}

// Spread end-of-line labels so they never overlap (min gap in px).
function spreadLabels(items, gap, top, bottom) {
  items.sort((a, b) => a.y - b.y);
  for (let i = 1; i < items.length; i++) {
    if (items[i].y - items[i - 1].y < gap) items[i].y = items[i - 1].y + gap;
  }
  const overflow = items.length ? items[items.length - 1].y - bottom : 0;
  if (overflow > 0) {
    for (const it of items) it.y -= overflow;
    for (let i = items.length - 2; i >= 0; i--) {
      if (items[i + 1].y - items[i].y < gap) items[i].y = items[i + 1].y - gap;
    }
  }
  for (const it of items) it.y = Math.max(top, it.y);
  return items;
}

class LineChart {
  // opts: { series: [{key,label,color,dash}], unit, digits, height, compact,
  //         yMin, yPad, refs: () => [{y,label}] }
  constructor(host, opts) {
    this.host = host;
    this.opts = Object.assign({ unit: "", digits: 1, height: 180, compact: false, yPad: 1 }, opts);
    this.rows = [];
    this.window = 300;
    host.classList.add("chart-host");
    this.svg = svgEl("svg", { class: "chart-svg", role: "img" }, host);
    this.tip = document.createElement("div");
    this.tip.className = "chart-tip";
    this.tip.hidden = true;
    host.appendChild(this.tip);
    this.hoverIdx = -1;
    const move = (e) => this.onMove(e);
    host.addEventListener("pointermove", move);
    host.addEventListener("pointerdown", move);
    host.addEventListener("pointerleave", () => this.clearHover());
    this.ro = new ResizeObserver(() => this.render());
    this.ro.observe(host);
  }

  setData(rows, windowSec) {
    this.rows = rows;
    if (windowSec) this.window = windowSec;
    this.render();
  }

  layout() {
    const c = this.opts.compact;
    const w = Math.max(200, this.host.clientWidth);
    const h = this.opts.height;
    return { w, h, l: c ? 4 : 40, r: c ? 4 : 58, t: c ? 6 : 10, b: c ? 6 : 24 };
  }

  visible() {
    const rows = this.rows;
    if (!rows.length) return [];
    const end = rows[rows.length - 1].t;
    const start = end - this.window;
    let i = rows.length - 1;
    while (i > 0 && rows[i - 1].t >= start) i--;
    return rows.slice(i);
  }

  render() {
    const o = this.opts;
    const L = this.layout();
    const svg = this.svg;
    svg.setAttribute("viewBox", `0 0 ${L.w} ${L.h}`);
    svg.setAttribute("width", L.w);
    svg.setAttribute("height", L.h);
    svg.textContent = "";
    const data = this.visible();
    this.view = data;
    if (data.length < 2) {
      svgEl("text", { x: L.w / 2, y: L.h / 2, class: "chart-empty", "text-anchor": "middle" }, svg).textContent = "等待数据…";
      return;
    }
    const t0 = data[data.length - 1].t - this.window;
    const t1 = data[data.length - 1].t;
    let lo = Infinity, hi = -Infinity;
    for (const r of data) for (const s of o.series) {
      const v = r[s.key];
      if (Number.isFinite(v)) { lo = Math.min(lo, v); hi = Math.max(hi, v); }
    }
    const refs = o.refs ? o.refs().filter((r) => Number.isFinite(r.y)) : [];
    for (const r of refs) { lo = Math.min(lo, r.y); hi = Math.max(hi, r.y); }
    if (Number.isFinite(o.yMin)) lo = Math.min(lo, o.yMin);
    const yr = niceRange(lo, hi, o.compact ? 2 : 4, o.yPad);
    const x = (t) => L.l + ((t - t0) / (t1 - t0)) * (L.w - L.l - L.r);
    const y = (v) => L.t + (1 - (v - yr.lo) / (yr.hi - yr.lo)) * (L.h - L.t - L.b);
    this.scale = { x, y, L, t0, t1 };

    if (!o.compact) {
      const grid = svgEl("g", { class: "chart-grid" }, svg);
      for (let v = yr.lo; v <= yr.hi + 1e-9; v += yr.step) {
        const yy = Math.round(y(v)) + 0.5;
        svgEl("line", { x1: L.l, x2: L.w - L.r, y1: yy, y2: yy, class: v === yr.lo ? "chart-base" : "" }, grid);
        const label = svgEl("text", { x: L.l - 6, y: yy + 4, "text-anchor": "end", class: "chart-tick" }, grid);
        label.textContent = (+v.toFixed(2)).toString();
      }
      const span = t1 - t0;
      const tickEvery = span <= 360 ? 60 : span <= 1000 ? 300 : 600;
      for (let t = Math.ceil(t0 / tickEvery) * tickEvery; t <= t1; t += tickEvery) {
        const xx = x(t);
        if (xx < L.l + 14 || xx > L.w - L.r - 14) continue;
        svgEl("text", { x: xx, y: L.h - 6, "text-anchor": "middle", class: "chart-tick" }, grid).textContent = clock(t);
      }
    }

    for (const r of refs) {
      const yy = y(r.y);
      svgEl("line", { x1: L.l, x2: L.w - L.r, y1: yy, y2: yy, class: "chart-ref" }, svg);
      if (!o.compact && r.label) {
        svgEl("text", { x: L.l + 4, y: yy - 4, class: "chart-ref-label" }, svg).textContent = r.label;
      }
    }

    const ends = [];
    for (const s of o.series) {
      let d = "";
      let pen = false;
      let last = null;
      for (const r of data) {
        const v = r[s.key];
        if (!Number.isFinite(v)) { pen = false; continue; }
        d += (pen ? "L" : "M") + x(r.t).toFixed(1) + " " + y(v).toFixed(1);
        pen = true;
        last = v;
      }
      if (!d) continue;
      const attrs = { d, class: "chart-line", stroke: s.color };
      if (s.dash) attrs["stroke-dasharray"] = s.dash;
      svgEl("path", attrs, svg);
      if (last !== null) ends.push({ s, y: y(last), v: last });
    }

    if (!o.compact && ends.length) {
      spreadLabels(ends, 13, L.t + 4, L.h - L.b);
      const g = svgEl("g", { class: "chart-endlabels" }, svg);
      for (const e of ends) {
        const xx = L.w - L.r + 6;
        svgEl("line", { x1: xx, x2: xx + 8, y1: e.y, y2: e.y, stroke: e.s.color, class: "chart-key" }, g);
        svgEl("text", { x: xx + 11, y: e.y + 4, class: "chart-endlabel" }, g).textContent = e.v.toFixed(o.digits);
      }
    }
    this.hoverLayer = svgEl("g", { class: "chart-hover" }, svg);
    if (this.hoverIdx >= 0) this.drawHover(this.hoverIdx);
  }

  onMove(e) {
    if (!this.view || this.view.length < 2 || !this.scale) return;
    const rect = this.svg.getBoundingClientRect();
    const px = e.clientX - rect.left;
    const { L, t0, t1 } = this.scale;
    const t = t0 + ((px - L.l) / (L.w - L.l - L.r)) * (t1 - t0);
    let best = 0, bestD = Infinity;
    this.view.forEach((r, i) => { const d = Math.abs(r.t - t); if (d < bestD) { bestD = d; best = i; } });
    this.hoverIdx = best;
    this.drawHover(best);
  }

  clearHover() {
    this.hoverIdx = -1;
    if (this.hoverLayer) this.hoverLayer.textContent = "";
    this.tip.hidden = true;
  }

  drawHover(i) {
    const r = this.view && this.view[i];
    if (!r || !this.hoverLayer) return;
    const { x, y, L } = this.scale;
    const g = this.hoverLayer;
    g.textContent = "";
    const xx = x(r.t);
    svgEl("line", { x1: xx, x2: xx, y1: L.t, y2: L.h - L.b, class: "chart-cross" }, g);
    const lines = [];
    for (const s of this.opts.series) {
      const v = r[s.key];
      if (!Number.isFinite(v)) continue;
      svgEl("circle", { cx: xx, cy: y(v), r: 4, fill: s.color, class: "chart-dot" }, g);
      lines.push(`<div class="tip-row"><i style="background:${s.color}"></i><span>${s.label}</span><b>${v.toFixed(this.opts.digits)} ${this.opts.unit}</b></div>`);
    }
    if (this.opts.extraTip) lines.push(this.opts.extraTip(r));
    this.tip.innerHTML = `<div class="tip-time">${clockSec(r.t)}</div>` + lines.join("");
    this.tip.hidden = false;
    const tw = this.tip.offsetWidth;
    const left = xx + 12 + tw > L.w ? xx - 12 - tw : xx + 12;
    this.tip.style.left = Math.max(0, left) + "px";
    this.tip.style.top = (this.opts.compact ? 0 : L.t) + "px";
  }
}

class StepChart {
  // Step curves: series [{label,color,points:[[x,y],...]}], x = temperature (℃), y = mA.
  constructor(host, opts) {
    this.host = host;
    this.opts = Object.assign({ height: 200, xMin: 30, xMax: 50 }, opts);
    this.series = [];
    this.marker = null;
    host.classList.add("chart-host");
    this.svg = svgEl("svg", { class: "chart-svg", role: "img" }, host);
    this.tip = document.createElement("div");
    this.tip.className = "chart-tip";
    this.tip.hidden = true;
    host.appendChild(this.tip);
    host.addEventListener("pointermove", (e) => this.onMove(e));
    host.addEventListener("pointerdown", (e) => this.onMove(e));
    host.addEventListener("pointerleave", () => { this.tip.hidden = true; if (this.hover) this.hover.textContent = ""; });
    this.ro = new ResizeObserver(() => this.render());
    this.ro.observe(host);
  }

  setData(series, marker) {
    this.series = series;
    this.marker = marker;
    this.render();
  }

  valueAt(points, xv) {
    let v = points.length ? points[0][1] : NaN;
    for (const [px, py] of points) if (xv >= px) v = py;
    return v;
  }

  render() {
    const o = this.opts;
    const w = Math.max(200, this.host.clientWidth);
    const h = o.height;
    const L = { l: 40, r: 12, t: 12, b: 26 };
    const svg = this.svg;
    svg.setAttribute("viewBox", `0 0 ${w} ${h}`);
    svg.setAttribute("width", w);
    svg.setAttribute("height", h);
    svg.textContent = "";
    if (!this.series.length) {
      svgEl("text", { x: w / 2, y: h / 2, class: "chart-empty", "text-anchor": "middle" }, svg).textContent = "兜底曲线尚未读取";
      return;
    }
    let hi = 0;
    for (const s of this.series) for (const p of s.points) hi = Math.max(hi, p[1]);
    const yr = niceRange(0, hi / 1000, 4, 1);
    const x = (v) => L.l + ((v - o.xMin) / (o.xMax - o.xMin)) * (w - L.l - L.r);
    const y = (a) => L.t + (1 - (a - yr.lo) / (yr.hi - yr.lo)) * (h - L.t - L.b);
    this.scale = { x, y, L, w, h };
    const grid = svgEl("g", { class: "chart-grid" }, svg);
    for (let v = yr.lo; v <= yr.hi + 1e-9; v += yr.step) {
      const yy = Math.round(y(v)) + 0.5;
      svgEl("line", { x1: L.l, x2: w - L.r, y1: yy, y2: yy, class: v === yr.lo ? "chart-base" : "" }, grid);
      svgEl("text", { x: L.l - 6, y: yy + 4, "text-anchor": "end", class: "chart-tick" }, grid).textContent = (+v.toFixed(1)).toString();
    }
    for (let t = Math.ceil(o.xMin / 2) * 2; t <= o.xMax; t += 2) {
      svgEl("text", { x: x(t), y: h - 8, "text-anchor": "middle", class: "chart-tick" }, grid).textContent = t + "°";
    }
    for (const s of this.series) {
      const pts = s.points.filter((p) => p[0] <= o.xMax);
      if (!pts.length) continue;
      let d = `M${x(o.xMin)} ${y(this.valueAt(s.points, o.xMin) / 1000)}`;
      for (const [px, py] of pts) {
        if (px <= o.xMin) continue;
        d += `H${x(px).toFixed(1)}V${y(py / 1000).toFixed(1)}`;
      }
      d += `H${x(o.xMax)}`;
      const attrs = { d, class: "chart-line", stroke: s.color };
      if (s.dash) attrs["stroke-dasharray"] = s.dash;
      svgEl("path", attrs, svg);
    }
    if (this.marker && Number.isFinite(this.marker.x)) {
      const mx = x(Math.min(o.xMax, Math.max(o.xMin, this.marker.x)));
      svgEl("line", { x1: mx, x2: mx, y1: L.t, y2: h - L.b, class: "chart-ref" }, svg);
      const anchor = mx > w - 90 ? "end" : "start";
      svgEl("text", { x: mx + (anchor === "end" ? -4 : 4), y: L.t + 10, "text-anchor": anchor, class: "chart-ref-label" }, svg).textContent = this.marker.label;
    }
    this.hover = svgEl("g", { class: "chart-hover" }, svg);
  }

  onMove(e) {
    if (!this.scale || !this.series.length) return;
    const { x, y, L, w, h } = this.scale;
    const rect = this.svg.getBoundingClientRect();
    const px = e.clientX - rect.left;
    const o = this.opts;
    const tv = Math.round((o.xMin + ((px - L.l) / (w - L.l - L.r)) * (o.xMax - o.xMin)) * 2) / 2;
    if (tv < o.xMin || tv > o.xMax) return;
    const xx = x(tv);
    this.hover.textContent = "";
    svgEl("line", { x1: xx, x2: xx, y1: L.t, y2: h - L.b, class: "chart-cross" }, this.hover);
    const rows = [];
    for (const s of this.series) {
      const v = this.valueAt(s.points, tv);
      if (!Number.isFinite(v)) continue;
      svgEl("circle", { cx: xx, cy: y(v / 1000), r: 4, fill: s.color, class: "chart-dot" }, this.hover);
      rows.push(`<div class="tip-row"><i style="background:${s.color}"></i><span>${s.label}</span><b>${(v / 1000).toFixed(1)} A</b></div>`);
    }
    this.tip.innerHTML = `<div class="tip-time">机身 ${tv.toFixed(1)} ℃</div>` + rows.join("");
    this.tip.hidden = false;
    const tw = this.tip.offsetWidth;
    this.tip.style.left = Math.max(0, xx + 12 + tw > w ? xx - 12 - tw : xx + 12) + "px";
    this.tip.style.top = L.t + "px";
  }
}

window.OucCharts = { LineChart, StepChart };
