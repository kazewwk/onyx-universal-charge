// SPDX-License-Identifier: GPL-2.0-only
// Charge session log. From plug-in until the charger has been gone for 10 s
// oucd writes one CSV row per second (its own sample plus the extra charging
// nodes tools/chglog.sh read) and the matching kernel lines, then gzips both
// and appends a summary line to index.jsonl. Everything lives in
// /data/adb/ouc/sessions under a size cap (log.max_mb). Read-only towards the
// system: sysfs, procfs and /dev/kmsg are only read. An I/O error here never
// reaches the control loop: it is reported once and the session stops
// recording.
//
// Files (directory 0700, files 0600):
//   <YYYYmmdd-HHMMSS>_<proto>.csv and .kmsg.txt while open: local start time,
//     created at the first flush (15 s after plug-in) and named after the
//     protocol of the newest plugged-in row then
//   <id>.csv.gz and <id>.kmsg.txt.gz once closed; a plain .csv means "not
//     closed" and is recovered at the next start
//   index.jsonl: one summary per closed session
//   state.json: the daemon's view (open session, kmsg, low space) for
//     `ctl sessions`, written at every flush and on every change
use std::fmt::Display;
use std::io::{self, Write as _};

use flate2::write::GzEncoder;
use flate2::Compression;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::boost::Values;
use crate::charger::{Charger, Proto};
use crate::config::Config;
use crate::controller::Output;
use crate::estimator::Estimate;
use crate::scene::Scene;
use crate::sensors::{Battery, Readings, SensorId};
use crate::status::{self, EventLog, Level};
use crate::sys::{atomic, remove, Kmsg, Mutation, Sys, DATA};

pub const DIR: &str = "/data/adb/ouc/sessions";
const INDEX: &str = "/data/adb/ouc/sessions/index.jsonl";
const STATE: &str = "/data/adb/ouc/sessions/state.json";
// A session ends once the charger has been offline this long; shorter gaps
// (a hiccup, an adapter trip) stay in it.
const GRACE_S: f64 = 10.0;
const FLUSH_S: f64 = 15.0;
const CAP_CHECK_S: f64 = 600.0;
// Free space is checked this often while it matters; the status totals are
// recounted this often.
const SPACE_CHECK_S: f64 = 15.0;
const SCAN_S: f64 = 60.0;
// Below 1 GiB free nothing is recorded; above 1.5 GiB recording resumes.
const LOW_SPACE: u64 = 1 << 30;
const SPACE_OK: u64 = 3 << 29;
const KMSG_CAP: u64 = 4 << 20;
const KMSG_PER_TICK: usize = 4096;
const KMSG_KEYS: [&str; 4] = ["ouc:", "stop charge", "exit quick charge", "regulation total_err"];
const KMSG_DROPPED: &str = "# further kernel lines dropped (4 MB per session)";
const MAX_EVENTS: usize = 100;
// Longest gap between two rows that the sums count (a stalled tick).
const MAX_DT_S: f64 = 10.0;
// Distinct labels, protocols, types and states kept per summary.
const MAX_KINDS: usize = 16;
const CELL_MAX: usize = 64;
const CHUNK: usize = 256 << 10;
// Longest line read back from a session file; longer ones are skipped.
const LINE_MAX: usize = 64 << 10;
// Session files by suffix, longest match first.
const SUFFIXES: [&str; 4] = [".csv.gz", ".kmsg.txt.gz", ".csv", ".kmsg.txt"];
// qc3b-info reason codes (kpm/ouc-control.h): an up step, the safe exit.
const QC3B_UP: u32 = 8;
const QC3B_EXITED: u32 = 22;

// Extra charging nodes, as tools/chglog.sh read them (raw kernel units). The
// reader takes a directory and a field name separately.
const USB: &str = "/sys/class/power_supply/usb";
const QCOM: &str = "/sys/class/qcom-battery";
const PD_AUTH: &str = "/sys/devices/platform/soc/soc:mca_strategy_pd_auth";
const PLATFORM_CP: &str = "/sys/devices/platform/soc/soc:mca_platform_cp";
const CP: &str = "/sys/class/xm_power/cp_master";
const FG: &str = "/sys/class/xm_power/fg_master";
const CHARGER_THERMAL: &str = "/sys/devices/platform/soc/soc:mca_charger_thermal";
const INTERFACE: &str = "/sys/devices/platform/soc/soc:mca_charge_interface";
const ZONES: &str = "/sys/class/thermal";
const SYSFS: [(&str, &str); 20] = [
    (USB, "input_current_limit"), (QCOM, "real_type"), (QCOM, "pd_verifed"), (PD_AUTH, "adapter_id"),
    (QCOM, "power_max"), (PLATFORM_CP, "cp_mode"), (CP, "vbus"), (CP, "ibus"), (CP, "vusb"), (CP, "tdie"),
    (FG, "vbatt"), (FG, "ibatt"), (FG, "temp"), (CHARGER_THERMAL, "wired_chg_curr"), (INTERFACE, "iin_limit"),
    (INTERFACE, "ichg_limit"), (INTERFACE, "power_limit"), (INTERFACE, "input_suspend"), (FG, "rsoc"), (FG, "rm"),
];
// Thermal zones by type (zone numbers are not stable across builds).
const ZONE_TYPES: [&str; 3] = ["conn_therm", "conn_therm2", "quiet_therm"];

// The CSV header. Values are as oucd publishes them (status.json units),
// booleans 0/1, an empty cell when unreadable; the SYSFS and zone columns at
// the end are raw kernel text.
pub const COLUMNS: &[&str] = &[
    "ts", "uptime", "online",
    "soc", "vbat_mv", "ibat_ma", "batt_mw", "batt_c", "batt_status",
    "chg_c", "conn_c", "skin_c", "batt_pred_c", "chg_pred_c", "conn_pred_c", "skin_pred_c",
    "state", "limiter", "target_ma", "applied_ma", "max_ma", "stock_ma", "stock_level", "envelope_ma",
    "scene", "screen", "game", "cooler",
    "proto", "label", "path", "vbus_mv", "ibus_ma", "charger_mw", "pump_ma",
    "lease", "mask", "pd_in", "pd_chg", "qc2_in", "qc2_chg", "qc3_in",
    "qc3b_lease", "qc3b_active", "qc3b_delta_mv", "qc3b_vbus_mv", "qc3b_ibus_ma", "qc3b_code", "qc3b_exited",
    "usb_icl", "real_type", "pd_verified", "adapter_id", "power_max", "cp_mode", "cp_vbus", "cp_ibus", "cp_vusb",
    "cp_tdie", "fg_vbatt", "fg_ibatt", "fg_temp", "wired_chg_curr", "iin_limit", "ichg_limit", "power_limit",
    "input_suspend", "rsoc", "rm",
    "conn_therm", "conn_therm2", "quiet_therm",
];

// One daemon tick, as the control loop saw it.
pub struct Sample<'a> {
    // Monotonic seconds, and the wall clock written to the rows.
    pub now: f64,
    pub ts: f64,
    pub battery: &'a Battery,
    pub charger: Charger,
    pub readings: &'a Readings,
    pub estimates: &'a [Estimate; 4],
    pub output: &'a Output,
    pub applied_ma: Option<u32>,
    pub stock_ma: Option<u32>,
    pub stock_level: Option<u32>,
    pub envelope_ma: Option<u32>,
    pub scene: &'a Scene,
    pub kpm: &'a status::Kpm,
    pub mask: Option<u32>,
    pub qc3b_code: Option<u32>,
}

fn opt<T: Display>(value: Option<T>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}

fn temp(value: Option<f64>) -> String {
    value.map_or_else(String::new, |c| format!("{c:.2}"))
}

fn flag(on: bool) -> String {
    if on { "1" } else { "0" }.into()
}

// The serde name of an enum (proto, path, limiter).
fn tag(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(text)) => text,
        _ => String::new(),
    }
}

// A CSV cell: no separators, no line breaks, bounded.
fn clean(text: &str) -> String {
    text.trim().chars().take(CELL_MAX).map(|c| match c {
        ',' => ';',
        c if c.is_control() => ' ',
        c => c,
    }).collect()
}

// First line of a node, as `read -r` in tools/chglog.sh.
fn node(sys: &impl Sys, path: &str) -> String {
    sys.read(path).map_or_else(String::new, |text| clean(text.lines().next().unwrap_or_default()))
}

fn r1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn r2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn path(id: &str, suffix: &str) -> String {
    format!("{DIR}/{id}{suffix}")
}

fn zones(sys: &impl Sys) -> [Option<String>; 3] {
    let mut found: [Option<String>; 3] = Default::default();
    for dir in sys.list(ZONES).into_iter().filter(|name| name.starts_with("thermal_zone")) {
        let kind = sys.read(&format!("{ZONES}/{dir}/type")).unwrap_or_default();
        if let Some(i) = ZONE_TYPES.iter().position(|zone| *zone == kind.trim()) {
            found[i].get_or_insert_with(|| format!("{ZONES}/{dir}/temp"));
        }
    }
    found
}

// One CSV row, in COLUMNS order.
fn cells(sys: &impl Sys, s: &Sample<'_>, zones: &[Option<String>; 3]) -> Vec<String> {
    let (b, c, k) = (s.battery, &s.charger, s.kpm);
    let q = &k.qc3b;
    let leased = |pick: fn(Values) -> u32| opt(k.values.map(pick));
    let reading = |id: SensorId| temp(s.readings[id as usize]);
    let predicted = |id: SensorId| temp(s.estimates[id as usize].prediction);
    let uptime = sys.read("/proc/uptime").and_then(|text| text.split_whitespace().next().map(clean));
    let mut row = vec![
        format!("{:.1}", s.ts), uptime.unwrap_or_default(), flag(c.online),
        opt(b.soc), opt(b.vbat_mv), opt(b.ibat_ma), opt(b.power_mw), reading(SensorId::Batt), clean(&b.status),
        reading(SensorId::Chg), reading(SensorId::Conn), reading(SensorId::Skin),
        predicted(SensorId::Batt), predicted(SensorId::Chg), predicted(SensorId::Conn), predicted(SensorId::Skin),
        s.output.state.as_str().into(), tag(s.output.limiter), opt(s.output.target_ma), opt(s.applied_ma),
        opt(s.output.max_ma), opt(s.stock_ma), opt(s.stock_level), opt(s.envelope_ma),
        s.scene.active.as_str().into(), flag(s.scene.screen), flag(s.scene.game), flag(s.scene.cooler_detected),
        tag(c.proto), clean(c.label), tag(c.path), opt(c.vbus_mv), opt(c.ibus_ma), opt(c.power_mw), opt(c.pump_ma),
        flag(k.lease), opt(s.mask), leased(|v| v.pd_in), leased(|v| v.pd_chg), leased(|v| v.qc2_in),
        leased(|v| v.qc2_chg), leased(|v| v.qc3_in),
        flag(q.lease), flag(q.active), opt(q.delta_mv), opt(q.vbus_mv), opt(q.ibus_ma), opt(s.qc3b_code), flag(q.exited),
    ];
    row.extend(SYSFS.iter().map(|(dir, field)| node(sys, &format!("{dir}/{field}"))));
    row.extend(zones.iter().map(|zone| zone.as_deref().map_or_else(String::new, |path| node(sys, path))));
    row
}

// Where the summary's fields sit, by header name, so a leftover file from
// another version still parses.
struct Layout {
    ts: Option<usize>,
    online: Option<usize>,
    soc: Option<usize>,
    ibat: Option<usize>,
    mw: Option<usize>,
    temps: [Option<usize>; 4],
    state: Option<usize>,
    proto: Option<usize>,
    label: Option<usize>,
    real_type: Option<usize>,
    lease: Option<usize>,
    qc3b_lease: Option<usize>,
    qc3b_delta: Option<usize>,
    qc3b_code: Option<usize>,
    qc3b_exited: Option<usize>,
}

impl Layout {
    fn new<'a>(header: impl IntoIterator<Item = &'a str>) -> Self {
        let names: Vec<&str> = header.into_iter().map(str::trim).collect();
        let at = |name: &str| names.iter().position(|column| *column == name);
        Self {
            ts: at("ts"), online: at("online"), soc: at("soc"), ibat: at("ibat_ma"), mw: at("batt_mw"),
            temps: [at("batt_c"), at("chg_c"), at("conn_c"), at("skin_c")],
            state: at("state"), proto: at("proto"), label: at("label"), real_type: at("real_type"),
            lease: at("lease"), qc3b_lease: at("qc3b_lease"), qc3b_delta: at("qc3b_delta_mv"),
            qc3b_code: at("qc3b_code"), qc3b_exited: at("qc3b_exited"),
        }
    }
}

// What the summary takes from one row.
#[derive(Clone, Debug, Default)]
struct Facts {
    ts: f64,
    online: bool,
    soc: Option<i64>,
    // Positive while charging (sensors.rs negates the gauge's current_now).
    ibat_ma: Option<i64>,
    batt_mw: Option<i64>,
    temps: [Option<f64>; 4],
    state: String,
    proto: String,
    label: String,
    real_type: String,
    lease: bool,
    qc3b_lease: bool,
    qc3b_delta_mv: Option<u32>,
    qc3b_code: Option<u32>,
    qc3b_exited: bool,
}

impl Facts {
    fn parse(layout: &Layout, cells: &[&str]) -> Option<Self> {
        let cell = |at: Option<usize>| at.and_then(|i| cells.get(i)).map(|text| text.trim()).filter(|text| !text.is_empty());
        let int = |at: Option<usize>| cell(at).and_then(|text| text.parse::<i64>().ok());
        let real = |at: Option<usize>| cell(at).and_then(|text| text.parse::<f64>().ok()).filter(|v| v.is_finite());
        let small = |at: Option<usize>| cell(at).and_then(|text| text.parse::<u32>().ok());
        let text = |at: Option<usize>| cell(at).unwrap_or_default().to_owned();
        let on = |at: Option<usize>| cell(at) == Some("1");
        let proto = text(layout.proto);
        Some(Self {
            ts: real(layout.ts)?,
            online: if layout.online.is_some() { on(layout.online) } else { !matches!(proto.as_str(), "" | "none") },
            soc: int(layout.soc), ibat_ma: int(layout.ibat), batt_mw: int(layout.mw),
            temps: layout.temps.map(real),
            state: text(layout.state), proto, label: text(layout.label), real_type: text(layout.real_type),
            lease: on(layout.lease), qc3b_lease: on(layout.qc3b_lease), qc3b_delta_mv: small(layout.qc3b_delta),
            qc3b_code: small(layout.qc3b_code), qc3b_exited: on(layout.qc3b_exited),
        })
    }
}

fn bump<T: Copy + std::ops::AddAssign>(list: &mut Vec<(String, T)>, key: &str, by: T) {
    if let Some(entry) = list.iter_mut().find(|(name, _)| name == key) {
        entry.1 += by;
    } else if !key.is_empty() && list.len() < MAX_KINDS {
        list.push((key.to_owned(), by));
    }
}

fn note(list: &mut Vec<String>, key: &str) {
    if !key.is_empty() && list.len() < MAX_KINDS && !list.iter().any(|name| name == key) {
        list.push(key.to_owned());
    }
}

// Running totals for index.jsonl: O(1) per session apart from the event
// list (at most MAX_EVENTS).
#[derive(Default)]
struct Summary {
    rows: u64,
    start_ts: Option<f64>,
    last_ts: Option<f64>,
    last_online_ts: Option<f64>,
    soc_start: Option<i64>,
    soc_end: Option<i64>,
    mah: f64,
    mwh: f64,
    charging_s: f64,
    max_mw: Option<i64>,
    max_c: [Option<f64>; 4],
    state_s: Vec<(String, f64)>,
    boost_s: f64,
    // Plugged-in rows per charger label.
    labels: Vec<(String, u64)>,
    protos: Vec<String>,
    real_types: Vec<String>,
    last_proto: Option<String>,
    qc3b: bool,
    raised: bool,
    exited: bool,
    trigger: Option<String>,
    events: Vec<Value>,
    prev: Option<Facts>,
}

impl Summary {
    fn add(&mut self, row: Facts) {
        self.rows += 1;
        if let Some(prev) = &self.prev {
            // Sample and hold: a row stands for the interval up to the next.
            let dt = (row.ts - prev.ts).clamp(0.0, MAX_DT_S);
            if let Some(ma) = prev.ibat_ma.filter(|ma| *ma > 0) {
                self.mah += ma as f64 * dt / 3600.0;
                self.mwh += prev.batt_mw.unwrap_or(0).max(0) as f64 * dt / 3600.0;
                self.charging_s += dt;
            }
            bump(&mut self.state_s, &prev.state, dt);
            if prev.lease || prev.qc3b_lease {
                self.boost_s += dt;
            }
        }
        self.start_ts.get_or_insert(row.ts);
        self.last_ts = Some(row.ts);
        if row.online {
            self.last_online_ts = Some(row.ts);
            bump(&mut self.labels, &row.label, 1);
            note(&mut self.protos, &row.proto);
            if !row.proto.is_empty() {
                self.last_proto = Some(row.proto.clone());
            }
        }
        if let Some(soc) = row.soc {
            self.soc_start.get_or_insert(soc);
            self.soc_end = Some(soc);
        }
        if let (Some(mw), true) = (row.batt_mw, row.ibat_ma.is_some_and(|ma| ma > 0)) {
            self.max_mw = Some(self.max_mw.map_or(mw, |max| max.max(mw)));
        }
        for (max, c) in self.max_c.iter_mut().zip(row.temps) {
            if let Some(c) = c {
                *max = Some(max.map_or(c, |old| old.max(c)));
            }
        }
        note(&mut self.real_types, &row.real_type);
        self.qc3b |= row.proto == "qc3b" || row.qc3b_lease;
        self.raised |= row.qc3b_code == Some(QC3B_UP) || row.qc3b_delta_mv.is_some_and(|mv| mv > 0);
        self.exited |= row.qc3b_code == Some(QC3B_EXITED) || row.qc3b_exited;
        self.prev = Some(row);
    }

    // KPM lines: "ouc: QC3 B safe exit (<trigger>, #n): ..." and
    // "ouc: QC3 B plug raised (...)".
    fn kernel_line(&mut self, text: &str) {
        if let Some((_, rest)) = text.split_once("QC3 B safe exit (") {
            self.qc3b = true;
            self.exited = true;
            if self.trigger.is_none() {
                let end = rest.find([',', ')']).unwrap_or(rest.len());
                self.trigger = Some(clean(&rest[..end]));
            }
        } else if text.contains("QC3 B plug raised") {
            self.qc3b = true;
            self.raised = true;
        }
    }

    fn event(&mut self, event: &status::Event) {
        if self.events.len() < MAX_EVENTS {
            self.events.push(json!(event));
        }
    }

    // The label seen on most plugged-in rows.
    fn label(&self) -> String {
        let mut best: Option<&(String, u64)> = None;
        for entry in &self.labels {
            if best.map_or(true, |top| entry.1 > top.1) {
                best = Some(entry);
            }
        }
        best.map_or_else(|| Proto::None.label().to_owned(), |(label, _)| label.clone())
    }

    fn to_json(&self, id: &str, files: Value, end: &str, incomplete: bool, kmsg_dropped: bool) -> Value {
        let start = self.start_ts.unwrap_or_default();
        let end_ts = self.last_online_ts.or(self.last_ts).unwrap_or(start);
        let avg_mw = (self.charging_s > 0.0).then(|| (self.mwh * 3600.0 / self.charging_s).round() as i64);
        let qc3b = self.qc3b.then(|| json!({"raised": self.raised, "exited": self.exited, "trigger": self.trigger}));
        let states: Map<String, Value> = self.state_s.iter().map(|(state, s)| (state.clone(), json!(r1(*s)))).collect();
        let max = |id: SensorId| self.max_c[id as usize].map(r2);
        json!({
            "id": id, "start_ts": r1(start), "end_ts": r1(end_ts), "duration_s": r1((end_ts - start).max(0.0)),
            "label": self.label(), "protos": self.protos, "real_types": self.real_types,
            "soc_start": self.soc_start, "soc_end": self.soc_end, "mah_in": r1(self.mah), "mwh_in": r1(self.mwh),
            "avg_mw": avg_mw, "max_mw": self.max_mw,
            "max_batt_c": max(SensorId::Batt), "max_chg_c": max(SensorId::Chg),
            "max_conn_c": max(SensorId::Conn), "max_skin_c": max(SensorId::Skin),
            "state_s": states, "boost_s": r1(self.boost_s), "qc3b": qc3b, "events": self.events, "files": files,
            "end": end, "incomplete": incomplete, "kmsg_dropped": kmsg_dropped, "low_space": end == "low_space"
        })
    }
}

// "YYYYmmdd-HHMMSS" for seconds since the epoch already shifted to local time.
fn stamp(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // civil_from_days (H. Hinnant).
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

// A file name for the session, unused so far.
fn free_id(sys: &impl Sys, stamp: &str, proto: Option<&str>) -> String {
    let proto = proto.filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("unknown");
    let base = format!("{stamp}_{proto}");
    (1..100).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
        .find(|id| SUFFIXES.iter().all(|suffix| !sys.exists(&path(id, suffix))))
        .unwrap_or(base)
}

// Gzips `src` into `dst` in chunks (a partial `dst` from an interrupted
// close is replaced). Returns the bytes of `dst`.
fn compress(sys: &impl Sys, src: &str, dst: &str) -> io::Result<u64> {
    remove(sys, dst)?;
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    let (mut offset, mut written) = (0u64, 0u64);
    loop {
        let chunk = sys.read_at(src, offset, CHUNK)?;
        if chunk.is_empty() {
            break;
        }
        offset += chunk.len() as u64;
        gz.write_all(&chunk)?;
        let out = std::mem::take(gz.get_mut());
        if !out.is_empty() {
            sys.mutate(dst, Mutation::Append(&out))?;
            written += out.len() as u64;
        }
    }
    let out = gz.finish()?;
    sys.mutate(dst, Mutation::Append(&out))?;
    Ok(written + out.len() as u64)
}

// Calls `each` with every complete line of a file, read in chunks. A torn
// last line (no newline) and lines over LINE_MAX are skipped.
fn lines(sys: &impl Sys, path: &str, mut each: impl FnMut(&str)) -> io::Result<()> {
    let (mut offset, mut pending, mut skipping) = (0u64, Vec::new(), false);
    loop {
        let chunk = sys.read_at(path, offset, CHUNK)?;
        if chunk.is_empty() {
            return Ok(());
        }
        offset += chunk.len() as u64;
        for piece in chunk.split_inclusive(|b| *b == b'\n') {
            let complete = piece.last() == Some(&b'\n');
            let piece = if complete { &piece[..piece.len() - 1] } else { piece };
            if !skipping {
                pending.extend_from_slice(piece);
                if pending.len() > LINE_MAX {
                    pending.clear();
                    skipping = true;
                }
            }
            if complete {
                if !skipping {
                    each(&*String::from_utf8_lossy(&pending));
                }
                pending.clear();
                skipping = false;
            }
        }
    }
}

fn indexed(sys: &impl Sys, id: &str) -> bool {
    let needle = format!("\"id\":{}", json!(id));
    sys.read_bytes(INDEX).is_ok_and(|bytes| String::from_utf8_lossy(&bytes).lines().any(|line| line.contains(&needle)))
}

// Gzips a session's files, records its summary and removes the plain files,
// the CSV last: a plain CSV left behind means "not closed".
fn seal(sys: &impl Sys, id: &str, rows: u64, summary: impl FnOnce(Value) -> Value) -> io::Result<()> {
    let (csv, kmsg) = (path(id, ".csv"), path(id, ".kmsg.txt"));
    let kmsg_gz = format!("{kmsg}.gz");
    let mut bytes = compress(sys, &csv, &format!("{csv}.gz"))?;
    let kmsg_name = if sys.exists(&kmsg) {
        bytes += compress(sys, &kmsg, &kmsg_gz)?;
        remove(sys, &kmsg)?;
        Some(format!("{id}.kmsg.txt.gz"))
    } else if sys.exists(&kmsg_gz) {
        // An interrupted close already got this far.
        bytes += sys.size(&kmsg_gz).unwrap_or_default();
        Some(format!("{id}.kmsg.txt.gz"))
    } else {
        None
    };
    let line = summary(json!({"csv": format!("{id}.csv.gz"), "kmsg": kmsg_name, "bytes": bytes, "rows": rows}));
    if !indexed(sys, id) {
        let mut text = line.to_string();
        text.push('\n');
        sys.mutate(INDEX, Mutation::Append(text.as_bytes()))?;
    }
    remove(sys, &csv)
}

// A leftover plain CSV (crash, reboot, a failed close): summarized from its
// own rows and kernel lines, then sealed as incomplete.
fn recover(sys: &impl Sys, id: &str) -> io::Result<()> {
    let mut summary = Summary::default();
    let mut layout: Option<Layout> = None;
    lines(sys, &path(id, ".csv"), |line| {
        let cells: Vec<&str> = line.split(',').collect();
        if layout.is_none() {
            layout = Some(Layout::new(cells.iter().copied()));
        } else if let Some(facts) = layout.as_ref().and_then(|layout| Facts::parse(layout, &cells)) {
            summary.add(facts);
        }
    })?;
    let kmsg = path(id, ".kmsg.txt");
    let mut dropped = false;
    if sys.exists(&kmsg) {
        lines(sys, &kmsg, |line| {
            if line.starts_with('#') {
                dropped = true;
            } else if let Some(text) = line.splitn(3, ' ').nth(2) {
                summary.kernel_line(text);
            }
        })?;
    }
    let rows = summary.rows;
    seal(sys, id, rows, |files| summary.to_json(id, files, "recovered", true, dropped))
}

#[derive(Default)]
struct Entry {
    files: Vec<String>,
    bytes: u64,
    gz: bool,
    plain: bool,
}

// The sessions directory: every file's bytes, and the session files by id
// (ids start with the local start time, so they sort oldest first).
#[derive(Default)]
struct Listing {
    total: u64,
    sessions: std::collections::BTreeMap<String, Entry>,
}

impl Listing {
    fn read(sys: &impl Sys) -> Self {
        let mut listing = Self::default();
        for name in sys.list(DIR) {
            let bytes = sys.size(&format!("{DIR}/{name}")).unwrap_or_default();
            listing.total += bytes;
            let Some((id, suffix)) = SUFFIXES.iter().find_map(|suffix| name.strip_suffix(suffix).map(|id| (id, *suffix))) else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            let entry = listing.sessions.entry(id.to_owned()).or_default();
            entry.bytes += bytes;
            entry.gz |= suffix == ".csv.gz";
            entry.plain |= suffix == ".csv";
            entry.files.push(name);
        }
        listing
    }

    // Closed sessions: sealed and no plain CSV left.
    fn closed(&self) -> u32 {
        self.sessions.values().filter(|entry| entry.gz && !entry.plain).count() as u32
    }
}

fn line_id(line: &str) -> Option<String> {
    serde_json::from_str::<Value>(line).ok()?.get("id")?.as_str().map(str::to_owned)
}

fn drop_from_index(sys: &impl Sys, gone: &[String]) -> io::Result<()> {
    let Some(bytes) = sys.read_bytes(INDEX).ok().filter(|_| !gone.is_empty()) else { return Ok(()) };
    let mut kept = String::new();
    for line in String::from_utf8_lossy(&bytes).lines().filter(|line| !line.trim().is_empty()) {
        if !line_id(line).is_some_and(|id| gone.contains(&id)) {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    atomic(sys, INDEX, kept.as_bytes(), true)
}

// Deletes whole sessions, oldest first, until the directory is at most 90 %
// of `cap`; never the open one. Returns how many went.
fn prune(sys: &impl Sys, cap: u64, open: Option<&str>) -> io::Result<u32> {
    let listing = Listing::read(sys);
    if listing.total <= cap {
        return Ok(0);
    }
    let target = cap / 10 * 9;
    let mut total = listing.total;
    let mut gone = Vec::new();
    for (id, entry) in &listing.sessions {
        if total <= target {
            break;
        }
        if Some(id.as_str()) == open {
            continue;
        }
        for name in &entry.files {
            remove(sys, &format!("{DIR}/{name}"))?;
        }
        total = total.saturating_sub(entry.bytes);
        gone.push(id.clone());
    }
    drop_from_index(sys, &gone)?;
    Ok(gone.len() as u32)
}

fn cap_bytes(cfg: &Config) -> u64 {
    u64::try_from(cfg.log.max_mb.clamp(64, 4096)).unwrap_or(2048) << 20
}

struct Session {
    // File name stem, chosen at the first flush.
    id: Option<String>,
    stamp: String,
    start_ts: f64,
    layout: Layout,
    zones: [Option<String>; 3],
    offline_since: Option<f64>,
    rows: String,
    lines: String,
    kmsg: Option<Box<dyn Kmsg>>,
    kmsg_file: bool,
    kmsg_bytes: u64,
    kmsg_dropped: bool,
    created: bool,
    next_row: f64,
    next_flush: f64,
    next_cap: f64,
    // A write failed: nothing more is recorded for this session.
    failed: bool,
    summary: Summary,
}

impl Session {
    fn sample(&mut self, sys: &impl Sys, s: &Sample<'_>) {
        // At most one row per second, on the main loop's schedule: a late
        // tick does not push the next row back.
        if s.now >= self.next_row {
            self.next_row = if self.next_row + 1.0 > s.now { self.next_row + 1.0 } else { s.now + 1.0 };
            let row = cells(sys, s, &self.zones);
            let refs: Vec<&str> = row.iter().map(String::as_str).collect();
            if let Some(facts) = Facts::parse(&self.layout, &refs) {
                self.summary.add(facts);
            }
            self.rows.push_str(&row.join(","));
            self.rows.push('\n');
        }
        let Some(mut kmsg) = self.kmsg.take() else { return };
        for _ in 0..KMSG_PER_TICK {
            match kmsg.record() {
                Ok(Some((kts, text))) => {
                    if KMSG_KEYS.iter().any(|key| text.contains(key)) {
                        self.kernel_line(kts, s.ts, &text);
                    }
                }
                Ok(None) => break,
                // The kernel log stops for this session; rows go on.
                Err(_) => return,
            }
        }
        self.kmsg = Some(kmsg);
    }

    // "<kernel s> <wall clock of the tick that read it> <message>"
    fn kernel_line(&mut self, kts: f64, ts: f64, text: &str) {
        self.summary.kernel_line(text);
        if self.kmsg_dropped {
            return;
        }
        let line = format!("{kts:.6} {ts:.1} {}\n", text.replace(['\r', '\n'], " "));
        if self.kmsg_bytes + line.len() as u64 > KMSG_CAP {
            self.kmsg_dropped = true;
            self.lines.push_str(KMSG_DROPPED);
            self.lines.push('\n');
            return;
        }
        self.kmsg_bytes += line.len() as u64;
        self.lines.push_str(&line);
    }

    // Appends the buffered rows and kernel lines; the first flush names and
    // creates the files. Returns the bytes written.
    fn flush(&mut self, sys: &impl Sys, now: f64) -> io::Result<u64> {
        self.next_flush = now + FLUSH_S;
        let id = match &self.id {
            Some(id) => id.clone(),
            None => {
                let id = free_id(sys, &self.stamp, self.summary.last_proto.as_deref());
                self.id = Some(id.clone());
                id
            }
        };
        let mut written = 0;
        if !self.created || !self.rows.is_empty() {
            let mut bytes = std::mem::take(&mut self.rows);
            if !self.created {
                bytes.insert_str(0, &format!("{}\n", COLUMNS.join(",")));
            }
            sys.mutate(&path(&id, ".csv"), Mutation::Append(bytes.as_bytes()))?;
            self.created = true;
            written += bytes.len() as u64;
        }
        if !self.lines.is_empty() || (!self.kmsg_file && self.kmsg.is_some()) {
            let bytes = std::mem::take(&mut self.lines);
            sys.mutate(&path(&id, ".kmsg.txt"), Mutation::Append(bytes.as_bytes()))?;
            self.kmsg_file = true;
            written += bytes.len() as u64;
        }
        Ok(written)
    }

    fn close(&mut self, sys: &impl Sys, end: &str, now: f64) -> io::Result<()> {
        if !self.failed {
            self.flush(sys, now)?;
        }
        let Some(id) = self.id.clone().filter(|_| self.created) else { return Ok(()) };
        let (summary, failed, dropped) = (&self.summary, self.failed, self.kmsg_dropped);
        seal(sys, &id, summary.rows, |files| summary.to_json(&id, files, end, failed, dropped))
    }
}

// Owned by the daemon; every call is infallible towards the control loop.
#[derive(Default)]
pub struct Logger {
    ready: bool,
    session: Option<Session>,
    enabled: bool,
    cap: u64,
    low_space: bool,
    kmsg_ok: Option<bool>,
    used_bytes: u64,
    count: u32,
    next_scan: f64,
    next_space: f64,
    // An error was reported since the last session start.
    reported: bool,
    // What state.json last said, its row count aside.
    state: Option<Value>,
}

impl Logger {
    pub fn tick(&mut self, sys: &impl Sys, events: &mut EventLog, cfg: &Config, s: &Sample<'_>) {
        let recent = events.take_recent();
        self.enabled = cfg.log.enabled;
        self.cap = cap_bytes(cfg);
        if !self.ready {
            self.ready = true;
            self.startup(sys, events, s.now);
        }
        if (self.session.is_some() || self.low_space || (self.enabled && s.charger.online)) && s.now >= self.next_space {
            self.next_space = s.now + SPACE_CHECK_S;
            self.check_space(sys, events);
        }
        if self.session.is_none() && self.enabled && !self.low_space && s.charger.online {
            self.start(sys, events, s);
        }
        let mut flushed = false;
        if let Some(mut session) = self.session.take() {
            for event in &recent {
                session.summary.event(event);
            }
            let stop = if !self.enabled {
                Some("disabled")
            } else if self.low_space {
                Some("low_space")
            } else {
                None
            };
            if stop.is_none() && !session.failed {
                session.sample(sys, s);
            }
            if s.charger.online {
                session.offline_since = None;
            } else if session.offline_since.is_none() {
                session.offline_since = Some(s.now);
            }
            // Rows go on during the grace period; the last one is kept.
            let end = stop.or_else(|| session.offline_since.is_some_and(|since| s.now - since >= GRACE_S).then_some("unplug"));
            if let Some(end) = end {
                self.close(sys, events, session, end, s.now);
            } else {
                if !session.failed && s.now >= session.next_flush {
                    match session.flush(sys, s.now) {
                        Ok(bytes) => {
                            self.used_bytes += bytes;
                            flushed = true;
                        }
                        Err(err) => {
                            session.failed = true;
                            self.report(sys, events, "写入", &err);
                        }
                    }
                }
                if s.now >= session.next_cap {
                    session.next_cap = s.now + CAP_CHECK_S;
                    self.enforce_cap(sys, events, session.id.as_deref());
                }
                self.session = Some(session);
            }
        }
        if s.now >= self.next_scan {
            self.scan(sys, s.now);
        }
        self.sync_state(sys, events, flushed);
    }

    // At daemon exit: the open session is closed and sealed.
    pub fn shutdown(&mut self, sys: &impl Sys, events: &mut EventLog) {
        if let Some(session) = self.session.take() {
            self.close(sys, events, session, "stop", sys.monotonic());
        }
        if self.ready {
            self.sync_state(sys, events, true);
        }
    }

    pub fn status(&self, cfg: &Config) -> status::Log {
        status::Log {
            enabled: cfg.log.enabled, active: self.session.as_ref().is_some_and(|session| !session.failed),
            used_bytes: self.used_bytes, count: self.count, low_space: self.low_space,
        }
    }

    fn startup(&mut self, sys: &impl Sys, events: &mut EventLog, now: f64) {
        if let Err(err) = sys.mutate(DIR, Mutation::Directory) {
            self.report(sys, events, "创建目录", &err);
            return;
        }
        self.kmsg_ok = Some(sys.kmsg().is_ok());
        self.recover_all(sys, events);
        self.enforce_cap(sys, events, None);
        self.scan(sys, now);
    }

    fn recover_all(&mut self, sys: &impl Sys, events: &mut EventLog) {
        let leftovers: Vec<String> =
            sys.list(DIR).into_iter().filter_map(|name| name.strip_suffix(".csv").map(str::to_owned)).collect();
        for id in leftovers.iter().filter(|id| !id.is_empty()) {
            if let Err(err) = recover(sys, id) {
                self.report(sys, events, "整理遗留记录", &err);
            }
        }
    }

    fn check_space(&mut self, sys: &impl Sys, events: &mut EventLog) {
        // Unknown free space blocks nothing.
        let Some(free) = sys.free_bytes(DATA) else { return };
        if !self.low_space && free < LOW_SPACE {
            self.low_space = true;
            events.add(sys, Level::Warn, "log_low_space", "存储剩余不足 1 GiB，充电记录已暂停");
        } else if self.low_space && free > SPACE_OK {
            self.low_space = false;
            events.add(sys, Level::Info, "log_resumed", "存储剩余已超过 1.5 GiB，充电记录恢复");
        }
    }

    fn start(&mut self, sys: &impl Sys, events: &mut EventLog, s: &Sample<'_>) {
        self.reported = false;
        // Leftovers of a session whose close failed earlier in this run.
        self.recover_all(sys, events);
        let local = s.ts + sys.local_offset(s.ts) as f64;
        let kmsg = sys.kmsg().ok();
        self.kmsg_ok = Some(kmsg.is_some());
        self.session = Some(Session {
            id: None, stamp: stamp(local.floor() as i64), start_ts: s.ts, layout: Layout::new(COLUMNS.iter().copied()),
            zones: zones(sys), offline_since: None, rows: String::new(), lines: String::new(), kmsg,
            kmsg_file: false, kmsg_bytes: 0, kmsg_dropped: false, created: false, next_row: s.now,
            next_flush: s.now + FLUSH_S, next_cap: s.now + CAP_CHECK_S, failed: false, summary: Summary::default(),
        });
    }

    fn close(&mut self, sys: &impl Sys, events: &mut EventLog, mut session: Session, end: &str, now: f64) {
        if let Err(err) = session.close(sys, end, now) {
            // The plain files stay and are recovered at the next start.
            self.report(sys, events, "保存", &err);
        }
        self.enforce_cap(sys, events, None);
        self.scan(sys, now);
    }

    fn enforce_cap(&mut self, sys: &impl Sys, events: &mut EventLog, open: Option<&str>) {
        match prune(sys, self.cap, open) {
            Ok(0) => {}
            Ok(n) => events.add(sys, Level::Info, "log_pruned", format!("充电记录超过容量上限，已删除最早的 {n} 次记录")),
            Err(err) => self.report(sys, events, "清理", &err),
        }
    }

    fn scan(&mut self, sys: &impl Sys, now: f64) {
        let listing = Listing::read(sys);
        self.used_bytes = listing.total;
        self.count = listing.closed();
        self.next_scan = now + SCAN_S;
    }

    fn sync_state(&mut self, sys: &impl Sys, events: &mut EventLog, force: bool) {
        let active = self.session.as_ref().and_then(|session| {
            let id = session.id.as_ref().filter(|_| !session.failed)?;
            Some(json!({
                "id": id, "start_ts": r1(session.start_ts), "rows": session.summary.rows, "label": session.summary.label()
            }))
        });
        let key = json!({
            "enabled": self.enabled, "kmsg": self.kmsg_ok, "low_space": self.low_space,
            "active": active.as_ref().map(|active| active["id"].clone())
        });
        if !force && self.state.as_ref() == Some(&key) {
            return;
        }
        // Not retried every tick if it fails.
        self.state = Some(key);
        let value = json!({
            "pid": std::process::id(), "enabled": self.enabled, "kmsg": self.kmsg_ok, "low_space": self.low_space,
            "active": active
        });
        let mut bytes = value.to_string().into_bytes();
        bytes.push(b'\n');
        if let Err(err) = atomic(sys, STATE, &bytes, false) {
            self.report(sys, events, "写入状态", &err);
        }
    }

    fn report(&mut self, sys: &impl Sys, events: &mut EventLog, operation: &str, err: &io::Error) {
        if !self.reported {
            self.reported = true;
            eprintln!("充电记录{operation}失败：{err}");
            events.add(sys, Level::Error, "log_error", format!("充电记录{operation}失败，本次充电不再记录：{err}"));
        }
    }
}

// status.log while no daemon publishes.
pub fn idle_status(sys: &impl Sys, cfg: &Config) -> status::Log {
    let listing = Listing::read(sys);
    status::Log {
        enabled: cfg.log.enabled, active: false, used_bytes: listing.total, count: listing.closed(), low_space: false,
    }
}

// state.json, if the daemon that wrote it is the one running now.
fn daemon_state(sys: &impl Sys) -> (Option<Value>, bool) {
    let stored: Option<Value> = sys.read_bytes(STATE).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let current = status::latest(sys).1;
    let running = current["daemon"]["state"] == "running"
        && stored.as_ref().is_some_and(|state| state["pid"].is_u64() && state["pid"] == current["daemon"]["pid"]);
    (stored, running)
}

// `ctl sessions [N]`: summaries newest first. The open session belongs to
// the daemon and comes from its state.json.
pub fn report(sys: &impl Sys, n: usize) -> Value {
    let cfg = Config::load(sys).unwrap_or_default();
    let (stored, running) = daemon_state(sys);
    let state = stored.unwrap_or(Value::Null);
    let listing = Listing::read(sys);
    let free = sys.free_bytes(DATA);
    let mut sessions: Vec<Value> = sys.read_bytes(INDEX).map(|bytes| {
        String::from_utf8_lossy(&bytes).lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(Value::is_object).collect()
    }).unwrap_or_default();
    let start = |summary: &Value| summary["start_ts"].as_f64().unwrap_or_default();
    sessions.sort_by(|a, b| start(b).total_cmp(&start(a)));
    sessions.truncate(n);
    let active = if running && state["active"].is_object() { state["active"].clone() } else { Value::Null };
    let low_space = if running {
        state["low_space"].as_bool().unwrap_or(false)
    } else {
        free.is_some_and(|free| free < LOW_SPACE)
    };
    json!({
        "ok": true, "enabled": cfg.log.enabled, "max_mb": cfg.log.max_mb, "used_bytes": listing.total,
        "free_bytes": free, "count": listing.closed(), "low_space": low_space,
        "kmsg": state["kmsg"].as_bool().unwrap_or(false), "active": active, "sessions": sessions
    })
}

// `ctl sessions clear`: every session but the open one, and the index.
// Returns how many sessions went.
pub fn clear(sys: &impl Sys) -> io::Result<u32> {
    let (stored, running) = daemon_state(sys);
    let open = stored.filter(|_| running).and_then(|state| state["active"]["id"].as_str().map(str::to_owned));
    let mut deleted = 0;
    for (id, entry) in &Listing::read(sys).sessions {
        if Some(id) == open.as_ref() {
            continue;
        }
        for name in &entry.files {
            remove(sys, &format!("{DIR}/{name}"))?;
        }
        deleted += 1;
    }
    remove(sys, INDEX)?;
    Ok(deleted)
}

#[cfg(test)]
#[path = "charge_log_tests.rs"]
mod tests;
