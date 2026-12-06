// SPDX-License-Identifier: GPL-2.0-only
use std::fmt::Write as _;
use std::io::{self, Write};
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::actuator;
use crate::charge_log;
use crate::charger::ChargerReader;
use crate::config::{self, Config, Mode};
use crate::kpm;
use crate::sensors::{self, SensorReader, IDS};
use crate::status::{self, EventLog, Level};
use crate::sys::{atomic, invalid, read_num, Mutation, RealSys, Sys, DATA, DIAG_PREFIX, OVERRIDE_DIR, THERMAL_MSG};
use crate::thermal::{crypto, install, patch, stock};

enum Response {
    Json(Value),
    // CSV or plain text, printed as is.
    Text(String),
}

impl From<Value> for Response {
    fn from(value: Value) -> Self { Self::Json(value) }
}

pub fn run(sys: &RealSys, args: &[&str]) -> ExitCode {
    let (response, exit) = match dispatch(sys, args) {
        Ok(response) => (response, ExitCode::SUCCESS),
        Err(err) => (json!({"ok": false, "error": err.to_string()}).into(), ExitCode::FAILURE),
    };
    let mut stdout = io::stdout().lock();
    let written = match response {
        Response::Json(value) => writeln!(stdout, "{value}"),
        Response::Text(text) => stdout.write_all(text.as_bytes()),
    };
    if written.is_ok() { exit } else { ExitCode::FAILURE }
}

fn dispatch(sys: &RealSys, args: &[&str]) -> io::Result<Response> {
    match args {
        ["status"] => {
            let mut value = status::latest(sys).1;
            value["ok"] = json!(true);
            Ok(value.into())
        }
        ["summary"] => Ok(Response::Text(summary(&status::latest(sys).1))),
        ["history" | "events", tail @ ..] => {
            if args[0] == "history" {
                Ok(Response::Text(status::history(sys, row_count(tail, status::HISTORY_ROWS)?)))
            } else {
                let n = row_count(tail, status::EVENT_ROWS)?;
                Ok(json!(status::events(sys, n)).into())
            }
        }
        ["config", "get"] => Ok(json!({
            "ok": true, "config": Config::load(sys)?, "limits": config::limits(), "defaults": Config::default()
        }).into()),
        ["config", "set", assignments @ ..] => update_config(sys, || Config::load(sys)?.set(assignments)),
        ["config", "reset"] => update_config(sys, || Ok(Config::default())),
        ["mode", "stock"] => {
            restore(sys)?;
            Ok(json!({"ok": true, "config": Config::load(sys)?}).into())
        }
        ["mode", mode @ ("aggressive" | "smart" | "balanced")] => update_config(sys, || Config::load(sys)?.set(&[&format!("mode={mode}")])),
        ["cooler", cooler @ ("on" | "off" | "auto")] => update_config(sys, || Config::load(sys)?.set(&[&format!("cooler={cooler}")])),
        ["bypass", enabled @ ("on" | "off")] => {
            let field = if *enabled == "on" { "bypass.enabled=1" } else { "bypass.enabled=0" };
            update_config(sys, || Config::load(sys)?.set(&[field]))
        }
        ["envelope"] => {
            let charger = ChargerReader::default().read(sys);
            let sconfig = read_num(sys, &format!("{THERMAL_MSG}/sconfig"));
            let envelope = patch::Envelope::load(sys)?;
            let curve = stock::curves(sys, sconfig, charger.path, &envelope)?;
            Ok(json!({
                "ok": true, "sensor": "VIRTUAL-SENSOR0", "scene_file": curve.file, "stock": curve.stock, "ouc": curve.ouc
            }).into())
        }
        ["restore"] => {
            restore(sys)?;
            Ok(json!({"ok": true}).into())
        }
        ["diag"] => Ok(json!({"ok": true, "path": diag(sys)?}).into()),
        // Charge session logs: newest summaries first (20, at most 200), or
        // delete every closed session.
        ["sessions", "clear"] => {
            let _transaction = sys.operation_lock(true)?;
            Ok(json!({"ok": true, "deleted": charge_log::clear(sys)?}).into())
        }
        ["sessions", tail @ ..] => {
            let n = match tail {
                [] => 20,
                _ => row_count(tail, 200)?,
            };
            Ok(charge_log::report(sys, n).into())
        }
        _ => Err(invalid("未知命令或参数无效")),
    }
}

fn row_count(args: &[&str], max: usize) -> io::Result<usize> {
    match args {
        [] => Ok(max),
        [n] => n.parse::<usize>().map(|n| n.min(max)).map_err(|_| invalid("行数须为非负整数")),
        _ => Err(invalid("只接受一个可选行数")),
    }
}

fn update_config(sys: &RealSys, update: impl FnOnce() -> io::Result<Config>) -> io::Result<Response> {
    let _transaction = sys.operation_lock(true)?;
    let cfg = update()?;
    cfg.save(sys)?;
    Ok(json!({"ok": true, "config": cfg}).into())
}

pub fn restore(sys: &RealSys) -> io::Result<()> {
    let _transaction = sys.operation_lock(true)?;
    restore_locked(sys)
}

fn restore_locked(sys: &impl Sys) -> io::Result<()> {
    let mut events = EventLog::load(sys);
    let release = actuator::release(sys).map_err(|err| context("撤销充电投票失败", err));
    let lease_off = kpm::off(sys, None).map_err(|err| context("撤销协议提升租约失败", err));
    let removed = install::remove_all(sys, &mut events)
        .map(|_| ()).map_err(|err| context("撤回温控覆盖失败", err));
    let restarted = install::restart(sys).map_err(|err| context("重启温控服务失败", err));
    let mut config = Config::load(sys).unwrap_or_default();
    config.mode = Mode::Stock;
    let saved = config.save(sys).map_err(|err| context("保存原厂模式失败", err));
    let result = release.and(lease_off).and(removed).and(restarted).and(saved);
    match &result {
        Ok(()) => events.add(sys, Level::Info, "restored", "已切换原厂模式并撤销 OUC 的温控干预和协议提升"),
        Err(err) => events.add(sys, Level::Error, "restore_error", format!("恢复原厂温控失败，{err}")),
    }
    let logged = events.flush(sys);
    result.and(logged)
}

// `ctl summary`: the module action's lines, from the published status, with
// the labels module/action.sh uses.
fn summary(s: &Value) -> String {
    let text = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
    let dash = |value: Option<String>| value.unwrap_or_else(|| "—".into());
    let state = if s["daemon"]["state"] == "stopped" {
        Some("守护进程未运行".to_owned())
    } else {
        text(&s["state"]).map(|state| {
            let label = match state.as_str() {
                "idle" => Some("待机"),
                "full" => Some("场景电流上限"),
                "regulating" => Some("调节中"),
                "holding" => Some("保持电流"),
                "bypass" => Some("旁路供电"),
                "guard" => Some("硬温度保护"),
                "fallback" => Some("兜底限流"),
                "stock" => Some("原厂模式"),
                "disabled" => Some("模块停用"),
                _ => None,
            };
            label.map_or(state, str::to_owned)
        })
    };
    let power = s["charger"]["power_mw"].as_i64().map(|mw| format!("{mw} mW"));
    let limiter = text(&s["control"]["limiter"]).map(|limiter| {
        let label = match limiter.as_str() {
            "batt" => Some("电池"),
            "chg" => Some("充电芯片"),
            "conn" => Some("USB 接口"),
            "skin" => Some("机身"),
            "soc" => Some("高电量"),
            "max" => Some("场景电流上限"),
            "envelope" => Some("兜底曲线"),
            "none" => Some("无"),
            _ => None,
        };
        label.map_or(limiter, str::to_owned)
    });
    let kpm = &s["kpm"];
    let boost = if kpm["lease"] == true { "正在提升" } else { "未提升" };
    let mut out = format!(
        "智能温控 {} · 输入功率 {} · 限制因素 {}\n快充提升 {boost} · {}\n",
        dash(state), dash(power), dash(limiter), dash(text(&kpm["reason"])),
    );
    let qc3b = &kpm["qc3b"];
    let reason = dash(text(&qc3b["reason"]));
    if qc3b["active"] == true {
        let delta = dash(qc3b["delta_mv"].as_u64().map(|mv| mv.to_string()));
        let _ = writeln!(out, "QC3 B 升压 已抬高 {delta} mV · {reason}");
    } else if qc3b["lease"] == true {
        let _ = writeln!(out, "QC3 B 升压 待命 · {reason}");
    }
    out
}

fn context(operation: &str, err: io::Error) -> io::Error {
    io::Error::new(err.kind(), format!("{operation}，{err}"))
}

fn diag(sys: &impl Sys) -> io::Result<String> {
    let stamp = sys.command("date", &["-u", "+%Y%m%dT%H%M%SZ"])
        .map_err(|err| context("无法取得诊断时间", err))?;
    let path = format!("{DIAG_PREFIX}{}.txt", stamp.trim());
    let mut current = status::latest(sys).1;
    // The foreground app is private and not needed to diagnose charging.
    if let Some(scene) = current.get_mut("scene").and_then(Value::as_object_mut) {
        scene.remove("top_pkg");
    }
    let config = Config::load(sys).map_or_else(
        |err| json!({"error": err.to_string()}),
        |cfg| json!(cfg),
    );
    let charger = ChargerReader::default().read(sys);
    let mut reader = SensorReader::default();
    let (battery, raw) = reader.read(sys, charger.path);
    let live = json!({
        "battery": battery,
        "temperatures_c": IDS.into_iter().zip(raw).collect::<Vec<_>>(),
        "batt_therm_c": reader.batt_therm(sys),
        "stock_level": sensors::stock_level(sys),
    });
    let overrides = sys.read(install::LIST).unwrap_or_default();
    let listing = sys.command("ls", &["-lZ", OVERRIDE_DIR])
        .unwrap_or_else(|err| format!("读取覆盖目录失败，{err}"));
    let props = sys.command("getprop", &[]).map(|props| {
        props.lines().filter(|line| line.to_ascii_lowercase().contains("thermal")).collect::<Vec<_>>().join("\n")
    }).unwrap_or_else(|err| format!("读取温控属性失败，{err}"));
    // The boost state as published is in [状态] (kpm); this is the kernel's view now.
    let kernel = kpm::describe(sys);

    let mut report = String::new();
    let _ = writeln!(report, "OUC {}  {}\n", crate::VERSION, stamp.trim());
    let _ = writeln!(report, "[状态]\n{current:#}\n\n[配置]\n{config:#}\n\n[实时传感器]\n{live:#}\n");
    let _ = writeln!(report, "[协议提升 KPM]\n{kernel:#}\n");
    let _ = writeln!(report, "[覆盖登记]\n{overrides}\n[最近 100 条事件]");
    for event in status::events(sys, 100) {
        let _ = writeln!(report, "{}", json!(event));
    }
    let _ = writeln!(report, "\n[覆盖目录 ls -lZ]\n{listing}\n[温控属性]\n{props}");
    atomic(sys, &path, report.as_bytes(), false).map_err(|err| context("无法保存诊断报告", err))?;
    Ok(path)
}

pub fn thermal(sys: &impl Sys, args: &[&str]) -> io::Result<()> {
    match args {
        ["decrypt", input] | ["decrypt", input, _] => {
            let decoded = crypto::decode(&sys.read_bytes(input)?)?;
            if let Some(out) = args.get(2) {
                if out.strip_prefix(OVERRIDE_DIR).is_some_and(|tail| tail.starts_with('/')) {
                    return Err(invalid("温控覆盖目录仅用于已登记的覆盖文件"));
                }
                if out.starts_with("/data/adb/ouc/") {
                    sys.mutate(DATA, Mutation::Directory)?;
                }
                atomic(sys, out, &decoded.bytes, false)
            } else {
                io::stdout().lock().write_all(&decoded.bytes)
            }
        }
        ["patch", "--dry-run", input] => {
            let decoded = crypto::decode(&sys.read_bytes(input)?)?;
            let file = input.rsplit('/').next().unwrap_or(input);
            let envelope = patch::Envelope::load(sys)?;
            let result = patch::apply(decoded.text()?, file, &envelope)?
                .ok_or_else(|| invalid("没有通过门控的充电段"))?;
            io::stdout().lock().write_all(result.text.as_bytes())
        }
        _ => Err(invalid("用法：thermal decrypt <输入> [输出] 或 thermal patch --dry-run <原厂配置>")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{FakeSys, KSUD};

    #[test]
    fn restore_turns_the_lease_off_and_selects_stock() {
        let sys = FakeSys::default();
        sys.reply(&format!("{KSUD} kpm list"), Some("ouc\n"));
        sys.put(config::FILE, br#"{"v":3,"mode":"aggressive","boost":{"enabled":true}}"#);
        restore_locked(&sys).unwrap();
        let off = format!("{KSUD} kpm control ouc off");
        assert!(sys.commands.borrow().contains(&off), "{:?}", sys.commands.borrow());
        let cfg = Config::load(&sys).unwrap();
        assert_eq!((cfg.mode, cfg.boost.enabled), (Mode::Stock, true));
    }

    #[test]
    fn diag_reports_the_kernel_boost_state_without_private_details() {
        let sys = FakeSys::default();
        sys.reply("date -u +%Y%m%dT%H%M%SZ", Some("20261204T000000Z\n"));
        sys.reply(&format!("{KSUD} kpm list"), Some("other_module\nouc\n"));
        sys.reply(&format!("{KSUD} kpm control ouc status"), Some("1287"));
        sys.reply(&format!("{KSUD} kpm control ouc version"), Some("200"));
        sys.put("/dev/ouc/status.json", br#"{"ts":0,"daemon":{"state":"running"},"scene":{"active":"game","top_pkg":"com.example.game"}}"#);
        let path = diag(&sys).unwrap();
        assert_eq!(path, format!("{DIAG_PREFIX}20261204T000000Z.txt"));
        let report = sys.read(&path).unwrap();
        assert!(report.contains("[协议提升 KPM]") && report.contains("\"applied\": 5"), "{report}");
        assert!(report.contains("\"list\": \"ouc\"") && report.contains("\"version\": 200"), "{report}");
        assert!(!report.contains("other_module"), "{report}");
        assert!(report.contains("\"active\": \"game\"") && !report.contains("top_pkg"), "{report}");
        assert!(!report.contains("com.example.game"), "{report}");
        assert!(report.contains("\"boost\""));
    }

    #[test]
    fn summary_prints_the_action_lines() {
        let regulating = json!({
            "daemon": {"state": "running"}, "state": "regulating", "charger": {"power_mw": 27450},
            "control": {"limiter": "skin"},
            "kpm": {"lease": true, "reason": "已提升 QC2：输入 1800 mA，充电 4000 mA",
                "qc3b": {"lease": false, "active": false, "delta_mv": null, "reason": "当前充电器不是 QC3 B 类"}}
        });
        assert_eq!(summary(&regulating), "智能温控 调节中 · 输入功率 27450 mW · 限制因素 机身\n\
            快充提升 正在提升 · 已提升 QC2：输入 1800 mA，充电 4000 mA\n");
        let assisting = json!({
            "daemon": {"state": "running"}, "state": "full", "charger": {"power_mw": null},
            "control": {"limiter": "max"},
            "kpm": {"lease": false, "reason": "QC3 B 类走电荷泵，由 QC3 B 类升压处理",
                "qc3b": {"lease": true, "active": true, "delta_mv": 600, "reason": "升压中"}}
        });
        assert_eq!(summary(&assisting), "智能温控 场景电流上限 · 输入功率 — · 限制因素 场景电流上限\n\
            快充提升 未提升 · QC3 B 类走电荷泵，由 QC3 B 类升压处理\nQC3 B 升压 已抬高 600 mV · 升压中\n");
        let standby = json!({
            "daemon": {"state": "running"}, "state": "holding", "charger": {"power_mw": -5},
            "control": {"limiter": "envelope"},
            "kpm": {"lease": false, "reason": "",
                "qc3b": {"lease": true, "active": false, "delta_mv": null, "reason": "未租约"}}
        });
        assert_eq!(summary(&standby), "智能温控 保持电流 · 输入功率 -5 mW · 限制因素 兜底曲线\n\
            快充提升 未提升 · —\nQC3 B 升压 待命 · 未租约\n");
        // Without a running daemon: the placeholder status.
        let sys = FakeSys::default();
        assert_eq!(summary(&status::latest(&sys).1), "智能温控 守护进程未运行 · 输入功率 — · 限制因素 无\n\
            快充提升 未提升 · 温控守护进程未运行\n");
    }
}
