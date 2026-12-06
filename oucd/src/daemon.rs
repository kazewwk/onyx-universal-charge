// SPDX-License-Identifier: GPL-2.0-only
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::actuator::{self, Actuator};
use crate::boost::{self, Boost};
use crate::charge_log::{self, Logger};
use crate::charger::{self, Charger, ChargerReader, Path, Proto};
use crate::config::{self, Config, Mode, Origin, SceneId};
use crate::controller::{Controller, Input, Output, State, Vote};
use crate::estimator::Estimator;
use crate::kpm;
use crate::scene::{Scene, SceneReader};
use crate::sensors::{self, SensorId, SensorReader};
use crate::status::{self, EventLog, Frame, Level, Publisher};
use crate::sys::{Mutation, RealSys, Sys, DATA};
use crate::thermal::install::{self, Desired, Installer};
use crate::thermal::patch::Envelope;
use crate::thermal::stock::{self, Curves};
use crate::VERSION;

const RUN_LOCK: &str = "/data/adb/ouc/oucd.lock";
const MODULE: &str = "/data/adb/modules/ouc";
// Unplugged and steady, a full tick runs this often.
const IDLE_TICK_S: f64 = 5.0;
// Event log: a charger change is logged once it held this long, a QC3 B
// assist start or stop once it held this long.
const CHARGER_STABLE_S: f64 = 3.0;
const ASSIST_STABLE_S: f64 = 10.0;
static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn stop_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

pub fn run(sys: &RealSys) -> io::Result<()> {
    sys.mutate(DATA, Mutation::Directory)?;
    let _single_instance = sys.lock(RUN_LOCK, Duration::ZERO)?;
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // The signal handler only sets a flag; all writes happen on the main thread.
        let old = unsafe { libc::signal(signal, stop_signal as *const () as libc::sighandler_t) };
        if old == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }

    let mut events = EventLog::load(sys);
    let mut leases = kpm::Client::default();
    let mut sessions = Logger::default();
    let result = run_loop(sys, &mut events, &mut leases, &mut sessions);
    let released = actuator::release(sys);
    // A KPM last seen loaded, or in an unknown state, gets `off`.
    let lease_off = kpm::off(sys, leases.known_loaded());
    // Then the open charge session is sealed (gzip), without waiting for a
    // ctl transaction to finish.
    {
        let _transaction = sys.operation_lock(false).ok();
        sessions.shutdown(sys, &mut events);
    }
    // Events still batched go out now.
    let logged = events.flush(sys);
    if STOP.load(Ordering::Relaxed) {
        if let Err(err) = released {
            eprintln!("退出时撤销充电投票失败：{err}");
        }
        if let Err(err) = lease_off {
            eprintln!("退出时撤销协议提升租约失败：{err}");
        }
        if let Err(err) = logged {
            eprintln!("退出时写入温控事件失败：{err}");
        }
        Ok(())
    } else {
        result.and(released).and(lease_off).and(logged)
    }
}

fn module_disabled(sys: &impl Sys) -> bool {
    !sys.exists(MODULE) || sys.exists(&format!("{MODULE}/disable")) || sys.exists(&format!("{MODULE}/remove"))
}

// Unplugged and steady (no thermal override work, no state change), a full
// tick runs every 5 s, without the top-app scan. Every second a few cheap
// reads still check for a charger, a config change or the module being
// disabled or removed, any of which brings the next full tick at once.
#[derive(Default)]
struct Pace {
    idle: bool,
    last: f64,
    config: Option<SystemTime>,
    disabled: bool,
}

impl Pace {
    fn due(&self, sys: &impl Sys, now: f64) -> bool {
        !self.idle || now - self.last >= IDLE_TICK_S || charger::online(sys)
            || sys.mtime(config::FILE) != self.config || module_disabled(sys) != self.disabled
    }

    fn ran(&mut self, now: f64, idle: bool, config: Option<SystemTime>, disabled: bool) {
        *self = Self { idle, last: now, config, disabled };
    }
}

fn run_loop(sys: &RealSys, events: &mut EventLog, leases: &mut kpm::Client, sessions: &mut Logger) -> io::Result<()> {
    let mut publisher = Publisher::new(sys)?;
    events.add(sys, Level::Info, "daemon_start", "智能充电温控已启动");

    let mut cfg = Config::default();
    cfg.mode = Mode::Stock;
    let mut config_seen: Option<Option<SystemTime>> = None;
    let mut charger_reader = ChargerReader::default();
    let mut sensor_reader = SensorReader::default();
    let mut estimator = Estimator::default();
    let mut scene_reader = SceneReader::default();
    let mut controller = Controller::default();
    let mut actuator = Actuator::default();
    let mut installer = Installer::default();
    let mut curves = CurveCache::default();
    let mut eligibility = Boost::default();
    let mut journal = Journal::default();
    let mut pace = Pace::default();
    let mut vote_error = None;
    let mut publish_error = None;
    let mut log_error = None;
    let mut previous_tick = sys.monotonic() - 1.0;
    let mut next_tick = sys.monotonic();

    while !STOP.load(Ordering::Relaxed) {
        let now = sys.monotonic();
        if now < next_tick {
            thread::sleep(Duration::from_secs_f64(next_tick - now));
            continue;
        }
        next_tick = if next_tick + 1.0 > now { next_tick + 1.0 } else { now + 1.0 };
        if !pace.due(sys, now) {
            continue;
        }
        // A concurrent restore/config transaction owns this lock briefly. In
        // particular, no tick can reapply a vote from a pre-restore config.
        let _operation = match sys.operation_lock(false) {
            Ok(lock) => lock,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
            Err(err) => return Err(err),
        };
        let dt = now - previous_tick;
        previous_tick = now;
        let stamp = sys.mtime(config::FILE);
        if config_seen != Some(stamp) {
            config_seen = Some(stamp);
            match Config::load_origin(sys) {
                Ok((loaded, origin)) => {
                    if matches!(origin, Origin::Upgraded | Origin::Migrated | Origin::Lifted) {
                        migrate(sys, events, &loaded, origin);
                    }
                    cfg = loaded;
                }
                Err(err) => events.add(sys, Level::Error, "config_invalid", format!("保留上次有效配置，{err}")),
            }
        }

        let disabled = module_disabled(sys);
        let charger = charger_reader.read(sys);
        let (battery, raw) = sensor_reader.read(sys, charger.path);
        let estimate = estimator.update(now, &raw);
        let skin = SensorId::Skin as usize;
        let scene = scene_reader.read(sys, &cfg, charger.online, battery.ibat_ma, estimate[skin].rate);
        curves.update(sys, scene.sconfig, charger.path, now);
        let (stock_ma, envelope_ma) = curves.currents(raw[skin]);
        let supported = actuator::bypass_supported(sys);
        let output = controller.step(&Input {
            disabled, charger, battery: &battery, readings: &raw, estimates: &estimate, scene: scene.active,
            game: scene.game, bypass_supported: supported,
            envelope_ma: envelope_ma.filter(|_| installer.status().state == install::State::Verified),
        }, &cfg, dt);
        if let Some(warning) = &output.warning {
            events.add(sys, Level::Warn, "guard_sensor_missing", warning);
        }

        let last_state = journal.state();
        let force = last_state.map_or(true, |last| last != output.state
            && matches!(output.state, State::Idle | State::Stock | State::Disabled | State::Guard | State::Fallback));
        let result = actuator.apply(sys, output.vote, (charger.online, charger.path), force, now);
        record_error(sys, events, "actuator_error", "下发充电投票失败", result, &mut vote_error);

        // The lease raises the Buck defaults; the votes above only lower them.
        // On QC3 class B the KPM assists VBUS instead (a separate lease), and
        // after its safe exit the plug-in takes the QC3 Buck lease.
        let plan = eligibility.decide(&boost::Input {
            disabled, charger, batt_c: raw[SensorId::Batt as usize], soc: battery.soc, state: output.state,
            leased: leases.leased(now), boosted_at: leases.boosted_at(), qc3b_exit_at: leases.qc3b_exit_at(),
        }, &cfg, now);
        if let Some(trip) = eligibility.take_trip_event() {
            events.add(sys, Level::Warn, "boost_trip", trip);
        }
        leases.tick(sys, &plan, !disabled && cfg.mode != Mode::Stock && cfg.boost.enabled, now);
        let kpm_status = leases.report(&plan, cfg.boost.enabled, now);

        let desired = if disabled {
            Desired::Disabled
        } else if cfg.mode == Mode::Stock {
            Desired::Stock
        } else if output.guard.is_some() {
            Desired::Guard
        } else {
            Desired::Enabled
        };
        installer.tick(sys, desired, events);
        let observed = Observation::new(&output, &scene, charger, installer.status().state, &kpm_status);
        journal.log(sys, events, now, observed);

        // The charge session log reads this tick; it never fails the loop.
        let stock_level = sensors::stock_level(sys);
        let applied_ma = actuator.applied_ma(charger.path);
        sessions.tick(sys, events, &cfg, &charge_log::Sample {
            now, ts: sys.now(), battery: &battery, charger, readings: &raw, estimates: &estimate, output: &output,
            applied_ma, stock_ma, stock_level, envelope_ma, scene: &scene, kpm: &kpm_status,
            mask: leases.lease_mask(now), qc3b_code: leases.qc3b_code(),
        });

        let frame = Frame {
            v: 2, ts: sys.now() as u64,
            daemon: status::Daemon { state: "running", pid: Some(std::process::id()), version: VERSION, uptime_s: now as u64 },
            mode: cfg.mode, state: output.state, reason: &output.reason, charger,
            battery: &battery, sensors: status::sensor_status(&cfg, &scene, battery.soc, &raw, &estimate), scene: &scene,
            control: status::Control {
                target_ma: output.target_ma, applied_ma, max_ma: output.max_ma,
                min_ma: output.min_ma, limiter: output.limiter, headroom_c: output.headroom_c,
                stock_level, stock_ma, envelope_ma, since_change_s: actuator.since_change(now),
            },
            bypass: status::Bypass {
                supported, enabled: cfg.bypass.enabled, active: actuator.bypass_active(),
                reason: if output.vote == Vote::Bypass && !actuator.bypass_active() {
                    "旁路供电下发失败"
                } else {
                    output.bypass_reason
                },
            },
            guard: status::Guard { tripped: output.guard.is_some(), sensor: output.guard },
            overrides: installer.status(), kpm: kpm_status, log: sessions.status(&cfg), events_seq: events.written(),
        };
        let result = publisher.publish(sys, &frame, now);
        record_error(sys, events, "status_error", "写入温控状态失败", result, &mut publish_error);
        let error = events.flush_batched(sys, now).err().map(|err| err.to_string());
        if error != log_error {
            if let Some(reason) = &error {
                eprintln!("写入温控事件失败：{reason}");
            }
            log_error = error;
        }
        let idle = !charger.online && !installer.busy() && last_state == Some(output.state);
        pace.ran(now, idle, stamp, disabled);
    }
    Ok(())
}

fn record_error(
    sys: &impl Sys, events: &mut EventLog, code: &str, operation: &str,
    result: io::Result<()>, last: &mut Option<String>,
) {
    let error = result.err().map(|err| err.to_string());
    if error != *last {
        if let Some(err) = &error {
            events.add(sys, Level::Error, code, format!("{operation}，{err}"));
        }
        *last = error;
    }
}

// A v2 or migrated v0.1 config is written back once as v3 (the old v0.1
// file stays), and so is a v0.3 file whose boost caps were lifted: saved with
// the qc3b fields, it is no longer recognised as v0.3. The new mtime makes
// the next tick reload it as current.
fn migrate(sys: &impl Sys, events: &mut EventLog, cfg: &Config, origin: Origin) {
    let done = match origin {
        Origin::Migrated => "已迁移 v0.1 协议提升设置，配置升级为第 3 版",
        Origin::Lifted => "已把 v0.3 的提升上限升到 v0.4 默认值",
        _ => "配置已升级为第 3 版",
    };
    match cfg.save(sys) {
        Ok(()) => events.add(sys, Level::Info, "config_migrated", done),
        Err(err) => events.add(sys, Level::Error, "config_invalid", format!("保存升级后的配置失败，{err}")),
    }
}

#[derive(Default)]
struct CurveCache {
    key: Option<(Option<u32>, Path)>,
    next: f64,
    curves: Option<Curves>,
}

impl CurveCache {
    fn update(&mut self, sys: &impl Sys, sconfig: Option<u32>, path: Path, now: f64) {
        let key = Some((sconfig, path));
        if key != self.key || now >= self.next {
            self.key = key;
            self.next = now + 60.0;
            self.curves = Envelope::load(sys).and_then(|envelope| stock::curves(sys, sconfig, path, &envelope)).ok();
        }
    }

    fn currents(&self, skin: Option<f64>) -> (Option<u32>, Option<u32>) {
        self.curves.as_ref().map_or((None, None), |curve| (
            stock::current_at(&curve.stock, skin), stock::current_at(&curve.ouc, skin),
        ))
    }
}

struct Observation {
    state: State,
    online: bool,
    scene: SceneId,
    proto: Proto,
    path: Path,
    charger_label: &'static str,
    guard: Option<SensorId>,
    overrides: install::State,
    reason: String,
    boost: bool,
    boost_reason: String,
    assist: bool,
    assist_delta_mv: Option<u32>,
    assist_reason: String,
}

// Closed-loop states flip with every deadband crossing; the log records only
// entering or leaving closed-loop control. The live status shows the limiter.
fn log_class(state: State) -> State {
    match state {
        State::Regulating | State::Holding | State::Full => State::Regulating,
        other => other,
    }
}

impl Observation {
    fn new(out: &Output, scene: &Scene, charger: Charger, overrides: install::State, kpm: &status::Kpm) -> Self {
        Self {
            state: out.state, online: charger.online, scene: scene.active, proto: charger.proto, path: charger.path,
            charger_label: charger.label, guard: out.guard, overrides,
            reason: out.reason.clone(), boost: kpm.lease, boost_reason: kpm.reason.clone(),
            assist: kpm.qc3b.active, assist_delta_mv: kpm.qc3b.delta_mv, assist_reason: kpm.qc3b.reason.clone(),
        }
    }
}

// Turns observations into events, keeping them few: scenes only while
// plugged in, charger changes once stable for 3 s, the QC3 B assist only
// once its state held for 10 s.
#[derive(Default)]
struct Journal {
    prior: Option<Observation>,
    scene: Option<SceneId>,
    charger: Option<(Proto, Path)>,
    charger_since: f64,
    assist: bool,
    assist_since: f64,
}

impl Journal {
    fn state(&self) -> Option<State> {
        self.prior.as_ref().map(|prior| prior.state)
    }

    fn log(&mut self, sys: &impl Sys, events: &mut EventLog, now: f64, obs: Observation) {
        let prior = self.prior.take();
        let prior = prior.as_ref();
        if prior.map(|prev| log_class(prev.state)) != Some(log_class(obs.state)) {
            events.add(sys, Level::Info, "state_changed", &obs.reason);
        }
        if obs.online && self.scene != Some(obs.scene) {
            events.add(sys, Level::Info, "scene_changed", format!("场景切换为{}", obs.scene.label()));
            self.scene = Some(obs.scene);
        }
        let charger = (obs.proto, obs.path);
        if prior.map(|prev| (prev.proto, prev.path)) != Some(charger) {
            self.charger_since = now;
        }
        if self.charger != Some(charger) && now - self.charger_since >= CHARGER_STABLE_S {
            events.add(sys, Level::Info, "charger_changed", format!("充电器状态：{}", obs.charger_label));
            self.charger = Some(charger);
        }
        if prior.and_then(|prev| prev.guard) != obs.guard {
            if let Some(sensor) = obs.guard {
                events.add(sys, Level::Guard, "guard_enter", format!("{}达到硬温度上限", sensor.label()));
            } else {
                events.add(sys, Level::Info, "guard_exit", "硬温度保护已解除");
            }
        }
        if prior.map(|prev| prev.overrides) != Some(obs.overrides) {
            events.add(sys, Level::Info, "overrides_changed", format!("温控覆盖{}", obs.overrides.label()));
        }
        // Only entering and leaving boost; the live status shows the reason.
        if prior.map_or(obs.boost, |prev| prev.boost != obs.boost) {
            if obs.boost {
                events.add(sys, Level::Info, "boost_enter", &obs.boost_reason);
            } else {
                events.add(sys, Level::Info, "boost_exit", format!("协议提升已停止：{}", obs.boost_reason));
            }
        }
        // QC3 B assist: the KPM raised VBUS above its base, or is back at the
        // base (status bit 7), and has stayed so for 10 s.
        if prior.map(|prev| prev.assist) != Some(obs.assist) {
            self.assist_since = now;
        }
        if obs.assist != self.assist && now - self.assist_since >= ASSIST_STABLE_S {
            if obs.assist {
                let msg = match obs.assist_delta_mv {
                    Some(mv) => format!("QC3 B 类辅助升压已开始：VBUS 抬高 {mv} mV"),
                    None => "QC3 B 类辅助升压已开始".into(),
                };
                events.add(sys, Level::Info, "qc3b_start", msg);
            } else {
                events.add(sys, Level::Info, "qc3b_stop", format!("QC3 B 类辅助升压已停止：{}", obs.assist_reason));
            }
            self.assist = obs.assist;
        }
        self.prior = Some(obs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;
    use serde_json::json;

    fn observed(lease: bool, reason: &str) -> Observation {
        observed_assist(lease, reason, status::Qc3bStatus::default())
    }

    fn observed_assist(lease: bool, reason: &str, qc3b: status::Qc3bStatus) -> Observation {
        let kpm = status::Kpm {
            loaded: true, sig_ok: Some(true), hooked: Some(true), enabled: true, lease, values: None,
            reason: reason.into(), version: Some(200), outdated: false, qc3b,
        };
        Observation::new(&Output::default(), &Scene::default(), Charger::default(), install::State::default(), &kpm)
    }

    fn observed_plug(proto: Proto, scene: SceneId) -> Observation {
        let charger = Charger { online: proto != Proto::None, proto, path: proto.path(), label: proto.label(), ..Charger::default() };
        let mut obs = observed(false, "");
        obs.online = charger.online;
        obs.proto = charger.proto;
        obs.path = charger.path;
        obs.charger_label = charger.label;
        obs.scene = scene;
        obs
    }

    fn assist(active: bool, delta_mv: Option<u32>, reason: &str) -> status::Qc3bStatus {
        status::Qc3bStatus { lease: active, active, delta_mv, vbus_mv: None, ibus_ma: None, reason: reason.into(), exited: false }
    }

    fn logged(sys: &FakeSys, prefix: &str) -> Vec<String> {
        status::events(sys, 100).iter().map(|event| json!(event))
            .filter(|event| event["code"].as_str().is_some_and(|code| code.starts_with(prefix)))
            .map(|event| format!("{} {}", event["code"].as_str().unwrap(), event["msg"].as_str().unwrap()))
            .collect()
    }

    #[test]
    fn logs_only_entering_and_leaving_boost() {
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        let mut journal = Journal::default();
        let ticks = [
            observed(false, "等待充电器类型稳定（3 秒）"), observed(false, "等待充电器类型稳定（2 秒）"),
            observed(true, "已提升 QC2：输入 1600 mA，充电 3600 mA"), observed(true, "已提升 QC2：输入 1500 mA，充电 3600 mA"),
            observed(false, "未连接有线充电器"), observed(false, "协议提升未开启"),
        ];
        for (now, tick) in ticks.into_iter().enumerate() {
            journal.log(&sys, &mut events, now as f64, tick);
        }
        events.flush(&sys).unwrap();
        assert_eq!(logged(&sys, "boost"), ["boost_enter 已提升 QC2：输入 1600 mA，充电 3600 mA", "boost_exit 协议提升已停止：未连接有线充电器"]);
        assert!(logged(&sys, "qc3b").is_empty());
    }

    #[test]
    fn qc3b_start_and_stop_are_logged_once_held_ten_seconds() {
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        let mut journal = Journal::default();
        let pump = "QC3 B 类走电荷泵，由 QC3 B 类升压处理";
        let timeline = (0..60).map(|t| match t {
            0..=4 => assist(false, None, "未租约"),
            5..=9 => assist(true, Some(200), "升压中"), // a 5 s blip: nothing logged
            10..=11 => assist(false, None, "电荷泵未在调节"),
            12..=19 => assist(true, Some(200), "升压中"),
            20..=30 => assist(true, Some(800), "已到上限，保持"),
            31..=35 => assist(false, None, "未连接有线充电器"),
            36..=38 => assist(true, Some(400), "升压中"),
            _ => assist(false, None, "未连接有线充电器"),
        });
        for (t, qc3b) in timeline.enumerate() {
            journal.log(&sys, &mut events, t as f64, observed_assist(false, pump, qc3b));
        }
        events.flush(&sys).unwrap();
        assert_eq!(logged(&sys, "qc3b"), [
            "qc3b_start QC3 B 类辅助升压已开始：VBUS 抬高 800 mV", "qc3b_stop QC3 B 类辅助升压已停止：未连接有线充电器",
        ]);
        assert!(logged(&sys, "boost").is_empty());
        // Already assisting when oucd starts: one start event after 10 s.
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        let mut journal = Journal::default();
        for t in 0..=10 {
            journal.log(&sys, &mut events, f64::from(t), observed_assist(false, pump, assist(true, None, "等待 KPM 数据")));
        }
        events.flush(&sys).unwrap();
        assert_eq!(logged(&sys, "qc3b"), ["qc3b_start QC3 B 类辅助升压已开始"]);
    }

    #[test]
    fn charger_changes_wait_three_seconds_and_scenes_log_only_while_plugged() {
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        let mut journal = Journal::default();
        let timeline = (0..26).map(|t| match t {
            0..=3 => (Proto::None, SceneId::ScreenOn),
            4 => (Proto::Pd, SceneId::ScreenOn),
            5 => (Proto::Qc2, SceneId::ScreenOn),
            6..=9 => (Proto::Pd, SceneId::ScreenOn),
            10..=12 => (Proto::Pd, SceneId::Game),
            13..=20 => (Proto::None, if t % 2 == 0 { SceneId::ScreenOff } else { SceneId::ScreenOn }),
            _ => (Proto::Pd, SceneId::ScreenOff),
        });
        for (t, (proto, scene)) in timeline.enumerate() {
            journal.log(&sys, &mut events, t as f64, observed_plug(proto, scene));
        }
        events.flush(&sys).unwrap();
        assert_eq!(logged(&sys, "charger"), [
            "charger_changed 充电器状态：未连接", "charger_changed 充电器状态：PD 固定档",
            "charger_changed 充电器状态：未连接", "charger_changed 充电器状态：PD 固定档",
        ]);
        let scene = |id: SceneId| format!("scene_changed 场景切换为{}", id.label());
        assert_eq!(logged(&sys, "scene"), [scene(SceneId::ScreenOn), scene(SceneId::Game), scene(SceneId::ScreenOff)]);
    }

    #[test]
    fn unplugged_ticks_slow_down_but_wake_at_once() {
        let sys = FakeSys::default();
        let mut pace = Pace::default();
        assert!(pace.due(&sys, 0.0));
        sys.put(MODULE, "");
        pace.ran(0.0, true, sys.mtime(config::FILE), module_disabled(&sys));
        for now in 1..5 {
            assert!(!pace.due(&sys, f64::from(now)), "{now}");
        }
        assert!(pace.due(&sys, 5.0));
        sys.put("/sys/class/power_supply/usb/online", "1");
        assert!(pace.due(&sys, 1.0));
        sys.put("/sys/class/power_supply/usb/online", "0");
        assert!(!pace.due(&sys, 1.0));
        sys.time.set(7);
        sys.put(config::FILE, "{}");
        assert!(pace.due(&sys, 1.0));
        pace.ran(0.0, true, sys.mtime(config::FILE), module_disabled(&sys));
        assert!(!pace.due(&sys, 1.0));
        sys.put(&format!("{MODULE}/disable"), "");
        assert!(pace.due(&sys, 1.0));
        // Not idle: every second.
        pace.ran(0.0, false, sys.mtime(config::FILE), module_disabled(&sys));
        assert!(pace.due(&sys, 1.0));
    }

    #[test]
    fn migrated_config_is_saved_once_as_v3() {
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        sys.put(config::LEGACY, "mode=auto\npersist=1\n");
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        migrate(&sys, &mut events, &cfg, origin);
        let (saved, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Current);
        assert!(saved.boost.enabled && sys.exists(config::LEGACY));
        assert_eq!(events.seq, 1);
    }

    #[test]
    fn v03_caps_are_lifted_saved_and_logged_once() {
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        sys.put(config::FILE, br#"{"v":3,"boost":{"enabled":true,"pd":true,"qc2":true,"qc3":true,
            "pd_in_ma":2000,"pd_chg_ma":3600,"qc2_in_ma":1500,"qc2_chg_ma":3600,"qc3_in_ma":2000}}"#);
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Lifted);
        migrate(&sys, &mut events, &cfg, origin);
        events.flush(&sys).unwrap();
        let (saved, origin) = Config::load_origin(&sys).unwrap();
        let b = &saved.boost;
        assert_eq!((origin, b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma), (Origin::Current, 3000, 4000, 1500, 4000));
        assert_eq!(logged(&sys, "config"), ["config_migrated 已把 v0.3 的提升上限升到 v0.4 默认值"]);
    }
}
