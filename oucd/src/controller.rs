// SPDX-License-Identifier: GPL-2.0-only
use serde::Serialize;

use crate::charger::{Charger, Path};
use crate::config::{Config, Mode, SceneId};
use crate::estimator::Estimate;
use crate::sensors::{Battery, Readings, SensorId, IDS};

const KP: f64 = 400.0;
const KI: f64 = 15.0;
const DEADBAND: f64 = 0.3;
const RISE_MA_PER_S: f64 = 300.0 / 5.0;
const DECREASE_DWELL_S: f64 = 10.0;
const GUARD_HYSTERESIS_C: f64 = 3.0;
// A sensor missing during the hard guard is reported at most this often.
const GUARD_WARN_S: f64 = 60.0;
// Every sensor predicted at least this far below its target: nothing to
// regulate. The prediction already includes the 60 s slope.
const FREE_HEADROOM_C: f64 = 3.0;
// Over target with the vote far above what flows: cut from the flow instead.
const TRACK_MARGIN_MA: f64 = 500.0;
// Peak-hold of the measured battery current, so a momentary dip (charge pump
// restart) is not mistaken for the real flow.
const FLOW_DECAY_MA_PER_S: f64 = 100.0;
// Highest Buck vote: the boost charge cap (KPM OUC_CHG_MAX, docs/13 §2.1),
// which is also the stock buck_charge_curr default vote. With headroom the
// vote sits here and lowers nothing, so the boost lease is not eaten.
const BUCK_MAX_MA: u32 = 4000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Idle,
    Full,
    Regulating,
    Holding,
    Bypass,
    Guard,
    Fallback,
    Stock,
    Disabled,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Full => "full",
            Self::Regulating => "regulating",
            Self::Holding => "holding",
            Self::Bypass => "bypass",
            Self::Guard => "guard",
            Self::Fallback => "fallback",
            Self::Stock => "stock",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Limiter {
    Batt,
    Chg,
    Conn,
    Skin,
    Soc,
    Max,
    Envelope,
    #[default]
    None,
}

impl From<SensorId> for Limiter {
    fn from(id: SensorId) -> Self {
        match id {
            SensorId::Batt => Self::Batt,
            SensorId::Chg => Self::Chg,
            SensorId::Conn => Self::Conn,
            SensorId::Skin => Self::Skin,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Vote {
    Release,
    Limit(Path, u32),
    Bypass,
}

pub struct Input<'a> {
    pub disabled: bool,
    pub charger: Charger,
    pub battery: &'a Battery,
    pub readings: &'a Readings,
    pub estimates: &'a [Estimate; 4],
    pub scene: SceneId,
    pub game: bool,
    pub bypass_supported: bool,
    pub envelope_ma: Option<u32>,
}

pub struct Output {
    pub state: State,
    pub target_ma: Option<u32>,
    pub min_ma: Option<u32>,
    pub max_ma: Option<u32>,
    pub limiter: Limiter,
    pub headroom_c: Option<f64>,
    pub reason: String,
    pub guard: Option<SensorId>,
    // For the event log: a sensor that cannot be read during the guard.
    pub warning: Option<String>,
    pub bypass_reason: &'static str,
    pub vote: Vote,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            state: State::Idle, target_ma: None, min_ma: None, max_ma: None,
            limiter: Limiter::None, headroom_c: None, reason: "等待采样".into(),
            guard: None, warning: None, bypass_reason: "等待采样", vote: Vote::Release,
        }
    }
}

impl Output {
    fn vote_current(&mut self, path: Path, ma: f64) {
        let ma = ma.round() as u32;
        self.target_ma = Some(ma);
        self.vote = Vote::Limit(path, ma);
    }
}

#[derive(Default)]
pub struct Controller {
    clock: f64,
    path: Path,
    current: Option<f64>,
    previous_error: Option<f64>,
    last_decrease: Option<f64>,
    flow: Option<f64>,
    guard: Option<SensorId>,
    guard_warned: Option<f64>,
}

fn taper_active(cfg: &Config, soc: Option<i32>) -> bool {
    cfg.soc_taper.delta_c > 0.0 && soc.is_some_and(|value| value >= cfg.soc_taper.start)
}

// Balanced lowers every target by this much; aggressive raises it by this
// much, but keeps the same margin below the hard limit.
const MODE_OFFSET_C: f64 = 2.0;

pub fn targets(cfg: &Config, scene: SceneId, soc: Option<i32>) -> [f64; 4] {
    let p = cfg.profile(scene);
    let smart = [p.batt, p.chg, p.conn, p.skin];
    let hard = hard_limits(cfg);
    let mut set: [f64; 4] = std::array::from_fn(|i| match cfg.mode {
        Mode::Balanced => smart[i] - MODE_OFFSET_C,
        Mode::Aggressive => (smart[i] + MODE_OFFSET_C).min(hard[i] - MODE_OFFSET_C).max(smart[i]),
        Mode::Smart | Mode::Stock => smart[i],
    });
    if taper_active(cfg, soc) {
        set[SensorId::Batt as usize] -= cfg.soc_taper.delta_c;
    }
    set
}

pub fn hard_limits(cfg: &Config) -> [f64; 4] {
    [cfg.hard.batt, cfg.hard.chg, cfg.hard.conn, cfg.hard.skin]
}

impl Controller {
    pub fn step(&mut self, input: &Input<'_>, cfg: &Config, dt: f64) -> Output {
        let dt = dt.max(0.0);
        self.clock += dt;
        let mut out = Output::default();
        out.warning = self.update_guard(input.readings, &hard_limits(cfg));
        out.guard = self.guard;
        if input.disabled || cfg.mode == Mode::Stock {
            self.clear_current();
            self.path = Path::None;
            out.state = if input.disabled { State::Disabled } else { State::Stock };
            out.bypass_reason = if input.disabled { "模块已停用" } else { "原厂模式" };
            out.reason = out.bypass_reason.into();
            return out;
        }

        if !input.charger.online || input.battery.status == "full" {
            self.clear_current();
            self.path = Path::None;
            out.bypass_reason = if input.charger.online { "电池已充满" } else { "未连接有线充电器" };
            out.reason = out.bypass_reason.into();
            return out;
        }

        let path = if input.charger.proto.accepts_vote() { input.charger.path } else { Path::None };
        if self.path != path {
            self.clear_current();
            self.path = path;
        }
        self.update_flow(input.battery.ibat_ma, dt);
        let max_ma = cfg.profile(input.scene).max_ma as u32;
        let range = match path {
            Path::Cp => Some((2000, max_ma.clamp(2000, 13500), 5000)),
            Path::Buck => Some((500, max_ma.clamp(500, BUCK_MAX_MA), 1500)),
            Path::None => None,
        };
        out.min_ma = range.map(|(min, _, _)| min);
        out.max_ma = range.map(|(_, max, _)| max);

        let set = targets(cfg, input.scene, input.battery.soc);
        let errors: [Option<f64>; 4] = std::array::from_fn(|i| input.estimates[i].prediction.map(|p| set[i] - p));
        let limit = errors.iter().enumerate().filter_map(|(i, e)| Some((i, (*e)?)))
            .min_by(|left, right| left.1.total_cmp(&right.1));
        out.headroom_c = limit.map(|(_, error)| error);

        if let Some(sensor) = self.guard {
            out.state = State::Guard;
            out.limiter = sensor.into();
            out.bypass_reason = "硬温度保护已触发";
            out.reason = format!("{}触发硬温度保护，使用原厂温控曲线", sensor.label());
            let min_ma = out.min_ma;
            self.fixed_vote(&mut out, min_ma, limit);
            return out;
        }

        let no_batt = errors[SensorId::Batt as usize].is_none();
        if no_batt || errors.iter().filter(|value| value.is_none()).count() >= 2 {
            out.state = State::Fallback;
            out.limiter = if no_batt { Limiter::Batt } else { Limiter::None };
            out.bypass_reason = "温度读数不足";
            out.reason = if no_batt { "缺少电池温度，保持兜底电流" } else { "多项温度缺失，保持兜底电流" }.into();
            self.fixed_vote(&mut out, range.map(|(_, max, fallback)| fallback.min(max)), limit);
            return out;
        }

        out.bypass_reason = bypass_reason(input, cfg);
        if out.bypass_reason == BYPASS_ACTIVE {
            self.clear_current();
            out.state = State::Bypass;
            out.vote = Vote::Bypass;
            out.reason = out.bypass_reason.into();
            return out;
        }

        let (Some((min, max, _)), Some((i, error))) = (range, limit) else {
            out.state = State::Holding;
            out.reason = format!("{}使用驱动原厂限流", input.charger.label);
            return out;
        };
        let min = f64::from(min);
        let max = f64::from(max);
        let free = errors.iter().all(|e| e.is_some_and(|e| e >= FREE_HEADROOM_C));
        let ma = if let Some(last) = self.current {
            self.pi(last, error, free, dt, min, max)
        } else if free {
            max
        } else {
            (input.battery.ibat_ma.unwrap_or(0) as f64).clamp(min, max)
        };

        self.record_current(ma, Some(error));
        out.vote_current(path, ma);
        out.state = if ma.round() >= max {
            State::Full
        } else if !free && error.abs() < DEADBAND {
            State::Holding
        } else {
            State::Regulating
        };
        out.limiter = if input.envelope_ma.is_some_and(|cap| cap < ma.round() as u32) {
            Limiter::Envelope
        } else if out.state == State::Full {
            Limiter::Max
        } else if IDS[i] == SensorId::Batt && taper_active(cfg, input.battery.soc) {
            Limiter::Soc
        } else {
            IDS[i].into()
        };
        out.reason = format!(
            "{} {:.1} ℃，目标 {:.1} ℃，{}",
            IDS[i].label(), input.estimates[i].prediction.unwrap_or(set[i]), set[i],
            match out.state {
                State::Holding => "保持电流",
                State::Full => "已到场景电流上限",
                _ if free => "温度余量充足，电流回升中",
                _ => "按预测温度调节电流",
            },
        );
        out
    }

    fn pi(&self, previous: f64, error: f64, free: bool, dt: f64, min: f64, max: f64) -> f64 {
        let mut current = previous.clamp(min, max);
        if free {
            // Far below every target: small temperature movements must not
            // cut the vote; recover towards the scene maximum.
            return (current + self.rise(dt)).min(max);
        }
        if error.abs() < DEADBAND {
            return current;
        }
        if error < 0.0 {
            if let Some(flow) = self.flow {
                current = current.min((flow + TRACK_MARGIN_MA).max(min));
            }
        }
        let proportional = KP * (error - self.previous_error.unwrap_or(error));
        let integral = if (current >= max && error > 0.0) || (current <= min && error < 0.0) {
            0.0
        } else {
            KI * error * dt
        };
        let delta = proportional + integral;
        let delta = if delta <= 0.0 { delta } else { delta.min(self.rise(dt)) };
        (current + delta).clamp(min, max)
    }

    fn rise(&self, dt: f64) -> f64 {
        if self.last_decrease.is_some_and(|at| self.clock - at < DECREASE_DWELL_S) {
            0.0
        } else {
            RISE_MA_PER_S * dt
        }
    }

    fn update_flow(&mut self, measured: Option<i64>, dt: f64) {
        let held = self.flow.map(|flow| flow - FLOW_DECAY_MA_PER_S * dt).filter(|flow| *flow > 0.0);
        let measured = measured.filter(|ma| *ma > 0).map(|ma| ma as f64);
        self.flow = match (measured, held) {
            (Some(now), Some(held)) => Some(now.max(held)),
            (now, held) => now.or(held),
        };
    }

    fn record_current(&mut self, ma: f64, error: Option<f64>) {
        if self.current.is_some_and(|old| ma.round() < old.round()) {
            self.last_decrease = Some(self.clock);
        }
        self.current = Some(ma);
        self.previous_error = error;
    }

    fn fixed_vote(&mut self, out: &mut Output, ma: Option<u32>, limit: Option<(usize, f64)>) {
        if let Some(ma) = ma {
            let ma = f64::from(ma);
            self.record_current(ma, limit.map(|(_, error)| error));
            out.vote_current(self.path, ma);
        }
    }

    fn clear_current(&mut self) {
        self.current = None;
        self.previous_error = None;
        self.last_decrease = None;
        self.flow = None;
    }

    // Trips when any reading reaches its hard limit. Clears once the tripped
    // sensor reads at least 3 ℃ below its limit and so does every other
    // sensor that reads at all. Returns a warning, at most once a minute,
    // while a sensor is missing during the guard.
    fn update_guard(&mut self, readings: &Readings, hard: &[f64; 4]) -> Option<String> {
        let guarded = self.guard.is_some();
        let cool = |i: usize| readings[i].map(|c| c <= hard[i] - GUARD_HYSTERESIS_C);
        if let Some(i) = (0..IDS.len()).find(|&i| readings[i].is_some_and(|c| c >= hard[i])) {
            self.guard = Some(IDS[i]);
        } else if let Some(tripped) = self.guard {
            if cool(tripped as usize) == Some(true) && (0..IDS.len()).all(|i| cool(i) != Some(false)) {
                self.guard = None;
            }
        }
        let missing: Vec<_> = (0..IDS.len()).filter(|&i| readings[i].is_none()).map(|i| IDS[i].label()).collect();
        let due = self.guard_warned.map_or(true, |at| self.clock - at >= GUARD_WARN_S);
        if !(guarded || self.guard.is_some()) || missing.is_empty() || !due {
            return None;
        }
        self.guard_warned = Some(self.clock);
        Some(format!("硬温度保护期间{}读数缺失", missing.join("、")))
    }
}

const BYPASS_ACTIVE: &str = "充电已暂停，保留有线输入";

fn bypass_reason(input: &Input<'_>, cfg: &Config) -> &'static str {
    if !input.bypass_supported {
        "充电控制接口不可用"
    } else if !cfg.bypass.enabled {
        "旁路供电未启用"
    } else if cfg.bypass.only_game && !input.game {
        "等待进入游戏"
    } else if !input.battery.soc.is_some_and(|soc| soc >= cfg.bypass.soc_min) {
        "电量未达到旁路阈值或不可读"
    } else {
        BYPASS_ACTIVE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::charger::Proto;

    struct Sample {
        proto: Proto,
        battery: Battery,
        readings: Readings,
        game: bool,
        supported: bool,
    }

    impl Sample {
        fn new(proto: Proto, batt: f64) -> Self {
            Self {
                proto, battery: Battery { soc: Some(50), ibat_ma: Some(5500), ..Battery::default() },
                readings: [Some(batt), Some(33.0), Some(33.0), Some(33.0)],
                game: false, supported: true,
            }
        }

        fn step(&self, c: &mut Controller, cfg: &Config) -> Output {
            let estimates = self.readings.map(|prediction| Estimate { prediction, rate: Some(0.0) });
            let input = Input {
                disabled: false, charger: Charger {
                    online: self.proto != Proto::None, path: self.proto.path(), proto: self.proto,
                    label: self.proto.label(), ..Charger::default()
                },
                battery: &self.battery, readings: &self.readings, estimates: &estimates,
                scene: SceneId::ScreenOn, game: self.game, bypass_supported: self.supported,
                envelope_ma: None,
            };
            c.step(&input, cfg, 1.0)
        }
    }

    #[test]
    fn starts_at_max_or_measured_and_steps_down_immediately() {
        let cfg = Config::default();
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pps, 36.0);
        assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(13500));
        sample.readings[0] = Some(44.0);
        let hot = sample.step(&mut c, &cfg);
        // Cut from the measured 5500 mA (+500), not from the 13500 mA vote.
        assert_eq!(hot.target_ma, Some(2740));
        assert_eq!(hot.limiter, Limiter::Batt);
        assert_eq!(Sample::new(Proto::Pps, 40.2).step(&mut Controller::default(), &cfg).target_ma, Some(5500));
    }

    #[test]
    fn far_below_every_target_small_rises_keep_full() {
        // Device run 2026-12-04 (QC3 B): 3-13 ℃ headroom, yet the vote dithered
        // 13470-13500 and the WebUI showed thermal regulation.
        let cfg = Config::default();
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pps, 30.0);
        sample.battery.ibat_ma = Some(2600);
        for step in 0..70 {
            sample.readings[0] = Some(30.0 + f64::from(step) * 0.1);
            let out = sample.step(&mut c, &cfg);
            assert_eq!((out.state, out.limiter, out.target_ma), (State::Full, Limiter::Max, Some(13500)), "step {step}");
        }
    }

    #[test]
    fn over_target_cuts_from_the_held_flow() {
        let cfg = Config::default();
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pps, 30.0);
        sample.battery.ibat_ma = Some(5000);
        assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(13500));
        sample.readings[0] = Some(37.5);
        let below = sample.step(&mut c, &cfg).target_ma.unwrap();
        assert!(below > 11000, "below target the flow does not pull the vote down: {below}");
        sample.readings[0] = Some(40.5);
        sample.battery.ibat_ma = Some(0); // momentary dip, e.g. charge pump restart
        let cut = sample.step(&mut c, &cfg);
        let ma = cut.target_ma.unwrap();
        assert!((4000..=4400).contains(&ma), "cut from the held 4900 mA flow: {ma}");
        assert_eq!((cut.state, cut.limiter), (State::Regulating, Limiter::Batt));
    }

    #[test]
    fn deadband_dwell_and_limited_ramp() {
        let cfg = Config::default();
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pps, 39.9);
        for _ in 0..15 {
            let out = sample.step(&mut c, &cfg);
            assert_eq!((out.state, out.target_ma), (State::Holding, Some(5500)));
        }
        sample.readings[0] = Some(42.0);
        let lower = sample.step(&mut c, &cfg).target_ma.unwrap();
        assert!(lower < 4500 + 500);
        sample.readings[0] = Some(36.0);
        for _ in 0..9 {
            assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(lower));
        }
        for i in 1..=5 {
            assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(lower + 60 * i));
        }
    }

    #[test]
    fn saturation_does_not_accumulate_integral() {
        let cfg = Config::default();
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pd, 35.0);
        for _ in 0..120 {
            assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(4000));
        }
        sample.readings[0] = Some(41.0);
        assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(1585));
        sample.readings[0] = Some(45.0);
        for _ in 0..60 {
            assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(500));
        }
        sample.readings[0] = Some(36.0);
        assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(560));
    }

    #[test]
    fn buck_ceiling_covers_the_boost_charge_caps() {
        // docs/13 §3: a 3600 mA ceiling would cap a 4000 mA boost lease.
        let caps = &crate::config::limits()["boost"];
        for key in ["pd_chg_ma", "qc2_chg_ma"] {
            assert_eq!(caps[key][1].as_u64(), Some(u64::from(BUCK_MAX_MA)), "{key}");
        }
        let cfg = Config::default();
        for proto in [Proto::Pd, Proto::Qc2, Proto::Qc3a] {
            let out = Sample::new(proto, 30.0).step(&mut Controller::default(), &cfg);
            assert_eq!((out.state, out.max_ma, out.vote), (State::Full, Some(4000), Vote::Limit(Path::Buck, 4000)), "{proto:?}");
        }
        // A lower scene maximum still applies.
        let low = cfg.set(&["profiles.screen_on.max_ma=3000"]).unwrap();
        assert_eq!(Sample::new(Proto::Pd, 30.0).step(&mut Controller::default(), &low).vote, Vote::Limit(Path::Buck, 3000));
    }

    #[test]
    fn guard_clears_on_the_tripped_sensor_and_every_present_other() {
        let cfg = Config::default();
        let hard = hard_limits(&cfg);
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pps, 46.0);
        let tripped = sample.step(&mut c, &cfg);
        assert_eq!((tripped.state, tripped.guard, tripped.target_ma), (State::Guard, Some(SensorId::Batt), Some(2000)));
        assert!(tripped.warning.is_none());
        sample.readings[0] = Some(43.1);
        assert_eq!(sample.step(&mut c, &cfg).state, State::Guard);
        // The tripped sensor itself has to read.
        sample.readings[0] = None;
        let missing = sample.step(&mut c, &cfg);
        assert_eq!(missing.state, State::Guard);
        assert_eq!(missing.warning.as_deref(), Some("硬温度保护期间电池读数缺失"));
        // A present sensor within 3 ℃ of its hard limit holds the guard.
        sample.readings[0] = Some(43.0);
        sample.readings[2] = Some(hard[2] - 2.0);
        assert_eq!(sample.step(&mut c, &cfg).state, State::Guard);
        // A missing one does not; the warning waits for the minute.
        sample.readings[2] = None;
        let cleared = sample.step(&mut c, &cfg);
        assert_ne!(cleared.state, State::Guard);
        assert!(cleared.guard.is_none() && cleared.warning.is_none());
        // Missing sensors outside the guard are not reported.
        assert!(sample.step(&mut c, &cfg).warning.is_none());
        sample.readings[0] = Some(46.0);
        let warnings = (0..120).filter(|_| sample.step(&mut c, &cfg).warning.is_some()).count();
        assert_eq!(warnings, 2);
        assert_eq!(sample.step(&mut c, &cfg).state, State::Guard);
    }

    #[test]
    fn fallback_limits_idle_and_nonvoting_protocols() {
        let cfg = Config::default();
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pps, 39.0);
        sample.readings[0] = None;
        let fallback = sample.step(&mut c, &cfg);
        assert_eq!((fallback.state, fallback.target_ma), (State::Fallback, Some(5000)));
        sample.proto = Proto::Pd;
        assert_eq!(sample.step(&mut c, &cfg).target_ma, Some(1500));
        sample.readings = [Some(39.0), None, None, Some(33.0)];
        assert_eq!(sample.step(&mut c, &cfg).state, State::Fallback);
        sample.proto = Proto::Sdp;
        assert_eq!(sample.step(&mut c, &cfg).vote, Vote::Release);
        sample.proto = Proto::None;
        assert_eq!(sample.step(&mut c, &cfg).state, State::Idle);
        sample.proto = Proto::Pps;
        sample.readings = [Some(36.0), Some(33.0), Some(33.0), Some(33.0)];
        let small = cfg.set(&["profiles.screen_on.max_ma=1000"]).unwrap();
        assert_eq!(sample.step(&mut c, &small).vote, Vote::Limit(Path::Cp, 2000));
        sample.proto = Proto::Pd;
        assert_eq!(sample.step(&mut c, &small).vote, Vote::Limit(Path::Buck, 1000));
        sample.battery.status = "full".into();
        assert_eq!(sample.step(&mut c, &cfg).vote, Vote::Release);
    }

    #[test]
    fn bypass_checks_game_soc_hardware_guard_and_mode() {
        let cfg = Config::default().set(&["bypass.enabled=1"]).unwrap();
        let mut c = Controller::default();
        let mut sample = Sample::new(Proto::Pps, 38.0);
        assert_ne!(sample.step(&mut c, &cfg).vote, Vote::Bypass);
        sample.game = true;
        sample.battery.soc = Some(19);
        assert_ne!(sample.step(&mut c, &cfg).vote, Vote::Bypass);
        sample.battery.soc = Some(20);
        assert_eq!(sample.step(&mut c, &cfg).vote, Vote::Bypass);
        sample.proto = Proto::Pd;
        assert_eq!(sample.step(&mut c, &cfg).vote, Vote::Bypass);
        sample.supported = false;
        assert_ne!(sample.step(&mut c, &cfg).vote, Vote::Bypass);
        sample.supported = true;
        sample.readings[2] = Some(52.0);
        assert_eq!(sample.step(&mut c, &cfg).vote, Vote::Limit(Path::Buck, 500));
        assert_eq!(sample.step(&mut c, &cfg.set(&["mode=stock"]).unwrap()).vote, Vote::Release);
        sample.readings[2] = Some(38.0);
        sample.game = false;
        assert_eq!(sample.step(&mut c, &cfg.set(&["bypass.only_game=0"]).unwrap()).vote, Vote::Bypass);
        sample.proto = Proto::None;
        assert_eq!(sample.step(&mut c, &cfg).vote, Vote::Release);
    }

    #[test]
    fn balanced_and_soc_taper_adjust_effective_targets() {
        let cfg = Config::default().set(&["mode=balanced"]).unwrap();
        assert_eq!(targets(&cfg, SceneId::ScreenOn, Some(85)), [36.0, 48.0, 43.0, 39.0]);
        assert_eq!(targets(&cfg, SceneId::ScreenOn, Some(84)), [38.0, 48.0, 43.0, 39.0]);
    }

    #[test]
    fn aggressive_raises_targets_below_the_hard_margin() {
        // docs/12 §3.4, in [batt, chg, conn, skin] order.
        let cfg = Config::default().set(&["mode=aggressive"]).unwrap();
        for (scene, want) in [
            (SceneId::ScreenOff, [44.0, 54.0, 48.0, 44.0]),
            (SceneId::ScreenOn, [42.0, 52.0, 47.0, 43.0]),
            (SceneId::Game, [40.0, 50.0, 46.0, 42.0]),
            (SceneId::Cooler, [43.0, 54.0, 48.0, 44.0]),
        ] {
            assert_eq!(targets(&cfg, scene, Some(50)), want, "{scene:?}");
        }
        assert_eq!(targets(&cfg, SceneId::ScreenOn, Some(85)), [40.0, 52.0, 47.0, 43.0]);
        assert_eq!(hard_limits(&cfg), hard_limits(&Config::default()));
        // A low hard limit never pulls the target below the smart value.
        let low = cfg.set(&["hard.batt=40", "hard.skin=40"]).unwrap();
        assert_eq!(targets(&low, SceneId::ScreenOff, Some(50)), [42.0, 54.0, 48.0, 44.0]);
        let tripped = Sample::new(Proto::Pps, 46.0).step(&mut Controller::default(), &cfg);
        assert_eq!((tripped.state, tripped.guard), (State::Guard, Some(SensorId::Batt)));
    }
}
