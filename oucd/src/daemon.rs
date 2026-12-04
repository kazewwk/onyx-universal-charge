// SPDX-License-Identifier: GPL-2.0-only
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::actuator::{self, Actuator};
use crate::charger::{Charger, ChargerReader, Path, Proto};
use crate::config::{self, Config, Mode, SceneId};
use crate::controller::{Controller, Input, Output, State, Vote};
use crate::estimator::Estimator;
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
    if STOP.load(Ordering::Relaxed) {
        if let Err(err) = released {
            eprintln!("退出时撤销充电投票失败：{err}");
        }
        Ok(())
    } else {
        result.and(released)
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
            match Config::load(sys) {
                Ok(loaded) => cfg = loaded,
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

        let desired = if disabled {
            Desired::Disabled
        } else if cfg.mode == Mode::Stock {
            Desired::Stock
        } else if output.guard.is_some() {
            Desired::Guard
        } else {
            Desired::Enabled
        };
        installer.tick(sys, desired, scene.sconfig, &mut events);
        let observed = Observation::new(&output, &scene, charger, installer.status().state);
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
            overrides: installer.status(), kpm: status::kpm(sys), events_seq: events.seq,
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
    fn new(out: &Output, scene: &Scene, charger: Charger, overrides: install::State) -> Self {
        Self {
            state: out.state, scene: scene.active, proto: charger.proto, path: charger.path,
            charger_label: charger.label, guard: out.guard, overrides,
            reason: out.reason.clone(),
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
    }
}
