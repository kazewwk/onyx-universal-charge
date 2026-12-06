// SPDX-License-Identifier: GPL-2.0-or-later
// Demo backend for previewing the WebUI in a normal browser (no KernelSU).
// It answers the same `oucd ctl ...` commands with simulated data. The numbers
// are a toy thermal model, not measurements; the UI labels this mode clearly.
"use strict";

(function () {
  const LIMITS = {
    profiles: { batt: [34, 44], skin: [36, 46], conn: [38, 50], chg: [40, 56], max_ma: [1000, 13500] },
    hard: { batt: [40, 46], skin: [40, 46], conn: [42, 52], chg: [45, 60] },
    soc_taper: { start: [70, 100], delta_c: [0, 5] },
    bypass: { soc_min: [10, 80] },
    boost: { pd_in_ma: [500, 3000], pd_chg_ma: [500, 4000], qc2_in_ma: [500, 2000], qc2_chg_ma: [500, 4000], qc3_in_ma: [500, 2000], qc3b_vmax_mv: [8500, 9000, 9500], qc3b_ibus_ma: [1000, 2500] },
    log: { max_mb: [64, 4096] },
  };
  const DEFAULTS = {
    v: 3,
    mode: "smart",
    profiles: {
      screen_off: { batt: 42, skin: 44, conn: 46, chg: 52, max_ma: 13500 },
      screen_on: { batt: 40, skin: 41, conn: 45, chg: 50, max_ma: 13500 },
      game: { batt: 38, skin: 40, conn: 44, chg: 48, max_ma: 8000 },
      cooler: { batt: 41, skin: 43, conn: 46, chg: 52, max_ma: 13500 },
    },
    hard: { batt: 46, skin: 46, conn: 52, chg: 60 },
    soc_taper: { start: 85, delta_c: 2 },
    game_apps: ["com.miHoYo.Yuanshen", "com.tencent.tmgp.sgame", "com.tencent.ig"],
    cooler: "auto",
    bypass: { enabled: false, only_game: true, soc_min: 20 },
    boost: { enabled: true, pd: true, qc2: true, qc3: true, pd_in_ma: 3000, pd_chg_ma: 4000, qc2_in_ma: 1800, qc2_chg_ma: 4000, qc3_in_ma: 2000, qc3b: false, qc3b_vmax_mv: 9500, qc3b_ibus_ma: 2500 },
    log: { enabled: true, max_mb: 2048 },
  };
  const config = JSON.parse(JSON.stringify(DEFAULTS));
  const QC3B = /[?&]qc3b(&|$)/.test(location.search);
  // ?kpmnull: assisting since before oucd started (delta unknown) and a failed
  // KPM status read; ?kpmold: an older ouc.kpm still loaded.
  const KPMNULL = /[?&]kpmnull(&|$)/.test(location.search);
  const KPMOLD = /[?&]kpmold(&|$)/.test(location.search);
  const LABEL = { batt: "电池", conn: "USB 接口", chg: "充电芯片", skin: "机身" };

  // Recorded charge sessions (`ctl sessions`), newest first. ?nosess: an oucd
  // without the command (the card stays hidden).
  const NOSESS = /[?&]nosess(&|$)/.test(location.search);
  const now0 = Math.floor(Date.now() / 1000);
  const sess = (o) => Object.assign({ real_types: [], events: [], incomplete: false, kmsg_dropped: false, low_space: false, qc3b: null, boost_s: 0, end: "unplug" }, o, {
    end_ts: o.start_ts + o.duration_s,
    files: { csv: o.id + ".csv.gz", kmsg: o.id + ".kmsg.txt.gz", bytes: Math.round(o.duration_s * 92 + 4000), rows: o.duration_s },
  });
  const SESSIONS = [
    sess({ id: "20261206-081502_qc3b", start_ts: now0 - 3 * 3600, duration_s: 3720, label: "QC3 B 类", protos: ["qc3b"], real_types: ["HVDCP3_B"],
      soc_start: 31, soc_end: 92, mah_in: 4310, mwh_in: 17240, avg_mw: 16680, max_mw: 21900, max_batt_c: 39.8, max_chg_c: 44.1, max_conn_c: 38.2, max_skin_c: 37.5,
      state_s: { full: 2110, regulating: 1240, holding: 370 }, boost_s: 3180, qc3b: { raised: true, exited: true, trigger: "soc" },
      events: [{ ts: now0 - 3 * 3600 + 25, msg: "QC3 B 类：电荷泵升压辅助" }, { ts: now0 - 3 * 3600 + 2900, msg: "QC3 B 已退出电荷泵，按 QC3 普通充电提升：输入 2000 mA" }] }),
    sess({ id: "20261205-231040_mipps", start_ts: now0 - 13 * 3600, duration_s: 2050, label: "小米 MiPPS", protos: ["mipps"], real_types: ["USB_PD"],
      soc_start: 12, soc_end: 100, mah_in: 6650, mwh_in: 27400, avg_mw: 48100, max_mw: 96500, max_batt_c: 42.6, max_chg_c: 49.3, max_conn_c: 41.0, max_skin_c: 40.2,
      state_s: { full: 1290, regulating: 760 } }),
    sess({ id: "20261205-142218_pd", start_ts: now0 - 22 * 3600, duration_s: 2840, label: "PD 固定档", protos: ["pd"], real_types: ["USB_PD"],
      soc_start: 40, soc_end: 83, mah_in: 3240, mwh_in: 13100, avg_mw: 16600, max_mw: 24300, max_batt_c: 36.9, max_chg_c: 41.7, max_conn_c: 37.4, max_skin_c: 35.8,
      state_s: { full: 2840 }, boost_s: 2790 }),
    sess({ id: "20261204-195533_sdp", start_ts: now0 - 2 * 86400 - 3600, duration_s: 5400, label: "标准 USB (SDP)", protos: ["unknown", "sdp"], real_types: ["USB"],
      soc_start: 55, soc_end: 61, mah_in: 470, mwh_in: 1850, avg_mw: 1230, max_mw: 2400, max_batt_c: 31.2, max_chg_c: 33.0, max_conn_c: 30.9, max_skin_c: 31.5,
      state_s: { full: 5400 } }),
    sess({ id: "20261203-073010_qc2", start_ts: now0 - 3 * 86400 - 6 * 3600, duration_s: 1630, label: "QC2", protos: ["qc2"], real_types: ["HVDCP"],
      soc_start: 22, soc_end: 47, mah_in: 1880, mwh_in: 7300, avg_mw: 16100, max_mw: 17900, max_batt_c: 35.4, max_chg_c: 40.2, max_conn_c: 36.6, max_skin_c: 34.9,
      state_s: { full: 1630 }, boost_s: 1600, incomplete: true }),
  ];

  // Illustrative stock curve (skin temp -> max battery current), demo only.
  const STOCK = [[30, 15600], [31.8, 10600], [34, 7000], [36, 5000], [37.5, 2500], [38.5, 2000], [41.5, 1500], [43, 1000], [45, 500]];
  const ENVELOPE = [[30, 13500], [40, 11000], [42, 8000], [43.5, 5000], [44.5, 3000], [45.5, 1500], [46.5, 500]];
  const stepAt = (pts, t) => { let v = pts[0][1]; for (const [x, y] of pts) if (t >= x) v = y; return v; };

  const amb = 26;
  const s = {
    t: Math.floor(Date.now() / 1000) - 1800, soc: 18, target: 3000, ibat: 3000,
    T: { batt: 30, conn: 29, chg: 31, skin: 30 }, hist: { batt: [], conn: [], chg: [], skin: [] },
    scene: "screen_off", state: "full", limiter: "none", headroom: 9, since: 0,
    events: [], seq: 0, history: [], guard: false, bypass: false,
  };

  function event(level, code, msg) {
    s.events.push({ ts: s.t, level, code, msg });
    if (s.events.length > 300) s.events.shift();
    s.seq++;
  }

  function sceneFor(elapsed) {
    if (config.cooler === "on") return "cooler";
    if (elapsed < 600) return "screen_off";
    if (elapsed < 1250) return "screen_on";
    if (elapsed < 1700) return "game";
    return "screen_on";
  }

  function rate(id) {
    const h = s.hist[id];
    if (h.length < 10) return 0;
    return ((h[h.length - 1] - h[0]) / (h.length - 1)) * 60;
  }

  let elapsed = 0;
  function step() {
    s.t += 1;
    elapsed += 1;
    const scene = sceneFor(elapsed);
    if (scene !== s.scene) {
      const names = { screen_off: "息屏", screen_on: "亮屏", game: "游戏", cooler: "散热器" };
      event("info", "scene", `场景切换：${names[s.scene]} → ${names[scene]}`);
      s.scene = scene;
    }
    const p = config.profiles[scene];
    const taper = s.soc >= config.soc_taper.start ? config.soc_taper.delta_c : 0;
    const sets = { batt: p.batt - taper, skin: p.skin, conn: p.conn, chg: p.chg };
    const mode = config.mode;
    // Same rule as oucd: balanced -2 ℃; aggressive +2 ℃ but at least 2 ℃ under the hard limit.
    const adj = (id, v) => (mode === "balanced" ? v - 2 : mode === "aggressive" ? Math.max(v, Math.min(v + 2, config.hard[id] - 2)) : v);

    const I = s.ibat / 1000;
    const load = scene === "game" ? 4 : scene === "screen_on" ? 1.5 : 0;
    const cool = scene === "cooler" ? -5 : 0;
    const eq = {
      batt: amb + 0.6 * I + 0.09 * I * I + load * 0.6 + cool,
      conn: amb + 1.1 * I + cool * 0.5,
      chg: amb + 1.7 * I + load * 0.5 + cool,
      skin: 0,
    };
    s.T.batt += (eq.batt - s.T.batt) / 280;
    s.T.conn += (eq.conn - s.T.conn) / 110;
    s.T.chg += (eq.chg - s.T.chg) / 90;
    eq.skin = 0.55 * s.T.batt + 0.25 * s.T.chg + 0.2 * amb + 1.2 + load * 0.9 + cool * 0.4;
    s.T.skin += (eq.skin - s.T.skin) / 160;
    for (const id in s.T) {
      s.hist[id].push(s.T[id]);
      if (s.hist[id].length > 60) s.hist[id].shift();
    }

    const cvMax = s.soc > 80 ? Math.max(500, 13500 * (1 - (s.soc - 80) / 21)) : 13500;
    const envMax = stepAt(ENVELOPE, s.T.skin);
    const ceiling = Math.min(p.max_ma, cvMax, envMax);
    let worst = Infinity, lim = "none";
    for (const id in sets) {
      const pred = s.T[id] + rate(id) * 1.5;
      const e = adj(id, sets[id]) - pred;
      if (e < worst) { worst = e; lim = id; }
    }
    const prevState = s.state, prevLim = s.limiter;
    const hardHit = Object.keys(config.hard).find((id) => s.T[id] >= config.hard[id]);
    if (mode === "stock") {
      s.target = stepAt(STOCK, s.T.skin);
      s.state = "stock";
      lim = "none";
    } else if (hardHit) {
      s.target = stepAt(STOCK, s.T.skin);
      s.state = "guard";
      lim = hardHit;
    } else {
      const want = s.target + worst * 120;
      if (want < s.target) s.target = Math.max(500, want);
      else if (elapsed % 5 === 0) s.target = Math.min(want, s.target + 250);
      s.target = Math.min(s.target, ceiling);
      if (s.target >= ceiling - 50) { s.state = "full"; lim = ceiling === cvMax ? "soc" : ceiling === envMax ? "envelope" : "max"; }
      else s.state = worst < 0.5 ? "regulating" : "holding";
    }
    s.bypass = config.bypass.enabled && scene === "game" && s.soc >= config.bypass.soc_min && mode !== "stock" && !hardHit;
    if (s.bypass) s.state = "bypass";
    s.ibat += ((s.bypass ? 0 : s.target) - s.ibat) / 4;
    s.soc = Math.min(100, s.soc + (s.ibat / 7550 / 3600) * 100);
    s.limiter = lim;
    s.headroom = Number.isFinite(worst) ? worst : 0;
    s.since = s.state === prevState && lim === prevLim ? s.since + 1 : 0;
    if (s.state !== prevState && prevState) {
      const names = { full: "满速", regulating: "温控调节", holding: "保持", guard: "触发硬上限，回到原厂", stock: "原厂模式", bypass: "旁路供电" };
      event(s.state === "guard" ? "guard" : "info", "state", `状态：${names[s.state] || s.state}`);
    }

    const vbat = 3600 + 600 * (s.soc / 100) + s.ibat * 0.012;
    const row = {
      ts: s.t, soc: Math.floor(s.soc), ibat_ma: Math.round(s.ibat), vbat_mv: Math.round(vbat),
      power_mw: Math.round((s.ibat * vbat) / 1000), target_ma: Math.round(s.bypass ? 0 : s.target),
      stock_ma: Math.min(13500, stepAt(STOCK, s.T.skin)),
      batt_c: s.T.batt, conn_c: s.T.conn, chg_c: s.T.chg, skin_c: s.T.skin, scene, state: s.state,
    };
    s.history.push(row);
    if (s.history.length > 1800) s.history.shift();
  }

  event("info", "start", "守护进程启动，兜底曲线已校验（演示）");
  event("info", "charger", "检测到充电器：小米 MiPPS，走电荷泵");
  for (let i = 0; i < 1800; i++) step();

  function status() {
    const r = s.history[s.history.length - 1];
    const p = config.profiles[s.scene];
    const taper = r.soc >= config.soc_taper.start ? config.soc_taper.delta_c : 0;
    const m = config.mode, adj = (id, v) => +(m === "balanced" ? v - 2 : m === "aggressive" ? Math.max(v, Math.min(v + 2, config.hard[id] - 2)) : v).toFixed(1);
    const sets = { batt: adj("batt", p.batt - taper), skin: adj("skin", p.skin), conn: adj("conn", p.conn), chg: adj("chg", p.chg) };
    const sensors = ["batt", "chg", "conn", "skin"].map((id) => ({
      id, label: LABEL[id], c: +s.T[id].toFixed(1), set: sets[id], hard: config.hard[id],
      rate: +rate(id).toFixed(2), pred: +(s.T[id] + rate(id) * 1.5).toFixed(1), ok: true,
    }));
    const lim = { batt: "电池温度", conn: "USB 接口温度", chg: "充电芯片温度", skin: "机身温度", soc: "高电量恒压阶段", max: "场景最大电流", envelope: "兜底曲线" };
    let reason;
    if (s.state === "guard") reason = `${lim[s.limiter]}达到硬上限，已交回原厂温控，回落 3 ℃ 后恢复`;
    else if (s.state === "stock") reason = "原厂模式：OUC 只监控，不调节";
    else if (s.state === "bypass") reason = "游戏中：充电器直接给手机供电，电池基本不充不放";
    else if (s.state === "full") reason = s.limiter === "soc" ? "电量较高，进入恒压阶段，电流自然下降" : `温度有余量，按${lim[s.limiter] || "上限"}满速充电`;
    else reason = `${lim[s.limiter]} ${sensors.find((x) => x.id === s.limiter).c} ℃，目标 ${sets[s.limiter]} ℃，按预测温度调节电流`;
    return {
      v: 2, ts: s.t,
      daemon: { state: "running", pid: 4242, version: "0.2.0-demo", uptime_s: 1800 + elapsed - 1800 },
      mode: config.mode, state: s.state, reason,
      charger: { online: true, proto: "mipps", label: "小米 MiPPS", path: s.bypass ? "buck" : "cp", vbus_mv: s.bypass ? 9000 : 8400 + Math.round(r.ibat_ma / 25), ibus_ma: Math.round(r.ibat_ma / 2 + 300), power_mw: Math.round(r.power_mw * 1.04 + 1200) },
      battery: { soc: r.soc, temp_c: +s.T.batt.toFixed(1), vbat_mv: r.vbat_mv, ibat_ma: r.ibat_ma, power_mw: r.power_mw, status: r.soc >= 100 ? "full" : "charging" },
      sensors,
      scene: { active: s.scene, screen: s.scene !== "screen_off", top_pkg: s.scene === "game" ? "com.miHoYo.Yuanshen" : "com.android.launcher3", game: s.scene === "game", cooler: config.cooler, cooler_detected: false, sconfig: 0 },
      control: { target_ma: r.target_ma, applied_ma: r.target_ma, max_ma: p.max_ma, min_ma: 500, limiter: s.limiter, headroom_c: +s.headroom.toFixed(1), stock_level: 8, stock_ma: r.stock_ma, envelope_ma: stepAt(ENVELOPE, s.T.skin), since_change_s: s.since },
      bypass: { supported: true, enabled: config.bypass.enabled, active: s.bypass, reason: config.bypass.only_game ? `仅游戏场景、电量 ≥ ${config.bypass.soc_min}% 时启用` : `电量 ≥ ${config.bypass.soc_min}% 时启用` },
      guard: { tripped: s.state === "guard", sensor: s.state === "guard" ? s.limiter : null },
      overrides: { state: "verified", files: 6, key: 0, checked_ts: s.t - 40 },
      log: { enabled: config.log.enabled, active: config.log.enabled, used_bytes: SESSIONS.reduce((a, x) => a + x.files.bytes, 0), count: SESSIONS.length, low_space: false },
      kpm: { enabled: config.boost.enabled, loaded: true, sig_ok: true, hooked: KPMNULL ? null : true, version: 204, outdated: KPMOLD, lease: false, values: null, reason: QC3B ? "QC3 B 类：电荷泵升压辅助" : "小米 MiPPS：原厂电荷泵策略，OUC 不提升",
        qc3b: QC3B && config.boost.qc3b ? { lease: true, active: true, delta_mv: KPMNULL ? null : 600, vbus_mv: KPMNULL ? null : 9080, ibus_ma: KPMNULL ? null : 2280, reason: "充电器电流已到上限" } : { lease: false, active: false, delta_mv: 0, vbus_mv: 0, ibus_ma: 0, reason: QC3B ? "QC3 B 类升压已关闭" : "非 QC3 B 类充电器" } },
      events_seq: s.seq,
    };
  }

  function setPath(obj, path, raw) {
    const keys = path.split(".");
    let o = obj;
    for (let i = 0; i < keys.length - 1; i++) { o = o[keys[i]]; if (!o || typeof o !== "object") return "未知设置项：" + path; }
    const k = keys[keys.length - 1];
    if (!(k in o)) return "未知设置项：" + path;
    const cur = o[k];
    let v;
    if (Array.isArray(cur)) v = raw ? raw.split(",") : [];
    else if (typeof cur === "boolean") v = raw === "1" || raw === "true";
    else if (typeof cur === "number") { v = Number(raw); if (!Number.isFinite(v)) return path + " 不是数字"; }
    else v = raw;
    const range = keys[0] === "profiles" ? LIMITS.profiles[k] : (LIMITS[keys[0]] || {})[k];
    // Two numbers are a range; a longer list (QC3 B voltage tiers) is the set of allowed values.
    if (range && range.length > 2 && !range.includes(v)) return `${path} 只能是 ${range.join(" / ")}`;
    if (range && range.length === 2 && (v < range[0] || v > range[1])) return `${path} 超出允许范围 ${range[0]}–${range[1]}`;
    o[k] = v;
    return null;
  }

  function exec(cmd) {
    step();
    const m = cmd.match(/ctl\s+(.*)$/);
    const args = m ? m[1].trim().split(/\s+/).map((a) => a.replace(/^'|'$/g, "")) : [];
    const ok = (extra) => JSON.stringify(Object.assign({ ok: true }, extra || {}));
    switch (args[0]) {
      case "status": return JSON.stringify(status());
      case "history": {
        const n = Math.min(1800, Number(args[1]) || 1800);
        const cols = ["ts", "soc", "ibat_ma", "vbat_mv", "power_mw", "target_ma", "stock_ma", "batt_c", "conn_c", "chg_c", "skin_c", "scene", "state"];
        return cols.join(",") + "\n" + s.history.slice(-n).map((r) => cols.map((c) => (typeof r[c] === "number" && c.endsWith("_c") ? r[c].toFixed(1) : r[c])).join(",")).join("\n");
      }
      case "events": return JSON.stringify(s.events.slice(-(Number(args[1]) || 200)));
      case "config":
        if (args[1] === "get") return ok({ config, limits: LIMITS, defaults: DEFAULTS });
        if (args[1] === "reset") { Object.assign(config, JSON.parse(JSON.stringify(DEFAULTS))); event("info", "config", "参数已恢复默认"); return ok({ config }); }
        if (args[1] === "set") {
          for (const pair of args.slice(2)) {
            const i = pair.indexOf("=");
            const err = i < 0 ? "格式错误：" + pair : setPath(config, pair.slice(0, i), pair.slice(i + 1));
            if (err) return JSON.stringify({ ok: false, error: err });
          }
          event("info", "config", "参数已保存");
          return ok({ config });
        }
        break;
      case "mode": config.mode = args[1]; event("info", "mode", "工作模式：" + args[1]); return ok();
      case "cooler": config.cooler = args[1]; return ok();
      case "bypass": config.bypass.enabled = args[1] === "on"; return ok();
      case "envelope": return ok({ sensor: "机身温度（VIRTUAL-SENSOR0）", scene_file: "thermal-normal.conf", stock: STOCK, ouc: ENVELOPE, demo: true });
      case "restore": config.mode = "stock"; event("warn", "restore", "已恢复原厂：撤销覆盖配置，停止调节"); return ok({ msg: "已恢复原厂" });
      case "diag": return ok({ path: "/sdcard/Download/ouc-diag-demo.txt" });
      case "sessions": {
        if (NOSESS) break;
        if (args[1] === "clear") { const n = SESSIONS.length; SESSIONS.length = 0; return ok({ deleted: n }); }
        const n = Math.min(200, Number(args[1]) || 20);
        return ok({
          enabled: config.log.enabled, max_mb: config.log.max_mb, used_bytes: SESSIONS.reduce((a, x) => a + x.files.bytes, 0) + 61000, free_bytes: 86.4 * 1024 ** 3,
          count: SESSIONS.length, low_space: false, kmsg: true,
          active: config.log.enabled ? { id: "20261206-112930_mipps", start_ts: s.t - 1800, rows: 1800, label: "小米 MiPPS" } : null,
          sessions: SESSIONS.slice(0, n),
        });
      }
    }
    return JSON.stringify({ ok: false, error: "演示模式不支持：" + args.join(" ") });
  }

  window.OucMock = { exec: (cmd) => new Promise((res) => setTimeout(() => res(exec(cmd)), 40)) };
})();
