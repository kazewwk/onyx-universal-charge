// SPDX-License-Identifier: GPL-2.0-only
use std::collections::VecDeque;
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::charger::Charger;
use crate::config::{Config, Mode};
use crate::controller::{self, Limiter, State};
use crate::estimator::Estimate;
use crate::scene::Scene;
use crate::sensors::{Battery, Readings, SensorId, IDS};
use crate::sys::{atomic, Mutation, Sys, RUNTIME, RUNTIME_FALLBACK};
use crate::thermal::install;
use crate::VERSION;

pub const CSV_HEADER: &str = "ts,soc,ibat_ma,vbat_mv,power_mw,target_ma,stock_ma,batt_c,conn_c,chg_c,skin_c,scene,state";
pub const HISTORY_ROWS: usize = 1800;
pub const EVENT_ROWS: usize = 500;
const EVENTS: &str = "/data/adb/ouc/events.log";
const UPTIME: &str = "/proc/uptime";
const KPM_CACHE: &str = "/data/adb/ouc/status.json";
const KPM_PID: &str = "/data/adb/ouc/daemon.pid";
const KPM_CONFIG: &str = "/data/adb/ouc/config";

#[derive(Serialize)]
pub struct Daemon {
    pub state: &'static str,
    pub pid: Option<u32>,
    pub version: &'static str,
    pub uptime_s: u64,
}

#[derive(Serialize)]
pub struct Sensor {
    id: SensorId,
    label: &'static str,
    c: Option<f64>,
    set: f64,
    hard: f64,
    rate: Option<f64>,
    pred: Option<f64>,
    ok: bool,
}

pub fn sensor_status(cfg: &Config, scene: &Scene, soc: Option<i32>, raw: &Readings, estimate: &[Estimate; 4]) -> [Sensor; 4] {
    let targets = controller::targets(cfg, scene.active, soc);
    let hard = controller::hard_limits(cfg);
    std::array::from_fn(|i| Sensor {
        id: IDS[i], label: IDS[i].label(), c: raw[i], set: targets[i], hard: hard[i],
        rate: estimate[i].rate.map(|rate| rate * 60.0), pred: estimate[i].prediction, ok: raw[i].is_some(),
    })
}

#[derive(Default, Serialize)]
pub struct Control {
    pub target_ma: Option<u32>,
    pub applied_ma: Option<u32>,
    pub max_ma: Option<u32>,
    pub min_ma: Option<u32>,
    pub limiter: Limiter,
    pub headroom_c: Option<f64>,
    pub stock_level: Option<u32>,
    pub stock_ma: Option<u32>,
    pub envelope_ma: Option<u32>,
    pub since_change_s: Option<u64>,
}

#[derive(Serialize)]
pub struct Bypass {
    pub supported: bool,
    pub enabled: bool,
    pub active: bool,
    pub reason: &'static str,
}

#[derive(Serialize)]
pub struct Guard {
    pub tripped: bool,
    pub sensor: Option<SensorId>,
}

#[derive(Serialize)]
pub struct Kpm {
    loaded: bool,
    lease: bool,
    tier: Option<u64>,
}

fn process_stat(sys: &impl Sys, pid: u32) -> Option<String> {
    if pid <= 1 {
        return None;
    }
    let stat = sys.read(&format!("/proc/{pid}/stat"))?;
    let (_, rest) = stat.rsplit_once(") ")?;
    match rest.split_whitespace().next()? {
        "Z" | "X" => None,
        _ => Some(rest.to_owned()),
    }
}

pub fn kpm(sys: &impl Sys) -> Option<Kpm> {
    let cfg = sys.read(KPM_CONFIG)?;
    if !cfg.lines().any(|line| line == "mode=auto") {
        return None;
    }
    let pid_file = sys.read(KPM_PID)?;
    let mut pid_fields = pid_file.split_whitespace();
    let pid = pid_fields.next()?.parse().ok()?;
    let start = pid_fields.next()?;
    if pid_fields.next().is_some() || process_stat(sys, pid)?.split_whitespace().nth(19)? != start {
        return None;
    }
    let uptime = sys.read(UPTIME)?;
    let now = uptime.split_whitespace().next()?.split('.').next()?.parse::<u64>().ok()?;
    let cached: Value = serde_json::from_str(&sys.read(KPM_CACHE)?).ok()?;
    let stamp = cached.get("sample_uptime_s")?.as_u64()?;
    if now.checked_sub(stamp)? >= 6 {
        return None;
    }
    let kernel = cached.get("kpm");
    Some(Kpm {
        // v0.1 starts its sampler only after the KPM accepts a control command.
        loaded: kernel.and_then(|field| field.get("loaded")).and_then(Value::as_bool).unwrap_or(true),
        lease: kernel.and_then(|field| field.get("lease"))
            .and_then(|v| v.as_bool().or_else(|| v.as_u64().map(|n| n != 0)))
            .or_else(|| cached.get("active").and_then(Value::as_bool))?,
        tier: kernel.and_then(|field| field.get("tier")).or_else(|| cached.get("tier")).and_then(Value::as_u64),
    })
}

#[derive(Serialize)]
pub struct Frame<'a> {
    pub v: u32,
    pub ts: u64,
    pub daemon: Daemon,
    pub mode: Mode,
    pub state: State,
    pub reason: &'a str,
    pub charger: Charger,
    pub battery: &'a Battery,
    pub sensors: [Sensor; 4],
    pub scene: &'a Scene,
    pub control: Control,
    pub bypass: Bypass,
    pub guard: Guard,
    pub overrides: &'a install::Status,
    pub kpm: Option<Kpm>,
    pub events_seq: u64,
}

fn empty_status(sys: &impl Sys) -> Value {
    let cfg = Config::load(sys).unwrap_or_default();
    let battery = Battery::default();
    let scene = Scene::default();
    let overrides = install::Status::default();
    json!(Frame {
        v: 2, ts: sys.now() as u64,
        daemon: Daemon { state: "stopped", pid: None, version: VERSION, uptime_s: 0 },
        mode: cfg.mode, state: if cfg.mode == Mode::Stock { State::Stock } else { State::Idle },
        reason: "温控守护进程未运行", charger: Charger::default(), battery: &battery,
        sensors: sensor_status(&cfg, &scene, battery.soc, &[None; 4], &[Estimate::default(); 4]),
        scene: &scene, control: Control::default(),
        bypass: Bypass { supported: crate::actuator::bypass_supported(sys), enabled: cfg.bypass.enabled,
            active: false, reason: "温控守护进程未运行" },
        guard: Guard { tripped: false, sensor: None }, overrides: &overrides,
        kpm: kpm(sys), events_seq: 0,
    })
}

pub fn latest(sys: &impl Sys) -> (Option<&'static str>, Value) {
    let selected = [RUNTIME, RUNTIME_FALLBACK].into_iter().filter_map(|directory| {
        let path = format!("{directory}/status.json");
        let value: Value = serde_json::from_slice(&sys.read_bytes(&path).ok()?).ok()?;
        let ts = value.get("ts")?.as_u64()?;
        value.get("daemon")?.as_object()?;
        Some((directory, value, ts, sys.mtime(&path)))
    }).max_by_key(|(_, _, ts, mtime)| (*ts, *mtime));
    let Some((directory, mut value, ts, _)) = selected else { return (None, empty_status(sys)) };
    let now = sys.now() as u64;
    let pid = value["daemon"]["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok());
    let alive = pid.is_some_and(|pid| {
        process_stat(sys, pid).is_some()
            && sys.read(&format!("/proc/{pid}/cmdline")).is_some_and(|raw| {
                let mut args = raw.split('\0');
                args.next().is_some_and(|exe| exe.rsplit('/').next() == Some("oucd"))
                    && args.next() == Some("run")
            })
    });
    if !alive || now.checked_sub(ts).map_or(true, |age| age > 5) {
        value["daemon"]["state"] = json!("stopped");
    }
    (Some(directory), value)
}

pub struct Publisher {
    dir: &'static str,
    rows: VecDeque<String>,
    next_history: f64,
}

impl Publisher {
    pub fn new(sys: &impl Sys) -> io::Result<Self> {
        let dir = if sys.mutate(RUNTIME, Mutation::Directory).is_ok() {
            RUNTIME
        } else {
            sys.mutate(RUNTIME_FALLBACK, Mutation::Directory)?;
            RUNTIME_FALLBACK
        };
        Ok(Self { dir, rows: VecDeque::with_capacity(HISTORY_ROWS), next_history: 0.0 })
    }

    pub fn publish(&mut self, sys: &impl Sys, frame: &Frame<'_>, now: f64) -> io::Result<()> {
        let row = csv_row(frame);
        if self.rows.len() == HISTORY_ROWS {
            self.rows.pop_front();
        }
        self.rows.push_back(row);
        let mut bytes = serde_json::to_vec(frame).map_err(io::Error::other)?;
        bytes.push(b'\n');
        if let Err(err) = atomic(sys, &format!("{}/status.json", self.dir), &bytes, false) {
            if self.dir == RUNTIME_FALLBACK {
                return Err(err);
            }
            sys.mutate(RUNTIME_FALLBACK, Mutation::Directory)?;
            self.dir = RUNTIME_FALLBACK;
            atomic(sys, &format!("{}/status.json", self.dir), &bytes, false)?;
            self.next_history = now;
        }
        if now >= self.next_history {
            let mut csv = format!("{CSV_HEADER}\n");
            for row in &self.rows {
                csv.push_str(row);
                csv.push('\n');
            }
            atomic(sys, &format!("{}/history.csv", self.dir), csv.as_bytes(), false)?;
            self.next_history = now + 10.0;
        }
        Ok(())
    }
}

fn csv_row(frame: &Frame<'_>) -> String {
    fn value<T: ToString>(val: Option<T>) -> String {
        val.map(|v| v.to_string()).unwrap_or_default()
    }
    let temp = |id: SensorId| frame.sensors[id as usize].c.map(|v| format!("{v:.2}")).unwrap_or_default();
    [
        frame.ts.to_string(), value(frame.battery.soc), value(frame.battery.ibat_ma),
        value(frame.battery.vbat_mv), value(frame.battery.power_mw),
        value(frame.control.target_ma), value(frame.control.stock_ma),
        temp(SensorId::Batt), temp(SensorId::Conn), temp(SensorId::Chg), temp(SensorId::Skin),
        frame.scene.active.as_str().into(), frame.state.as_str().into(),
    ].join(",")
}

pub fn history(sys: &impl Sys, n: usize) -> String {
    let dir = latest(sys).0;
    let read = |directory| sys.read(&format!("{directory}/history.csv"));
    let csv = dir.and_then(read).or_else(|| [RUNTIME, RUNTIME_FALLBACK].into_iter().find_map(read))
        .unwrap_or_default();
    let rows: Vec<_> = csv.lines().skip(1).collect();
    let mut result = format!("{CSV_HEADER}\n");
    for row in &rows[rows.len().saturating_sub(n)..] {
        result.push_str(row);
        result.push('\n');
    }
    result
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warn,
    Guard,
    Error,
}

#[derive(Deserialize, Serialize)]
pub struct Event {
    ts: u64,
    level: Level,
    code: String,
    msg: String,
}

pub fn events(sys: &impl Sys, n: usize) -> Vec<Event> {
    let mut rows: Vec<_> = sys.read(EVENTS).unwrap_or_default().lines()
        .rev().filter_map(|line| serde_json::from_str(line).ok()).take(n).collect();
    rows.reverse();
    rows
}

pub struct EventLog {
    pending: Vec<Event>,
    pub seq: u64,
}

impl EventLog {
    pub fn load(sys: &impl Sys) -> Self {
        Self { pending: Vec::new(), seq: events(sys, EVENT_ROWS).len() as u64 }
    }

    pub fn add(&mut self, sys: &impl Sys, level: Level, code: &str, msg: impl Into<String>) {
        self.pending.push(Event { ts: sys.now() as u64, level, code: code.into(), msg: msg.into() });
        self.seq = self.seq.saturating_add(1);
        if self.pending.len() > EVENT_ROWS {
            self.pending.remove(0);
        }
    }

    pub fn flush(&mut self, sys: &impl Sys) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        // Merge events that a concurrent CLI command wrote between daemon ticks.
        let old = events(sys, EVENT_ROWS - self.pending.len());
        let mut jsonl = Vec::new();
        for event in old.iter().chain(&self.pending) {
            serde_json::to_writer(&mut jsonl, event).map_err(io::Error::other)?;
            jsonl.push(b'\n');
        }
        atomic(sys, EVENTS, &jsonl, true)?;
        self.pending.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;

    fn keys(value: &Value, names: &[&str]) {
        let object = value.as_object().expect("JSON object");
        assert_eq!(object.len(), names.len(), "{value}");
        for key in names {
            assert!(object.contains_key(*key), "missing {key} in {value}");
        }
    }

    #[test]
    fn status_has_all_fields_even_when_daemon_is_stopped() {
        let sys = FakeSys::default();
        let s = latest(&sys).1;
        keys(&s, &["v", "ts", "daemon", "mode", "state", "reason", "charger", "battery",
            "sensors", "scene", "control", "bypass", "guard", "overrides", "kpm", "events_seq"]);
        keys(&s["daemon"], &["state", "pid", "version", "uptime_s"]);
        keys(&s["charger"], &["online", "proto", "label", "path", "vbus_mv", "ibus_ma", "power_mw"]);
        keys(&s["battery"], &["soc", "temp_c", "vbat_mv", "ibat_ma", "power_mw", "status"]);
        assert_eq!(s["sensors"].as_array().unwrap().len(), 4);
        for item in s["sensors"].as_array().unwrap() {
            keys(item, &["id", "label", "c", "set", "hard", "rate", "pred", "ok"]);
            assert!(item["c"].is_null());
            assert_eq!(item["ok"], false);
        }
        keys(&s["scene"], &["active", "screen", "top_pkg", "game", "cooler", "cooler_detected", "sconfig"]);
        keys(&s["control"], &["target_ma", "applied_ma", "max_ma", "min_ma", "limiter",
            "headroom_c", "stock_level", "stock_ma", "envelope_ma", "since_change_s"]);
        keys(&s["bypass"], &["supported", "enabled", "active", "reason"]);
        keys(&s["guard"], &["tripped", "sensor"]);
        keys(&s["overrides"], &["state", "files", "key", "checked_ts"]);
        assert!(s["kpm"].is_null());
    }

    #[test]
    fn csv_header_is_exact_and_limit_preserves_order() {
        let sys = FakeSys::default();
        let expected = "ts,soc,ibat_ma,vbat_mv,power_mw,target_ma,stock_ma,batt_c,conn_c,chg_c,skin_c,scene,state\n";
        assert_eq!(history(&sys, 10), expected);
        sys.put("/dev/ouc/status.json", br#"{"ts":0,"daemon":{"state":"running"}}"#);
        sys.put("/dev/ouc/history.csv", format!("{expected}old\nmiddle\nnew\n"));
        assert_eq!(history(&sys, 2), format!("{expected}middle\nnew\n"));
    }

    #[test]
    fn live_status_becomes_stopped_after_five_seconds() {
        let sys = FakeSys::default();
        sys.put("/dev/ouc/status.json", br#"{"ts":100,"daemon":{"state":"running","pid":42}}"#);
        sys.put("/proc/42/stat", "42 (oucd) S");
        sys.put("/proc/42/cmdline", "/data/adb/modules/ouc/bin/oucd\0run\0");
        sys.time.set(105);
        assert_eq!(latest(&sys).1["daemon"]["state"], "running");
        sys.time.set(106);
        assert_eq!(latest(&sys).1["daemon"]["state"], "stopped");
    }
}
