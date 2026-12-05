// SPDX-License-Identifier: GPL-2.0-only
// KPM lease client. Every call is `ksud kpm ...`; for control commands ksud
// prints the module's return value (kpm/ouc-control.h). If oucd stops
// renewing, the KPM drops back to stock when the lease expires.
use std::io;

use serde_json::{json, Value};

use crate::boost::{Decision, Lease};
use crate::status::Kpm;
use crate::sys::{invalid, Sys, KPM_FILE, KSUD};

const LEASE_MS: u32 = 8000;
const LEASE_S: f64 = 8.0;
const RENEW_S: f64 = 4.0;
const LIST_S: f64 = 30.0;
const LOAD_RETRY_S: f64 = 60.0;
const STATUS_S: f64 = 5.0;
const STATUS_IDLE_S: f64 = 30.0;
const ST_SIG_OK: u32 = 1 << 0;
const ST_HOOKED: u32 = 1 << 1;
const ST_LEASE: u32 = 1 << 2;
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

    fn applied(self) -> u32 {
        self.0 >> ST_APPLY_SHIFT
    }
}

pub fn status(sys: &impl Sys) -> io::Result<Word> {
    let text = control(sys, "status")?;
    text.parse::<u32>().map(Word).map_err(|_| invalid(format!("KPM 状态字无法解析：{text}")))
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
            "lease": word.lease(), "applied": word.applied()
        }))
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
}

impl Client {
    // `wanted`: boost is on outside stock mode, so the KPM should be loaded.
    pub fn tick(&mut self, sys: &impl Sys, decision: &Decision, wanted: bool, now: f64) {
        if wanted && !self.wanted {
            self.next_list = now;
            self.next_load = now;
        }
        self.wanted = wanted;
        if self.loaded != Some(true) && now >= self.next_list && (wanted || self.loaded.is_none()) {
            self.loaded = Some(loaded(sys).unwrap_or(false));
            self.next_list = now + LIST_S;
            self.next_status = now;
            self.word = None;
        }
        if wanted && self.loaded == Some(false) && now >= self.next_load {
            self.next_load = now + LOAD_RETRY_S;
            self.refused = false;
            self.load_failed = load(sys).is_err();
            if !self.load_failed {
                self.loaded = Some(true);
            }
        }
        match decision {
            Decision::Lease(lease) if self.loaded == Some(true) => self.renew(sys, *lease, now),
            _ => self.release(sys, now),
        }
        if self.loaded == Some(true) && now >= self.next_status {
            self.poll(sys, now);
        }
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
            // still loaded before the next attempt.
            let _ = send(sys, "off");
            self.lease = None;
            self.off_sent = true;
            self.refused = true;
            self.retry_at = now + RENEW_S;
            self.loaded = None;
            self.next_list = now;
        }
    }

    // Sends "off" once after a lease, and once at startup to clear a lease a
    // previous instance may have left.
    fn release(&mut self, sys: &impl Sys, now: f64) {
        if self.loaded == Some(true) && (self.lease.is_some() || !self.off_sent) {
            // If this fails the KPM still drops the lease when it expires.
            let _ = send(sys, "off");
            self.off_sent = true;
            self.next_status = now;
        }
        self.lease = None;
    }

    fn poll(&mut self, sys: &impl Sys, now: f64) {
        match status(sys) {
            Ok(word) => self.word = Some(word),
            Err(_) => {
                // Unloaded behind our back, or ksud failed: list again.
                self.word = None;
                self.loaded = None;
                self.next_list = now;
            }
        }
        self.next_status = now + if self.lease.is_some() { STATUS_S } else { STATUS_IDLE_S };
    }

    fn active(&self, now: f64) -> Option<Lease> {
        self.lease.filter(|(_, sent)| now - sent < LEASE_S).map(|(lease, _)| lease)
    }

    pub fn leased(&self, now: f64) -> bool {
        self.active(now).is_some()
    }

    pub fn report(&self, decision: &Decision, enabled: bool, now: f64) -> Kpm {
        let lease = self.active(now);
        let loaded = self.loaded == Some(true);
        let word = self.word.filter(|_| loaded);
        let missing = if self.refused {
            "KPM 未接受续租，按原厂策略"
        } else if self.load_failed {
            "KPM 加载失败，按原厂策略"
        } else {
            "KPM 未加载，按原厂策略"
        };
        let reason = match decision {
            Decision::Off(reason) => reason.clone(),
            Decision::Lease(_) if lease.is_none() => missing.into(),
            Decision::Lease(_) if word.is_some_and(|w| !w.sig_ok()) => "KPM 签名校验未通过，提升不生效".into(),
            Decision::Lease(_) if word.is_some_and(|w| !w.hooked()) => "KPM 未挂钩，提升不生效".into(),
            Decision::Lease(lease) => lease.reason(),
        };
        Kpm {
            loaded, sig_ok: word.is_some_and(Word::sig_ok), hooked: word.is_some_and(Word::hooked), enabled,
            lease: lease.is_some(), values: lease.map(|lease| lease.values), reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boost::{Values, PD, QC3};
    use crate::sys::FakeSys;

    const FULL: Values = Values { pd_in: 2000, pd_chg: 3600, qc2_in: 1600, qc2_chg: 3600, qc3_in: 2000 };
    const LEASE: Lease = Lease { mask: PD, values: FULL };
    const LEASE_LINE: &str = "kpm control ouc lease 8000 1 2000 3600 1600 3600 2000";

    fn calls(sys: &FakeSys) -> Vec<String> {
        let prefix = format!("{KSUD} ");
        sys.commands.borrow_mut().drain(..).map(|line| line.trim_start_matches(&prefix).to_owned()).collect()
    }

    fn reply(sys: &FakeSys, line: &str, output: Option<&str>) {
        sys.reply(&format!("{KSUD} {line}"), output);
    }

    fn off(reason: &str) -> Decision {
        Decision::Off(reason.into())
    }

    #[test]
    fn lease_command_matches_the_kpm_format() {
        assert_eq!(format!("kpm control ouc {}", lease_command(&LEASE)), LEASE_LINE);
        let small = Lease { mask: QC3, values: Values { pd_in: 500, pd_chg: 500, qc2_in: 500, qc2_chg: 500, qc3_in: 1800 } };
        assert_eq!(lease_command(&small), "lease 8000 4 500 500 500 500 1800");
    }

    #[test]
    fn decodes_the_status_word() {
        let sys = FakeSys::default();
        reply(&sys, "kpm control ouc status", Some(format!("{}\n", (5 << 8) | 7).as_str()));
        let word = status(&sys).unwrap();
        assert!(word.sig_ok() && word.hooked() && word.lease());
        assert_eq!(word.applied(), 5);
        reply(&sys, "kpm control ouc status", Some("2"));
        let word = status(&sys).unwrap();
        assert!(!word.sig_ok() && word.hooked() && !word.lease());
        for bad in [Some("-22"), Some(""), Some("ok"), None] {
            reply(&sys, "kpm control ouc status", bad);
            assert!(status(&sys).is_err(), "{bad:?}");
        }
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
    }

    #[test]
    fn loads_leases_renews_every_four_seconds_and_turns_off_once() {
        let sys = FakeSys::default();
        reply(&sys, "kpm control ouc status", Some("7"));
        let mut kpm = Client::default();
        let lease = Decision::Lease(LEASE);
        kpm.tick(&sys, &off("等待充电器类型稳定（30 秒）"), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm", "kpm control ouc off",
            "kpm control ouc status"]);
        kpm.tick(&sys, &lease, true, 1.0);
        assert_eq!(calls(&sys), [LEASE_LINE, "kpm control ouc status"]);
        let report = kpm.report(&lease, true, 1.0);
        assert!(report.loaded && report.sig_ok && report.hooked && report.enabled && report.lease);
        assert_eq!((report.values, report.reason.as_str()), (Some(FULL), "已提升 PD 固定档：输入 2000 mA，充电 3600 mA"));
        assert!(kpm.leased(8.9) && !kpm.leased(9.0));
        for now in [2.0, 3.0, 4.0] {
            kpm.tick(&sys, &lease, true, now);
        }
        assert!(calls(&sys).is_empty());
        kpm.tick(&sys, &lease, true, 5.0);
        assert_eq!(calls(&sys), [LEASE_LINE]);
        // New values go out at once.
        let lower = Lease { values: Values { pd_in: 1500, ..FULL }, ..LEASE };
        kpm.tick(&sys, &Decision::Lease(lower), true, 6.0);
        assert_eq!(calls(&sys), ["kpm control ouc lease 8000 1 1500 3600 1600 3600 2000", "kpm control ouc status"]);
        for now in [7.0, 8.0] {
            kpm.tick(&sys, &off("未连接有线充电器"), true, now);
        }
        assert_eq!(calls(&sys), ["kpm control ouc off", "kpm control ouc status"]);
        let report = kpm.report(&off("未连接有线充电器"), true, 8.0);
        assert!(report.loaded && !report.lease && report.values.is_none());
        assert_eq!(report.reason, "未连接有线充电器");
        // Idle status polls are slow.
        for now in 9..38 {
            kpm.tick(&sys, &off("未连接有线充电器"), true, f64::from(now));
        }
        assert_eq!(calls(&sys), ["kpm control ouc status"]);
    }

    #[test]
    fn a_loaded_kpm_gets_off_at_startup_without_reloading() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc\n"));
        reply(&sys, "kpm control ouc status", Some("3"));
        let mut kpm = Client::default();
        kpm.tick(&sys, &off("协议提升未开启"), false, 0.0);
        kpm.tick(&sys, &off("协议提升未开启"), false, 1.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm control ouc off", "kpm control ouc status"]);
        let report = kpm.report(&off("协议提升未开启"), false, 1.0);
        assert!(report.loaded && report.sig_ok && report.hooked && !report.enabled && !report.lease);
    }

    #[test]
    fn refused_lease_and_failed_load_back_off() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, "kpm control ouc status", Some("3"));
        reply(&sys, LEASE_LINE, Some("-22"));
        let mut kpm = Client::default();
        let lease = Decision::Lease(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", LEASE_LINE, "kpm control ouc off"]);
        let report = kpm.report(&lease, true, 0.0);
        assert!(!report.lease);
        assert_eq!(report.reason, "KPM 未接受续租，按原厂策略");
        kpm.tick(&sys, &lease, true, 1.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm control ouc status"]);
        kpm.tick(&sys, &lease, true, 3.0);
        assert!(calls(&sys).is_empty());
        reply(&sys, LEASE_LINE, Some("0"));
        kpm.tick(&sys, &lease, true, 4.0);
        assert_eq!(calls(&sys), [LEASE_LINE, "kpm control ouc status"]);
        assert!(kpm.report(&lease, true, 4.0).lease);

        // Unloaded behind our back: the status poll fails, list, reload fails.
        reply(&sys, "kpm control ouc status", None);
        reply(&sys, "kpm list", Some(""));
        reply(&sys, "kpm load /data/adb/modules/ouc/ouc.kpm", None);
        kpm.tick(&sys, &lease, true, 9.0);
        assert_eq!(calls(&sys), [LEASE_LINE, "kpm control ouc status"]);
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
    }

    #[test]
    fn signature_mismatch_shows_in_the_reason() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, "kpm control ouc status", Some("2"));
        let mut kpm = Client::default();
        let lease = Decision::Lease(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        let report = kpm.report(&lease, true, 0.0);
        assert!(report.lease && !report.sig_ok && report.hooked);
        assert_eq!(report.reason, "KPM 签名校验未通过，提升不生效");
    }
}
