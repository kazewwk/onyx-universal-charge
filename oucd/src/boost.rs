// SPDX-License-Identifier: GPL-2.0-only
// Protocol boost eligibility (docs/12 §3.2), ported from the v0.1 shell
// policy (ouc_decide). The KPM lease raises the Buck per-type defaults for
// plain PD, QC2 and QC3 class A; the thermal votes still only lower them.
// QC3 class B runs on the charge pump instead: there the KPM assists the
// stock VBUS regulation (docs/13 §2.2, §3), a separate decision and lease.
// Once the KPM's safe exit has moved it to the Buck for the rest of the
// plug-in, it takes the QC3 Buck lease.
use serde::Serialize;

use crate::charger::{Charger, Path, Proto};
use crate::config::{self, Config, Mode};
use crate::controller::State;

// Xiaomi chargers read as plain PD until verification finishes.
const PD_STABLE_S: f64 = 30.0;
const QC_STABLE_S: f64 = 20.0;
// A source sagging below its path's floor is collapsing. Buck 9 V protocols:
// 7.6 V (MCA's own non-compliant QC check uses 7.2 V). QC3 B charge pump:
// VBUS rides at 2·VBAT + 300 mV (about 7.1 V at VBAT 3.4 V) and the pump
// needs more than 2·VBAT (≥ 6.3 V even at 3.0 V), while an adapter that
// gives up falls back towards 5 V: 6.0 V. Four low samples within the
// window end boosting for this plug-in; one sample per v0.1 sampling period
// counts.
const COLLAPSE_BUCK_MV: i64 = 7600;
const COLLAPSE_CP_MV: i64 = 6000;
const COLLAPSE_COUNT: usize = 4;
const COLLAPSE_WINDOW_S: f64 = 60.0;
const COLLAPSE_SPACING_S: f64 = 2.0;
// Below 15 ℃ the stock driver stays (DT ffc_temp_low); boosting resumes once
// the battery has held 17 ℃ for 30 s.
const COLD_C: f64 = 15.0;
const COLD_CLEAR_C: f64 = 17.0;
const WARM_DELAY_S: f64 = 30.0;
const XIAOMI: &str = "检测到小米充电器：原厂策略，OUC 不介入";
// Adapter-trip memory. Going offline while boosted (a lease in force, or
// within 10 s of the last lease start or QC3 B step) leaves a pending trip.
// An adapter that trips (OCP hiccup, restart) comes back by itself, so the
// trip counts only if the charger is online again within 6 s of the last
// online sample; an ordinary unplug lets it lapse. What comes back decides,
// by the first type it identifies as: SDP or CDP is a data port (a swap to
// a PC; a restarting adapter never enumerates as one), no trip; any other
// type is a trip for the boosted protocol; still unidentified 15 s after the
// return, a trip as well. A trip blocks boost for the pending protocol for
// 10 minutes from the return; a second within 30 minutes blocks it until
// reboot. Unlike the rest, this survives unplugging.
const TRIP_WINDOW_S: f64 = 10.0;
const TRIP_RETURN_S: f64 = 6.0;
const TRIP_IDENTIFY_S: f64 = 15.0;
const TRIP_BLOCK_S: f64 = 600.0;
const TRIP_REPEAT_S: f64 = 1800.0;
const TRIP_BLOCKED: &str = "上次提升时充电器断开，10 分钟内不再提升";
const TRIP_BOOT: &str = "充电器 30 分钟内两次在提升时断开，本次开机不再提升";

pub const PD: u32 = 1;
pub const QC2: u32 = 2;
pub const QC3: u32 = 4;
// QC3 class B assist power cap (docs/13 §3: fixed, not configurable; the
// KPM accepts 10000-22000).
pub const QC3B_PMAX_MW: u32 = 22000;
// The assist runs only from 20 % up to (not including) 85 % SOC; from 85 %
// stock finishes the charge.
const QC3B_SOC_MIN: i32 = 20;
const QC3B_SOC_MAX: i32 = 85;
// After the KPM 0.2.4 safe exit (reason 22) stock charges a QC3 B plug-in
// through the Buck until unplug, with in_hvdcp3 as the input limit: the field
// the QC3 lease raises. Only then may it take that lease, with the pump idle
// and VBUS at most 9.7 V. Never before the exit: during stock's own QC3 B
// detection the plug runs on the Buck at up to 12.7 V.
const QC3B_BUCK_VBUS_MV: i64 = 9700;
const QC3B_EXITED: &str = "已退出电荷泵，交给普通充电（本次插入不再升压）";
const QC3B_ON_CP: &str = "QC3 B 类走电荷泵，由 QC3 B 类升压处理";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Values {
    pub pd_in: u32,
    pub pd_chg: u32,
    pub qc2_in: u32,
    pub qc2_chg: u32,
    pub qc3_in: u32,
}

impl From<&config::Boost> for Values {
    fn from(boost: &config::Boost) -> Self {
        // Config::decode already clamped these to the KPM caps.
        let ma = |value: i32| value.max(0) as u32;
        Self {
            pd_in: ma(boost.pd_in_ma), pd_chg: ma(boost.pd_chg_ma), qc2_in: ma(boost.qc2_in_ma),
            qc2_chg: ma(boost.qc2_chg_ma), qc3_in: ma(boost.qc3_in_ma),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lease {
    pub mask: u32,
    pub values: Values,
    // A QC3 B plug-in on the Buck after the safe exit: the QC3 command, its
    // own label.
    pub qc3b: bool,
}

impl Lease {
    pub fn reason(&self) -> String {
        let v = self.values;
        match self.mask {
            PD => format!("已提升 PD 固定档：输入 {} mA，充电 {} mA", v.pd_in, v.pd_chg),
            QC2 => format!("已提升 QC2：输入 {} mA，充电 {} mA", v.qc2_in, v.qc2_chg),
            _ if self.qc3b => format!("QC3 B 已退出电荷泵，按 QC3 普通充电提升：输入 {} mA", v.qc3_in),
            _ => format!("已提升 QC3 A 类：输入 {} mA", v.qc3_in),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Lease(Lease),
    Off(String),
}

// The QC3 class B assist lease: VBUS ceiling and charger-side current cap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Qc3b {
    pub vmax_mv: u32,
    pub ibus_ma: u32,
}

impl From<&config::Boost> for Qc3b {
    fn from(boost: &config::Boost) -> Self {
        // Config::decode already snapped the tier and clamped the current.
        Self { vmax_mv: boost.qc3b_vmax_mv.max(0) as u32, ibus_ma: boost.qc3b_ibus_ma.max(0) as u32 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Assist {
    On(Qc3b),
    Off(String),
}

// One tick's boost decisions. A charger is Buck or charge pump, so at most
// one of the two applies at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub lease: Decision,
    pub qc3b: Assist,
    // This QC3 B plug-in has left the charge pump (latched until unplug or a
    // type change).
    pub exited: bool,
}

pub struct Input {
    pub disabled: bool,
    pub charger: Charger,
    pub batt_c: Option<f64>,
    // Battery SOC (%), for the QC3 B assist window.
    pub soc: Option<i32>,
    pub state: State,
    // A Buck or QC3 B lease was in force during this sample (counts VBUS
    // collapses and adapter trips).
    pub leased: bool,
    // When a lease last started or the QC3 B assist last stepped VBUS.
    pub boosted_at: Option<f64>,
    // When the latest qc3b-info poll reported the safe exit (reason 22).
    pub qc3b_exit_at: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
struct Trip {
    proto: Proto,
    at: f64,
    until: f64,
}

// Offline while boosted: a trip if the charger is back within 6 s of
// `offline_at`, the last online sample, and does not identify as a data port.
#[derive(Clone, Copy, Debug)]
struct Pending {
    proto: Proto,
    offline_at: f64,
    // Back in time, not identified yet.
    back_at: Option<f64>,
}

// Per plug-in state, which unplugging resets, and the trip memory, which
// it does not.
#[derive(Default)]
pub struct Boost {
    proto: Option<Proto>,
    plugged_at: f64,
    // The last online sample.
    online_at: f64,
    since: f64,
    xiaomi: bool,
    collapses: Vec<f64>,
    // The floor (mV) VBUS fell below four times: no boost until unplug.
    cooldown: Option<i64>,
    cold: bool,
    warm_since: Option<f64>,
    pending: Option<Pending>,
    trips: Vec<Trip>,
    trip_event: Option<String>,
    // When this QC3 B plug-in was seen to have left the charge pump.
    exited_at: Option<f64>,
}

fn remaining(seconds: f64) -> u32 {
    seconds.ceil().max(1.0) as u32
}

fn collapse_mv(path: Path) -> i64 {
    if path == Path::Cp { COLLAPSE_CP_MV } else { COLLAPSE_BUCK_MV }
}

fn held_by(state: State) -> Option<&'static str> {
    match state {
        State::Guard => Some("硬温度保护期间不提升"),
        State::Fallback => Some("温度读数不足，不提升"),
        State::Bypass => Some("旁路供电期间不提升"),
        State::Stock => Some("原厂模式"),
        State::Disabled => Some("模块已停用"),
        _ => None,
    }
}

impl Boost {
    pub fn decide(&mut self, input: &Input, cfg: &Config, now: f64) -> Plan {
        self.track(input, now);
        Plan {
            lease: match self.eligible(input, cfg, now) {
                Ok(lease) => Decision::Lease(lease),
                Err(reason) => Decision::Off(reason),
            },
            qc3b: match self.assist(input, cfg, now) {
                Ok(qc3b) => Assist::On(qc3b),
                Err(reason) => Assist::Off(reason),
            },
            exited: self.exited_at.is_some(),
        }
    }

    // Where the current flows. `charger.path` follows the protocol; a QC3 B
    // plug-in that has left the pump charges through the Buck once the pump
    // reads 0.
    fn path(&self, charger: &Charger) -> Path {
        if self.exited_at.is_some() && charger.pump_ma == Some(0) { Path::Buck } else { charger.path }
    }

    fn track(&mut self, input: &Input, now: f64) {
        let charger = &input.charger;
        if !charger.online {
            if let Some(proto) = self.proto {
                let recent = input.boosted_at.is_some_and(|at| at >= self.plugged_at && now - at <= TRIP_WINDOW_S);
                if input.leased || recent {
                    self.pending = Some(Pending { proto, offline_at: self.online_at, back_at: None });
                }
            }
            // Back but gone again before identifying: wait for the next return.
            if let Some(pending) = self.pending.as_mut().filter(|pending| pending.back_at.is_some()) {
                pending.offline_at = self.online_at;
                pending.back_at = None;
            }
            let pending = self.pending.filter(|pending| now - pending.offline_at <= TRIP_RETURN_S);
            let trips = std::mem::take(&mut self.trips);
            let trip_event = self.trip_event.take();
            *self = Self { pending, trips, trip_event, ..Self::default() };
            return;
        }
        // Back within 6 s: the first type it identifies as decides. The trip
        // belongs to the protocol that was boosted and counts from the return.
        if let Some(mut pending) = self.pending.take() {
            let back_at = pending.back_at.or((now - pending.offline_at <= TRIP_RETURN_S).then_some(now));
            if let Some(back_at) = back_at {
                match charger.proto {
                    Proto::Sdp | Proto::Cdp => {}
                    Proto::None | Proto::Unknown if now - back_at < TRIP_IDENTIFY_S => {
                        pending.back_at = Some(back_at);
                        self.pending = Some(pending);
                    }
                    _ => self.trip(pending.proto, back_at),
                }
            }
        }
        self.online_at = now;
        if self.proto.is_none() {
            self.plugged_at = now;
        }
        if self.proto != Some(charger.proto) {
            self.proto = Some(charger.proto);
            self.since = now;
            self.exited_at = None;
        }
        // Only a report polled since this type showed up: one left over from
        // before the plug-in or a type change does not count.
        let exit_seen = input.qc3b_exit_at.is_some_and(|at| at >= self.since);
        if charger.proto == Proto::Qc3b && exit_seen && self.exited_at.is_none() {
            self.exited_at = Some(now);
        }
        self.xiaomi |= charger.xiaomi;
        match input.batt_c {
            Some(c) if c < COLD_C => {
                self.cold = true;
                self.warm_since = None;
            }
            Some(c) if self.cold && c >= COLD_CLEAR_C => {
                let since = *self.warm_since.get_or_insert(now);
                if now - since >= WARM_DELAY_S {
                    self.cold = false;
                    self.warm_since = None;
                }
            }
            _ => self.warm_since = None,
        }
        let floor = collapse_mv(self.path(charger));
        let low = charger.vbus_mv.is_some_and(|mv| mv < floor);
        let spaced = self.collapses.last().map_or(true, |last| now - last >= COLLAPSE_SPACING_S);
        if self.cooldown.is_none() && input.leased && low && spaced {
            self.collapses.retain(|at| now - at < COLLAPSE_WINDOW_S);
            self.collapses.push(now);
            if self.collapses.len() >= COLLAPSE_COUNT {
                self.cooldown = Some(floor);
                self.collapses.clear();
            }
        }
    }

    fn trip(&mut self, proto: Proto, now: f64) {
        let repeat = self.trips.iter().any(|trip| trip.proto == proto && now - trip.at <= TRIP_REPEAT_S);
        let (until, text) = if repeat { (f64::INFINITY, TRIP_BOOT) } else { (now + TRIP_BLOCK_S, TRIP_BLOCKED) };
        self.trips.retain(|trip| trip.proto != proto);
        self.trips.push(Trip { proto, at: now, until });
        self.trip_event = Some(format!("{}：{text}", proto.label()));
    }

    // The event for a trip just recorded, once.
    pub fn take_trip_event(&mut self) -> Option<String> {
        self.trip_event.take()
    }

    fn blocked(&self, proto: Proto, now: f64) -> Option<&'static str> {
        self.trips.iter().find(|trip| trip.proto == proto && now < trip.until)
            .map(|trip| if trip.until.is_infinite() { TRIP_BOOT } else { TRIP_BLOCKED })
    }

    // Both decisions: the switches, a charger to act on, the trip memory, the
    // cooldown.
    fn plugged(&self, input: &Input, cfg: &Config, now: f64) -> Result<(), String> {
        if input.disabled {
            return Err("模块已停用".into());
        }
        if cfg.mode == Mode::Stock {
            return Err("原厂模式".into());
        }
        if !cfg.boost.enabled {
            return Err("协议提升未开启".into());
        }
        if !input.charger.online {
            return Err("未连接有线充电器".into());
        }
        if let Some(reason) = self.blocked(input.charger.proto, now) {
            return Err(reason.into());
        }
        if let Some(mv) = self.cooldown {
            return Err(format!("60 秒内 VBUS 低于 {:.1} V 达 4 次，本次插入不再提升", mv as f64 / 1000.0));
        }
        Ok(())
    }

    // Both decisions, once the protocol qualifies: battery temperature,
    // VBUS, the protocol's own switch, the controller state, `need` seconds
    // of type stability, or `need` seconds since `exited_at` (the QC3 B
    // safe exit) when given.
    fn ready(
        &self, input: &Input, now: f64, switched_off: Option<&str>, need: f64, exited_at: Option<f64>,
    ) -> Result<(), String> {
        let Some(batt) = input.batt_c else { return Err("电池温度不可读".into()) };
        if self.cold {
            return Err(match self.warm_since {
                Some(since) => format!("电池温度回升，{} 秒后提升", remaining(WARM_DELAY_S - (now - since))),
                None => format!("电池 {batt:.1} ℃ 偏低：原厂策略"),
            });
        }
        if input.charger.vbus_mv.is_none() {
            return Err("VBUS 不可读".into());
        }
        if let Some(reason) = switched_off {
            return Err(reason.into());
        }
        if let Some(reason) = held_by(input.state) {
            return Err(reason.into());
        }
        let stable = now - exited_at.unwrap_or(self.since);
        if stable < need {
            let left = remaining(need - stable);
            return Err(match exited_at {
                Some(_) => format!("退出电荷泵后等待 {left} 秒再提升"),
                None => format!("等待充电器类型稳定（{left} 秒）"),
            });
        }
        Ok(())
    }

    fn eligible(&self, input: &Input, cfg: &Config, now: f64) -> Result<Lease, String> {
        self.plugged(input, cfg, now)?;
        let charger = &input.charger;
        if matches!(charger.proto, Proto::Pps | Proto::Mipps) {
            return Err("PPS / 小米快充：原厂策略，OUC 不介入".into());
        }
        if self.xiaomi {
            return Err(XIAOMI.into());
        }
        let (mask, enabled, need) = match charger.proto {
            Proto::Pd => (PD, cfg.boost.pd, PD_STABLE_S),
            Proto::Qc2 => (QC2, cfg.boost.qc2, QC_STABLE_S),
            Proto::Qc3a => (QC3, cfg.boost.qc3, QC_STABLE_S),
            Proto::Qc3b if self.buck_after_exit(charger) => (QC3, cfg.boost.qc3, QC_STABLE_S),
            Proto::Qc3b => return Err(QC3B_ON_CP.into()),
            other => return Err(format!("{}：原厂策略", other.label())),
        };
        if mask == PD && !charger.auth_readable {
            return Err("PD 认证状态不可读".into());
        }
        // After the exit the wait counts from the exit.
        self.ready(input, now, (!enabled).then_some("该协议的优化已关闭"), need, self.exited_at)?;
        Ok(Lease { mask, values: Values::from(&cfg.boost), qc3b: charger.proto == Proto::Qc3b })
    }

    // A QC3 B plug-in after the safe exit, on the Buck at most 9.7 V.
    fn buck_after_exit(&self, charger: &Charger) -> bool {
        self.exited_at.is_some() && self.path(charger) == Path::Buck
            && charger.vbus_mv.is_some_and(|mv| mv <= QC3B_BUCK_VBUS_MV)
    }

    // QC3 class B on the charge pump (docs/13 §3).
    fn assist(&self, input: &Input, cfg: &Config, now: f64) -> Result<Qc3b, String> {
        self.plugged(input, cfg, now)?;
        let charger = &input.charger;
        if charger.proto != Proto::Qc3b {
            return Err("当前充电器不是 QC3 B 类".into());
        }
        // Stock does not reopen the pump until unplug.
        if self.exited_at.is_some() {
            return Err(QC3B_EXITED.into());
        }
        if charger.path != Path::Cp {
            return Err("QC3 B 类未走电荷泵通路".into());
        }
        if self.xiaomi {
            return Err(XIAOMI.into());
        }
        match input.soc {
            None => return Err("电量不可读".into()),
            Some(soc) if soc < QC3B_SOC_MIN => return Err(format!("电量低于 {QC3B_SOC_MIN} %：原厂策略")),
            Some(soc) if soc >= QC3B_SOC_MAX => return Err(format!("电量已到 {QC3B_SOC_MAX} %：交给原厂充满")),
            Some(_) => {}
        }
        self.ready(input, now, (!cfg.boost.qc3b).then_some("QC3 B 类升压已关闭"), QC_STABLE_S, None)?;
        Ok(Qc3b::from(&cfg.boost))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSIST: Qc3b = Qc3b { vmax_mv: 9500, ibus_ma: 2500 };

    struct Plug {
        boost: Boost,
        input: Input,
        cfg: Config,
    }

    impl Plug {
        fn new(proto: Proto) -> Self {
            let mut plug = Self {
                boost: Boost::default(),
                input: Input {
                    disabled: false, charger: Charger::default(), batt_c: Some(30.0), soc: Some(50),
                    state: State::Regulating, leased: false, boosted_at: None, qc3b_exit_at: None,
                },
                // The QC3 B assist is off by default; these tests cover it switched on.
                cfg: Config::default().set(&["boost.enabled=1", "boost.qc3b=1"]).unwrap(),
            };
            plug.plug(proto);
            plug
        }

        fn plug(&mut self, proto: Proto) {
            let c = &mut self.input.charger;
            c.online = proto != Proto::None;
            c.proto = proto;
            c.label = proto.label();
            c.path = proto.path();
            c.vbus_mv = c.online.then_some(9000);
            c.auth_readable = proto == Proto::Pd;
            // The pump runs on the charge pump protocols.
            c.pump_ma = (c.path == Path::Cp).then_some(1500);
            if !c.online {
                c.xiaomi = false;
            }
        }

        // The KPM poll at `at` reported the safe exit: the pump idle, the
        // Buck at 9.25 V.
        fn exit(&mut self, at: f64) {
            self.input.qc3b_exit_at = Some(at);
            self.input.charger.pump_ma = Some(0);
            self.input.charger.vbus_mv = Some(9250);
        }

        fn at(&mut self, now: f64) -> Plan {
            self.boost.decide(&self.input, &self.cfg, now)
        }

        fn expect(&mut self, now: f64, mask: u32, reason: &str) -> Plan {
            let plan = self.at(now);
            match &plan.lease {
                Decision::Lease(lease) => assert_eq!(lease.mask, mask, "t={now} {plan:?}"),
                Decision::Off(text) => {
                    assert_eq!(mask, 0, "t={now} {plan:?}");
                    assert!(text.contains(reason), "t={now}: {text} lacks {reason}");
                }
            }
            plan
        }

        fn expect_assist(&mut self, now: f64, want: Option<Qc3b>, reason: &str) -> Plan {
            let plan = self.at(now);
            match (&plan.qc3b, want) {
                (Assist::On(got), Some(want)) => assert_eq!(*got, want, "t={now}"),
                (Assist::Off(text), None) => assert!(text.contains(reason), "t={now}: {text} lacks {reason}"),
                (got, want) => panic!("t={now}: {got:?}, want {want:?}"),
            }
            plan
        }
    }

    fn lease(plan: Plan) -> Lease {
        match plan.lease {
            Decision::Lease(lease) => lease,
            Decision::Off(reason) => panic!("no lease: {reason}"),
        }
    }

    #[test]
    fn plain_pd_waits_thirty_seconds_then_leases_the_configured_values() {
        let mut p = Plug::new(Proto::Pd);
        p.expect(1000.0, 0, "等待充电器类型稳定（30 秒）");
        p.expect(1029.0, 0, "等待充电器类型稳定（1 秒）");
        let full = lease(p.expect(1030.0, PD, ""));
        assert_eq!(full.values, Values { pd_in: 3000, pd_chg: 4000, qc2_in: 1800, qc2_chg: 4000, qc3_in: 2000 });
        assert_eq!(full.reason(), "已提升 PD 固定档：输入 3000 mA，充电 4000 mA");
        p.cfg = p.cfg.set(&["boost.pd_in_ma=1500", "boost.pd_chg_ma=9999", "boost.qc3_in_ma=100"]).unwrap();
        let capped = lease(p.expect(1031.0, PD, ""));
        assert_eq!((capped.values.pd_in, capped.values.pd_chg, capped.values.qc3_in), (1500, 4000, 500));
        // No SOC cutoff: the KPM leaves constant voltage and termination alone.
    }

    #[test]
    fn qc_types_wait_twenty_seconds_and_class_b_gets_no_buck_lease() {
        let mut p = Plug::new(Proto::Qc3a);
        p.expect(1000.0, 0, "等待");
        p.expect(1020.0, QC3, "");
        p.cfg = p.cfg.set(&["boost.qc3=0"]).unwrap();
        p.expect(1021.0, 0, "该协议的优化已关闭");
        p.plug(Proto::Qc3b);
        p.expect(1022.0, 0, "QC3 B 类走电荷泵，由 QC3 B 类升压处理");
        p.plug(Proto::Qc2);
        p.expect(1023.0, 0, "等待充电器类型稳定（20 秒）");
        p.expect(1043.0, QC2, "");
        for proto in [Proto::Dcp, Proto::Qc35, Proto::Unknown, Proto::Sdp] {
            p.plug(proto);
            p.expect(1044.0, 0, "：原厂策略");
        }
    }

    #[test]
    fn xiaomi_signal_and_pps_lock_until_unplug() {
        let mut p = Plug::new(Proto::Pd);
        p.input.charger.xiaomi = true; // SVID 2717 or verification
        p.expect(1000.0, 0, "检测到小米充电器");
        p.input.charger.xiaomi = false;
        p.expect(1040.0, 0, "检测到小米充电器");
        p.plug(Proto::None);
        p.expect(1042.0, 0, "未连接有线充电器");
        p.plug(Proto::Pd);
        p.expect(1044.0, 0, "等待充电器类型稳定");
        p.expect(1074.0, PD, "");
        for proto in [Proto::Pps, Proto::Mipps] {
            p.plug(proto);
            p.expect(1076.0, 0, "PPS / 小米快充");
        }
    }

    #[test]
    fn pd_needs_readable_auth_battery_temperature_and_vbus() {
        let mut p = Plug::new(Proto::Pd);
        p.at(1000.0);
        p.input.charger.auth_readable = false;
        p.expect(1030.0, 0, "PD 认证状态不可读");
        p.input.charger.auth_readable = true;
        p.input.batt_c = None;
        p.expect(1031.0, 0, "电池温度不可读");
        p.input.batt_c = Some(30.0);
        p.input.charger.vbus_mv = None;
        p.expect(1032.0, 0, "VBUS 不可读");
        p.input.charger.vbus_mv = Some(9000);
        p.expect(1033.0, PD, "");
    }

    #[test]
    fn cold_battery_needs_seventeen_degrees_for_thirty_seconds() {
        let mut p = Plug::new(Proto::Qc2);
        p.expect(1000.0, 0, "等待");
        p.input.batt_c = Some(16.0); // first sample: 15-17 ℃ is fine
        p.expect(1020.0, QC2, "");
        p.input.batt_c = Some(14.9);
        p.expect(1022.0, 0, "电池 14.9 ℃ 偏低");
        p.input.batt_c = Some(16.0);
        p.expect(1024.0, 0, "偏低");
        p.input.batt_c = Some(30.0);
        p.expect(1026.0, 0, "30 秒后提升");
        p.expect(1055.0, 0, "1 秒后提升");
        p.expect(1056.0, QC2, "");
        p.input.batt_c = Some(14.0);
        p.expect(1058.0, 0, "偏低");
        p.plug(Proto::None);
        p.at(1060.0);
        p.plug(Proto::Qc2);
        p.input.batt_c = Some(16.0);
        p.at(1062.0);
        p.expect(1082.0, QC2, "");
    }

    #[test]
    fn four_vbus_collapses_in_sixty_seconds_end_boost_until_unplug() {
        let mut p = Plug::new(Proto::Qc2);
        p.at(1000.0);
        p.expect(1020.0, QC2, "");
        p.input.charger.vbus_mv = Some(7500);
        // Not leased: a sag does not count.
        p.expect(1021.0, QC2, "");
        p.input.leased = true;
        for t in [1022.0, 1023.0, 1024.0, 1026.0, 1027.0] {
            p.expect(t, QC2, ""); // 1023 and 1027 fall inside the 2 s spacing
        }
        p.expect(1028.0, 0, "60 秒内 VBUS 低于 7.6 V 达 4 次，本次插入不再提升");
        p.input.charger.vbus_mv = Some(9000);
        p.input.leased = false;
        p.expect(1100.0, 0, "不再提升");
        p.plug(Proto::None);
        p.expect(1102.0, 0, "未连接");
        p.plug(Proto::Qc2);
        p.at(1104.0);
        p.expect(1124.0, QC2, "");
        // Old samples leave the window.
        p.input.leased = true;
        p.input.charger.vbus_mv = Some(7000);
        for t in [1130.0, 1150.0, 1170.0, 1191.0, 1211.0] {
            p.expect(t, QC2, "");
        }
    }

    #[test]
    fn gated_by_mode_switch_module_and_controller_state() {
        let mut p = Plug::new(Proto::Pd);
        p.at(1000.0);
        p.expect(1030.0, PD, "");
        for (state, reason) in [
            (State::Guard, "硬温度保护"), (State::Fallback, "温度读数不足"), (State::Bypass, "旁路供电"),
        ] {
            p.input.state = state;
            p.expect(1031.0, 0, reason);
        }
        p.input.state = State::Full;
        p.expect(1032.0, PD, "");
        p.input.state = State::Idle; // battery full while plugged in
        p.expect(1033.0, PD, "");
        let enabled = p.cfg.clone();
        p.cfg = enabled.set(&["boost.enabled=0"]).unwrap();
        p.expect(1034.0, 0, "协议提升未开启");
        p.cfg = enabled.set(&["mode=stock"]).unwrap();
        p.expect(1035.0, 0, "原厂模式");
        p.cfg = enabled.set(&["mode=aggressive"]).unwrap();
        p.expect(1036.0, PD, "");
        p.input.disabled = true;
        p.expect(1037.0, 0, "模块已停用");
        // The stability timer kept running while gated.
        p.input.disabled = false;
        p.expect(1038.0, PD, "");
    }

    #[test]
    fn qc3b_assist_waits_twenty_seconds_and_follows_the_config() {
        let mut p = Plug::new(Proto::Qc3b);
        let plan = p.expect_assist(1000.0, None, "等待充电器类型稳定（20 秒）");
        assert_eq!(plan.lease, Decision::Off("QC3 B 类走电荷泵，由 QC3 B 类升压处理".into()));
        p.expect_assist(1019.0, None, "等待充电器类型稳定（1 秒）");
        let plan = p.expect_assist(1020.0, Some(ASSIST), "");
        // The Buck lease never applies on the charge pump.
        assert!(matches!(plan.lease, Decision::Off(_)), "{plan:?}");
        p.cfg = p.cfg.set(&["boost.qc3b_vmax_mv=9500", "boost.qc3b_ibus_ma=1500"]).unwrap();
        p.expect_assist(1021.0, Some(Qc3b { vmax_mv: 9500, ibus_ma: 1500 }), "");
        p.cfg = p.cfg.set(&["boost.qc3b_vmax_mv=8600", "boost.qc3b_ibus_ma=9999"]).unwrap();
        p.expect_assist(1022.0, Some(Qc3b { vmax_mv: 8500, ibus_ma: 2500 }), "");
        let enabled = p.cfg.clone();
        p.cfg = enabled.set(&["boost.qc3b=0"]).unwrap();
        p.expect_assist(1023.0, None, "QC3 B 类升压已关闭");
        p.cfg = enabled.set(&["boost.enabled=0"]).unwrap();
        p.expect_assist(1024.0, None, "协议提升未开启");
        p.cfg = enabled.set(&["mode=stock"]).unwrap();
        p.expect_assist(1025.0, None, "原厂模式");
        // The Buck protocol switches do not gate it.
        p.cfg = enabled.set(&["mode=aggressive", "boost.pd=0", "boost.qc2=0", "boost.qc3=0"]).unwrap();
        p.expect_assist(1026.0, Some(Qc3b { vmax_mv: 8500, ibus_ma: 2500 }), "");
        p.input.disabled = true;
        p.expect_assist(1027.0, None, "模块已停用");
    }

    #[test]
    fn qc3b_assist_needs_a_class_b_charger_on_the_charge_pump() {
        let mut p = Plug::new(Proto::Qc2);
        p.at(1000.0);
        let plan = p.expect(1020.0, QC2, "");
        assert_eq!(plan.qc3b, Assist::Off("当前充电器不是 QC3 B 类".into()));
        for proto in [Proto::Pd, Proto::Pps, Proto::Mipps, Proto::Qc35, Proto::Qc3a, Proto::Dcp, Proto::Unknown] {
            p.plug(proto);
            p.expect_assist(1021.0, None, "当前充电器不是 QC3 B 类");
        }
        p.plug(Proto::None);
        p.expect_assist(1022.0, None, "未连接有线充电器");
        p.plug(Proto::Qc3b);
        p.input.charger.path = Path::Buck;
        p.at(1023.0);
        p.expect_assist(1043.0, None, "QC3 B 类未走电荷泵通路");
        p.input.charger.path = Path::Cp;
        p.expect_assist(1044.0, Some(ASSIST), "");
    }

    #[test]
    fn qc3b_assist_is_gated_by_the_controller_state() {
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.expect_assist(1020.0, Some(ASSIST), "");
        for (state, reason) in [
            (State::Guard, "硬温度保护"), (State::Fallback, "温度读数不足"), (State::Bypass, "旁路供电"),
            (State::Stock, "原厂模式"), (State::Disabled, "模块已停用"),
        ] {
            p.input.state = state;
            p.expect_assist(1021.0, None, reason);
        }
        for state in [State::Idle, State::Full, State::Regulating, State::Holding] {
            p.input.state = state;
            p.expect_assist(1022.0, Some(ASSIST), "");
        }
    }

    #[test]
    fn qc3b_assist_keeps_the_cold_and_xiaomi_rules() {
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.expect_assist(1020.0, Some(ASSIST), "");
        p.input.batt_c = Some(14.9);
        p.expect_assist(1022.0, None, "电池 14.9 ℃ 偏低");
        p.input.batt_c = Some(30.0);
        p.expect_assist(1024.0, None, "30 秒后提升");
        p.expect_assist(1054.0, Some(ASSIST), "");
        p.input.batt_c = None;
        p.expect_assist(1055.0, None, "电池温度不可读");
        p.input.batt_c = Some(30.0);
        p.input.charger.vbus_mv = None;
        p.expect_assist(1056.0, None, "VBUS 不可读");
        p.input.charger.vbus_mv = Some(9000);
        p.expect_assist(1058.0, Some(ASSIST), "");
        // A Xiaomi signal latches until unplug.
        p.plug(Proto::None);
        p.at(1102.0);
        p.plug(Proto::Qc3b);
        p.input.charger.xiaomi = true;
        p.at(1104.0);
        p.input.charger.xiaomi = false;
        p.expect_assist(1124.0, None, "检测到小米充电器");
        p.plug(Proto::None);
        p.at(1126.0);
        p.plug(Proto::Qc3b);
        p.at(1128.0);
        p.expect_assist(1148.0, Some(ASSIST), "");
    }

    #[test]
    fn qc3b_assist_runs_from_twenty_to_below_eighty_five_percent() {
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.expect_assist(1020.0, Some(ASSIST), "");
        for (soc, want, reason) in [
            (Some(19), None, "电量低于 20 %：原厂策略"),
            (Some(20), Some(ASSIST), ""),
            (Some(84), Some(ASSIST), ""),
            (Some(85), None, "电量已到 85 %：交给原厂充满"),
            (Some(100), None, "电量已到 85 %：交给原厂充满"),
            (Some(0), None, "电量低于 20 %：原厂策略"),
            (None, None, "电量不可读"),
            (Some(50), Some(ASSIST), ""),
        ] {
            p.input.soc = soc;
            p.expect_assist(1021.0, want, reason);
        }
        // After the charger checks, before the switch and the stability wait.
        p.input.soc = Some(90);
        p.cfg = p.cfg.set(&["boost.qc3b=0"]).unwrap();
        p.expect_assist(1022.0, None, "电量已到 85 %");
        p.input.charger.path = Path::Buck;
        p.expect_assist(1023.0, None, "QC3 B 类未走电荷泵通路");
        // The Buck lease has no SOC window.
        p.plug(Proto::Qc2);
        p.expect_assist(1024.0, None, "当前充电器不是 QC3 B 类");
        p.expect(1044.0, QC2, "");
        p.input.soc = None;
        p.expect(1045.0, QC2, "");
    }

    #[test]
    fn qc3b_gets_no_buck_lease_before_the_safe_exit() {
        // Stock's own QC3 B detection: the Buck at up to 12.7 V, the pump idle.
        let mut p = Plug::new(Proto::Qc3b);
        p.input.charger.pump_ma = Some(0);
        p.input.charger.vbus_mv = Some(12700);
        assert!(!p.expect(1000.0, 0, QC3B_ON_CP).exited);
        p.input.charger.vbus_mv = Some(9250);
        for t in [1020.0, 1100.0] {
            assert!(!p.expect(t, 0, QC3B_ON_CP).exited);
        }
        // A reason 22 polled before this plug-in does not count.
        p.input.qc3b_exit_at = Some(999.0);
        assert!(!p.expect(1101.0, 0, QC3B_ON_CP).exited);
    }

    #[test]
    fn qc3b_after_the_safe_exit_takes_the_qc3_buck_lease() {
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        let plan = p.expect_assist(1020.0, Some(ASSIST), "");
        assert_eq!(plan.lease, Decision::Off(QC3B_ON_CP.into()));
        p.exit(1030.0);
        // The wait counts from the exit; the assist ends.
        let plan = p.expect(1031.0, 0, "退出电荷泵后等待 20 秒再提升");
        assert!(plan.exited);
        assert_eq!(plan.qc3b, Assist::Off(QC3B_EXITED.into()));
        p.expect(1050.0, 0, "退出电荷泵后等待 1 秒再提升");
        let held = lease(p.expect(1051.0, QC3, ""));
        assert_eq!((held.values.qc3_in, held.qc3b), (2000, true));
        assert_eq!(held.reason(), "QC3 B 已退出电荷泵，按 QC3 普通充电提升：输入 2000 mA");
        // VBUS above 9.7 V, or the pump not reading 0: no lease.
        p.input.charger.vbus_mv = Some(9800);
        p.expect(1052.0, 0, QC3B_ON_CP);
        p.input.charger.vbus_mv = Some(9700);
        p.expect(1053.0, QC3, "");
        for pump in [Some(800), None] {
            p.input.charger.pump_ma = pump;
            p.expect(1054.0, 0, QC3B_ON_CP);
        }
        p.input.charger.pump_ma = Some(0);
        p.expect(1055.0, QC3, "");
        // The QC3 switch and the usual gates apply.
        let enabled = p.cfg.clone();
        p.cfg = enabled.set(&["boost.qc3=0"]).unwrap();
        p.expect(1056.0, 0, "该协议的优化已关闭");
        p.cfg = enabled.set(&["boost.enabled=0"]).unwrap();
        p.expect(1057.0, 0, "协议提升未开启");
        p.cfg = enabled;
        p.input.state = State::Guard;
        p.expect(1058.0, 0, "硬温度保护");
        p.input.state = State::Regulating;
        p.expect(1059.0, QC3, "");
        // The Buck collapse floor (7.6 V), not the pump's 6.0 V.
        p.input.leased = true;
        p.input.charger.vbus_mv = Some(7500);
        for t in [1060.0, 1062.0, 1064.0] {
            p.expect(t, QC3, "");
        }
        p.expect(1066.0, 0, "60 秒内 VBUS 低于 7.6 V 达 4 次，本次插入不再提升");
    }

    #[test]
    fn the_exit_latch_ends_with_the_plug_in_or_the_type() {
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.exit(1010.0);
        assert!(p.at(1011.0).exited);
        p.expect(1031.0, QC3, "");
        // A type change clears it; the old report does not count again.
        p.plug(Proto::Qc3a);
        assert!(!p.expect(1032.0, 0, "等待").exited);
        p.plug(Proto::Qc3b);
        p.exit(1010.0);
        assert!(!p.expect(1033.0, 0, QC3B_ON_CP).exited);
        assert!(!p.expect(1060.0, 0, QC3B_ON_CP).exited);
        // A report polled after the change latches again.
        p.exit(1060.0);
        assert!(p.at(1061.0).exited);
        // The Xiaomi rule still holds.
        p.input.charger.xiaomi = true;
        p.expect(1081.0, 0, "检测到小米充电器");
        // Unplugging clears it.
        p.plug(Proto::None);
        assert!(!p.expect(1082.0, 0, "未连接有线充电器").exited);
        p.plug(Proto::Qc3b);
        p.exit(1060.0);
        assert!(!p.expect(1084.0, 0, QC3B_ON_CP).exited);
        assert!(!p.expect(1104.0, 0, QC3B_ON_CP).exited);
    }

    #[test]
    fn qc3b_collapse_floor_is_six_volts_on_the_charge_pump() {
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.expect_assist(1020.0, Some(ASSIST), "");
        p.input.leased = true;
        // Low VBAT: the pump's VBUS rides at 2·VBAT + 300 mV, 7.1 V at 3.4 V.
        // Healthy, however long it lasts.
        p.input.charger.vbus_mv = Some(7100);
        for t in (0..30).map(|i| 1022.0 + 2.0 * f64::from(i)) {
            p.expect_assist(t, Some(ASSIST), "");
        }
        p.input.charger.vbus_mv = Some(6000);
        for t in [1082.0, 1084.0, 1086.0, 1088.0, 1090.0] {
            p.expect_assist(t, Some(ASSIST), ""); // at the floor is not below it
        }
        // The adapter falling back towards 5 V: four samples end the assist.
        p.input.charger.vbus_mv = Some(5200);
        for t in [1092.0, 1093.0, 1094.0, 1096.0, 1097.0] {
            p.expect_assist(t, Some(ASSIST), ""); // 1093 and 1097 fall inside the 2 s spacing
        }
        let plan = p.expect_assist(1098.0, None, "60 秒内 VBUS 低于 6.0 V 达 4 次，本次插入不再提升");
        assert!(matches!(&plan.lease, Decision::Off(text) if text.contains("低于 6.0 V")), "{plan:?}");
        p.input.charger.vbus_mv = Some(8800);
        p.expect_assist(1150.0, None, "不再提升");
        // Unplugging clears it.
        p.input.leased = false; // no lease since the cooldown
        p.plug(Proto::None);
        p.at(1152.0);
        p.plug(Proto::Qc3b);
        p.at(1154.0);
        p.expect_assist(1174.0, Some(ASSIST), "");
        // Not leased: a sag does not count.
        p.input.leased = false;
        p.input.charger.vbus_mv = Some(5000);
        for t in [1176.0, 1178.0, 1180.0, 1182.0, 1184.0] {
            p.expect_assist(t, Some(ASSIST), "");
        }
    }

    #[test]
    fn buck_collapse_floor_stays_at_seven_point_six_volts() {
        let mut p = Plug::new(Proto::Qc3a);
        p.at(1000.0);
        p.expect(1020.0, QC3, "");
        p.input.leased = true;
        p.input.charger.vbus_mv = Some(7600);
        for t in [1022.0, 1024.0, 1026.0, 1028.0, 1030.0] {
            p.expect(t, QC3, "");
        }
        // 7.1 V is healthy on the charge pump but a collapse on a 9 V Buck source.
        p.input.charger.vbus_mv = Some(7100);
        for t in [1032.0, 1034.0, 1036.0] {
            p.expect(t, QC3, "");
        }
        let plan = p.expect(1038.0, 0, "60 秒内 VBUS 低于 7.6 V 达 4 次，本次插入不再提升");
        assert!(matches!(&plan.qc3b, Assist::Off(text) if text.contains("低于 7.6 V")), "{plan:?}");
    }

    #[test]
    fn an_ordinary_unplug_while_boosted_is_no_trip() {
        let mut p = Plug::new(Proto::Qc2);
        p.at(1000.0);
        // Twice in a row: the old rule had blocked QC2 for the boot by now.
        for start in [1020.0, 1100.0] {
            p.expect(start, QC2, "");
            p.input.leased = true;
            p.input.boosted_at = Some(start);
            p.expect(start + 2.0, QC2, ""); // the last online sample
            p.plug(Proto::None);
            p.expect(start + 3.0, 0, "未连接");
            p.input.leased = false;
            p.expect(start + 8.0, 0, "未连接"); // offline for 6 s: still pending
            assert!(p.boost.pending.is_some(), "t={start}");
            p.plug(Proto::Qc2);
            p.expect(start + 9.0, 0, "等待充电器类型稳定"); // back after 7 s
            assert_eq!(p.boost.take_trip_event(), None, "t={start}");
            assert!(p.boost.pending.is_none(), "t={start}");
            p.expect(start + 29.0, QC2, "");
        }
    }

    #[test]
    fn a_charger_back_within_six_seconds_blocks_the_protocol_ten_minutes_then_for_the_boot() {
        let mut p = Plug::new(Proto::Qc2);
        p.at(1000.0);
        p.expect(1020.0, QC2, "");
        p.input.leased = true;
        p.input.boosted_at = Some(1020.0);
        p.expect(1022.0, QC2, ""); // the last online sample
        p.plug(Proto::None);
        p.expect(1023.0, 0, "未连接");
        assert_eq!(p.boost.take_trip_event(), None); // pending, not a trip yet
        p.input.leased = false;
        p.plug(Proto::Qc2); // back 2 s after the last online sample
        p.expect(1024.0, 0, "上次提升时充电器断开，10 分钟内不再提升");
        assert_eq!(p.boost.take_trip_event().as_deref(), Some("QC2：上次提升时充电器断开，10 分钟内不再提升"));
        assert_eq!(p.boost.take_trip_event(), None);
        p.expect(1050.0, 0, "上次提升时充电器断开，10 分钟内不再提升");
        // A plug-in without boost does not count, however quick the replug;
        // other protocols are not blocked.
        p.plug(Proto::None);
        p.at(1051.0);
        p.plug(Proto::Pd);
        p.at(1052.0);
        p.expect(1082.0, PD, "");
        p.plug(Proto::None);
        p.at(1083.0);
        p.plug(Proto::Qc2);
        p.at(1084.0);
        assert_eq!(p.boost.take_trip_event(), None);
        // Ten minutes on the monotonic clock.
        p.expect(1623.0, 0, "上次提升时充电器断开");
        p.expect(1624.0, QC2, "");
        // A second trip within 30 minutes, here through the 10 s window after
        // the lease started: blocked for this boot.
        p.input.boosted_at = Some(1624.0);
        p.expect(1626.0, QC2, "");
        p.plug(Proto::None);
        p.at(1627.0);
        p.plug(Proto::Qc2);
        p.expect(1628.0, 0, "充电器 30 分钟内两次在提升时断开，本次开机不再提升");
        assert_eq!(p.boost.take_trip_event().as_deref(), Some("QC2：充电器 30 分钟内两次在提升时断开，本次开机不再提升"));
        p.expect(100_000.0, 0, "充电器 30 分钟内两次在提升时断开，本次开机不再提升");
    }

    #[test]
    fn a_trip_belongs_to_the_protocol_that_was_boosted() {
        let mut p = Plug::new(Proto::Qc2);
        p.at(1000.0);
        p.expect(1020.0, QC2, "");
        p.input.leased = true;
        p.expect(1021.0, QC2, ""); // the last online sample
        p.plug(Proto::None);
        p.at(1022.0);
        p.input.leased = false;
        // Detection reports an unknown type first: the trip waits for the
        // type, then counts from the return.
        p.plug(Proto::Unknown);
        p.expect(1023.0, 0, "原厂策略");
        assert_eq!(p.boost.take_trip_event(), None);
        p.plug(Proto::Qc2);
        p.expect(1025.0, 0, "上次提升时充电器断开，10 分钟内不再提升");
        assert_eq!(p.boost.take_trip_event().as_deref(), Some("QC2：上次提升时充电器断开，10 分钟内不再提升"));
        p.expect(1622.0, 0, "上次提升时充电器断开");
        p.expect(1623.0, QC2, "");
        assert_eq!(p.boost.take_trip_event(), None);
    }

    #[test]
    fn a_swap_to_a_pc_port_is_no_trip() {
        // The field case: the QC3 lease after the safe exit, the cable moved
        // to a PC within 6 s, unknown first, then SDP.
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.exit(1010.0);
        p.at(1011.0);
        p.expect(1031.0, QC3, "");
        p.input.leased = true;
        p.input.boosted_at = Some(1031.0);
        p.expect(1040.0, QC3, ""); // the last online sample
        p.plug(Proto::None);
        p.at(1041.0);
        assert!(p.boost.pending.is_some());
        p.input.leased = false;
        p.plug(Proto::Unknown);
        p.expect(1044.0, 0, "原厂策略");
        assert!(p.boost.pending.is_some()); // back, not identified yet
        assert_eq!(p.boost.take_trip_event(), None);
        p.plug(Proto::Sdp);
        p.expect(1048.0, 0, "原厂策略");
        assert!(p.boost.pending.is_none());
        assert_eq!(p.boost.take_trip_event(), None);
        // Back on the adapter: QC3 B is not blocked.
        p.plug(Proto::None);
        p.at(1100.0);
        p.plug(Proto::Qc3b);
        p.at(1102.0);
        p.expect_assist(1122.0, Some(ASSIST), "");
        // A CDP port straight away: no trip either.
        p.input.leased = true;
        p.expect_assist(1123.0, Some(ASSIST), ""); // the last online sample
        p.plug(Proto::None);
        p.at(1124.0);
        p.input.leased = false;
        p.plug(Proto::Cdp);
        p.expect(1126.0, 0, "原厂策略");
        assert!(p.boost.pending.is_none());
        assert_eq!(p.boost.take_trip_event(), None);
        p.plug(Proto::Qc3b);
        p.at(1130.0);
        p.expect_assist(1150.0, Some(ASSIST), "");
        // Back after more than 6 s, even as a DCP: an ordinary replug.
        p.input.leased = true;
        p.expect_assist(1151.0, Some(ASSIST), ""); // the last online sample
        p.plug(Proto::None);
        p.at(1152.0);
        p.input.leased = false;
        p.at(1157.0);
        assert!(p.boost.pending.is_some());
        p.plug(Proto::Dcp);
        p.at(1158.0);
        assert!(p.boost.pending.is_none());
        assert_eq!(p.boost.take_trip_event(), None);
        p.plug(Proto::Qc3b);
        p.at(1160.0);
        p.expect_assist(1180.0, Some(ASSIST), "");
    }

    #[test]
    fn a_returning_adapter_trips_once_it_identifies() {
        // Back as unknown, then a DCP while QC3 B detection runs: a trip for
        // QC3 B, ten minutes from the return.
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.expect_assist(1020.0, Some(ASSIST), "");
        p.input.leased = true;
        p.expect_assist(1021.0, Some(ASSIST), ""); // the last online sample
        p.plug(Proto::None);
        p.at(1022.0);
        p.input.leased = false;
        p.plug(Proto::Unknown);
        p.at(1023.0);
        assert_eq!(p.boost.take_trip_event(), None);
        p.plug(Proto::Dcp);
        p.at(1025.0);
        assert_eq!(p.boost.take_trip_event().as_deref(), Some("QC3 B 类：上次提升时充电器断开，10 分钟内不再提升"));
        assert!(p.boost.pending.is_none());
        p.plug(Proto::Qc3b);
        p.expect_assist(1045.0, None, "10 分钟内不再提升");
        p.expect_assist(1622.0, None, "10 分钟内不再提升");
        p.expect_assist(1623.0, Some(ASSIST), "");
        // Still unidentified 15 s after the return: a trip as well (more than
        // 30 minutes after the first, so ten minutes again).
        p.input.leased = true;
        p.expect_assist(3000.0, Some(ASSIST), ""); // the last online sample
        p.plug(Proto::None);
        p.at(3001.0);
        p.input.leased = false;
        p.plug(Proto::Unknown);
        p.at(3002.0);
        p.at(3016.0);
        assert_eq!(p.boost.take_trip_event(), None);
        p.at(3017.0);
        assert_eq!(p.boost.take_trip_event().as_deref(), Some("QC3 B 类：上次提升时充电器断开，10 分钟内不再提升"));
        assert!(p.boost.pending.is_none());
        p.plug(Proto::Qc3b);
        p.expect_assist(3037.0, None, "10 分钟内不再提升");
        p.expect_assist(3601.0, None, "10 分钟内不再提升");
        p.expect_assist(3602.0, Some(ASSIST), "");
        // Back but gone again before identifying: the next return decides.
        p.input.leased = true;
        p.expect_assist(3700.0, Some(ASSIST), ""); // the last online sample
        p.plug(Proto::None);
        p.at(3701.0);
        p.input.leased = false;
        p.plug(Proto::Unknown);
        p.at(3703.0);
        p.plug(Proto::None);
        p.at(3704.0);
        assert!(p.boost.pending.is_some());
        p.plug(Proto::Sdp);
        p.at(3706.0);
        assert!(p.boost.pending.is_none());
        assert_eq!(p.boost.take_trip_event(), None);
    }

    #[test]
    fn a_pending_trip_needs_a_lease_or_a_recent_step_and_lapses_after_six_seconds() {
        let mut p = Plug::new(Proto::Qc3b);
        p.at(1000.0);
        p.expect_assist(1020.0, Some(ASSIST), "");
        // 11 s after the last step, no lease: nothing pending.
        p.input.boosted_at = Some(1020.0);
        p.expect_assist(1030.0, Some(ASSIST), "");
        p.plug(Proto::None);
        p.at(1031.0);
        assert!(p.boost.pending.is_none());
        p.plug(Proto::Qc3b);
        p.at(1032.0);
        assert_eq!(p.boost.take_trip_event(), None);
        p.expect_assist(1052.0, Some(ASSIST), "");
        // A step 3 s before going offline: pending, dropped once the charger
        // has been away for more than 6 s.
        p.input.boosted_at = Some(1050.0);
        p.plug(Proto::None);
        p.at(1053.0);
        p.at(1058.0);
        assert!(p.boost.pending.is_some());
        p.at(1059.0);
        assert!(p.boost.pending.is_none());
        p.plug(Proto::Qc3b);
        p.at(1060.0);
        assert_eq!(p.boost.take_trip_event(), None);
        p.expect_assist(1080.0, Some(ASSIST), "");
        // A step within 10 s and back within 6 s: a trip, which blocks the
        // Buck lease too.
        p.input.boosted_at = Some(1081.0);
        p.expect_assist(1082.0, Some(ASSIST), ""); // the last online sample
        p.plug(Proto::None);
        p.at(1084.0);
        p.plug(Proto::Qc3b);
        let plan = p.expect_assist(1086.0, None, "上次提升时充电器断开，10 分钟内不再提升");
        assert!(matches!(&plan.lease, Decision::Off(text) if text.contains("10 分钟内不再提升")), "{plan:?}");
        assert_eq!(p.boost.take_trip_event().as_deref(), Some("QC3 B 类：上次提升时充电器断开，10 分钟内不再提升"));
        p.expect_assist(1685.0, None, "10 分钟内不再提升");
        p.expect_assist(1686.0, Some(ASSIST), "");
        // More than 30 minutes after the last trip: a fresh 10-minute block.
        p.input.leased = true;
        p.expect_assist(2900.0, Some(ASSIST), "");
        p.plug(Proto::None);
        p.at(2901.0);
        p.plug(Proto::Qc3b);
        p.at(2903.0);
        assert_eq!(p.boost.take_trip_event().as_deref(), Some("QC3 B 类：上次提升时充电器断开，10 分钟内不再提升"));
    }
}
