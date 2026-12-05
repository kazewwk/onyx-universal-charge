// SPDX-License-Identifier: GPL-2.0-only
// Protocol boost eligibility (docs/12 §3.2), ported from the v0.1 shell
// policy (ouc_decide). The KPM lease raises the Buck per-type defaults for
// plain PD, QC2 and QC3 class A; the thermal votes still only lower them.
use serde::Serialize;

use crate::charger::{Charger, Proto};
use crate::config::{self, Config, Mode};
use crate::controller::State;

// Xiaomi chargers read as plain PD until verification finishes.
const PD_STABLE_S: f64 = 30.0;
const QC_STABLE_S: f64 = 20.0;
// A 9 V source sagging this low is collapsing (MCA's own non-compliant QC
// check uses 7.2 V). Four low samples within the window end boosting for
// this plug-in; one sample per v0.1 sampling period counts.
const COLLAPSE_MV: i64 = 7600;
const COLLAPSE_COUNT: usize = 4;
const COLLAPSE_WINDOW_S: f64 = 60.0;
const COLLAPSE_SPACING_S: f64 = 2.0;
// Below 15 ℃ the stock driver stays (DT ffc_temp_low); boosting resumes once
// the battery has held 17 ℃ for 30 s.
const COLD_C: f64 = 15.0;
const COLD_CLEAR_C: f64 = 17.0;
const WARM_DELAY_S: f64 = 30.0;

pub const PD: u32 = 1;
pub const QC2: u32 = 2;
pub const QC3: u32 = 4;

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
}

impl Lease {
    pub fn reason(&self) -> String {
        let v = self.values;
        match self.mask {
            PD => format!("已提升 PD 固定档：输入 {} mA，充电 {} mA", v.pd_in, v.pd_chg),
            QC2 => format!("已提升 QC2：输入 {} mA，充电 {} mA", v.qc2_in, v.qc2_chg),
            _ => format!("已提升 QC3 A 类：输入 {} mA", v.qc3_in),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Lease(Lease),
    Off(String),
}

pub struct Input {
    pub disabled: bool,
    pub charger: Charger,
    pub batt_c: Option<f64>,
    pub state: State,
    // A lease was in force during this sample (counts VBUS collapses).
    pub leased: bool,
}

// Per plug-in state; unplugging resets all of it.
#[derive(Default)]
pub struct Boost {
    proto: Option<Proto>,
    since: f64,
    xiaomi: bool,
    collapses: Vec<f64>,
    cooldown: bool,
    cold: bool,
    warm_since: Option<f64>,
}

fn remaining(seconds: f64) -> u32 {
    seconds.ceil().max(1.0) as u32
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
    pub fn decide(&mut self, input: &Input, cfg: &Config, now: f64) -> Decision {
        self.track(input, now);
        match self.eligible(input, cfg, now) {
            Ok(lease) => Decision::Lease(lease),
            Err(reason) => Decision::Off(reason),
        }
    }

    fn track(&mut self, input: &Input, now: f64) {
        let charger = &input.charger;
        if !charger.online {
            *self = Self::default();
            return;
        }
        if self.proto != Some(charger.proto) {
            self.proto = Some(charger.proto);
            self.since = now;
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
        let low = charger.vbus_mv.is_some_and(|mv| mv < COLLAPSE_MV);
        let spaced = self.collapses.last().map_or(true, |last| now - last >= COLLAPSE_SPACING_S);
        if !self.cooldown && input.leased && low && spaced {
            self.collapses.retain(|at| now - at < COLLAPSE_WINDOW_S);
            self.collapses.push(now);
            if self.collapses.len() >= COLLAPSE_COUNT {
                self.cooldown = true;
                self.collapses.clear();
            }
        }
    }

    fn eligible(&self, input: &Input, cfg: &Config, now: f64) -> Result<Lease, String> {
        let charger = &input.charger;
        if input.disabled {
            return Err("模块已停用".into());
        }
        if cfg.mode == Mode::Stock {
            return Err("原厂模式".into());
        }
        if !cfg.boost.enabled {
            return Err("协议提升未开启".into());
        }
        if !charger.online {
            return Err("未连接有线充电器".into());
        }
        if self.cooldown {
            return Err("60 秒内 VBUS 低于 7.6 V 达 4 次，本次插入不再提升".into());
        }
        if matches!(charger.proto, Proto::Pps | Proto::Mipps) {
            return Err("PPS / 小米快充：原厂策略，OUC 不介入".into());
        }
        if self.xiaomi {
            return Err("检测到小米充电器：原厂策略，OUC 不介入".into());
        }
        let (mask, enabled, need) = match charger.proto {
            Proto::Pd => (PD, cfg.boost.pd, PD_STABLE_S),
            Proto::Qc2 => (QC2, cfg.boost.qc2, QC_STABLE_S),
            Proto::Qc3a => (QC3, cfg.boost.qc3, QC_STABLE_S),
            other => return Err(format!("{}：原厂策略", other.label())),
        };
        if mask == PD && !charger.auth_readable {
            return Err("PD 认证状态不可读".into());
        }
        let Some(batt) = input.batt_c else { return Err("电池温度不可读".into()) };
        if self.cold {
            return Err(match self.warm_since {
                Some(since) => format!("电池温度回升，{} 秒后提升", remaining(WARM_DELAY_S - (now - since))),
                None => format!("电池 {batt:.1} ℃ 偏低：原厂策略"),
            });
        }
        if charger.vbus_mv.is_none() {
            return Err("VBUS 不可读".into());
        }
        if !enabled {
            return Err("该协议的优化已关闭".into());
        }
        if let Some(reason) = held_by(input.state) {
            return Err(reason.into());
        }
        let stable = now - self.since;
        if stable < need {
            return Err(format!("等待充电器类型稳定（{} 秒）", remaining(need - stable)));
        }
        Ok(Lease { mask, values: Values::from(&cfg.boost) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    disabled: false, charger: Charger::default(), batt_c: Some(30.0),
                    state: State::Regulating, leased: false,
                },
                cfg: Config::default().set(&["boost.enabled=1"]).unwrap(),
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
            if !c.online {
                c.xiaomi = false;
            }
        }

        fn at(&mut self, now: f64) -> Decision {
            self.boost.decide(&self.input, &self.cfg, now)
        }

        fn expect(&mut self, now: f64, mask: u32, reason: &str) -> Decision {
            let decision = self.at(now);
            match &decision {
                Decision::Lease(lease) => assert_eq!(lease.mask, mask, "t={now} {decision:?}"),
                Decision::Off(text) => {
                    assert_eq!(mask, 0, "t={now} {decision:?}");
                    assert!(text.contains(reason), "t={now}: {text} lacks {reason}");
                }
            }
            decision
        }
    }

    fn lease(decision: Decision) -> Lease {
        match decision {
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
        assert_eq!(full.values, Values { pd_in: 2000, pd_chg: 3600, qc2_in: 1600, qc2_chg: 3600, qc3_in: 2000 });
        assert_eq!(full.reason(), "已提升 PD 固定档：输入 2000 mA，充电 3600 mA");
        p.cfg = p.cfg.set(&["boost.pd_in_ma=1500", "boost.pd_chg_ma=9999", "boost.qc3_in_ma=100"]).unwrap();
        let capped = lease(p.expect(1031.0, PD, ""));
        assert_eq!((capped.values.pd_in, capped.values.pd_chg, capped.values.qc3_in), (1500, 3600, 500));
        // No SOC cutoff: the KPM leaves constant voltage and termination alone.
    }

    #[test]
    fn qc_types_wait_twenty_seconds_and_class_b_stays_stock() {
        let mut p = Plug::new(Proto::Qc3a);
        p.expect(1000.0, 0, "等待");
        p.expect(1020.0, QC3, "");
        p.cfg = p.cfg.set(&["boost.qc3=0"]).unwrap();
        p.expect(1021.0, 0, "该协议的优化已关闭");
        p.plug(Proto::Qc3b);
        p.expect(1022.0, 0, "QC3 B 类：原厂策略");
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
        p.expect(1028.0, 0, "不再提升");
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
}
