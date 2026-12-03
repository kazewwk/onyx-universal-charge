"use strict";

const $ = (id) => document.getElementById(id);
const ctl = "/system/bin/sh /data/adb/modules/ouc/bin/ouc-ctl.sh";
const commands = {
  status: ctl + " status",
  enable: ctl + " enable",
  disable: ctl + " disable",
  pdOn: ctl + " set pd 1",
  pdOff: ctl + " set pd 0",
  qc2On: ctl + " set qc2 1",
  qc2Off: ctl + " set qc2 0",
  qc3On: ctl + " set qc3 1",
  qc3Off: ctl + " set qc3 0",
  tierFull: ctl + " set tier 2",
  tierMid: ctl + " set tier 1",
  persistOn: ctl + " persist 1",
  persistOff: ctl + " persist 0",
  capNone: ctl + " cap none",
  restore: ctl + " restore",
  log: ctl + " log",
};

let callbackId = 0;
let polling = false;
let updating = false;
let generation = 0;
let latest = null;
let logUrl;
let configKey;

function run(command) {
  return new Promise((resolve, reject) => {
    if (!window.ksu || typeof window.ksu.exec !== "function") {
      reject(new Error("请从 KernelSU 模块页面打开 WebUI"));
      return;
    }

    const name = "__oucReply" + ++callbackId;
    const timer = setTimeout(() => {
      delete window[name];
      reject(new Error("等待设备响应超时"));
    }, 15000);

    window[name] = (errno, stdout, stderr) => {
      clearTimeout(timer);
      delete window[name];
      if (errno === 0) {
        resolve(stdout);
      } else {
        reject(new Error((stderr || "").trim() || "命令失败（" + errno + "）"));
      }
    };

    try {
      window.ksu.exec(command, "{}", name);
    } catch (error) {
      clearTimeout(timer);
      delete window[name];
      reject(error);
    }
  });
}

function unit(value, scale, digits, suffix) {
  return Number.isFinite(value) ? (value / scale).toFixed(digits) + suffix : "—";
}

function show(id, value) {
  $(id).textContent = value || "—";
}

function showReadError(error) {
  $("connection").textContent = error.message;
  $("active").textContent = "状态未知";
  $("active").classList.remove("engaged", "mid");
  show("reason", "未取得最新读数");
  $("boost").hidden = true;
}

function kernelText(kpm) {
  if (!kpm) return "内核补丁：状态不可读";
  if (!kpm.loaded) return "内核补丁：未加载（自动优化关闭时属正常）";
  const parts = [kpm.sig_ok ? "签名校验通过" : "签名不符，已拒绝工作"];
  parts.push(kpm.lease ? "正在提升" : "未提升");
  parts.push("累计生效 " + kpm.applied + " 次");
  return "内核补丁：已加载 · " + parts.join(" · ");
}

function paint(data, forceControls = false) {
  latest = data;
  const mid = data.active && data.tier === 1;
  $("active").textContent = data.active ? (mid ? "OUC 已介入 · 中档" : "OUC 已介入 · 满档") : "原厂策略";
  $("active").classList.toggle("engaged", data.active && !mid);
  $("active").classList.toggle("mid", mid);
  show("reason", data.reason);
  $("boost").hidden = !data.active;
  if (data.active) {
    $("boost").textContent = "OUC 上限：输入 " + data.boost_in_ma + " mA · 电池 " + data.boost_chg_ma +
      " mA（实际电流还受原厂温控和充电器能力限制）";
  }
  show("kernel", kernelText(data.kpm));
  show("real-type", data.real_type);
  show("thermal-level", data.wired_ctrl_limit);
  show("input-limit", data.iin_limit);
  show("charge-limit", data.ichg_limit);
  show("vbus", unit(data.vbus_uv, 1e6, 2, " V"));
  show("ibus", unit(data.ibus_ua, 1e6, 2, " A"));
  const inputPower = Number.isFinite(data.vbus_uv) && Number.isFinite(data.ibus_ua)
    ? data.vbus_uv * data.ibus_ua
    : null;
  show("power", unit(inputPower, 1e12, 1, " W"));
  show("battery-voltage", unit(data.batt_uv, 1e6, 2, " V"));
  let current = unit(data.batt_ua, 1e6, 2, " A");
  if (data.batt_ua < 0) current = "充电 " + unit(-data.batt_ua, 1e6, 2, " A");
  if (data.batt_ua > 0) current = "放电 " + current;
  show("battery-current", current);
  show("soc", unit(data.capacity, 1, 0, "%"));
  show("battery-temp", unit(data.batt_temp_decic, 10, 1, " ℃"));
  show("connector-temp", unit(data.conn_temp_millic, 1000, 1, " ℃"));

  const key = [data.mode, data.pd, data.qc2, data.qc3, data.tier_max, data.persist, data.cap_in_ma].join("/");
  if (forceControls || configKey !== key) {
    configKey = key;
    $("mode").checked = data.mode === "auto";
    $("pd").checked = data.pd === 1;
    $("qc2").checked = data.qc2 === 1;
    $("qc3").checked = data.qc3 === 1;
    $("tier-max").value = data.tier_max === 1 ? "1" : "2";
    $("persist").checked = data.persist === 1;
    $("cap-enabled").checked = Number.isInteger(data.cap_in_ma);
    $("cap").value = data.cap_in_ma ?? 2000;
    $("cap").disabled = !$("cap-enabled").checked;
    updateCapLabel();
  }
  $("controls").disabled = updating;
  $("connection").textContent = data.usb_online === 1 ? "有线充电器已连接"
    : data.usb_online === 0 ? "有线充电器未连接" : "USB 连接状态未知";
}

async function refresh() {
  if (polling || updating) return;
  polling = true;
  const revision = generation;
  try {
    const data = JSON.parse(await run(commands.status));
    if (revision === generation) paint(data);
  } catch (error) {
    if (revision === generation) showReadError(error);
  } finally {
    polling = false;
  }
}

function message(text, error = false) {
  $("message").hidden = !text;
  $("message").textContent = text;
  $("message").classList.toggle("error", error);
}

async function change(command, success) {
  if (updating) return;
  updating = true;
  ++generation;
  $("controls").disabled = true;
  message("正在更新…");

  try {
    await run(command);
    message(success);
  } catch (error) {
    message(error.message, true);
  }
  try {
    paint(JSON.parse(await run(commands.status)), true);
  } catch (error) {
    if (latest) paint(latest, true);
    showReadError(error);
  } finally {
    updating = false;
    $("controls").disabled = !latest;
  }
}

function updateCapLabel() {
  $("cap-value").textContent = $("cap-enabled").checked ? $("cap").value + " mA" : "未设置";
}

function changeCap() {
  if (!$("cap-enabled").checked) {
    change(commands.capNone, "已清除输入电流上限");
    return;
  }
  const cap = Number($("cap").value);
  if (Number.isInteger(cap) && cap >= 500 && cap <= 2000) {
    change(ctl + " cap " + cap, "已更新输入电流上限");
  }
}

async function exportLog() {
  if (updating) return;
  $("export").disabled = true;
  message("");
  try {
    const log = await run(commands.log);
    if (logUrl) URL.revokeObjectURL(logUrl);
    logUrl = URL.createObjectURL(new Blob([log], { type: "text/plain;charset=utf-8" }));
    $("log-download").href = logUrl;
    $("log-text").value = log;
    $("log-panel").hidden = false;
    $("log-panel").scrollIntoView({ block: "nearest" });
    if (!log) message("暂无日志");
  } catch (error) {
    message(error.message, true);
  } finally {
    $("export").disabled = false;
  }
}

$("mode").addEventListener("change", (event) => {
  const enabled = event.target.checked;
  change(enabled ? commands.enable : commands.disable, enabled ? "已开启自动优化" : "已关闭自动优化");
});
$("pd").addEventListener("change", (event) => {
  change(event.target.checked ? commands.pdOn : commands.pdOff, "已更新 PD 设置");
});
$("qc2").addEventListener("change", (event) => {
  change(event.target.checked ? commands.qc2On : commands.qc2Off, "已更新 QC2 设置");
});
$("qc3").addEventListener("change", (event) => {
  change(event.target.checked ? commands.qc3On : commands.qc3Off, "已更新 QC3 设置");
});
$("tier-max").addEventListener("change", (event) => {
  const mid = event.target.value === "1";
  change(mid ? commands.tierMid : commands.tierFull, mid ? "最高档位：中档" : "最高档位：满档");
});
$("persist").addEventListener("change", (event) => {
  change(event.target.checked ? commands.persistOn : commands.persistOff, "已更新开机设置");
});
$("cap-enabled").addEventListener("change", changeCap);
$("cap").addEventListener("input", updateCapLabel);
$("cap").addEventListener("change", changeCap);
$("restore").addEventListener("click", () => change(commands.restore, "已恢复原厂配置"));
$("export").addEventListener("click", exportLog);
$("log-select").addEventListener("click", () => {
  $("log-text").focus();
  $("log-text").select();
});

refresh();
setInterval(refresh, 2000);
