// SPDX-License-Identifier: GPL-2.0-or-later
// OUC 0.2 WebUI. Talks to `oucd ctl …` through KernelSU's ksu.exec; falls back
// to a simulated backend (mock.js) when opened in a normal browser.
"use strict";

const MOD = "/data/adb/modules/ouc";
const OUCD = MOD + "/bin/oucd";
const $ = (id) => document.getElementById(id);
const SENSOR_ORDER = ["batt", "chg", "conn", "skin"];
const SENSOR_NAME = { batt: "电池", chg: "充电芯片", conn: "USB 接口", skin: "机身" };
const SERIES_VAR = { batt: "--s1", chg: "--s2", conn: "--s3", skin: "--s4" };
const SCENE_NAME = { screen_off: "息屏", screen_on: "亮屏", game: "游戏", cooler: "散热器" };
const LIMITER_NAME = { batt: "电池温度", chg: "充电芯片温度", conn: "USB 接口温度", skin: "机身温度", soc: "高电量恒压", max: "场景最大电流", envelope: "兜底曲线", none: "" };
const STATE = {
  full: { cls: "good", icon: "i-check", text: "满速" },
  regulating: { cls: "warning", icon: "i-thermo", text: "温控调节" },
  holding: { cls: "accent", icon: "i-thermo", text: "保持" },
  bypass: { cls: "accent", icon: "i-bypass", text: "旁路供电" },
  guard: { cls: "critical", icon: "i-shield", text: "硬上限保护" },
  fallback: { cls: "serious", icon: "i-alert", text: "保守模式" },
  stock: { cls: "", icon: "i-pause", text: "原厂模式" },
  disabled: { cls: "", icon: "i-pause", text: "模块已停用" },
  idle: { cls: "", icon: "i-plug", text: "未充电" },
  stopped: { cls: "serious", icon: "i-alert", text: "守护进程未运行" },
};
const MODE_DESC = {
  aggressive: "所有目标温度提高 2 ℃，但至少比硬上限低 2 ℃。驱动在电池 48 ℃ 以上才降流，硬上限不变。更快、更热，适合息屏放桌上充电。",
  smart: "按场景目标温度闭环调节：温度有余量就尽量快，接近目标提前减流。",
  balanced: "所有目标温度降低 2 ℃。更凉、略慢，适合夏天或长时间插电。",
  stock: "OUC 不调节：撤掉兜底曲线和限流投票，充电完全按原厂。监控数据照常显示。",
};

const app = {
  backend: null,
  demo: false,
  status: null,
  rows: [],
  cfg: null,
  draft: null,
  limits: null,
  defaults: null,
  envelope: null,
  events: [],
  eventsSeq: -1,
  tab: "overview",
  win: 300,
  prof: "screen_on",
  evFilter: "all",
  sess: null,
  sessN: 20,
  sessAt: 0,
  sessKey: "",
  charts: {},
  busy: false,
};

/* ---------- backend ---------- */

let callbackId = 0;
function ksuExec(command) {
  return new Promise((resolve, reject) => {
    const name = "__oucReply" + ++callbackId;
    const timer = setTimeout(() => { delete window[name]; reject(new Error("等待设备响应超时")); }, 15000);
    window[name] = (errno, stdout, stderr) => {
      clearTimeout(timer);
      delete window[name];
      if (errno === 0) resolve(stdout);
      else {
        const err = new Error((stderr || "").trim() || "命令失败（" + errno + "）");
        err.stdout = stdout;
        reject(err);
      }
    };
    try { window.ksu.exec(command, "{}", name); } catch (e) { clearTimeout(timer); delete window[name]; reject(e); }
  });
}

function loadScript(src) {
  return new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = src;
    s.onload = resolve;
    s.onerror = () => reject(new Error("无法加载 " + src));
    document.head.appendChild(s);
  });
}

async function initBackend() {
  if (window.ksu && typeof window.ksu.exec === "function") {
    app.backend = ksuExec;
    return;
  }
  await loadScript("mock.js");
  app.backend = window.OucMock.exec;
  app.demo = true;
}

function q(arg) {
  return "'" + String(arg).replace(/'/g, "'\\''") + "'";
}

async function ctl(...args) {
  const cmd = OUCD + " ctl " + args.map(q).join(" ");
  let out;
  try {
    out = await app.backend(cmd);
  } catch (e) {
    let msg = null;
    if (e.stdout) { try { msg = JSON.parse(e.stdout).error || null; } catch (_) { /* not JSON */ } }
    throw msg ? new Error(msg) : e;
  }
  if (args[0] === "history") return out;
  const j = JSON.parse(out);
  if (j && j.ok === false) throw new Error(j.error || "命令失败");
  return j;
}

/* ---------- helpers ---------- */

function css(name) { return getComputedStyle(document.documentElement).getPropertyValue(name).trim(); }
function amps(ma, digits) {
  if (!Number.isFinite(ma)) return "—";
  const a = ma / 1000;
  return a.toFixed(digits !== undefined ? digits : Math.abs(a) < 10 ? 2 : 1) + " A";
}
function deg(c, digits = 1) { return Number.isFinite(c) ? c.toFixed(digits) + " ℃" : "—"; }
function setText(id, text) {
  const el = $(id);
  const t = text === undefined || text === null || text === "" ? "—" : String(text);
  if (el && el.textContent !== t) el.textContent = t; // unchanged text stays quiet for aria-live
}
function el(tag, cls, text) { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; }
function icon(id) { const s = document.createElementNS("http://www.w3.org/2000/svg", "svg"); const u = document.createElementNS("http://www.w3.org/2000/svg", "use"); u.setAttribute("href", "#" + id); s.appendChild(u); return s; }
function deepCopy(o) { return JSON.parse(JSON.stringify(o)); }
function getPath(o, path) { return path.split(".").reduce((a, k) => (a == null ? a : a[k]), o); }
function setPath(o, path, v) { const ks = path.split("."); const last = ks.pop(); const t = ks.reduce((a, k) => a[k], o); t[last] = v; }

let toastTimer;
function toast(msg) {
  const t = $("toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 2600);
}

function banner(kind, msg, action) {
  const b = $("banner");
  const key = kind + "|" + msg + "|" + (action ? action.label : "");
  if (b.dataset.key === key) return; // polled every second; keep the button stable
  b.dataset.key = key;
  if (!msg) { b.hidden = true; return; }
  b.className = "banner " + kind;
  b.textContent = "";
  b.appendChild(icon(kind === "error" ? "i-alert" : "i-info"));
  b.appendChild(el("span", "", msg));
  if (action) {
    const btn = el("button", "btn small", action.label);
    btn.addEventListener("click", () => { btn.disabled = true; action.run().finally(() => { btn.disabled = false; }); });
    b.appendChild(btn);
  }
  b.hidden = false;
}

// Two-tap confirmation for destructive buttons (WebView confirm() is unreliable).
function armed(btn, label, action) {
  const original = btn.textContent;
  btn.addEventListener("click", async () => {
    if (btn.dataset.armed !== "1") {
      btn.dataset.armed = "1";
      btn.textContent = label;
      setTimeout(() => { btn.dataset.armed = ""; btn.textContent = original; }, 4000);
      return;
    }
    btn.dataset.armed = "";
    btn.textContent = original;
    await action();
  });
}

/* ---------- history ---------- */

function rowFromStatus(s) {
  const by = {};
  for (const x of s.sensors || []) by[x.id] = x.ok ? x.c : NaN;
  const b = s.battery || {}, c = s.control || {};
  return {
    t: s.ts,
    ibat: Number.isFinite(b.ibat_ma) ? b.ibat_ma / 1000 : NaN,
    target: Number.isFinite(c.target_ma) && s.state !== "idle" ? c.target_ma / 1000 : NaN,
    stock: Number.isFinite(c.stock_ma) ? c.stock_ma / 1000 : NaN,
    power: Number.isFinite(b.power_mw) ? b.power_mw / 1000 : NaN,
    batt: by.batt, chg: by.chg, conn: by.conn, skin: by.skin,
    soc: b.soc, state: s.state, scene: s.scene && s.scene.active,
  };
}

function parseHistory(csv) {
  const lines = csv.trim().split(/\r?\n/);
  if (lines.length < 2) return [];
  const head = lines[0].split(",");
  const idx = (k) => head.indexOf(k);
  const num = (a, k) => { const i = idx(k); return i < 0 || a[i] === "" ? NaN : Number(a[i]); };
  const out = [];
  for (let i = 1; i < lines.length; i++) {
    const a = lines[i].split(",");
    out.push({
      t: num(a, "ts"), ibat: num(a, "ibat_ma") / 1000, target: num(a, "target_ma") / 1000,
      stock: num(a, "stock_ma") / 1000, power: num(a, "power_mw") / 1000,
      batt: num(a, "batt_c"), chg: num(a, "chg_c"), conn: num(a, "conn_c"), skin: num(a, "skin_c"),
      soc: num(a, "soc"), state: a[idx("state")], scene: a[idx("scene")],
    });
  }
  return out.filter((r) => Number.isFinite(r.t));
}

function pushRow(r) {
  const last = app.rows[app.rows.length - 1];
  if (last && r.t <= last.t) return;
  app.rows.push(r);
  if (app.rows.length > 1800) app.rows.splice(0, app.rows.length - 1800);
}

function decimate(rows, win) {
  const stride = win > 900 ? 3 : win > 300 ? 2 : 1;
  if (stride === 1) return rows;
  return rows.filter((_, i) => i % stride === 0 || i === rows.length - 1);
}

/* ---------- overview ---------- */

function paintOverview(s) {
  const b = s.battery || {}, ch = s.charger || {}, c = s.control || {};
  const online = ch.online;
  const charging = online && Number.isFinite(b.ibat_ma) && b.ibat_ma > 0;
  setText("h-power", charging ? (b.power_mw / 1000).toFixed(1) : "0");
  const sub = [];
  if (Number.isFinite(b.ibat_ma)) sub.push("电池 " + amps(b.ibat_ma));
  if (Number.isFinite(b.vbat_mv)) sub.push((b.vbat_mv / 1000).toFixed(2) + " V");
  if (online && Number.isFinite(ch.vbus_mv)) sub.push("输入 " + (ch.vbus_mv / 1000).toFixed(1) + " V / " + amps(ch.ibus_ma));
  setText("h-sub", sub.join(" · "));
  setText("h-proto", online ? ch.label || ch.proto : "未接充电器");
  const pathName = { cp: "电荷泵", buck: "Buck", none: "—" }[ch.path] || "—";
  const pathEl = $("h-path");
  pathEl.hidden = !online;
  const q = s.kpm && s.kpm.qc3b;
  pathEl.textContent = !(q && q.active) ? pathName
    : Number.isFinite(q.delta_mv) && q.delta_mv > 0 ? pathName + " · 升压 +" + q.delta_mv + " mV" : pathName + " · 升压中";
  $("h-proto").className = "chip" + (online ? " accent" : "");
  const soc = Number.isFinite(b.soc) ? b.soc : 0;
  setText("h-soc", Number.isFinite(b.soc) ? String(b.soc) : "—");
  $("ring-bar").setAttribute("stroke-dashoffset", (263.9 * (1 - soc / 100)).toFixed(1));
  setText("h-status", { charging: "充电中", full: "已充满", discharging: "放电中", not_charging: "未充电" }[b.status] || (online ? "已连接" : "未充电"));

  const key = s.daemon && s.daemon.state === "stopped" ? "stopped" : s.state;
  const st = STATE[key] || { cls: "", icon: "i-info", text: s.state || "—" };
  const chip = $("s-chip");
  chip.className = "chip " + st.cls;
  chip.querySelector("use").setAttribute("href", "#" + st.icon);
  const chipText = chip.querySelector("span");
  if (chipText.textContent !== st.text) chipText.textContent = st.text; // aria-live: announce changes only
  const lim = LIMITER_NAME[c.limiter] || "";
  const limText = lim && ["regulating", "holding", "full", "guard"].includes(s.state)
    ? "限制因素：" + lim + (Number.isFinite(c.headroom_c) && s.state !== "guard" && c.limiter !== "soc" && c.limiter !== "max" && c.limiter !== "envelope" ? " · 余量 " + c.headroom_c.toFixed(1) + " ℃" : "")
    : "";
  setText("s-limiter", limText || " ");
  setText("s-reason", s.reason);

  const scale = Math.max(1000, c.max_ma || 0, c.stock_ma || 0, b.ibat_ma || 0, c.target_ma || 0);
  const pct = (v) => (Number.isFinite(v) ? Math.max(0, Math.min(100, (v / scale) * 100)) : 0) + "%";
  const showTarget = online && s.state !== "idle" && s.state !== "stock" && s.state !== "disabled";
  $("m-fill").style.width = showTarget ? pct(c.target_ma) : "0%";
  $("m-actual").style.left = pct(Math.max(0, b.ibat_ma || 0));
  $("m-stock").style.left = pct(c.stock_ma);
  $("m-stock").hidden = !Number.isFinite(c.stock_ma);
  setText("m-target", showTarget ? amps(c.target_ma) : "不限制");
  setText("m-actual-v", amps(b.ibat_ma));
  setText("m-stock-v", amps(c.stock_ma));

  paintTiles(s);

  const sc = s.scene || {};
  for (const btn of $("scene-seg").children) {
    const on = btn.dataset.scene === sc.active;
    btn.classList.toggle("on", on);
    btn.textContent = "";
    if (on) btn.appendChild(el("span", "dot"));
    btn.appendChild(document.createTextNode(SCENE_NAME[btn.dataset.scene]));
  }
  setText("sc-pkg", sc.top_pkg || "—");
  const coolerVal = app.cfg ? app.cfg.cooler : sc.cooler;
  for (const btn of $("cooler-seg").children) btn.classList.toggle("on", btn.dataset.cooler === coolerVal);

  const bp = s.bypass || {};
  const tog = $("bp-toggle");
  tog.disabled = !bp.supported || app.busy;
  if (document.activeElement !== tog) tog.checked = !!bp.enabled;
  setText("bp-desc", bp.supported ? bp.reason : "本机驱动不支持");
  setText("bp-state", bp.active ? "旁路中 · 电池 " + amps(b.ibat_ma) : bp.enabled ? "待命（条件未满足）" : "未启用");
}

function paintTiles(s) {
  const host = $("temps");
  const lim = s.control && s.control.limiter;
  const sensors = SENSOR_ORDER.map((id) => (s.sensors || []).find((x) => x.id === id) || { id, label: SENSOR_NAME[id], ok: false });
  if (host.children.length !== sensors.length) {
    host.textContent = "";
    for (const x of sensors) {
      const t = el("div", "card tile");
      t.dataset.id = x.id;
      t.innerHTML = `<div class="tile-head"><span class="t-name"></span><span class="tag" hidden>限制中</span></div>
        <div class="tile-value num"><span class="t-val">—</span><small>℃</small></div>
        <div class="zone-wrap"><div class="zone"><i class="z-ok"></i><i class="z-warn"></i><i class="z-hot"></i></div><div class="zone-mark"></div></div>
        <div class="tile-meta num"><span class="t-set"></span><span class="t-rate"></span></div>`;
      host.appendChild(t);
    }
  }
  sensors.forEach((x, i) => {
    const t = host.children[i];
    t.querySelector(".t-name").textContent = x.label || SENSOR_NAME[x.id];
    const limiting = lim === x.id && ["regulating", "holding", "guard"].includes(s.state);
    t.classList.toggle("limiting", limiting);
    t.querySelector(".tag").hidden = !limiting;
    t.querySelector(".t-val").textContent = x.ok && Number.isFinite(x.c) ? x.c.toFixed(1) : "—";
    t.querySelector(".t-set").textContent = Number.isFinite(x.set) ? "目标 " + x.set + " ℃ · 上限 " + x.hard + " ℃" : "";
    const r = x.rate;
    t.querySelector(".t-rate").textContent = Number.isFinite(r) && x.ok ? (r > 0.05 ? "↑ " : r < -0.05 ? "↓ " : "→ ") + Math.abs(r).toFixed(1) + " ℃/分" : "";
    paintZone(t, x);
  });
}

function zoneScale(x) {
  const hi = (x.hard || 50) + 4;
  const lo = Math.min(25, (x.set || 30) - 12);
  return { lo, hi };
}

function paintZone(container, x) {
  const { lo, hi } = zoneScale(x);
  const pos = (v) => Math.max(0, Math.min(100, ((v - lo) / (hi - lo)) * 100));
  const ok = container.querySelector(".z-ok"), warn = container.querySelector(".z-warn"), hot = container.querySelector(".z-hot");
  const pSet = pos(x.set), pHard = pos(x.hard);
  ok.style.width = pSet + "%";
  warn.style.left = pSet + "%";
  warn.style.width = Math.max(0, pHard - pSet) + "%";
  hot.style.left = pHard + "%";
  hot.style.width = 100 - pHard + "%";
  const m = container.querySelector(".zone-mark");
  m.hidden = !(x.ok && Number.isFinite(x.c));
  m.style.left = pos(x.c) + "%";
}

/* ---------- charts ---------- */

function legend(host, items) {
  host.textContent = "";
  for (const it of items) {
    const s = el("span");
    const i = el("i", it.dash ? "dash" : it.ref ? "ref" : "");
    if (it.color) { i.style.background = it.color; i.style.color = it.color; }
    s.appendChild(i);
    s.appendChild(document.createTextNode(it.label));
    host.appendChild(s);
  }
}

function initCharts() {
  const { LineChart, StepChart } = window.OucCharts;
  const colors = () => ({ s1: css("--s1"), s2: css("--s2"), s3: css("--s3"), s4: css("--s4") });
  const c = colors();
  app.charts.spark = new LineChart($("spark"), {
    series: [{ key: "power", label: "电池功率", color: c.s1 }], unit: "W", digits: 1, height: 64, compact: true, yMin: 0, yPad: 2,
  });
  const curSeries = [
    { key: "ibat", label: "实际", color: c.s1 },
    { key: "target", label: "OUC 允许", color: c.s2, dash: "6 4" },
    { key: "stock", label: "原厂（估）", color: c.s3, dash: "2 4" },
  ];
  app.charts.current = new LineChart($("c-current"), { series: curSeries, unit: "A", digits: 2, height: 190, yMin: 0, yPad: 1 });
  legend($("lg-current"), curSeries.map((s) => ({ label: s.label, color: s.color, dash: !!s.dash })));
  const tSeries = SENSOR_ORDER.map((id) => ({ key: id, label: SENSOR_NAME[id], color: css(SERIES_VAR[id]) }));
  app.charts.temp = new LineChart($("c-temp"), {
    series: tSeries, unit: "℃", digits: 1, height: 210, yPad: 4,
    refs: () => {
      const s = app.status;
      if (!s) return [];
      const lim = s.control && s.control.limiter;
      const x = (s.sensors || []).find((y) => y.id === lim) || (s.sensors || []).find((y) => y.id === "batt");
      return x && Number.isFinite(x.set) ? [{ y: x.set, label: x.label + "目标 " + x.set + " ℃" }] : [];
    },
  });
  legend($("lg-temp"), tSeries.map((s) => ({ label: s.label, color: s.color })).concat([{ label: "限制因素的目标温度", ref: true }]));
  app.charts.env = new StepChart($("c-env"), { height: 200, xMin: 30, xMax: 50 });
  legend($("lg-env"), [{ label: "OUC 兜底", color: c.s1 }, { label: "原厂", color: c.s2, dash: true }]);
}

function paintCharts() {
  if (!app.charts.current) return;
  const rows = decimate(app.rows, app.win);
  app.charts.current.setData(rows, app.win);
  app.charts.temp.setData(rows, app.win);
  const s = app.status;
  if (s) {
    const lim = s.control && s.control.limiter;
    const x = (s.sensors || []).find((y) => y.id === lim);
    setText("temp-note", x && ["regulating", "holding", "guard"].includes(s.state) ? "当前由" + x.label + "温度限制电流。" : "当前没有温度在限制电流。");
    paintTargets(s);
  }
  paintEnvelope();
  paintTable();
}

function paintEnvelope() {
  const e = app.envelope;
  if (!e) { app.charts.env.setData([], null); return; }
  setText("env-file", (e.scene_file || "") + (e.demo ? " · 演示数据" : ""));
  const skin = app.status && (app.status.sensors || []).find((x) => x.id === "skin");
  app.charts.env.setData(
    [{ label: "OUC 兜底", color: css("--s1"), points: e.ouc || [] }, { label: "原厂", color: css("--s2"), dash: "6 4", points: e.stock || [] }],
    skin && skin.ok ? { x: skin.c, label: "机身 " + skin.c.toFixed(1) + " ℃" } : null,
  );
}

function paintTargets(s) {
  setText("tg-scene", SCENE_NAME[s.scene && s.scene.active] || "");
  const host = $("target-bars");
  const sensors = SENSOR_ORDER.map((id) => (s.sensors || []).find((x) => x.id === id)).filter(Boolean);
  if (host.children.length !== sensors.length) {
    host.textContent = "";
    for (let i = 0; i < sensors.length; i++) {
      const r = el("div", "bar-row");
      r.innerHTML = `<div class="bar-head"><span class="b-name"></span><b class="b-val num"></b></div>
        <div class="zone-wrap"><div class="zone"><i class="z-ok"></i><i class="z-warn"></i><i class="z-hot"></i></div><div class="zone-mark"></div></div>
        <div class="bar-scale"><span class="b-set"></span><span class="b-hard"></span></div>`;
      host.appendChild(r);
    }
  }
  sensors.forEach((x, i) => {
    const r = host.children[i];
    const { lo, hi } = zoneScale(x);
    r.querySelector(".b-name").textContent = x.label;
    r.querySelector(".b-val").textContent = (x.ok ? x.c.toFixed(1) : "—") + " / " + x.set + " ℃";
    r.querySelector(".b-set").textContent = "目标 " + x.set + "°";
    r.querySelector(".b-hard").textContent = "上限 " + x.hard + "°";
    const at = (v) => Math.max(8, Math.min(92, ((v - lo) / (hi - lo)) * 100)) + "%";
    r.querySelector(".b-set").style.left = at(x.set);
    r.querySelector(".b-hard").style.left = at(x.hard);
    paintZone(r, x);
  });
}

function paintTable() {
  const tbl = $("tbl");
  if (!tbl.closest("details").open) return;
  const cols = [["时间", (r) => new Date(r.t * 1000).toTimeString().slice(0, 8)], ["功率 W", (r) => fmt(r.power, 1)], ["电流 A", (r) => fmt(r.ibat, 2)], ["允许 A", (r) => fmt(r.target, 2)],
    ["电池", (r) => fmt(r.batt, 1)], ["芯片", (r) => fmt(r.chg, 1)], ["接口", (r) => fmt(r.conn, 1)], ["机身", (r) => fmt(r.skin, 1)]];
  tbl.tHead.innerHTML = "<tr>" + cols.map((c) => `<th>${c[0]}</th>`).join("") + "</tr>";
  tbl.tBodies[0].innerHTML = app.rows.slice(-20).reverse().map((r) => "<tr>" + cols.map((c) => `<td>${c[1](r)}</td>`).join("") + "</tr>").join("");
}
function fmt(v, d) { return Number.isFinite(v) ? v.toFixed(d) : "—"; }

/* ---------- policy ---------- */

const PROFILE_FIELDS = [
  { k: "batt", label: "电池目标", unit: "℃", step: 0.5, hint: "锂电池长期在 45 ℃ 以上充电会加速老化；驱动在 48 ℃ 以上自动降流。" },
  { k: "skin", label: "机身目标", unit: "℃", step: 0.5, hint: "机身表面估算温度（与 mi_thermald 同一个值），决定手持是否烫手。" },
  { k: "conn", label: "USB 接口目标", unit: "℃", step: 0.5, hint: "接口过热多半是线材或接触不良；驱动在 60–65 ℃ 会直接断开充电。" },
  { k: "chg", label: "充电芯片目标", unit: "℃", step: 0.5, hint: "充电芯片附近的板温。" },
  { k: "max_ma", label: "最大电流", unit: "A", step: 500, scale: 1000, hint: "该场景 OUC 允许的最大电池电流；实际还受充电器和驱动限制。" },
];

const BOOST_FIELDS = [
  { k: "pd_in_ma", label: "PD 输入电流上限", hint: "9 V 下 3 A 约 27 W。原厂取它和充电器声明的档位电流中较小的一个，不会超过充电器能力。" },
  { k: "pd_chg_ma", label: "PD 电池电流上限", hint: "Buck 通路的电池电流，原厂 Buck 上限 4 A。" },
  { k: "qc2_in_ma", label: "QC2 输入电流上限", hint: "充电器撑不住会塌压；60 秒内 4 次低于 7.6 V，本次插入自动停止提升。" },
  { k: "qc2_chg_ma", label: "QC2 电池电流上限" },
  { k: "qc3_in_ma", label: "QC3 A 类输入电流上限" },
];

const QC3B_FIELDS = [
  { k: "qc3b_ibus_ma", label: "充电器电流上限", hint: "充电器一侧的电流（电池侧约为两倍）。超过充电器额定会塌压，自动停止升压；不确定时保持 2.5 A（原厂上限）。" },
];

function slider(path, def) {
  const range = def.range;
  const wrap = el("div", "field");
  const val = getPath(app.draft, path);
  const saved = getPath(app.cfg, path);
  const scale = def.scale || 1;
  const show = (v) => (scale === 1 ? Number(v).toFixed(def.step < 1 ? 1 : 0) : (v / scale).toFixed(1)) + " " + def.unit;
  wrap.innerHTML = `<div class="field-head"><label></label><output class="num"></output></div>
    <input type="range"><div class="range-ends"><span></span><span></span></div>${def.hint ? '<div class="hint"></div>' : ""}`;
  wrap.querySelector("label").textContent = def.label;
  const out = wrap.querySelector("output");
  const input = wrap.querySelector("input");
  input.min = range[0]; input.max = range[1]; input.step = def.step; input.value = val;
  input.setAttribute("aria-label", def.label);
  const ends = wrap.querySelectorAll(".range-ends span");
  ends[0].textContent = show(range[0]);
  ends[1].textContent = show(range[1]);
  if (def.hint) wrap.querySelector(".hint").textContent = def.hint;
  const sync = () => {
    out.textContent = show(input.value);
    out.classList.toggle("changed", Number(input.value) !== saved);
  };
  input.addEventListener("input", () => { setPath(app.draft, path, Number(input.value)); sync(); updateSaveBar(); });
  sync();
  return wrap;
}

function renderPolicy() {
  if (!app.cfg) return;
  const d = app.draft, L = app.limits;
  for (const b of $("mode-seg").children) b.classList.toggle("on", b.dataset.mode === app.cfg.mode);
  setText("mode-desc", MODE_DESC[app.cfg.mode]);
  for (const b of $("prof-seg").children) b.classList.toggle("on", b.dataset.prof === app.prof);

  const pf = $("prof-fields");
  pf.textContent = "";
  for (const f of PROFILE_FIELDS) pf.appendChild(slider(`profiles.${app.prof}.${f.k}`, Object.assign({ range: L.profiles[f.k] }, f)));

  const hf = $("hard-fields");
  hf.textContent = "";
  for (const id of SENSOR_ORDER) hf.appendChild(slider(`hard.${id}`, { label: SENSOR_NAME[id], unit: "℃", step: 0.5, range: L.hard[id] }));

  const tf = $("taper-fields");
  tf.textContent = "";
  tf.appendChild(slider("soc_taper.start", { label: "从电量", unit: "%", step: 1, range: L.soc_taper.start }));
  tf.appendChild(slider("soc_taper.delta_c", { label: "电池目标再降", unit: "℃", step: 0.5, range: L.soc_taper.delta_c }));

  const bf = $("bypass-fields");
  bf.textContent = "";
  bf.appendChild(slider("bypass.soc_min", { label: "最低电量", unit: "%", step: 1, range: L.bypass.soc_min, hint: "电量低于此值时照常充电，不旁路。" }));

  const xf = $("boost-fields");
  xf.textContent = "";
  if (L.boost && d.boost) {
    for (const f of BOOST_FIELDS) {
      if (L.boost[f.k]) xf.appendChild(slider(`boost.${f.k}`, Object.assign({ unit: "A", step: 100, scale: 1000, range: L.boost[f.k] }, f)));
    }
  }
  renderQc3b();
  for (const box of document.querySelectorAll("#view-policy input[type=checkbox][data-key]")) box.checked = !!getPath(d, box.dataset.key);

  renderApps();
  updateSaveBar();
}

function renderApps() {
  const host = $("apps");
  host.textContent = "";
  const list = app.draft.game_apps || [];
  if (!list.length) host.appendChild(el("span", "muted small", "列表为空"));
  list.forEach((pkg, i) => {
    const c = el("span", "app-chip");
    c.appendChild(el("span", "", pkg));
    const x = el("button");
    x.setAttribute("aria-label", "移除 " + pkg);
    x.appendChild(icon("i-x"));
    x.querySelector("svg").style.cssText = "width:14px;height:14px";
    x.addEventListener("click", () => { app.draft.game_apps.splice(i, 1); renderApps(); updateSaveBar(); });
    c.appendChild(x);
    host.appendChild(c);
  });
}

const PKG_RE = /^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$/;
function addApp(pkg) {
  pkg = (pkg || "").trim();
  if (!PKG_RE.test(pkg)) { toast("包名格式不对"); return false; }
  if (app.draft.game_apps.includes(pkg)) { toast("已在列表里"); return false; }
  if (app.draft.game_apps.length >= 64) { toast("最多 64 个"); return false; }
  app.draft.game_apps.push(pkg);
  renderApps();
  updateSaveBar();
  return true;
}

function changes() {
  const out = [];
  const walk = (a, b, prefix) => {
    for (const k of Object.keys(a)) {
      const p = prefix ? prefix + "." + k : k;
      if (["v", "mode", "cooler"].includes(p)) continue;
      const va = a[k], vb = b ? b[k] : undefined;
      if (Array.isArray(va)) { if (JSON.stringify(va) !== JSON.stringify(vb)) out.push([p, va.join(",")]); }
      else if (va && typeof va === "object") walk(va, vb, p);
      else if (va !== vb) out.push([p, typeof va === "boolean" ? (va ? "1" : "0") : String(va)]);
    }
  };
  if (app.draft && app.cfg) walk(app.draft, app.cfg, "");
  return out;
}

function updateSaveBar() {
  const n = changes().length;
  $("save-bar").hidden = n === 0;
  setText("save-count", n + " 项未保存");
}

async function save() {
  const ch = changes();
  if (!ch.length) return;
  $("btn-save").disabled = true;
  try {
    const r = await ctl("config", "set", ...ch.map(([k, v]) => k + "=" + v));
    app.cfg = r.config;
    app.draft = deepCopy(r.config);
    renderPolicy();
    toast("已保存，下一轮控制即生效");
  } catch (e) {
    toast("保存失败：" + e.message);
  } finally {
    $("btn-save").disabled = false;
  }
}

async function loadConfig() {
  const r = await ctl("config", "get");
  app.cfg = r.config;
  app.limits = r.limits;
  app.defaults = r.defaults;
  if (!app.draft || !changes().length) app.draft = deepCopy(r.config);
  renderPolicy();
}

async function command(label, ...args) {
  if (app.busy) return;
  app.busy = true;
  try {
    await ctl(...args);
    toast(label);
    await Promise.all([loadConfig(), poll()]);
  } catch (e) {
    toast("失败：" + e.message);
  } finally {
    app.busy = false;
  }
}

// The supervisor detaches itself (new session, root cgroup), so clearing the
// manager from recents does not take it down.
async function startDaemon() {
  if (app.demo) { toast("演示模式：不执行"); return; }
  try {
    await app.backend("/system/bin/sh " + MOD + "/bin/oucd-supervisor.sh </dev/null >/dev/null 2>&1 &");
    toast("已启动，几秒后刷新状态");
  } catch (e) {
    toast("启动失败：" + e.message);
  }
}

/* ---------- boost ---------- */

function paintBoost(s) {
  const k = s.kpm;
  let text = "—";
  if (k && !k.enabled) text = "未启用";
  else if (k && !k.loaded) text = "内核补丁未加载";
  else if (k && k.outdated) text = "内核补丁版本过旧，重启手机后加载新版";
  else if (k && k.hooked === null) text = "内核补丁状态读取失败，本轮不做修改";
  else if (k && !k.hooked) text = "内核补丁未挂钩（签名不符，不做任何修改）";
  else if (k && k.lease) text = k.reason || "正在提升";
  else if (k) text = k.reason || "未提升";
  setText("boost-desc", text);
  paintQc3b(k);
}

// QC3 B voltage tiers come from limits.boost.qc3b_vmax_mv (a list); the block
// stays hidden against an oucd that doesn't report them.
function renderQc3b() {
  const L = app.limits, d = app.draft;
  const tiers = L && L.boost && L.boost.qc3b_vmax_mv;
  const block = $("qc3b-block");
  block.hidden = !(Array.isArray(tiers) && tiers.length && d.boost && "qc3b_vmax_mv" in d.boost);
  if (block.hidden) return;

  const seg = $("qc3b-vseg");
  const cur = d.boost.qc3b_vmax_mv, saved = app.cfg.boost && app.cfg.boost.qc3b_vmax_mv;
  seg.textContent = "";
  for (const mv of tiers) {
    const b = el("button", mv === cur ? "on" : "", (mv / 1000).toFixed(1) + " V");
    b.type = "button";
    b.setAttribute("role", "radio");
    b.setAttribute("aria-checked", String(mv === cur));
    b.addEventListener("click", () => { d.boost.qc3b_vmax_mv = mv; renderQc3b(); updateSaveBar(); });
    seg.appendChild(b);
  }
  const out = $("qc3b-vout");
  out.textContent = (cur / 1000).toFixed(1) + " V";
  out.classList.toggle("changed", cur !== saved);

  const qf = $("qc3b-fields");
  qf.textContent = "";
  for (const f of QC3B_FIELDS) {
    if (L.boost[f.k]) qf.appendChild(slider(`boost.${f.k}`, Object.assign({ unit: "A", step: 100, scale: 1000, range: L.boost[f.k] }, f)));
  }
  paintQc3b(app.status && app.status.kpm);
}

function paintQc3b(k) {
  const live = $("qc3b-live");
  const q = k && k.qc3b;
  if (!q) { live.textContent = "仅在插入 QC3 B 类充电器时工作"; live.classList.remove("on"); return; }
  const parts = [];
  if (q.active) parts.push(Number.isFinite(q.delta_mv) && q.delta_mv > 0 ? "已抬高 +" + q.delta_mv + " mV" : "升压中");
  if (Number.isFinite(q.vbus_mv) && q.vbus_mv > 0) parts.push("VBUS " + (q.vbus_mv / 1000).toFixed(2) + " V");
  if (Number.isFinite(q.ibus_ma) && q.ibus_ma > 0) parts.push("IBUS " + (q.ibus_ma / 1000).toFixed(2) + " A");
  parts.push(q.reason || (q.lease ? "升压待命" : "未升压"));
  live.textContent = parts.join(" · ");
  live.classList.toggle("on", !!(q.lease || q.active));
}

/* ---------- log ---------- */

async function loadEvents() {
  try {
    app.events = await ctl("events", "200");
    paintEvents();
  } catch (e) { /* keep last */ }
}

function paintEvents() {
  const host = $("events");
  host.textContent = "";
  const list = app.events.filter((e) => app.evFilter === "all" || e.level === app.evFilter || (app.evFilter === "guard" && e.level === "error")).slice().reverse();
  if (!list.length) { host.appendChild(el("li", "empty", "暂无事件")); host.firstChild.style.display = "block"; return; }
  for (const e of list.slice(0, 150)) {
    const li = el("li", "ev-" + e.level);
    li.appendChild(icon(e.level === "guard" ? "i-shield" : e.level === "warn" || e.level === "error" ? "i-alert" : "i-info"));
    li.appendChild(el("span", "", e.msg));
    const t = el("time", "", new Date(e.ts * 1000).toTimeString().slice(0, 8));
    li.appendChild(t);
    host.appendChild(li);
  }
}

/* ---------- charge sessions ---------- */

// `oucd ctl sessions [N]` lists the recorded charge sessions; the card stays
// hidden against an oucd without the command.
const SESS_TIERS = [256, 512, 1024, 2048];
const MIB = 1024 * 1024;
const PROTO_NAME = { mipps: "小米 MiPPS", pps: "PD PPS", pd: "PD 固定档", qc3b: "QC3 B 类", qc35: "QC3.5", qc3a: "QC3 A 类", qc2: "QC2", dcp: "DCP", sdp: "电脑 USB (SDP)", cdp: "CDP", unknown: "未知" };
// KPM safe exit triggers, as printed in "ouc: QC3 B safe exit (<trigger>, ...".
const EXIT_NAME = { soc: "电量到 85 %", vbat: "电池电压接近满充", vbus: "电压超限", ibat: "电池电流超限", ibus: "输入电流超限", power: "功率超限", "lease end": "升压结束" };

function bytes(n) {
  if (!Number.isFinite(n) || n < 0) return "—";
  if (n < MIB) return Math.max(1, Math.round(n / 1024)) + " KB";
  if (n < 1024 * MIB) return (n / MIB).toFixed(n < 10 * MIB ? 1 : 0) + " MB";
  return (n / 1024 / MIB).toFixed(2) + " GB";
}
function capText(mb) { return mb >= 1024 ? +(mb / 1024).toFixed(1) + " GB" : mb + " MB"; }
function span(s) {
  if (!Number.isFinite(s) || s < 0) return "—";
  const m = Math.round(s / 60);
  if (m < 1) return Math.round(s) + " 秒";
  return m < 60 ? m + " 分" : Math.floor(m / 60) + " 时 " + String(m % 60).padStart(2, "0") + " 分";
}
function when(ts) {
  if (!Number.isFinite(ts)) return "—";
  const d = new Date(ts * 1000), now = new Date();
  const hm = String(d.getHours()).padStart(2, "0") + ":" + String(d.getMinutes()).padStart(2, "0");
  const day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 86400000);
  if (diff === 0) return "今天 " + hm;
  if (diff === 1) return "昨天 " + hm;
  const md = d.getMonth() + 1 + "-" + String(d.getDate()).padStart(2, "0");
  return (d.getFullYear() === now.getFullYear() ? md : d.getFullYear() + "-" + md) + " " + hm;
}
// A line of label + bold value pieces, text only (labels come from the charger).
function meta(parts) {
  const m = el("div", "sess-meta");
  for (const [k, v] of parts) {
    if (v === null || v === undefined || v === "") continue;
    const s = el("span", "", k ? k + " " : "");
    s.appendChild(el("b", "", v));
    m.appendChild(s);
  }
  return m;
}

async function loadSessions() {
  if (app.sessLoading) return;
  app.sessLoading = true;
  try {
    app.sess = await ctl("sessions", String(app.sessN));
    app.sessAt = Date.now();
    $("sess-card").hidden = false;
    paintSessions();
  } catch (e) {
    if (!app.sess) $("sess-card").hidden = true;
  } finally {
    app.sessLoading = false;
  }
}

function paintSessions() {
  const r = app.sess;
  if (!r) return;
  const tog = $("sess-toggle");
  if (document.activeElement !== tog) tog.checked = !!r.enabled;
  tog.disabled = app.busy;
  const a = r.active;
  $("sess-live").hidden = !a;
  setText("sess-desc", !r.enabled ? "已关闭，已有的记录保留"
    : r.low_space ? "手机剩余空间不足，暂停记录"
    : a ? "正在记录 " + (a.label || "充电器") + " · " + span(Date.now() / 1000 - a.start_ts) + " · " + (a.rows || 0) + " 行"
    : "插上充电器时自动开始");

  const cap = (r.max_mb || 2048) * MIB;
  const used = r.used_bytes || 0;
  const pct = Math.max(0, Math.min(100, (used / cap) * 100));
  setText("sess-used", "已用 " + bytes(used));
  setText("sess-cap", "上限 " + capText(r.max_mb || 2048) + " · " + (r.count || 0) + " 次充电");
  const fill = $("sess-fill");
  fill.style.width = (used > 0 ? Math.max(pct, 1.5) : 0) + "%";
  fill.classList.toggle("warn", pct >= 90);
  $("sess-bar").setAttribute("aria-label", "记录占用 " + bytes(used) + "，上限 " + capText(r.max_mb || 2048));
  const note = [];
  if (r.low_space) note.push("剩余空间不到 1 GB，已暂停记录");
  else if (Number.isFinite(r.free_bytes)) note.push("手机剩余 " + bytes(r.free_bytes));
  if (r.kmsg === false) note.push("读不到内核日志，只记录数据");
  const noteEl = $("sess-note");
  noteEl.textContent = note.join(" · ");
  noteEl.classList.toggle("serious", !!r.low_space);

  const tiers = SESS_TIERS.includes(r.max_mb) || !Number.isFinite(r.max_mb) ? SESS_TIERS : SESS_TIERS.concat([r.max_mb]).sort((x, y) => x - y);
  const seg = $("sess-max-seg");
  seg.textContent = "";
  for (const mb of tiers) {
    const b = el("button", mb === r.max_mb ? "on" : "", capText(mb));
    b.type = "button";
    b.setAttribute("role", "radio");
    b.setAttribute("aria-checked", String(mb === r.max_mb));
    b.disabled = app.busy;
    b.addEventListener("click", () => { if (mb !== r.max_mb) setLog("log.max_mb", mb, "记录空间上限：" + capText(mb)); });
    seg.appendChild(b);
  }
  setText("sess-max-out", capText(r.max_mb || 2048));

  const host = $("sessions");
  const open = new Set([...host.querySelectorAll("details[open]")].map((d) => d.dataset.id));
  host.textContent = "";
  const list = r.sessions || [];
  if (!list.length) host.appendChild(el("li", "empty", r.enabled ? "还没有记录，下次插上充电器就会开始" : "没有记录"));
  for (const x of list) host.appendChild(sessionItem(x, open.has(x.id)));
  $("sess-more").hidden = !(list.length >= app.sessN && (r.count || 0) > list.length && app.sessN < 200);
  $("btn-sess-clear").disabled = !(r.count > 0);
}

function sessionItem(x, open) {
  const li = el("li");
  const d = el("details");
  d.dataset.id = x.id || "";
  d.open = open;
  const sum = el("summary");
  const protos = (Array.isArray(x.protos) ? x.protos : []).filter((p) => p && p !== "none").map((p) => PROTO_NAME[p] || p);
  sum.appendChild(el("div", "sess-title", x.label || protos.join(" / ") || "未知充电器"));
  sum.appendChild(el("div", "sess-when", when(x.start_ts)));
  const soc = Number.isFinite(x.soc_start) && Number.isFinite(x.soc_end) ? x.soc_start + " → " + x.soc_end + " %" : null;
  const wh = Number.isFinite(x.mwh_in) && x.mwh_in > 0 ? (x.mwh_in / 1000).toFixed(1) + " Wh" : null;
  sum.appendChild(meta([
    ["电量", soc], ["", span(x.duration_s)], ["充入", wh],
    ["平均", Number.isFinite(x.avg_mw) && x.avg_mw > 0 ? (x.avg_mw / 1000).toFixed(1) + " W" : null],
    ["电池最高", Number.isFinite(x.max_batt_c) ? x.max_batt_c.toFixed(1) + " ℃" : null],
  ]));
  const tags = el("div", "sess-tags");
  const q = x.qc3b;
  if (q && q.raised) tags.appendChild(el("span", "chip accent", "QC3 B 升压"));
  if (q && q.exited) tags.appendChild(el("span", "chip", "安全退出" + (q.trigger ? "：" + (EXIT_NAME[q.trigger] || q.trigger) : "")));
  if (Number.isFinite(x.boost_s) && x.boost_s > 0 && !(q && q.raised)) tags.appendChild(el("span", "chip accent", "已提升 " + span(x.boost_s)));
  if (x.incomplete) tags.appendChild(el("span", "chip warning", "未正常结束"));
  if (x.low_space) tags.appendChild(el("span", "chip serious", "空间不足中止"));
  if (x.kmsg_dropped) tags.appendChild(el("span", "chip", "内核日志已截断"));
  sum.appendChild(tags);
  d.appendChild(sum);

  // Details are built on first open; most sessions are never expanded.
  const body = el("div", "sess-body");
  const fill = () => {
    if (body.childElementCount) return;
    const kv = (k, v) => { if (v === null || v === undefined || v === "") return; const r = el("div", "kv"); r.appendChild(el("span", "", k)); r.appendChild(el("b", "num", v)); body.appendChild(r); };
    const c = (v) => (Number.isFinite(v) ? v.toFixed(1) + " ℃" : "—");
    kv("时间", when(x.start_ts) + (Number.isFinite(x.end_ts) ? " – " + new Date(x.end_ts * 1000).toTimeString().slice(0, 5) : ""));
    kv("协议", protos.join(" / ") + (Array.isArray(x.real_types) && x.real_types.length ? " · " + x.real_types.join(" / ") : ""));
    kv("充入", (Number.isFinite(x.mah_in) ? Math.round(x.mah_in) + " mAh" : "—") + (wh ? " · " + wh : ""));
    kv("峰值功率", Number.isFinite(x.max_mw) ? (x.max_mw / 1000).toFixed(1) + " W" : null);
    kv("最高温度", "电池 " + c(x.max_batt_c) + " · 芯片 " + c(x.max_chg_c));
    kv("", "接口 " + c(x.max_conn_c) + " · 机身 " + c(x.max_skin_c));
    if (Number.isFinite(x.boost_s) && x.boost_s > 0) kv("OUC 提升", span(x.boost_s));
    const st = x.state_s && typeof x.state_s === "object" ? Object.entries(x.state_s).filter(([, s]) => s > 0).sort((p, n) => n[1] - p[1]) : [];
    if (st.length) kv("状态", st.slice(0, 4).map(([k, s]) => ((STATE[k] && STATE[k].text) || k) + " " + span(s)).join(" · "));
    // files: {csv, kmsg, bytes, rows} (index.jsonl).
    const f = x.files && typeof x.files === "object" && !Array.isArray(x.files) ? x.files : {};
    const size = Number.isFinite(f.bytes) ? bytes(f.bytes) : null;
    kv("记录", [size, Number.isFinite(f.rows) ? f.rows + " 行" : null, f.kmsg ? "含内核日志" : null].filter(Boolean).join(" · ") || null);
    kv("编号", x.id);
    const ev = Array.isArray(x.events) ? x.events : [];
    if (ev.length) {
      const ul = el("ul", "sess-events");
      for (const e of ev) {
        const msg = typeof e === "string" ? e : e && e.msg;
        if (!msg) continue;
        const t = e && Number.isFinite(e.ts) ? new Date(e.ts * 1000).toTimeString().slice(0, 8) + "  " : "";
        ul.appendChild(el("li", "", t + msg));
      }
      if (ul.childElementCount) body.appendChild(ul);
    }
  };
  if (open) fill();
  d.addEventListener("toggle", () => { if (d.open) fill(); });
  d.appendChild(body);
  li.appendChild(d);
  return li;
}

async function setLog(key, value, label) {
  if (app.busy) return;
  app.busy = true;
  paintSessions();
  try {
    const r = await ctl("config", "set", key + "=" + (typeof value === "boolean" ? (value ? "1" : "0") : String(value)));
    if (r.config) {
      app.cfg = r.config;
      if (app.draft && app.draft.log) setPath(app.draft, key, getPath(r.config, key)); // not an unsaved policy change
    }
    toast(label);
  } catch (e) {
    toast("失败：" + e.message);
  } finally {
    app.busy = false;
    await loadSessions();
  }
}

// KPM version is major*10000 + minor*100 + patch (200 = 0.2.0), or a string.
function kpmVersion(v) {
  if (typeof v === "string" && v) return "v" + v.replace(/^v/, "");
  if (!Number.isInteger(v) || v <= 0) return "";
  return "v" + Math.floor(v / 10000) + "." + (Math.floor(v / 100) % 100) + "." + (v % 100);
}

function kpmState(k) {
  if (!k) return "—";
  if (!k.loaded) return "未加载";
  const v = kpmVersion(k.version);
  const state = k.outdated ? "版本过旧，重启后更新" : k.hooked === null ? "状态读取失败" : k.hooked ? "已挂钩" : "未挂钩（签名不符）";
  return v ? state + " · " + v : state;
}

function paintDiag(s) {
  const host = $("diag");
  const d = s.daemon || {}, o = s.overrides || {}, sc = s.scene || {};
  const up = Number.isFinite(d.uptime_s) ? Math.floor(d.uptime_s / 3600) + " 时 " + Math.floor((d.uptime_s % 3600) / 60) + " 分" : "—";
  const ovName = { verified: "已生效并校验", pending: "等待校验", failed: "校验失败，已回滚", removed: "未安装", disabled: "已撤掉" }[o.state] || o.state;
  const items = [
    ["守护进程", (d.state === "running" ? "运行中" : "未运行") + (d.pid ? " · pid " + d.pid : "")],
    ["版本", d.version], ["运行时长", up], ["工作模式", { aggressive: "激进", smart: "智能", balanced: "均衡", stock: "原厂" }[s.mode] || s.mode],
    ["兜底曲线", (ovName || "—") + (Number.isFinite(o.files) ? " · " + o.files + " 个文件" : "")],
    ["原厂温控档位", s.control && Number.isFinite(s.control.stock_level) ? String(s.control.stock_level) : "—"],
    ["mi_thermald 场景", Number.isFinite(sc.sconfig) ? String(sc.sconfig) : "—"],
    ["内核补丁", kpmState(s.kpm)],
  ];
  host.textContent = "";
  for (const [k, v] of items) {
    const r = el("div", "kv");
    r.appendChild(el("span", "", k));
    r.appendChild(el("b", "", v || "—"));
    host.appendChild(r);
  }
  setText("version", d.version ? "v" + d.version.replace(/^v/, "") : "");
}

/* ---------- loop ---------- */

async function poll() {
  let s;
  try {
    s = await ctl("status");
  } catch (e) {
    app.pollFails = (app.pollFails || 0) + 1;
    $("conn").className = "chip conn critical";
    $("conn").textContent = "未连接";
    banner("error", "读不到守护进程状态：" + e.message);
    return;
  }
  app.status = s;
  app.pollFails = 0;
  const stopped = s.daemon && s.daemon.state === "stopped";
  app.pollSlow = stopped;
  $("conn").className = "chip conn " + (app.demo ? "accent" : stopped ? "serious" : "good");
  $("conn").textContent = app.demo ? "演示数据" : stopped ? "守护进程未运行" : "实时";
  if (app.demo) banner("demo", "当前在电脑浏览器里预览，数据是模拟的。在 SukiSU 模块页打开才是真实数据。");
  else if (stopped) banner("error", "守护进程没有在运行，显示的是最后一次状态。", { label: "启动", run: startDaemon });
  else banner("", "");
  if (!stopped) pushRow(rowFromStatus(s));
  paintOverview(s);
  app.charts.spark.setData(app.rows, 300);
  const recent = app.rows.slice(-300).map((r) => r.power).filter(Number.isFinite);
  setText("spark-range", recent.length ? Math.min(...recent).toFixed(1) + "–" + Math.max(...recent).toFixed(1) + " W" : "");
  if (app.tab === "charts") paintCharts();
  if (app.tab === "log") paintDiag(s);
  paintBoost(s);
  if (s.events_seq !== app.eventsSeq) { app.eventsSeq = s.events_seq; if (app.tab === "log") loadEvents(); }
  if (app.tab === "log") {
    // A new or finished session refreshes the list at once; an open one every 10 s.
    const lg = s.log || {};
    const key = [lg.enabled, lg.active, lg.count, lg.low_space].join("|");
    if (key !== app.sessKey || (lg.active && Date.now() - app.sessAt > 10000)) { app.sessKey = key; loadSessions(); }
  }
}

// One status call at a time: the next one is scheduled when the last returns,
// every second, every 3 s while the daemon is stopped, backing off to 15 s
// while the device does not answer. Coming back to the page polls at once.
let pollTimer = 0, polling = false;
async function pollLoop() {
  clearTimeout(pollTimer);
  if (polling) return;
  polling = true;
  try {
    if (!document.hidden) await poll();
  } finally {
    polling = false;
  }
  const delay = app.pollFails ? Math.min(1000 * 2 ** app.pollFails, 15000) : app.pollSlow ? 3000 : 1000;
  pollTimer = setTimeout(pollLoop, delay);
}

function showTab(name) {
  app.tab = name;
  for (const b of document.querySelectorAll(".tab")) b.setAttribute("aria-selected", String(b.dataset.tab === name));
  for (const v of document.querySelectorAll(".view")) v.hidden = v.id !== "view-" + name;
  if (name === "charts") {
    paintCharts();
    ctl("envelope").then((e) => { app.envelope = e; paintEnvelope(); }).catch(() => {});
  }
  if (name === "log") { loadEvents(); loadSessions(); if (app.status) paintDiag(app.status); }
  if (name === "policy") loadConfig().catch((e) => toast("读取配置失败：" + e.message));
  window.scrollTo({ top: 0 });
}

function bind() {
  for (const b of document.querySelectorAll(".tab")) b.addEventListener("click", () => showTab(b.dataset.tab));
  for (const b of $("range").children) b.addEventListener("click", () => {
    app.win = Number(b.dataset.win);
    for (const x of $("range").children) x.classList.toggle("on", x === b);
    paintCharts();
  });
  $("tbl").closest("details").addEventListener("toggle", paintTable);
  for (const b of $("cooler-seg").children) b.addEventListener("click", () => command("散热器：" + b.textContent, "cooler", b.dataset.cooler));
  $("bp-toggle").addEventListener("change", (e) => command(e.target.checked ? "已启用旁路供电" : "已关闭旁路供电", "bypass", e.target.checked ? "on" : "off"));
  // Stock withdraws every OUC change (votes, overrides, boost), so it takes a second tap.
  for (const b of $("mode-seg").children) b.addEventListener("click", () => {
    if (app.cfg && b.dataset.mode === app.cfg.mode) return;
    if (b.dataset.mode === "stock" && b.dataset.armed !== "1") {
      b.dataset.armed = "1";
      b.textContent = "再点确认";
      setTimeout(() => { b.dataset.armed = ""; b.textContent = "原厂"; }, 4000);
      return;
    }
    b.dataset.armed = "";
    if (b.dataset.mode === "stock") b.textContent = "原厂";
    command("工作模式：" + b.textContent, "mode", b.dataset.mode);
  });
  for (const b of $("prof-seg").children) b.addEventListener("click", () => { app.prof = b.dataset.prof; renderPolicy(); });
  for (const box of document.querySelectorAll("#view-policy input[type=checkbox][data-key]")) {
    box.addEventListener("change", () => { setPath(app.draft, box.dataset.key, box.checked); updateSaveBar(); });
  }
  $("app-add").addEventListener("click", () => { if (addApp($("app-input").value)) $("app-input").value = ""; });
  $("app-input").addEventListener("keydown", (e) => { if (e.key === "Enter") $("app-add").click(); });
  $("app-add-top").addEventListener("click", () => {
    const pkg = app.status && app.status.scene && app.status.scene.top_pkg;
    if (!pkg) toast("读不到前台应用");
    else if (addApp(pkg)) toast("已添加 " + pkg + "，记得保存");
  });
  $("btn-save").addEventListener("click", save);
  $("btn-revert").addEventListener("click", () => { app.draft = deepCopy(app.cfg); renderPolicy(); });
  armed($("btn-defaults"), "再点一次确认", () => command("参数已恢复默认", "config", "reset").then(() => { app.draft = deepCopy(app.cfg); renderPolicy(); }));
  armed($("btn-restore"), "再点一次确认", () => command("已恢复原厂", "restore"));
  for (const b of $("ev-filters").children) b.addEventListener("click", () => {
    app.evFilter = b.dataset.f;
    for (const x of $("ev-filters").children) x.classList.toggle("accent", x === b);
    paintEvents();
  });
  $("sess-toggle").addEventListener("change", (e) => setLog("log.enabled", e.target.checked, e.target.checked ? "已开启充电记录" : "已关闭充电记录，已有记录保留"));
  $("sess-more").addEventListener("click", () => { app.sessN = Math.min(200, app.sessN + 20); loadSessions(); });
  armed($("btn-sess-clear"), "再点一次清空", async () => {
    try { const r = await ctl("sessions", "clear"); toast("已删除 " + (r.deleted || 0) + " 份记录"); } catch (e) { toast("清空失败：" + e.message); }
    app.sessN = 20;
    await loadSessions();
  });
  $("btn-diag").addEventListener("click", async () => {
    try { const r = await ctl("diag"); toast("已保存到 " + r.path); } catch (e) { toast("导出失败：" + e.message); }
  });
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => location.reload());
}

async function main() {
  bind();
  try {
    await initBackend();
  } catch (e) {
    banner("error", e.message);
    return;
  }
  initCharts();
  try {
    app.rows = parseHistory(await ctl("history", "1800"));
  } catch (e) { /* history is optional */ }
  loadConfig().catch(() => {});
  document.addEventListener("visibilitychange", () => { if (!document.hidden) pollLoop(); });
  await pollLoop();
}

main();
