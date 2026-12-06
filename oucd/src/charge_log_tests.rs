// SPDX-License-Identifier: GPL-2.0-only
use std::io::Read;

use flate2::read::GzDecoder;

use super::*;
use crate::status::Qc3bStatus;
use crate::sys::FakeSys;

// 2026-12-06 00:00:00 UTC; FakeSys has no time zone offset.
const T0: f64 = 1_796_515_200.0;

fn gunzip(bytes: &[u8]) -> String {
    let mut text = String::new();
    GzDecoder::new(bytes).read_to_string(&mut text).unwrap();
    text
}

struct World {
    battery: Battery,
    charger: Charger,
    readings: Readings,
    estimates: [Estimate; 4],
    output: Output,
    scene: Scene,
    kpm: status::Kpm,
    mask: Option<u32>,
    code: Option<u32>,
}

impl World {
    fn new() -> Self {
        Self {
            battery: Battery {
                soc: Some(50), temp_c: Some(35.0), vbat_mv: Some(4200), ibat_ma: Some(5000), power_mw: Some(21000),
                status: "charging".into(),
            },
            charger: Charger::default(),
            readings: [Some(35.0), Some(40.0), Some(38.0), Some(36.5)],
            estimates: [Estimate::default(); 4],
            output: Output::default(),
            scene: Scene::default(),
            kpm: status::Kpm {
                loaded: false, sig_ok: None, hooked: None, enabled: false, lease: false, values: None,
                reason: String::new(), version: None, outdated: false, qc3b: Qc3bStatus::default(),
            },
            mask: None,
            code: None,
        }
    }

    fn plug(&mut self, proto: Proto) {
        self.charger = Charger {
            online: proto != Proto::None, proto, path: proto.path(), label: proto.label(), ..Charger::default()
        };
    }

    fn sample(&self, now: f64) -> Sample<'_> {
        Sample {
            now, ts: T0 + now, battery: &self.battery, charger: self.charger, readings: &self.readings,
            estimates: &self.estimates, output: &self.output, applied_ma: Some(3000), stock_ma: None,
            stock_level: Some(2), envelope_ma: None, scene: &self.scene, kpm: &self.kpm, mask: self.mask,
            qc3b_code: self.code,
        }
    }
}

struct Rig {
    sys: FakeSys,
    events: EventLog,
    log: Logger,
    cfg: Config,
    world: World,
}

impl Rig {
    fn new() -> Self {
        let sys = FakeSys::default();
        let events = EventLog::load(&sys);
        Self { sys, events, log: Logger::default(), cfg: Config::default(), world: World::new() }
    }

    fn tick(&mut self, now: f64) {
        let sample = self.world.sample(now);
        self.log.tick(&self.sys, &mut self.events, &self.cfg, &sample);
    }

    fn ticks(&mut self, times: std::ops::RangeInclusive<i32>) {
        for t in times {
            self.tick(f64::from(t));
        }
    }

    fn active(&self) -> bool {
        self.log.status(&self.cfg).active
    }

    fn index(&self) -> Vec<Value> {
        self.sys.read(INDEX).unwrap_or_default().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn logged(&mut self, code: &str) -> usize {
        self.events.flush(&self.sys).unwrap();
        status::events(&self.sys, 500).iter().filter(|event| json!(event)["code"] == code).count()
    }
}

#[test]
fn sessions_survive_short_unplugs_and_end_after_ten_seconds() {
    let mut rig = Rig::new();
    rig.world.plug(Proto::Pd);
    rig.ticks(0..=4);
    rig.events.add(&rig.sys, Level::Info, "charger_changed", "充电器状态：PD 固定档");
    rig.ticks(5..=30);
    // A 5 s gap (an adapter trip, say) stays in the session.
    rig.world.plug(Proto::None);
    rig.ticks(31..=35);
    assert!(rig.active());
    rig.world.plug(Proto::Pd);
    rig.ticks(36..=60);
    rig.world.plug(Proto::None);
    for t in 61..=70 {
        rig.tick(f64::from(t));
        assert!(rig.active(), "{t}");
    }
    rig.tick(71.0);
    assert!(!rig.active());
    let index = rig.index();
    assert_eq!(index.len(), 1);
    let s = &index[0];
    let id = "20261206-000000_pd";
    assert_eq!(s["id"], id);
    assert_eq!((&s["start_ts"], &s["end_ts"], &s["duration_s"]), (&json!(T0), &json!(T0 + 60.0), &json!(60.0)));
    assert_eq!((&s["label"], &s["protos"], &s["end"]), (&json!("PD 固定档"), &json!(["pd"]), &json!("unplug")));
    assert_eq!((&s["incomplete"], &s["low_space"], &s["kmsg_dropped"]), (&json!(false), &json!(false), &json!(false)));
    assert_eq!(s["files"]["rows"], 72);
    assert_eq!(s["files"]["csv"], format!("{id}.csv.gz"));
    assert_eq!(s["files"]["kmsg"], Value::Null);
    assert_eq!(s["events"][0]["code"], "charger_changed");
    let gz = rig.sys.read_bytes(&path(id, ".csv.gz")).unwrap();
    assert_eq!(s["files"]["bytes"], gz.len());
    assert!(!rig.sys.exists(&path(id, ".csv")));
    // Every row is kept, the unplugged ones too.
    let csv = gunzip(&gz);
    let rows: Vec<&str> = csv.lines().collect();
    assert_eq!(rows.len(), 73);
    assert_eq!(rows[0], COLUMNS.join(","));
    let online = COLUMNS.iter().position(|column| *column == "online").unwrap();
    let offline = rows[1..].iter().filter(|row| row.split(',').nth(online) == Some("0")).count();
    assert_eq!(offline, 5 + 11);
    // The daemon's view: nothing open, the closed session counted.
    let state: Value = serde_json::from_slice(&rig.sys.read_bytes(STATE).unwrap()).unwrap();
    assert_eq!(state["active"], Value::Null);
    let status = rig.log.status(&rig.cfg);
    assert_eq!(status.count, 1);
    assert!(status.used_bytes >= gz.len() as u64);
}

#[test]
fn rows_are_decimated_to_one_per_second() {
    let mut rig = Rig::new();
    rig.world.plug(Proto::Pps);
    for i in 0..40 {
        rig.tick(f64::from(i) * 0.25);
    }
    // Late ticks keep the 1 s schedule instead of dropping rows.
    for t in [10.0, 11.2, 12.0, 13.5, 14.0] {
        rig.tick(t);
    }
    rig.log.shutdown(&rig.sys, &mut rig.events);
    let s = &rig.index()[0];
    assert_eq!((&s["id"], &s["files"]["rows"], &s["end"]), (&json!("20261206-000000_pps"), &json!(15), &json!("stop")));
    let csv = gunzip(&rig.sys.read_bytes(&path("20261206-000000_pps", ".csv.gz")).unwrap());
    let stamps: Vec<&str> = csv.lines().skip(1).map(|row| row.split(',').next().unwrap()).collect();
    assert_eq!(stamps[..3], ["1796515200.0", "1796515201.0", "1796515202.0"]);
    assert_eq!(stamps[10..], ["1796515210.0", "1796515211.2", "1796515212.0", "1796515213.5", "1796515214.0"]);
}

#[test]
fn csv_rows_always_have_every_column() {
    let mut names = COLUMNS.to_vec();
    names.sort_unstable();
    names.dedup();
    assert_eq!((names.len(), COLUMNS.len()), (72, 72));

    let sys = FakeSys::default();
    let mut world = World::new();
    world.plug(Proto::Qc3b);
    world.kpm.lease = true;
    world.kpm.values = Some(Values { pd_in: 3000, pd_chg: 4000, qc2_in: 1800, qc2_chg: 4000, qc3_in: 2000 });
    world.mask = Some(4);
    world.code = Some(QC3B_UP);
    world.kpm.qc3b = Qc3bStatus {
        lease: true, active: true, delta_mv: Some(600), vbus_mv: Some(8500), ibus_ma: Some(2300),
        reason: "升压中".into(), exited: false,
    };
    world.estimates[SensorId::Skin as usize].prediction = Some(37.256);
    sys.put("/proc/uptime", "12345.67 999.00\n");
    sys.put(&format!("{QCOM}/real_type"), "HVDCP_3_B, x\nsecond line");
    sys.put(&format!("{INTERFACE}/input_suspend"), "0\n");
    sys.put(&format!("{FG}/rsoc"), "51\n");
    sys.put(&format!("{ZONES}/thermal_zone3/type"), "conn_therm\n");
    sys.put(&format!("{ZONES}/thermal_zone3/temp"), "36000\n");
    sys.put(&format!("{ZONES}/thermal_zone9/type"), "quiet_therm");
    sys.put(&format!("{ZONES}/thermal_zone9/temp"), "31000");
    let found = zones(&sys);
    assert!(found[1].is_none());
    let row = cells(&sys, &world.sample(1.0), &found);
    assert_eq!(row.len(), COLUMNS.len());
    assert_eq!(row.join(",").split(',').count(), COLUMNS.len());
    let at = |name: &str| row[COLUMNS.iter().position(|column| *column == name).unwrap()].as_str();
    assert_eq!((at("ts"), at("uptime"), at("online"), at("soc")), ("1796515201.0", "12345.67", "1", "50"));
    assert_eq!((at("ibat_ma"), at("batt_mw"), at("batt_c"), at("skin_pred_c")), ("5000", "21000", "35.00", "37.26"));
    assert_eq!((at("proto"), at("path"), at("label"), at("limiter")), ("qc3b", "cp", "QC3 B 类", "none"));
    assert_eq!((at("applied_ma"), at("stock_level"), at("stock_ma"), at("scene")), ("3000", "2", "", "screen_off"));
    assert_eq!((at("lease"), at("mask"), at("pd_in"), at("qc3_in")), ("1", "4", "3000", "2000"));
    assert_eq!((at("qc3b_delta_mv"), at("qc3b_code"), at("qc3b_exited")), ("600", "8", "0"));
    // Raw nodes: first line only, commas replaced.
    assert_eq!((at("real_type"), at("input_suspend"), at("rsoc")), ("HVDCP_3_B; x", "0", "51"));
    assert_eq!((at("conn_therm"), at("conn_therm2"), at("quiet_therm"), at("rm")), ("36000", "", "31000", ""));

    // Nothing readable: still every column, as empty cells.
    let mut bare = World::new();
    bare.battery = Battery::default();
    bare.readings = [None; 4];
    let row = cells(&FakeSys::default(), &bare.sample(0.0), &Default::default());
    assert_eq!(row.len(), COLUMNS.len());
    assert_eq!(row.join(",").split(',').count(), COLUMNS.len());
    assert_eq!(row[3..8], ["", "", "", "", ""]);
}

fn facts(ts: f64, ibat_ma: i64, batt_mw: i64, state: &str) -> Facts {
    Facts {
        ts, online: true, ibat_ma: Some(ibat_ma), batt_mw: Some(batt_mw), state: state.into(), proto: "pps".into(),
        label: "USB PD PPS".into(), ..Facts::default()
    }
}

#[test]
fn summary_integrates_charge_and_keeps_maxima() {
    let mut s = Summary::default();
    for t in 0..=3600 {
        let mut row = facts(f64::from(t), 3600, 15000, if t < 100 { "full" } else { "regulating" });
        row.lease = t < 600;
        row.soc = Some(i64::from(20 + t / 100));
        row.temps = [Some(30.0 + f64::from(t) / 1000.0), Some(40.0), None, Some(if t == 1800 { 44.444 } else { 35.0 })];
        row.real_type = "PD_PPS".into();
        s.add(row);
    }
    let v = s.to_json("x", json!({}), "unplug", false, false);
    assert_eq!((&v["mah_in"], &v["mwh_in"], &v["avg_mw"], &v["max_mw"]), (&json!(3600.0), &json!(15000.0), &json!(15000), &json!(15000)));
    assert_eq!(v["state_s"], json!({"full": 100.0, "regulating": 3500.0}));
    assert_eq!((&v["boost_s"], &v["duration_s"]), (&json!(600.0), &json!(3600.0)));
    assert_eq!((&v["soc_start"], &v["soc_end"]), (&json!(20), &json!(56)));
    assert_eq!((&v["max_batt_c"], &v["max_chg_c"], &v["max_conn_c"], &v["max_skin_c"]), (&json!(33.6), &json!(40.0), &Value::Null, &json!(44.44)));
    assert_eq!((&v["label"], &v["protos"], &v["real_types"]), (&json!("USB PD PPS"), &json!(["pps"]), &json!(["PD_PPS"])));
    assert_eq!(v["qc3b"], Value::Null);

    // A stalled tick counts as 10 s; discharging and its power are left out.
    let mut s = Summary::default();
    s.add(facts(0.0, 1000, 4000, "full"));
    s.add(facts(100.0, -500, -2000, "full"));
    s.add(facts(101.0, 2000, 8000, "full"));
    s.add(facts(102.0, 2000, 9000, "holding"));
    let v = s.to_json("x", json!({}), "unplug", false, false);
    // 1000 mA for 10 s plus 2000 mA for 1 s; 4000 mW for 10 s plus 8000 mW for 1 s.
    assert_eq!((&v["mah_in"], &v["mwh_in"], &v["avg_mw"], &v["max_mw"]), (&json!(3.3), &json!(13.3), &json!(4364), &json!(9000)));
    assert_eq!(v["state_s"], json!({"full": 12.0}));
}

#[test]
fn qc3b_summary_comes_from_reason_codes_and_the_kernel_trigger() {
    let row = |t: i32, code: u32, delta: Option<u32>| {
        let mut row = facts(f64::from(t), 3000, 12000, "full");
        (row.proto, row.qc3b_lease, row.qc3b_code, row.qc3b_delta_mv) = ("qc3b".into(), true, Some(code), delta);
        row
    };
    let mut s = Summary::default();
    for (t, code, delta) in [(0, 4, None), (1, 4, Some(0)), (2, 4, Some(0)), (3, 22, None)] {
        s.add(row(t, code, delta));
    }
    s.kernel_line("ouc: QC3 B plug raised (up step to 8700 mV went out), safe exit armed");
    s.kernel_line("ouc: QC3 B safe exit (vbat, #3): vbus=9100 ibus=1500 vbat=4400 ibat=3000");
    s.kernel_line("ouc: QC3 B safe exit (ibus, #4): vbus=9100");
    s.kernel_line("ouc: QC3 B safe exit done (vbat), no quick charge until unplug");
    let v = s.to_json("x", json!({}), "unplug", false, false);
    assert_eq!(v["qc3b"], json!({"raised": true, "exited": true, "trigger": "vbat"}));
    assert_eq!(v["boost_s"], json!(3.0));
    // Codes alone: an up step (8) or a raised delta; no trigger without the kernel line.
    for (code, delta) in [(8, None), (11, Some(600))] {
        let mut s = Summary::default();
        s.add(row(0, code, delta));
        let v = s.to_json("x", json!({}), "unplug", false, false);
        assert_eq!(v["qc3b"], json!({"raised": true, "exited": false, "trigger": null}));
    }
    let mut s = Summary::default();
    s.add(row(0, 22, None));
    assert_eq!(s.to_json("x", json!({}), "unplug", false, false)["qc3b"], json!({"raised": false, "exited": true, "trigger": null}));
}

#[test]
fn kernel_lines_are_filtered_capped_and_summarized() {
    let mut rig = Rig::new();
    rig.sys.kernel_log_on();
    rig.sys.printk(1.0, "ouc: QC3 B safe exit (before, #1): logged before the session");
    rig.world.plug(Proto::Qc3b);
    rig.tick(0.0);
    for (ts, text) in [
        (100.5, "healthd: battery l=50"), (100.6, "ouc: QC3 B safe exit (vbat, #1): vbus=9100"),
        (100.7, "mca: stop charge by thermal"), (100.8, "exit quick charge reason=3"),
        (100.9, "cp: regulation total_err=2"), (101.0, "OUC: upper case is not ours"),
    ] {
        rig.sys.printk(ts, text);
    }
    rig.tick(1.0);
    rig.log.shutdown(&rig.sys, &mut rig.events);
    let s = &rig.index()[0];
    let id = "20261206-000000_qc3b";
    assert_eq!((&s["qc3b"]["trigger"], &s["files"]["kmsg"]), (&json!("vbat"), &json!(format!("{id}.kmsg.txt.gz"))));
    let gz = rig.sys.read_bytes(&path(id, ".kmsg.txt.gz")).unwrap();
    assert_eq!(s["files"]["bytes"], gz.len() as u64 + rig.sys.size(&path(id, ".csv.gz")).unwrap());
    assert_eq!(gunzip(&gz).lines().collect::<Vec<_>>(), [
        "100.600000 1796515201.0 ouc: QC3 B safe exit (vbat, #1): vbus=9100",
        "100.700000 1796515201.0 mca: stop charge by thermal",
        "100.800000 1796515201.0 exit quick charge reason=3",
        "100.900000 1796515201.0 cp: regulation total_err=2",
    ]);
    let state: Value = serde_json::from_slice(&rig.sys.read_bytes(STATE).unwrap()).unwrap();
    assert_eq!(state["kmsg"], true);

    // 4 MB per session, then one note.
    let mut rig = Rig::new();
    rig.sys.kernel_log_on();
    rig.world.plug(Proto::Pd);
    rig.tick(0.0);
    let line = format!("ouc: qc3b r=8 {}", "x".repeat(100));
    for i in 0..40_000 {
        rig.sys.printk(f64::from(i), &line);
    }
    rig.ticks(1..=12);
    rig.log.shutdown(&rig.sys, &mut rig.events);
    let s = &rig.index()[0];
    assert_eq!(s["kmsg_dropped"], true);
    let text = gunzip(&rig.sys.read_bytes(&path("20261206-000000_pd", ".kmsg.txt.gz")).unwrap());
    assert!(text.len() as u64 <= KMSG_CAP + 100, "{}", text.len());
    assert!(text.len() as u64 > KMSG_CAP - 200, "{}", text.len());
    assert_eq!(text.lines().filter(|line| line.starts_with('#')).collect::<Vec<_>>(), [KMSG_DROPPED]);
    assert_eq!(text.lines().last(), Some(KMSG_DROPPED));

    // No /dev/kmsg: rows only, flagged once.
    let mut rig = Rig::new();
    rig.world.plug(Proto::Pd);
    rig.ticks(0..=15);
    let state: Value = serde_json::from_slice(&rig.sys.read_bytes(STATE).unwrap()).unwrap();
    assert_eq!((&state["kmsg"], &state["active"]["id"]), (&json!(false), &json!("20261206-000000_pd")));
    assert!(!rig.sys.exists(&path("20261206-000000_pd", ".kmsg.txt")));
}

#[test]
fn a_leftover_csv_is_recovered_as_incomplete() {
    let mut rig = Rig::new();
    let id = "20261205-230000_qc3b";
    let mut world = World::new();
    world.plug(Proto::Qc3b);
    world.kpm.qc3b.lease = true;
    world.code = Some(QC3B_EXITED);
    let mut csv = format!("{}\n", COLUMNS.join(","));
    for t in 0..3 {
        csv.push_str(&cells(&rig.sys, &world.sample(f64::from(t)), &Default::default()).join(","));
        csv.push('\n');
    }
    // A row torn by the crash.
    csv.push_str("1796515203.0,99");
    rig.sys.put(&path(id, ".csv"), &csv);
    rig.sys.put(&path(id, ".kmsg.txt"), format!(
        "12.000000 1796515201.0 ouc: QC3 B safe exit (soc, #1): vbus=9000\n{KMSG_DROPPED}\n"
    ));
    rig.tick(0.0);
    let index = rig.index();
    assert_eq!(index.len(), 1);
    let s = &index[0];
    assert_eq!((&s["id"], &s["incomplete"], &s["end"]), (&json!(id), &json!(true), &json!("recovered")));
    assert_eq!((&s["files"]["rows"], &s["start_ts"], &s["duration_s"]), (&json!(3), &json!(T0), &json!(2.0)));
    assert_eq!((&s["kmsg_dropped"], &s["mah_in"]), (&json!(true), &json!(r1(5000.0 * 2.0 / 3600.0))));
    assert_eq!(s["qc3b"], json!({"raised": false, "exited": true, "trigger": "soc"}));
    assert_eq!(gunzip(&rig.sys.read_bytes(&path(id, ".csv.gz")).unwrap()), csv);
    assert!(!rig.sys.exists(&path(id, ".csv")) && !rig.sys.exists(&path(id, ".kmsg.txt")));
    assert!(rig.sys.exists(&path(id, ".kmsg.txt.gz")));
    assert_eq!(rig.log.status(&rig.cfg).count, 1);

    // Interrupted after its index line: sealed again without a second line.
    rig.sys.put(&path(id, ".csv"), &csv);
    let mut again = Logger::default();
    let sample = rig.world.sample(0.0);
    again.tick(&rig.sys, &mut rig.events, &rig.cfg, &sample);
    assert_eq!(rig.index().len(), 1);
    assert!(!rig.sys.exists(&path(id, ".csv")));
    assert_eq!(rig.index()[0]["files"]["kmsg"], format!("{id}.kmsg.txt.gz"));
}

#[test]
fn the_cap_deletes_oldest_whole_sessions_and_keeps_the_open_one() {
    let sys = FakeSys::default();
    // The open session sorts first, so it is skipped rather than reached last.
    let open = "20261201-000000_pps";
    sys.put(&path(open, ".csv"), vec![b'x'; 200]);
    let mut index = String::new();
    for day in 2..=6 {
        let id = format!("2026120{day}-000000_pd");
        sys.put(&path(&id, ".csv.gz"), vec![0u8; 300]);
        index.push_str(&format!("{}\n", json!({"id": id})));
    }
    sys.put(&path("20261202-000000_pd", ".kmsg.txt.gz"), vec![0u8; 50]);
    sys.put(INDEX, &index);
    // 1550 bytes of sessions, 200 open, the index: over 1000, down to 900.
    assert_eq!(prune(&sys, 1000, Some(open)).unwrap(), 4);
    assert_eq!(sys.list(DIR), [format!("{open}.csv"), "20261206-000000_pd.csv.gz".into(), "index.jsonl".into()]);
    assert_eq!(sys.read(INDEX).unwrap(), format!("{}\n", json!({"id": "20261206-000000_pd"})));
    assert!(Listing::read(&sys).total <= 900);
    assert_eq!(prune(&sys, 1000, Some(open)).unwrap(), 0);
    // Without an open session, it goes as well once it is the oldest.
    assert_eq!(prune(&sys, 400, None).unwrap(), 1);
    assert!(!sys.exists(&path(open, ".csv")));
    assert_eq!(cap_bytes(&Config::default()), 2048 << 20);
}

#[test]
fn low_free_space_pauses_recording_with_hysteresis() {
    let mut rig = Rig::new();
    rig.sys.free.set(Some(900 << 20));
    rig.world.plug(Proto::Pd);
    rig.ticks(0..=29);
    let status = rig.log.status(&rig.cfg);
    assert!(!status.active && status.low_space);
    assert_eq!(rig.logged("log_low_space"), 1);
    // Above 1 GiB but not yet 1.5 GiB: still paused.
    rig.sys.free.set(Some(1200 << 20));
    rig.ticks(30..=59);
    assert!(!rig.active() && rig.log.status(&rig.cfg).low_space);
    rig.sys.free.set(Some(1600 << 20));
    rig.tick(60.0);
    assert!(rig.active() && !rig.log.status(&rig.cfg).low_space);
    assert_eq!(rig.logged("log_resumed"), 1);
    rig.ticks(61..=79);
    // Free space drops while recording: closed at the next check (90 s).
    rig.sys.free.set(Some(500 << 20));
    rig.ticks(80..=89);
    assert!(rig.active());
    rig.tick(90.0);
    assert!(!rig.active() && rig.log.status(&rig.cfg).low_space);
    let s = &rig.index()[0];
    assert_eq!((&s["id"], &s["low_space"], &s["end"]), (&json!("20261206-000100_pd"), &json!(true), &json!("low_space")));
    assert_eq!(rig.logged("log_low_space"), 2);
    rig.ticks(91..=120);
    assert_eq!(rig.index().len(), 1);
    assert!(!rig.active());
}

#[test]
fn turning_the_log_off_closes_the_session() {
    let mut rig = Rig::new();
    rig.world.plug(Proto::Qc2);
    rig.ticks(0..=19);
    rig.cfg.log.enabled = false;
    rig.tick(20.0);
    let status = rig.log.status(&rig.cfg);
    assert!(!status.enabled && !status.active);
    assert_eq!((&rig.index()[0]["end"], &rig.index()[0]["files"]["rows"]), (&json!("disabled"), &json!(20)));
    rig.ticks(21..=40);
    assert_eq!(rig.index().len(), 1);
    assert!(!rig.sys.list(DIR).iter().any(|name| name.ends_with(".csv")));
    let state: Value = serde_json::from_slice(&rig.sys.read_bytes(STATE).unwrap()).unwrap();
    assert_eq!((&state["enabled"], &state["active"]), (&json!(false), &Value::Null));
    // The files stay; turned back on, the next tick starts a new session.
    rig.cfg.log.enabled = true;
    rig.tick(41.0);
    assert!(rig.active());
    assert!(rig.sys.exists(&path("20261206-000000_qc2", ".csv.gz")));
}

#[test]
fn ctl_sessions_reports_newest_first_and_clear_keeps_the_open_one() {
    let mut rig = Rig::new();
    rig.world.plug(Proto::Pd);
    rig.ticks(0..=19);
    rig.world.plug(Proto::None);
    rig.ticks(20..=30);
    rig.world.plug(Proto::Qc2);
    rig.ticks(100..=119);
    rig.world.plug(Proto::None);
    rig.ticks(120..=130);
    rig.world.plug(Proto::Pps);
    rig.ticks(200..=220);
    // The daemon that wrote state.json publishes status.json.
    let pid = std::process::id();
    let now = T0 as u64 + 220;
    rig.sys.time.set(now);
    let running = json!({"ts": now, "daemon": {"state": "running", "pid": pid}}).to_string();
    rig.sys.put("/dev/ouc/status.json", &running);
    rig.sys.put(&format!("/proc/{pid}/stat"), format!("{pid} (oucd) S 1"));
    rig.sys.put(&format!("/proc/{pid}/cmdline"), "/data/adb/modules/ouc/bin/oucd\0run\0");

    let r = report(&rig.sys, 20);
    let mut keys: Vec<&String> = r.as_object().unwrap().keys().collect();
    keys.sort_unstable();
    assert_eq!(keys, ["active", "count", "enabled", "free_bytes", "kmsg", "low_space", "max_mb", "ok", "sessions", "used_bytes"]);
    assert_eq!((&r["ok"], &r["enabled"], &r["max_mb"], &r["count"]), (&json!(true), &json!(true), &json!(2048), &json!(2)));
    assert_eq!((&r["free_bytes"], &r["kmsg"], &r["low_space"]), (&Value::Null, &json!(false), &json!(false)));
    assert!(r["used_bytes"].as_u64().unwrap() > 0);
    let ids: Vec<&str> = r["sessions"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["20261206-000140_qc2", "20261206-000000_pd"]);
    assert_eq!(r["sessions"][0], rig.index()[1]);
    assert_eq!((&r["active"]["id"], &r["active"]["label"]), (&json!("20261206-000320_pps"), &json!("USB PD PPS")));
    assert_eq!(r["active"]["start_ts"], json!(T0 + 200.0));
    assert!(r["active"]["rows"].as_u64().unwrap() >= 16);
    assert_eq!(report(&rig.sys, 1)["sessions"].as_array().unwrap().len(), 1);
    // No running daemon: no open session.
    rig.sys.mutate("/dev/ouc/status.json", Mutation::Remove).unwrap();
    assert_eq!(report(&rig.sys, 20)["active"], Value::Null);

    rig.sys.put("/dev/ouc/status.json", &running);
    assert_eq!(clear(&rig.sys).unwrap(), 2);
    assert!(rig.sys.exists(&path("20261206-000320_pps", ".csv")) && !rig.sys.exists(INDEX));
    let r = report(&rig.sys, 20);
    assert_eq!((&r["count"], &r["sessions"]), (&json!(0), &json!([])));
    // The open session closes into a fresh index.
    rig.log.shutdown(&rig.sys, &mut rig.events);
    assert_eq!(report(&rig.sys, 20)["sessions"][0]["id"], "20261206-000320_pps");
}

#[test]
fn gzip_round_trips_in_chunks() {
    let sys = FakeSys::default();
    let (src, dst) = (path("a", ".csv"), path("a", ".csv.gz"));
    let text: String = (0..40_000usize).map(|i| format!("{i},{},{}\n", i * 7 % 13, "abc".repeat(i % 5))).collect();
    assert!(text.len() > 2 * CHUNK);
    sys.put(&src, &text);
    sys.put(&dst, b"partial output of an interrupted close");
    let bytes = compress(&sys, &src, &dst).unwrap();
    let gz = sys.read_bytes(&dst).unwrap();
    assert_eq!(bytes, gz.len() as u64);
    assert_eq!(gunzip(&gz), text);
    // The chunked line reader sees the same lines.
    let mut seen = Vec::new();
    lines(&sys, &src, |line| seen.push(line.to_owned())).unwrap();
    assert_eq!(seen, text.lines().collect::<Vec<_>>());
    // Empty input is still a valid gzip file.
    sys.put(&src, "");
    compress(&sys, &src, &dst).unwrap();
    assert_eq!(gunzip(&sys.read_bytes(&dst).unwrap()), "");
}

#[test]
fn write_errors_stop_the_session_not_the_loop() {
    let mut rig = Rig::new();
    rig.world.plug(Proto::Pd);
    rig.sys.fail_appends.set(true);
    rig.ticks(0..=30);
    assert!(!rig.active());
    assert_eq!(rig.logged("log_error"), 1);
    rig.world.plug(Proto::None);
    rig.ticks(31..=41);
    assert!(rig.index().is_empty());
    // The next session records again.
    rig.sys.fail_appends.set(false);
    rig.world.plug(Proto::Pd);
    rig.ticks(50..=70);
    assert!(rig.active());
    rig.log.shutdown(&rig.sys, &mut rig.events);
    assert_eq!(rig.index().len(), 1);
    assert_eq!(rig.logged("log_error"), 1);
}

#[test]
fn names_use_local_time_and_never_collide() {
    assert_eq!(stamp(0), "19700101-000000");
    assert_eq!(stamp(-1), "19691231-235959");
    assert_eq!(stamp(1_709_164_800), "20240229-000000");
    assert_eq!(stamp(1_796_515_200 + 12 * 3600 + 34 * 60 + 56), "20261206-123456");
    let sys = FakeSys::default();
    assert_eq!(free_id(&sys, "20261206-000000", Some("pd")), "20261206-000000_pd");
    sys.put(&path("20261206-000000_pd", ".csv.gz"), "");
    assert_eq!(free_id(&sys, "20261206-000000", Some("pd")), "20261206-000000_pd-2");
    assert_eq!(free_id(&sys, "20261206-000000", None), "20261206-000000_unknown");
    assert_eq!(free_id(&sys, "20261206-000000", Some("../x")), "20261206-000000_unknown");
}
