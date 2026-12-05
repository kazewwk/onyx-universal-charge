// SPDX-License-Identifier: GPL-2.0-only
// KPM lease client. Every call is `ksud kpm ...`; for control commands ksud
// prints the module's return value (kpm/ouc-control.h). If oucd stops
// renewing, the KPM drops back to stock when the lease expires. Two leases
// run independently: `lease` (Buck defaults) and, since KPM v2, `qc3b` (QC3
// class B assist, docs/13 §2.3). `off` clears both.
use std::io;

use serde_json::{json, Value};

use crate::boost::{Assist, Decision, Lease, Plan, Qc3b, QC3B_PMAX_MW};
use crate::status::{Kpm, Qc3bStatus};
use crate::sys::{invalid, Sys, KPM_FILE, KSUD};

const LEASE_MS: u32 = 8000;
const LEASE_S: f64 = 8.0;
const RENEW_S: f64 = 4.0;
const LIST_S: f64 = 30.0;
const LOAD_RETRY_S: f64 = 60.0;
const STATUS_S: f64 = 5.0;
const STATUS_IDLE_S: f64 = 30.0;
// A qc3b command that failed other than with -EINVAL is retried after this.
const QC3B_RETRY_S: f64 = 60.0;
// ksud prints -EINVAL as this; the v0.1 patch answers it to every qc3b command.
const EINVAL: &str = "-22";
const UNSUPPORTED: &str = "补丁不支持 QC3 B 升压";
const ST_SIG_OK: u32 = 1 << 0;
const ST_HOOKED: u32 = 1 << 1;
const ST_LEASE: u32 = 1 << 2;
const ST_QC3B_LEASE: u32 = 1 << 6;
const ST_QC3B_ACTIVE: u32 = 1 << 7;
const ST_APPLY_SHIFT: u32 = 8;

fn ksud(sys: &impl Sys, args: &[&str]) -> io::Result<String> {
    let argv: Vec<&str> = ["kpm"].into_iter().chain(args.iter().copied()).collect();
    sys.command(KSUD, &argv)
}

pub fn loaded(sys: &impl Sys) -> io::Result<bool> {
    Ok(ksud(sys, &["list"])?.lines().any(|name| name.trim() == "ouc"))
}

fn load(sys: &impl Sys) -> io::Result<()> {
    ksud(sys, &["load", KPM_FILE]).map(|_| ())
}

fn control(sys: &impl Sys, command: &str) -> io::Result<String> {
    Ok(ksud(sys, &["control", "ouc", command])?.trim().to_owned())
}

fn send(sys: &impl Sys, command: &str) -> io::Result<()> {
    match control(sys, command)?.as_str() {
        "" | "0" => Ok(()),
        other => Err(invalid(format!("KPM 拒绝命令（{other}）"))),
    }
}

pub fn lease_command(lease: &Lease) -> String {
    let v = lease.values;
    format!("lease {LEASE_MS} {} {} {} {} {} {}", lease.mask, v.pd_in, v.pd_chg, v.qc2_in, v.qc2_chg, v.qc3_in)
}

pub fn qc3b_command(qc3b: &Qc3b) -> String {
    format!("qc3b {LEASE_MS} {} {} {QC3B_PMAX_MW}", qc3b.vmax_mv, qc3b.ibus_ma)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Word(u32);

impl Word {
    fn sig_ok(self) -> bool {
        self.0 & ST_SIG_OK != 0
    }

    fn hooked(self) -> bool {
        self.0 & ST_HOOKED != 0
    }

    fn lease(self) -> bool {
        self.0 & ST_LEASE != 0
    }

    fn qc3b_lease(self) -> bool {
        self.0 & ST_QC3B_LEASE != 0
    }

    // VBUS is above the base the assist started from.
    fn qc3b_active(self) -> bool {
        self.0 & ST_QC3B_ACTIVE != 0
    }

    fn applied(self) -> u32 {
        self.0 >> ST_APPLY_SHIFT
    }
}

pub fn status(sys: &impl Sys) -> io::Result<Word> {
    let text = control(sys, "status")?;
    text.parse::<u32>().map(Word).map_err(|_| invalid(format!("KPM 状态字无法解析：{text}")))
}

// `qc3b-info`: bits 0-7 (cur − base) / 20 mV, 8-15 the last VBUS / 50 mV,
// 16-23 the last IBUS / 25 mA, 24-29 the reason code of the last decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Info(u32);

impl Info {
    fn delta_mv(self) -> u32 {
        (self.0 & 0xff) * 20
    }

    fn vbus_mv(self) -> u32 {
        ((self.0 >> 8) & 0xff) * 50
    }

    fn ibus_ma(self) -> u32 {
        ((self.0 >> 16) & 0xff) * 25
    }

    fn code(self) -> u32 {
        (self.0 >> 24) & 0x3f
    }
}

// Reason codes from kpm/ouc-control.h.
pub fn reason_text(code: u32) -> String {
    match code {
        0 => "暂无数据",
        1 => "未租约",
        2 => "非 B 类或非平台 QC",
        3 => "签名不符，不调压",
        4 => "电荷泵未在调节",
        5 => "原厂本轮已调压",
        6 => "调压间隔未到",
        7 => "读数失败",
        8 => "升压中",
        9 => "电流或功率到上限，降压",
        10 => "电池电压或电流到上限，降压",
        11 => "已到上限，保持",
        12 => "退回基准电压",
        other => return format!("未知原因（{other}）"),
    }
    .into()
}

// Ok(None): the KPM rejects the command (-EINVAL), as the v0.1 patch does.
pub fn qc3b_info(sys: &impl Sys) -> io::Result<Option<Info>> {
    let text = control(sys, "qc3b-info")?;
    if text == EINVAL {
        return Ok(None);
    }
    text.parse::<u32>().map(|word| Some(Info(word)))
        .map_err(|_| invalid(format!("KPM qc3b-info 无法解析：{text}")))
}

// For exit and restore. Without a loaded KPM, or without KPM support in
// ksud, there is no lease to drop.
pub fn off(sys: &impl Sys) -> io::Result<()> {
    if loaded(sys).unwrap_or(false) { send(sys, "off") } else { Ok(()) }
}

pub fn describe(sys: &impl Sys) -> Value {
    let error = |err: io::Error| json!({"error": err.to_string()});
    json!({
        "list": ksud(sys, &["list"]).map_or_else(error, |names| json!(names.trim())),
        "status": status(sys).map_or_else(error, |word| json!({
            "word": word.0, "sig_ok": word.sig_ok(), "hooked": word.hooked(),
            "lease": word.lease(), "applied": word.applied(),
            "qc3b_lease": word.qc3b_lease(), "qc3b_active": word.qc3b_active()
        })),
        "qc3b_info": qc3b_info(sys).map_or_else(error, |info| match info {
            Some(info) => json!({
                "word": info.0, "delta_mv": info.delta_mv(), "vbus_mv": info.vbus_mv(),
                "ibus_ma": info.ibus_ma(), "code": info.code(), "reason": reason_text(info.code())
            }),
            None => json!({"error": UNSUPPORTED}),
        })
    })
}

#[derive(Default)]
pub struct Client {
    wanted: bool,
    loaded: Option<bool>,
    next_list: f64,
    next_load: f64,
    load_failed: bool,
    word: Option<Word>,
    next_status: f64,
    // Accepted lease and when it was sent.
    lease: Option<(Lease, f64)>,
    retry_at: f64,
    refused: bool,
    off_sent: bool,
    // The same for the QC3 class B assist lease.
    qc3b: Option<(Qc3b, f64)>,
    qc3b_retry_at: f64,
    qc3b_refused: bool,
    // The loaded KPM answered -EINVAL (v0.1 patch): no qc3b command or query
    // goes out again until a KPM is listed or loaded anew.
    qc3b_unsupported: bool,
    info: Option<Info>,
}

impl Client {
    // `wanted`: boost is on outside stock mode, so the KPM should be loaded.
    pub fn tick(&mut self, sys: &impl Sys, plan: &Plan, wanted: bool, now: f64) {
        if wanted && !self.wanted {
            self.next_list = now;
            self.next_load = now;
        }
        self.wanted = wanted;
        if self.loaded != Some(true) && now >= self.next_list && (wanted || self.loaded.is_none()) {
            self.loaded = Some(loaded(sys).unwrap_or(false));
            self.next_list = now + LIST_S;
            self.next_status = now;
            self.forget();
        }
        if wanted && self.loaded == Some(false) && now >= self.next_load {
            self.next_load = now + LOAD_RETRY_S;
            self.refused = false;
            self.load_failed = load(sys).is_err();
            if !self.load_failed {
                self.loaded = Some(true);
                self.forget();
            }
        }
        match &plan.lease {
            Decision::Lease(lease) if self.loaded == Some(true) => self.renew(sys, *lease, now),
            _ => self.release(sys, now),
        }
        match &plan.qc3b {
            Assist::On(qc3b) if self.loaded == Some(true) && !self.qc3b_unsupported => {
                self.renew_qc3b(sys, *qc3b, now);
            }
            _ => self.release_qc3b(sys, now),
        }
        if self.loaded == Some(true) && now >= self.next_status {
            self.poll(sys, now);
        }
    }

    // A KPM listed or loaded anew may be another build.
    fn forget(&mut self) {
        self.word = None;
        self.info = None;
        self.qc3b_unsupported = false;
        self.qc3b_refused = false;
        self.qc3b_retry_at = 0.0;
    }

    fn renew(&mut self, sys: &impl Sys, lease: Lease, now: f64) {
        let due = match self.lease {
            Some((old, sent)) => old != lease || now - sent >= RENEW_S,
            None => now >= self.retry_at,
        };
        if !due {
            return;
        }
        if send(sys, &lease_command(&lease)).is_ok() {
            if self.lease.is_none() {
                self.next_status = now;
            }
            self.lease = Some((lease, now));
            self.refused = false;
            self.off_sent = false;
        } else {
            // Drop to stock now rather than at expiry, then check the KPM is
            // still loaded before the next attempt. `off` clears both leases.
            let _ = send(sys, "off");
            self.lease = None;
            self.qc3b = None;
            self.off_sent = true;
            self.refused = true;
            self.retry_at = now + RENEW_S;
            self.loaded = None;
            self.next_list = now;
        }
    }

    // Sends "off" once after a lease, and once at startup to clear a lease a
    // previous instance may have left (either kind: `off` clears both).
    fn release(&mut self, sys: &impl Sys, now: f64) {
        if self.loaded == Some(true) && (self.lease.is_some() || !self.off_sent) {
            // If this fails the KPM still drops the lease when it expires.
            let _ = send(sys, "off");
            self.off_sent = true;
            self.qc3b = None;
            self.next_status = now;
        }
        self.lease = None;
    }

    fn renew_qc3b(&mut self, sys: &impl Sys, qc3b: Qc3b, now: f64) {
        let due = match self.qc3b {
            Some((old, sent)) => old != qc3b || now - sent >= RENEW_S,
            None => now >= self.qc3b_retry_at,
        };
        if !due {
            return;
        }
        let reply = control(sys, &qc3b_command(&qc3b));
        if reply.as_ref().is_ok_and(|text| matches!(text.as_str(), "" | "0")) {
            if self.qc3b.is_none() {
                self.next_status = now;
            }
            self.qc3b = Some((qc3b, now));
            self.qc3b_refused = false;
            return;
        }
        // An older patch (-EINVAL) stays unsupported until a KPM is listed or
        // loaded anew; anything else is retried after a minute. The Buck lease
        // carries on either way.
        if self.qc3b.take().is_some() {
            let _ = send(sys, "qc3b off");
        }
        self.qc3b_refused = true;
        self.qc3b_unsupported = reply.is_ok_and(|text| text == EINVAL);
        self.qc3b_retry_at = now + QC3B_RETRY_S;
    }

    // Sends "qc3b off" once when the assist lease ends; the KPM then steps
    // VBUS back to its base.
    fn release_qc3b(&mut self, sys: &impl Sys, now: f64) {
        if self.qc3b.take().is_some() && self.loaded == Some(true) && !self.qc3b_unsupported {
            // If this fails the KPM still drops the lease when it expires.
            let _ = send(sys, "qc3b off");
            self.next_status = now;
        }
    }

    fn poll(&mut self, sys: &impl Sys, now: f64) {
        match status(sys) {
            Ok(word) => {
                self.word = Some(word);
                if !self.qc3b_unsupported {
                    match qc3b_info(sys) {
                        Ok(Some(info)) => self.info = Some(info),
                        Ok(None) => {
                            self.qc3b_unsupported = true;
                            self.info = None;
                        }
                        Err(_) => self.info = None,
                    }
                }
            }
            Err(_) => {
                // Unloaded behind our back, or ksud failed: list again.
                self.word = None;
                self.info = None;
                self.loaded = None;
                self.next_list = now;
            }
        }
        // Fast while a lease is held or the KPM is still stepping VBUS back.
        let busy = self.lease.is_some() || self.qc3b.is_some() || self.word.is_some_and(Word::qc3b_active);
        self.next_status = now + if busy { STATUS_S } else { STATUS_IDLE_S };
    }

    fn active(&self, now: f64) -> Option<Lease> {
        self.lease.filter(|(_, sent)| now - sent < LEASE_S).map(|(lease, _)| lease)
    }

    fn assisting(&self, now: f64) -> bool {
        self.qc3b.is_some_and(|(_, sent)| now - sent < LEASE_S)
    }

    // Either lease is in force (counts VBUS collapses).
    pub fn leased(&self, now: f64) -> bool {
        self.active(now).is_some() || self.assisting(now)
    }

    pub fn report(&self, plan: &Plan, enabled: bool, now: f64) -> Kpm {
        let lease = self.active(now);
        let loaded = self.loaded == Some(true);
        let word = self.word.filter(|_| loaded);
        let absent = if self.load_failed { "KPM 加载失败，按原厂策略" } else { "KPM 未加载，按原厂策略" };
        let missing = if self.refused { "KPM 未接受续租，按原厂策略" } else { absent };
        let reason = match &plan.lease {
            Decision::Off(reason) => reason.clone(),
            Decision::Lease(_) if lease.is_none() => missing.into(),
            Decision::Lease(_) if word.is_some_and(|w| !w.sig_ok()) => "KPM 签名校验未通过，提升不生效".into(),
            Decision::Lease(_) if word.is_some_and(|w| !w.hooked()) => "KPM 未挂钩，提升不生效".into(),
            Decision::Lease(lease) => lease.reason(),
        };
        Kpm {
            loaded, sig_ok: word.is_some_and(Word::sig_ok), hooked: word.is_some_and(Word::hooked), enabled,
            lease: lease.is_some(), values: lease.map(|lease| lease.values), reason,
            qc3b: self.qc3b_report(&plan.qc3b, word, absent),
        }
    }

    fn qc3b_report(&self, assist: &Assist, word: Option<Word>, absent: &str) -> Qc3bStatus {
        // Code 0: the KPM has decided nothing yet, so the numbers mean nothing.
        let info = self.info.filter(|info| word.is_some() && info.code() != 0);
        let reason = match assist {
            Assist::Off(reason) => reason.clone(),
            Assist::On(_) if self.loaded != Some(true) => absent.into(),
            Assist::On(_) if self.qc3b_unsupported || self.qc3b_refused => UNSUPPORTED.into(),
            Assist::On(_) => info.map_or_else(|| "等待 KPM 数据".into(), |info| reason_text(info.code())),
        };
        Qc3bStatus {
            lease: word.is_some_and(Word::qc3b_lease), active: word.is_some_and(Word::qc3b_active),
            delta_mv: info.map(Info::delta_mv), vbus_mv: info.map(Info::vbus_mv), ibus_ma: info.map(Info::ibus_ma),
            reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boost::{Values, PD, QC3};
    use crate::sys::FakeSys;

    const FULL: Values = Values { pd_in: 3000, pd_chg: 4000, qc2_in: 1800, qc2_chg: 4000, qc3_in: 2000 };
    const LEASE: Lease = Lease { mask: PD, values: FULL };
    const LEASE_LINE: &str = "kpm control ouc lease 8000 1 3000 4000 1800 4000 2000";
    const ASSIST: Qc3b = Qc3b { vmax_mv: 9000, ibus_ma: 2300 };
    const QC3B_LINE: &str = "kpm control ouc qc3b 8000 9000 2300 20000";
    const STATUS: &str = "kpm control ouc status";
    const INFO: &str = "kpm control ouc qc3b-info";

    fn calls(sys: &FakeSys) -> Vec<String> {
        let prefix = format!("{KSUD} ");
        sys.commands.borrow_mut().drain(..).map(|line| line.trim_start_matches(&prefix).to_owned()).collect()
    }

    fn reply(sys: &FakeSys, line: &str, output: Option<&str>) {
        sys.reply(&format!("{KSUD} {line}"), output);
    }

    fn off(reason: &str) -> Plan {
        Plan { lease: Decision::Off(reason.into()), qc3b: Assist::Off(reason.into()) }
    }

    fn buck(lease: Lease) -> Plan {
        Plan { lease: Decision::Lease(lease), qc3b: Assist::Off("当前充电器不是 QC3 B 类".into()) }
    }

    fn assist(qc3b: Qc3b) -> Plan {
        Plan { lease: Decision::Off("QC3 B 类走电荷泵，由 QC3 B 类升压处理".into()), qc3b: Assist::On(qc3b) }
    }

    fn info_word(code: u32, ibus: u32, vbus: u32, delta: u32) -> String {
        ((code << 24) | (ibus << 16) | (vbus << 8) | delta).to_string()
    }

    #[test]
    fn commands_match_the_kpm_format_and_the_allowlist() {
        assert_eq!(format!("kpm control ouc {}", lease_command(&LEASE)), LEASE_LINE);
        let small = Lease { mask: QC3, values: Values { pd_in: 500, pd_chg: 500, qc2_in: 500, qc2_chg: 500, qc3_in: 1800 } };
        assert_eq!(lease_command(&small), "lease 8000 4 500 500 500 500 1800");
        assert_eq!(format!("kpm control ouc {}", qc3b_command(&ASSIST)), QC3B_LINE);
        let low = Qc3b { vmax_mv: 8500, ibus_ma: 1000 };
        assert_eq!(qc3b_command(&low), "qc3b 8000 8500 1000 20000");
        // The config extremes pass the command allowlist.
        let sys = FakeSys::default();
        let high = Qc3b { vmax_mv: 9500, ibus_ma: 2500 };
        let all = Lease { mask: 7, ..LEASE };
        for command in [lease_command(&LEASE), lease_command(&all), lease_command(&small), qc3b_command(&low), qc3b_command(&high)] {
            assert!(control(&sys, &command).is_ok(), "{command}");
        }
        for command in ["qc3b off", "qc3b-info"] {
            assert!(control(&sys, command).is_ok(), "{command}");
        }
    }

    #[test]
    fn decodes_the_status_word() {
        let sys = FakeSys::default();
        reply(&sys, STATUS, Some(format!("{}\n", (5 << 8) | 7).as_str()));
        let word = status(&sys).unwrap();
        assert!(word.sig_ok() && word.hooked() && word.lease() && !word.qc3b_lease() && !word.qc3b_active());
        assert_eq!(word.applied(), 5);
        reply(&sys, STATUS, Some("2"));
        let word = status(&sys).unwrap();
        assert!(!word.sig_ok() && word.hooked() && !word.lease());
        reply(&sys, STATUS, Some(format!("{}", (9 << 8) | 0xc3).as_str()));
        let word = status(&sys).unwrap();
        assert!(word.sig_ok() && word.hooked() && !word.lease() && word.qc3b_lease() && word.qc3b_active());
        assert_eq!(word.applied(), 9);
        for bad in [Some("-22"), Some(""), Some("ok"), None] {
            reply(&sys, STATUS, bad);
            assert!(status(&sys).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn decodes_qc3b_info_and_reason_codes() {
        let sys = FakeSys::default();
        reply(&sys, INFO, Some(&format!("{}\n", info_word(8, 92, 170, 30))));
        let info = qc3b_info(&sys).unwrap().unwrap();
        assert_eq!((info.delta_mv(), info.vbus_mv(), info.ibus_ma(), info.code()), (600, 8500, 2300, 8));
        // Saturated fields; bits 30-31 are not part of the code.
        reply(&sys, INFO, Some(&u32::MAX.to_string()));
        let info = qc3b_info(&sys).unwrap().unwrap();
        assert_eq!((info.delta_mv(), info.vbus_mv(), info.ibus_ma(), info.code()), (5100, 12750, 6375, 63));
        reply(&sys, INFO, Some("-22"));
        assert_eq!(qc3b_info(&sys).unwrap(), None);
        for bad in [Some("-2"), Some(""), Some("x"), Some("4294967296"), None] {
            reply(&sys, INFO, bad);
            assert!(qc3b_info(&sys).is_err(), "{bad:?}");
        }
        let texts: Vec<_> = (0..=13).map(reason_text).collect();
        assert_eq!(texts, [
            "暂无数据", "未租约", "非 B 类或非平台 QC", "签名不符，不调压", "电荷泵未在调节", "原厂本轮已调压",
            "调压间隔未到", "读数失败", "升压中", "电流或功率到上限，降压", "电池电压或电流到上限，降压",
            "已到上限，保持", "退回基准电压", "未知原因（13）",
        ]);
    }

    #[test]
    fn off_only_when_the_kpm_is_listed() {
        let sys = FakeSys::default();
        off_and_check(&sys, &["kpm list"]);
        reply(&sys, "kpm list", Some("other\nouc\n"));
        off_and_check(&sys, &["kpm list", "kpm control ouc off"]);
        reply(&sys, "kpm list", None); // ksud without KPM support
        off_and_check(&sys, &["kpm list"]);
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, "kpm control ouc off", Some("-108"));
        assert!(super::off(&sys).is_err());
    }

    fn off_and_check(sys: &FakeSys, want: &[&str]) {
        super::off(sys).unwrap();
        assert_eq!(calls(sys), want);
    }

    #[test]
    fn disabled_boost_lists_once_and_never_loads() {
        let sys = FakeSys::default();
        let mut kpm = Client::default();
        for now in 0..100 {
            kpm.tick(&sys, &off("协议提升未开启"), false, f64::from(now));
        }
        assert_eq!(calls(&sys), ["kpm list"]);
        let report = kpm.report(&off("协议提升未开启"), false, 100.0);
        assert!(!report.loaded && !report.lease && report.values.is_none());
        assert_eq!(report.reason, "协议提升未开启");
        assert_eq!(report.qc3b, Qc3bStatus { reason: "协议提升未开启".into(), ..Qc3bStatus::default() });
    }

    #[test]
    fn loads_leases_renews_every_four_seconds_and_turns_off_once() {
        let sys = FakeSys::default();
        reply(&sys, STATUS, Some("7"));
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &off("等待充电器类型稳定（30 秒）"), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm", "kpm control ouc off",
            STATUS, INFO]);
        kpm.tick(&sys, &lease, true, 1.0);
        assert_eq!(calls(&sys), [LEASE_LINE, STATUS, INFO]);
        let report = kpm.report(&lease, true, 1.0);
        assert!(report.loaded && report.sig_ok && report.hooked && report.enabled && report.lease);
        assert_eq!((report.values, report.reason.as_str()), (Some(FULL), "已提升 PD 固定档：输入 3000 mA，充电 4000 mA"));
        assert!(!report.qc3b.lease && !report.qc3b.active && report.qc3b.vbus_mv.is_none());
        assert!(kpm.leased(8.9) && !kpm.leased(9.0));
        for now in [2.0, 3.0, 4.0] {
            kpm.tick(&sys, &lease, true, now);
        }
        assert!(calls(&sys).is_empty());
        kpm.tick(&sys, &lease, true, 5.0);
        assert_eq!(calls(&sys), [LEASE_LINE]);
        // New values go out at once.
        let lower = Lease { values: Values { pd_in: 1500, ..FULL }, ..LEASE };
        kpm.tick(&sys, &buck(lower), true, 6.0);
        assert_eq!(calls(&sys), ["kpm control ouc lease 8000 1 1500 4000 1800 4000 2000", STATUS, INFO]);
        for now in [7.0, 8.0] {
            kpm.tick(&sys, &off("未连接有线充电器"), true, now);
        }
        assert_eq!(calls(&sys), ["kpm control ouc off", STATUS, INFO]);
        let report = kpm.report(&off("未连接有线充电器"), true, 8.0);
        assert!(report.loaded && !report.lease && report.values.is_none());
        assert_eq!(report.reason, "未连接有线充电器");
        // Idle status polls are slow.
        for now in 9..38 {
            kpm.tick(&sys, &off("未连接有线充电器"), true, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, INFO]);
    }

    #[test]
    fn a_loaded_kpm_gets_off_at_startup_without_reloading() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc\n"));
        reply(&sys, STATUS, Some("3"));
        let mut kpm = Client::default();
        kpm.tick(&sys, &off("协议提升未开启"), false, 0.0);
        kpm.tick(&sys, &off("协议提升未开启"), false, 1.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm control ouc off", STATUS, INFO]);
        let report = kpm.report(&off("协议提升未开启"), false, 1.0);
        assert!(report.loaded && report.sig_ok && report.hooked && !report.enabled && !report.lease);
    }

    #[test]
    fn refused_lease_and_failed_load_back_off() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, LEASE_LINE, Some("-22"));
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", LEASE_LINE, "kpm control ouc off"]);
        let report = kpm.report(&lease, true, 0.0);
        assert!(!report.lease);
        assert_eq!(report.reason, "KPM 未接受续租，按原厂策略");
        kpm.tick(&sys, &lease, true, 1.0);
        assert_eq!(calls(&sys), ["kpm list", STATUS, INFO]);
        kpm.tick(&sys, &lease, true, 3.0);
        assert!(calls(&sys).is_empty());
        reply(&sys, LEASE_LINE, Some("0"));
        kpm.tick(&sys, &lease, true, 4.0);
        assert_eq!(calls(&sys), [LEASE_LINE, STATUS, INFO]);
        assert!(kpm.report(&lease, true, 4.0).lease);

        // Unloaded behind our back: the status poll fails, list, reload fails.
        reply(&sys, STATUS, None);
        reply(&sys, "kpm list", Some(""));
        reply(&sys, "kpm load /data/adb/modules/ouc/ouc.kpm", None);
        kpm.tick(&sys, &lease, true, 9.0);
        assert_eq!(calls(&sys), [LEASE_LINE, STATUS]);
        kpm.tick(&sys, &lease, true, 10.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm"]);
        let report = kpm.report(&lease, true, 10.0);
        assert!(!report.loaded && !report.lease && !report.sig_ok);
        assert_eq!(report.reason, "KPM 加载失败，按原厂策略");
        for now in 11..70 {
            kpm.tick(&sys, &lease, true, f64::from(now));
        }
        assert_eq!(calls(&sys), ["kpm list"]); // listed again at 40 s, load waits for 70 s
        kpm.tick(&sys, &lease, true, 70.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm"]);
        assert_eq!(kpm.report(&assist(ASSIST), true, 70.0).qc3b.reason, "KPM 加载失败，按原厂策略");
    }

    #[test]
    fn signature_mismatch_shows_in_the_reason() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("2"));
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        let report = kpm.report(&lease, true, 0.0);
        assert!(report.lease && !report.sig_ok && report.hooked);
        assert_eq!(report.reason, "KPM 签名校验未通过，提升不生效");
    }

    #[test]
    fn qc3b_lease_renews_every_four_seconds_and_turns_off_once() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc\n"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some(&info_word(4, 0, 0, 0)));
        let mut kpm = Client::default();
        kpm.tick(&sys, &off("等待充电器类型稳定（20 秒）"), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm control ouc off", STATUS, INFO]);

        let plan = assist(ASSIST);
        reply(&sys, STATUS, Some(&(3 | 64 | 128).to_string()));
        reply(&sys, INFO, Some(&info_word(8, 92, 170, 30)));
        kpm.tick(&sys, &plan, true, 1.0);
        assert_eq!(calls(&sys), [QC3B_LINE, STATUS, INFO]);
        let report = kpm.report(&plan, true, 1.0);
        assert!(report.loaded && !report.lease && report.values.is_none());
        assert_eq!(report.reason, "QC3 B 类走电荷泵，由 QC3 B 类升压处理");
        assert_eq!(report.qc3b, Qc3bStatus {
            lease: true, active: true, delta_mv: Some(600), vbus_mv: Some(8500), ibus_ma: Some(2300),
            reason: "升压中".into(),
        });
        // The assist lease counts for the VBUS collapse detector.
        assert!(kpm.leased(8.9) && !kpm.leased(9.0));
        for now in [2.0, 3.0, 4.0] {
            kpm.tick(&sys, &plan, true, now);
        }
        assert!(calls(&sys).is_empty());
        kpm.tick(&sys, &plan, true, 5.0);
        assert_eq!(calls(&sys), [QC3B_LINE]);
        kpm.tick(&sys, &plan, true, 6.0);
        assert_eq!(calls(&sys), [STATUS, INFO]);
        // New settings go out at once.
        kpm.tick(&sys, &assist(Qc3b { vmax_mv: 9500, ibus_ma: 2500 }), true, 7.0);
        assert_eq!(calls(&sys), ["kpm control ouc qc3b 8000 9500 2500 20000"]);

        // Leaving eligibility: one "qc3b off" (not "off"), then fast polls
        // while the KPM steps VBUS back to its base.
        reply(&sys, STATUS, Some(&(3 | 128).to_string()));
        reply(&sys, INFO, Some(&info_word(12, 0, 172, 10)));
        let gone = off("未连接有线充电器");
        kpm.tick(&sys, &gone, true, 8.0);
        assert_eq!(calls(&sys), ["kpm control ouc qc3b off", STATUS, INFO]);
        let report = kpm.report(&gone, true, 8.0);
        assert_eq!(report.qc3b, Qc3bStatus {
            lease: false, active: true, delta_mv: Some(200), vbus_mv: Some(8600), ibus_ma: Some(0),
            reason: "未连接有线充电器".into(),
        });
        assert!(!kpm.leased(8.0));
        kpm.tick(&sys, &gone, true, 12.0);
        assert!(calls(&sys).is_empty());
        reply(&sys, STATUS, Some("3"));
        kpm.tick(&sys, &gone, true, 13.0);
        assert_eq!(calls(&sys), [STATUS, INFO]);
        // Back at base: idle polls.
        for now in 14..44 {
            kpm.tick(&sys, &gone, true, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, INFO]);
    }

    #[test]
    fn old_kpm_rejects_qc3b_once_and_keeps_the_buck_lease() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, QC3B_LINE, Some("-22"));
        reply(&sys, INFO, Some("-22"));
        let mut kpm = Client::default();
        let plan = assist(ASSIST);
        kpm.tick(&sys, &plan, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm control ouc off", QC3B_LINE, STATUS]);
        let report = kpm.report(&plan, true, 0.0);
        assert_eq!(report.qc3b, Qc3bStatus { reason: "补丁不支持 QC3 B 升压".into(), ..Qc3bStatus::default() });
        assert!(!kpm.leased(0.0));
        // No retries, no "qc3b off", no qc3b-info: only the idle status polls.
        for now in 1..100 {
            kpm.tick(&sys, &plan, true, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, STATUS, STATUS]);
        // The Buck lease is unaffected.
        let pd = buck(LEASE);
        kpm.tick(&sys, &pd, true, 100.0);
        assert_eq!(calls(&sys), [LEASE_LINE, STATUS]);
        let report = kpm.report(&pd, true, 100.0);
        assert!(report.lease);
        assert_eq!(report.qc3b.reason, "当前充电器不是 QC3 B 类");
    }

    #[test]
    fn old_kpm_found_by_the_info_query_until_a_kpm_is_listed_again() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some("-22"));
        let mut kpm = Client::default();
        kpm.tick(&sys, &off("等待充电器类型稳定（20 秒）"), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm control ouc off", STATUS, INFO]);
        let plan = assist(ASSIST);
        kpm.tick(&sys, &plan, true, 20.0);
        assert!(calls(&sys).is_empty());
        assert_eq!(kpm.report(&plan, true, 20.0).qc3b.reason, "补丁不支持 QC3 B 升压");
        // The status poll fails (unloaded), the next list finds a KPM again:
        // it may be a newer build.
        reply(&sys, STATUS, None);
        kpm.tick(&sys, &plan, true, 30.0);
        assert_eq!(calls(&sys), [STATUS]);
        reply(&sys, STATUS, Some("67"));
        reply(&sys, INFO, Some(&info_word(1, 0, 0, 0)));
        kpm.tick(&sys, &plan, true, 31.0);
        assert_eq!(calls(&sys), ["kpm list", QC3B_LINE, STATUS, INFO]);
        let report = kpm.report(&plan, true, 31.0);
        assert!(report.qc3b.lease && !report.qc3b.active && kpm.leased(31.0));
        assert_eq!((report.qc3b.reason.as_str(), report.qc3b.vbus_mv), ("未租约", Some(0)));
    }

    #[test]
    fn failed_qc3b_command_retries_after_a_minute() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some(&info_word(0, 0, 0, 0)));
        reply(&sys, QC3B_LINE, None);
        let mut kpm = Client::default();
        let plan = assist(ASSIST);
        kpm.tick(&sys, &plan, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm control ouc off", QC3B_LINE, STATUS, INFO]);
        let report = kpm.report(&plan, true, 0.0);
        assert_eq!((report.qc3b.reason.as_str(), report.qc3b.vbus_mv), ("补丁不支持 QC3 B 升压", None));
        assert!(!kpm.leased(0.0));
        for now in 1..60 {
            kpm.tick(&sys, &plan, true, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, INFO]);
        reply(&sys, QC3B_LINE, Some("0"));
        kpm.tick(&sys, &plan, true, 60.0);
        assert_eq!(calls(&sys), [QC3B_LINE, STATUS, INFO]);
        assert_eq!(kpm.report(&plan, true, 60.0).qc3b.reason, "等待 KPM 数据");
        assert!(kpm.leased(60.0));
    }
}
