// SPDX-License-Identifier: GPL-2.0-only
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::actuator::{self, Actuator};
use crate::boost::{self, Boost};
use crate::charger::{Charger, ChargerReader, Path, Proto};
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
static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn stop_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

pub fn run(sys: &RealSys) -> io::Result<()> {
    sys.mutate(DATA, Mutation::Directory)?;
    let _single_instance = sys.lock(RUN_LOCK, false)?;
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // The signal handler only sets a flag; all writes happen on the main thread.
        let old = unsafe { libc::signal(signal, stop_signal as *const () as libc::sighandler_t) };
        if old == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }

    let result = run_loop(sys);
    let released = actuator::release(sys);
    let lease_off = kpm::off(sys);
    if STOP.load(Ordering::Relaxed) {
        if let Err(err) = released {
            eprintln!("退出时撤销充电投票失败：{err}");
        }
        if let Err(err) = lease_off {
            eprintln!("退出时撤销协议提升租约失败：{err}");
        }
        Ok(())
    } else {
        result.and(released).and(lease_off)
    }
}

fn run_loop(sys: &RealSys) -> io::Result<()> {
    let mut publisher = Publisher::new(sys)?;
    let mut events = EventLog::load(sys);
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
    let mut leases = kpm::Client::default();
    let mut previous: Option<Observation> = None;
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
                        migrate(sys, &mut events, &loaded, origin);
                    }
                    cfg = loaded;
                }
                Err(err) => events.add(sys, Level::Error, "config_invalid", format!("保留上次有效配置，{err}")),
            }
        }

        let disabled = !sys.exists(MODULE) || sys.exists(&format!("{MODULE}/disable")) || sys.exists(&format!("{MODULE}/remove"));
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

        let force = previous.as_ref().map_or(true, |last| last.state != output.state
            && matches!(output.state, State::Idle | State::Stock | State::Disabled | State::Guard | State::Fallback));
        let result = actuator.apply(sys, output.vote, (charger.online, charger.path), force, now);
        record_error(sys, &mut events, "actuator_error", "下发充电投票失败", result, &mut vote_error);

        // The lease raises the Buck defaults; the votes above only lower them.
        // On QC3 class B the KPM assists VBUS instead (a separate lease).
        let plan = eligibility.decide(&boost::Input {
            disabled, charger, batt_c: raw[SensorId::Batt as usize], state: output.state,
            leased: leases.leased(now),
        }, &cfg, now);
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
        installer.tick(sys, desired, &mut events);
        let observed = Observation::new(&output, &scene, charger, installer.status().state, &kpm_status);
        observed.log(sys, &mut events, previous.as_ref());
        previous = Some(observed);

        let frame = Frame {
            v: 2, ts: sys.now() as u64,
            daemon: status::Daemon { state: "running", pid: Some(std::process::id()), version: VERSION, uptime_s: now as u64 },
            mode: cfg.mode, state: output.state, reason: &output.reason, charger,
            battery: &battery, sensors: status::sensor_status(&cfg, &scene, battery.soc, &raw, &estimate), scene: &scene,
            control: status::Control {
                target_ma: output.target_ma, applied_ma: actuator.applied_ma(charger.path), max_ma: output.max_ma,
                min_ma: output.min_ma, limiter: output.limiter, headroom_c: output.headroom_c,
                stock_level: sensors::stock_level(sys), stock_ma, envelope_ma, since_change_s: actuator.since_change(now),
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
            overrides: installer.status(), kpm: kpm_status, events_seq: events.seq,
        };
        let result = publisher.publish(sys, &frame, now);
        record_error(sys, &mut events, "status_error", "写入温控状态失败", result, &mut publish_error);
        let error = events.flush(sys).err().map(|err| err.to_string());
        if error != log_error {
            if let Some(reason) = &error {
                eprintln!("写入温控事件失败：{reason}");
            }
            log_error = error;
        }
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
            state: out.state, scene: scene.active, proto: charger.proto, path: charger.path,
            charger_label: charger.label, guard: out.guard, overrides,
            reason: out.reason.clone(), boost: kpm.lease, boost_reason: kpm.reason.clone(),
            assist: kpm.qc3b.active, assist_delta_mv: kpm.qc3b.delta_mv, assist_reason: kpm.qc3b.reason.clone(),
        }
    }

    fn log(&self, sys: &impl Sys, events: &mut EventLog, prior: Option<&Self>) {
        if prior.map(|prev| log_class(prev.state)) != Some(log_class(self.state)) {
            events.add(sys, Level::Info, "state_changed", &self.reason);
        }
        if prior.map(|prev| prev.scene) != Some(self.scene) {
            events.add(sys, Level::Info, "scene_changed", format!("场景切换为{}", self.scene.label()));
        }
        if prior.map(|prev| (prev.proto, prev.path)) != Some((self.proto, self.path)) {
            events.add(sys, Level::Info, "charger_changed", format!("充电器状态：{}", self.charger_label));
        }
        if prior.and_then(|prev| prev.guard) != self.guard {
            if let Some(sensor) = self.guard {
                events.add(sys, Level::Guard, "guard_enter", format!("{}达到硬温度上限", sensor.label()));
            } else {
                events.add(sys, Level::Info, "guard_exit", "硬温度保护已解除");
            }
        }
        if prior.map(|prev| prev.overrides) != Some(self.overrides) {
            events.add(sys, Level::Info, "overrides_changed", format!("温控覆盖{}", self.overrides.label()));
        }
        // Only entering and leaving boost; the live status shows the reason.
        if prior.map_or(self.boost, |prev| prev.boost != self.boost) {
            if self.boost {
                events.add(sys, Level::Info, "boost_enter", &self.boost_reason);
            } else {
                events.add(sys, Level::Info, "boost_exit", format!("协议提升已停止：{}", self.boost_reason));
            }
        }
        // QC3 B assist: when the KPM first raises VBUS above its base, and
        // when it is back at the base (status bit 7).
        if prior.map_or(self.assist, |prev| prev.assist != self.assist) {
            if self.assist {
                let msg = match self.assist_delta_mv {
                    Some(mv) => format!("QC3 B 类辅助升压已开始：VBUS 抬高 {mv} mV"),
                    None => "QC3 B 类辅助升压已开始".into(),
                };
                events.add(sys, Level::Info, "qc3b_start", msg);
            } else {
                events.add(sys, Level::Info, "qc3b_stop", format!("QC3 B 类辅助升压已停止：{}", self.assist_reason));
            }
        }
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
            loaded: true, sig_ok: true, hooked: true, enabled: true, lease, values: None, reason: reason.into(), qc3b,
        };
        Observation::new(&Output::default(), &Scene::default(), Charger::default(), install::State::default(), &kpm)
    }

    fn assist(active: bool, delta_mv: Option<u32>, reason: &str) -> status::Qc3bStatus {
        status::Qc3bStatus { lease: active, active, delta_mv, vbus_mv: None, ibus_ma: None, reason: reason.into() }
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
        let ticks = [
            observed(false, "等待充电器类型稳定（3 秒）"), observed(false, "等待充电器类型稳定（2 秒）"),
            observed(true, "已提升 QC2：输入 1600 mA，充电 3600 mA"), observed(true, "已提升 QC2：输入 1500 mA，充电 3600 mA"),
            observed(false, "未连接有线充电器"), observed(false, "协议提升未开启"),
        ];
        for (i, tick) in ticks.iter().enumerate() {
            tick.log(&sys, &mut events, i.checked_sub(1).map(|prev| &ticks[prev]));
        }
        events.flush(&sys).unwrap();
        assert_eq!(logged(&sys, "boost"), ["boost_enter 已提升 QC2：输入 1600 mA，充电 3600 mA", "boost_exit 协议提升已停止：未连接有线充电器"]);
        assert!(logged(&sys, "qc3b").is_empty());
    }

    #[test]
    fn logs_only_starting_and_stopping_the_qc3b_assist() {
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        let pump = "QC3 B 类走电荷泵，由 QC3 B 类升压处理";
        let ticks = [
            observed_assist(false, pump, assist(false, None, "等待充电器类型稳定（3 秒）")),
            observed_assist(false, pump, assist(false, None, "未租约")),
            observed_assist(false, pump, assist(true, Some(200), "升压中")),
            observed_assist(false, pump, assist(true, Some(800), "已到上限，保持")),
            observed_assist(false, pump, assist(true, Some(400), "电流或功率到上限，降压")),
            observed_assist(false, "未连接有线充电器", assist(false, None, "未连接有线充电器")),
            observed_assist(false, "未连接有线充电器", assist(false, None, "未连接有线充电器")),
        ];
        for (i, tick) in ticks.iter().enumerate() {
            tick.log(&sys, &mut events, i.checked_sub(1).map(|prev| &ticks[prev]));
        }
        events.flush(&sys).unwrap();
        assert_eq!(logged(&sys, "qc3b"), [
            "qc3b_start QC3 B 类辅助升压已开始：VBUS 抬高 200 mV", "qc3b_stop QC3 B 类辅助升压已停止：未连接有线充电器",
        ]);
        assert!(logged(&sys, "boost").is_empty());
        // Already assisting when oucd starts: one start event, no delta known.
        let sys = FakeSys::default();
        let mut events = EventLog::load(&sys);
        observed_assist(false, pump, assist(true, None, "等待 KPM 数据")).log(&sys, &mut events, None);
        events.flush(&sys).unwrap();
        assert_eq!(logged(&sys, "qc3b"), ["qc3b_start QC3 B 类辅助升压已开始"]);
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
