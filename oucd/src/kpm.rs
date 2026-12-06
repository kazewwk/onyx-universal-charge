// SPDX-License-Identifier: GPL-2.0-only
// KPM lease client. Every call is `ksud kpm ...`; for control commands ksud
// prints the module's return value (kpm/ouc-control.h). If oucd stops
// renewing, the KPM drops back to stock when the lease expires. Two leases
// run independently: `lease` (Buck defaults) and, since KPM v2, `qc3b` (QC3
// class B assist, docs/13 §2.3). `off` clears both.
use std::io;

use serde_json::{json, Value};

use crate::boost::{Assist, Decision, Lease, Plan, Qc3b, Values, QC3B_PMAX_MW};
use crate::status::{Kpm, Qc3bStatus};
use crate::sys::{invalid, Sys, KPM_FILE, KSUD};

const LEASE_MS: u32 = 8000;
const LEASE_S: f64 = 8.0;
const RENEW_S: f64 = 4.0;
const LIST_S: f64 = 30.0;
const LOAD_RETRY_S: f64 = 60.0;
const STATUS_S: f64 = 5.0;
const STATUS_IDLE_S: f64 = 30.0;
// A qc3b command that failed other than for missing support (a ksud timeout,
// say) is retried after these delays, the last one repeating.
const QC3B_BACKOFF_S: [f64; 4] = [4.0, 8.0, 16.0, 30.0];
// ksud prints -EINVAL and -ENOENT as these: no such command (the v0.1
// patch) or no hook behind it.
const EINVAL: &str = "-22";
const ENOENT: &str = "-2";
const UNSUPPORTED: &str = "补丁不支持 QC3 B 升压";
const KSUD_FAILED: &str = "ksud 调用失败";
// `version` answers 200 for KPM 0.2.0; older builds have no such command.
const KPM_V2: u32 = 200;
// KPM 0.2.4 adds the QC3 B safe exit: after an up step on this plug-in it
// moves stock off the charge pump when the raise cannot be held. A raise
// cannot be undone otherwise (docs/13 §5.4), so an older or unknown version
// gets no qc3b lease; the Buck lease keeps the KPM_V2 threshold.
const KPM_SAFE_EXIT: u32 = 204;
const QC3B_OUTDATED: &str = "内核补丁版本过旧（需 0.2.4 以上），QC3 B 升压不可用";
// qc3b-info reason code of the safe exit (KPM 0.2.4): stock left the pump
// and stays on the Buck until unplug.
const QC3B_EXIT_CODE: u32 = 22;
// What an older KPM accepts (its caps; the v0.3 config limits).
const OLD_CAPS: Values = Values { pd_in: 2000, pd_chg: 3600, qc2_in: 1600, qc2_chg: 3600, qc3_in: 2000 };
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

// The KPM has no such command, or no hook behind it.
fn unsupported(reply: &str) -> bool {
    matches!(reply, EINVAL | ENOENT)
}

pub fn lease_command(lease: &Lease) -> String {
    let v = lease.values;
    format!("lease {LEASE_MS} {} {} {} {} {} {}", lease.mask, v.pd_in, v.pd_chg, v.qc2_in, v.qc2_chg, v.qc3_in)
}

pub fn qc3b_command(qc3b: &Qc3b) -> String {
    format!("qc3b {LEASE_MS} {} {} {QC3B_PMAX_MW}", qc3b.vmax_mv, qc3b.ibus_ma)
}

fn capped(lease: Lease) -> Lease {
    let (v, cap) = (lease.values, OLD_CAPS);
    Lease {
        values: Values {
            pd_in: v.pd_in.min(cap.pd_in), pd_chg: v.pd_chg.min(cap.pd_chg), qc2_in: v.qc2_in.min(cap.qc2_in),
            qc2_chg: v.qc2_chg.min(cap.qc2_chg), qc3_in: v.qc3_in.min(cap.qc3_in),
        },
        ..lease
    }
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
        // KPM 0.2.0 and older; 0.2.1 reports which limit holds (14-19).
        11 => "已到上限，保持",
        12 => "退回基准电压",
        13 => "VBUS 与记录不符",
        14 => "电压记录已到上限",
        15 => "充电器电流已到上限",
        16 => "功率已到上限",
        17 => "电池电流已到上限",
        18 => "电池电压接近满充",
        19 => "充电器不跟随升压，本次插入不再升",
        20 => "电压记录偏高，已按实测校正",
        21 => "降压请求无响应，本次插入停止辅助",
        // KPM 0.2.4 safe exit: stock left the charge pump until unplug.
        22 => "已退出电荷泵，交给普通充电（本次插入不再升压）",
        // KPM 0.2.4: SOC at or above 85 %, no up step.
        23 => "电量已到 85 %，不再升压",
        other => return format!("未知原因（{other}）"),
    }
    .into()
}

// Ok(None): no QC3 B support (-EINVAL / -ENOENT), as in the v0.1 patch.
pub fn qc3b_info(sys: &impl Sys) -> io::Result<Option<Info>> {
    let text = control(sys, "qc3b-info")?;
    if unsupported(&text) {
        return Ok(None);
    }
    text.parse::<u32>().map(|word| Some(Info(word)))
        .map_err(|_| invalid(format!("KPM qc3b-info 无法解析：{text}")))
}

// Ok(None): no `version` command, as before KPM 0.2.0.
pub fn version(sys: &impl Sys) -> io::Result<Option<u32>> {
    let text = control(sys, "version")?;
    if unsupported(&text) {
        return Ok(None);
    }
    text.parse::<u32>().map(Some).map_err(|_| invalid(format!("KPM 版本无法解析：{text}")))
}

// For exit and restore. `known`: what the caller last saw, used when the list
// fails. A KPM known to be loaded must take `off`; when it is unknown, `off`
// goes out anyway and may fail (no KPM, no KPM support in ksud).
pub fn off(sys: &impl Sys, known: Option<bool>) -> io::Result<()> {
    match loaded(sys).ok().or(known) {
        Some(false) => Ok(()),
        Some(true) => send(sys, "off"),
        None => {
            let _ = send(sys, "off");
            Ok(())
        }
    }
}

pub fn describe(sys: &impl Sys) -> Value {
    let error = |err: io::Error| json!({"error": err.to_string()});
    json!({
        // Only this module's line: the list names every loaded KPM.
        "list": ksud(sys, &["list"]).map_or_else(error, |names| {
            json!(names.lines().map(str::trim).find(|name| *name == "ouc"))
        }),
        "version": version(sys).map_or_else(error, |version| match version {
            Some(version) => json!(version),
            None => json!({"error": "KPM 没有 version 命令（0.2.0 之前）"}),
        }),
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
    // None: unknown, until a list succeeds, and again once a call suggests
    // the KPM is gone. A failed list keeps what was known.
    loaded: Option<bool>,
    listed: bool,
    // A status poll failed: list again (on the poll cadence) to see whether
    // the KPM is still there, keeping the last known state meanwhile.
    relist: bool,
    list_failed: bool,
    next_list: f64,
    next_load: f64,
    load_failed: bool,
    // From the last status poll; None when it failed.
    word: Option<Word>,
    next_status: f64,
    // The `version` reply, asked once per KPM listed or loaded: Some(None)
    // without the command, None until a query got an answer.
    version: Option<Option<u32>>,
    next_version: f64,
    // Accepted lease and when it was sent.
    lease: Option<(Lease, f64)>,
    retry_at: f64,
    refused: bool,
    off_sent: bool,
    // The same for the QC3 class B assist lease.
    qc3b: Option<(Qc3b, f64)>,
    qc3b_retry_at: f64,
    qc3b_failures: usize,
    // The loaded KPM answered -EINVAL / -ENOENT: no qc3b command or query
    // goes out again until a KPM is listed or loaded anew.
    qc3b_unsupported: bool,
    info: Option<Info>,
    // When `info` was polled.
    info_at: f64,
    // When a lease last started or the assist last stepped VBUS.
    boosted_at: Option<f64>,
}

impl Client {
    // `wanted`: boost is on outside stock mode, so the KPM should be loaded.
    pub fn tick(&mut self, sys: &impl Sys, plan: &Plan, wanted: bool, now: f64) {
        if wanted && !self.wanted {
            self.next_list = now;
            self.next_load = now;
            self.next_status = now;
        }
        self.wanted = wanted;
        // Once at startup, to clear a lease a previous instance left; then
        // only while boost is wanted, or to check after a failed poll.
        // Every load attempt follows a list in the same tick.
        let list = self.loaded != Some(true) && (wanted || !self.listed);
        let load_due = wanted && self.loaded == Some(false) && now >= self.next_load;
        if (list || self.relist) && (now >= self.next_list || load_due) {
            self.listed = true;
            self.next_list = now + LIST_S;
            match loaded(sys) {
                Ok(found) => {
                    self.list_failed = false;
                    self.load_failed &= !found;
                    self.loaded = Some(found);
                    // After a failed poll the next one keeps its cadence.
                    if !self.relist {
                        self.next_status = now;
                    }
                    self.relist = false;
                    self.forget();
                }
                Err(_) => self.list_failed = true,
            }
        }
        if wanted && self.loaded == Some(false) && now >= self.next_load {
            self.next_load = now + LOAD_RETRY_S;
            self.refused = false;
            self.load_failed = load(sys).is_err();
            if self.load_failed {
                // A timed-out load may still have loaded the KPM: list on
                // the next tick, and load again only once a list succeeds
                // without `ouc`.
                self.loaded = None;
                self.next_list = now;
            } else {
                self.loaded = Some(true);
                self.forget();
            }
        }
        if self.loaded == Some(true) && self.version.is_none() && now >= self.next_version {
            self.next_version = now + STATUS_S;
            self.version = version(sys).ok();
        }
        let outdated = self.outdated();
        match &plan.lease {
            Decision::Lease(lease) if self.loaded == Some(true) => {
                self.renew(sys, if outdated { capped(*lease) } else { *lease }, now);
            }
            _ => self.release(sys, now),
        }
        match &plan.qc3b {
            Assist::On(qc3b) if self.loaded == Some(true) && !self.qc3b_unsupported && self.safe_exit() => {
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
        self.version = None;
        self.next_version = 0.0;
        self.qc3b_unsupported = false;
        self.qc3b_failures = 0;
        self.qc3b_retry_at = 0.0;
    }

    // Loaded, and its version is missing, older than 0.2.0 or not known yet.
    fn outdated(&self) -> bool {
        self.loaded == Some(true) && !self.version.flatten().is_some_and(|version| version >= KPM_V2)
    }

    // The loaded KPM is known to have the QC3 B safe exit.
    fn safe_exit(&self) -> bool {
        self.version.flatten().is_some_and(|version| version >= KPM_SAFE_EXIT)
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
                self.boosted_at = Some(now);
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
                self.boosted_at = Some(now);
            }
            self.qc3b = Some((qc3b, now));
            self.qc3b_failures = 0;
            return;
        }
        // Missing support holds until a KPM is listed or loaded anew; any
        // other failure, a ksud timeout included, is retried with a growing
        // delay. The Buck lease carries on either way.
        if self.qc3b.take().is_some() {
            let _ = send(sys, "qc3b off");
        }
        if reply.as_deref().is_ok_and(unsupported) {
            self.qc3b_unsupported = true;
        } else {
            self.qc3b_retry_at = now + QC3B_BACKOFF_S[self.qc3b_failures.min(QC3B_BACKOFF_S.len() - 1)];
            self.qc3b_failures += 1;
        }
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
                if !self.qc3b_unsupported && !self.outdated() {
                    match qc3b_info(sys) {
                        Ok(Some(info)) => {
                            // A new delta: the KPM stepped VBUS.
                            if self.info.is_some_and(|old| old.delta_mv() != info.delta_mv()) {
                                self.boosted_at = Some(now);
                            }
                            self.info = Some(info);
                            self.info_at = now;
                        }
                        Ok(None) => {
                            self.qc3b_unsupported = true;
                            self.info = None;
                        }
                        Err(_) => self.info = None,
                    }
                }
            }
            Err(_) => {
                // Unloaded behind our back, or ksud failed: no status word
                // this cycle (sig_ok / hooked null); list again.
                self.word = None;
                self.info = None;
                self.relist = true;
                self.next_list = now;
            }
        }
        // Fast while a lease is held or the KPM is still stepping VBUS back.
        // With boost off, polls stop once the KPM is idle; turning boost on
        // polls again at once.
        let busy = self.lease.is_some() || self.qc3b.is_some() || self.word.is_some_and(Word::qc3b_active);
        self.next_status = match (busy, self.wanted) {
            (true, _) => now + STATUS_S,
            (false, true) => now + STATUS_IDLE_S,
            (false, false) => f64::INFINITY,
        };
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

    // For the adapter-trip memory (boost::Input::boosted_at).
    pub fn boosted_at(&self) -> Option<f64> {
        self.boosted_at
    }

    // For the `off` at exit.
    pub fn known_loaded(&self) -> Option<bool> {
        self.loaded
    }

    // When the latest qc3b-info poll reported the safe exit, for the
    // per-plug-in latch (boost::Input::qc3b_exit_at).
    pub fn qc3b_exit_at(&self) -> Option<f64> {
        let exited = self.loaded == Some(true) && self.safe_exit()
            && self.info.is_some_and(|info| info.code() == QC3B_EXIT_CODE);
        exited.then_some(self.info_at)
    }

    // For the charge session log: the mask of the Buck lease in force, and
    // the reason code of the latest qc3b-info poll (0 included).
    pub fn lease_mask(&self, now: f64) -> Option<u32> {
        self.active(now).map(|lease| lease.mask)
    }

    pub fn qc3b_code(&self) -> Option<u32> {
        self.info.filter(|_| self.loaded == Some(true) && self.word.is_some()).map(Info::code)
    }

    pub fn report(&self, plan: &Plan, enabled: bool, now: f64) -> Kpm {
        let lease = self.active(now);
        let loaded = self.loaded == Some(true);
        let word = self.word.filter(|_| loaded);
        let outdated = self.outdated();
        let absent = if self.load_failed {
            "KPM 加载失败，按原厂策略"
        } else if self.list_failed {
            "ksud 调用失败，按原厂策略"
        } else {
            "KPM 未加载，按原厂策略"
        };
        let missing = if self.refused { "KPM 未接受续租，按原厂策略" } else { absent };
        let reason = match (&plan.lease, lease) {
            (Decision::Off(reason), _) => reason.clone(),
            (Decision::Lease(_), None) => missing.into(),
            (Decision::Lease(_), Some(_)) if word.is_some_and(|w| !w.sig_ok()) => "KPM 签名校验未通过，提升不生效".into(),
            (Decision::Lease(_), Some(_)) if word.is_some_and(|w| !w.hooked()) => "KPM 未挂钩，提升不生效".into(),
            (Decision::Lease(_), Some(held)) if outdated => format!("{}（KPM 版本过旧，按旧上限）", held.reason()),
            (Decision::Lease(_), Some(held)) => held.reason(),
        };
        Kpm {
            loaded, sig_ok: word.map(Word::sig_ok), hooked: word.map(Word::hooked), enabled,
            lease: lease.is_some(), values: lease.map(|lease| lease.values), reason,
            version: self.version.flatten().filter(|_| loaded), outdated,
            qc3b: self.qc3b_report(&plan.qc3b, plan.exited, word, absent),
        }
    }

    fn qc3b_report(&self, assist: &Assist, exited: bool, word: Option<Word>, absent: &str) -> Qc3bStatus {
        // Code 0: the KPM has decided nothing yet, so the numbers mean nothing.
        let info = self.info.filter(|info| word.is_some() && info.code() != 0);
        let reason = match assist {
            Assist::Off(reason) => reason.clone(),
            Assist::On(_) if self.loaded != Some(true) => absent.into(),
            Assist::On(_) if !self.safe_exit() => QC3B_OUTDATED.into(),
            Assist::On(_) if self.qc3b_unsupported => UNSUPPORTED.into(),
            Assist::On(_) if self.qc3b_failures > 0 => KSUD_FAILED.into(),
            Assist::On(_) => info.map_or_else(|| "等待 KPM 数据".into(), |info| reason_text(info.code())),
        };
        Qc3bStatus {
            lease: word.is_some_and(Word::qc3b_lease), active: word.is_some_and(Word::qc3b_active),
            delta_mv: info.map(Info::delta_mv), vbus_mv: info.map(Info::vbus_mv), ibus_ma: info.map(Info::ibus_ma),
            reason, exited,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boost::{PD, QC3};
    use crate::sys::FakeSys;

    const FULL: Values = Values { pd_in: 3000, pd_chg: 4000, qc2_in: 1800, qc2_chg: 4000, qc3_in: 2000 };
    const LEASE: Lease = Lease { mask: PD, values: FULL, qc3b: false };
    const LEASE_LINE: &str = "kpm control ouc lease 8000 1 3000 4000 1800 4000 2000";
    const CAPPED_LINE: &str = "kpm control ouc lease 8000 1 2000 3600 1600 3600 2000";
    const ASSIST: Qc3b = Qc3b { vmax_mv: 9000, ibus_ma: 2300 };
    const QC3B_LINE: &str = "kpm control ouc qc3b 8000 9000 2300 22000";
    const STATUS: &str = "kpm control ouc status";
    const INFO: &str = "kpm control ouc qc3b-info";
    const VERSION_LINE: &str = "kpm control ouc version";
    const OFF: &str = "kpm control ouc off";

    fn calls(sys: &FakeSys) -> Vec<String> {
        let prefix = format!("{KSUD} ");
        sys.commands.borrow_mut().drain(..).map(|line| line.trim_start_matches(&prefix).to_owned()).collect()
    }

    fn reply(sys: &FakeSys, line: &str, output: Option<&str>) {
        sys.reply(&format!("{KSUD} {line}"), output);
    }

    // A KPM 0.2.0 build.
    fn v2(sys: &FakeSys) {
        reply(sys, VERSION_LINE, Some("200\n"));
    }

    // KPM 0.2.4: the first build with the QC3 B safe exit.
    fn safe_exit(sys: &FakeSys) {
        reply(sys, VERSION_LINE, Some("204\n"));
    }

    fn off(reason: &str) -> Plan {
        Plan { lease: Decision::Off(reason.into()), qc3b: Assist::Off(reason.into()), exited: false }
    }

    fn buck(lease: Lease) -> Plan {
        Plan { lease: Decision::Lease(lease), qc3b: Assist::Off("当前充电器不是 QC3 B 类".into()), exited: false }
    }

    fn assist(qc3b: Qc3b) -> Plan {
        Plan { lease: Decision::Off("QC3 B 类走电荷泵，由 QC3 B 类升压处理".into()), qc3b: Assist::On(qc3b), exited: false }
    }

    fn info_word(code: u32, ibus: u32, vbus: u32, delta: u32) -> String {
        ((code << 24) | (ibus << 16) | (vbus << 8) | delta).to_string()
    }

    #[test]
    fn commands_match_the_kpm_format_and_the_allowlist() {
        assert_eq!(format!("kpm control ouc {}", lease_command(&LEASE)), LEASE_LINE);
        assert_eq!(format!("kpm control ouc {}", lease_command(&capped(LEASE))), CAPPED_LINE);
        let small = Lease { mask: QC3, values: Values { pd_in: 500, pd_chg: 500, qc2_in: 500, qc2_chg: 500, qc3_in: 1800 }, qc3b: false };
        assert_eq!(lease_command(&small), "lease 8000 4 500 500 500 500 1800");
        assert_eq!(capped(small), small);
        assert_eq!(format!("kpm control ouc {}", qc3b_command(&ASSIST)), QC3B_LINE);
        let low = Qc3b { vmax_mv: 8500, ibus_ma: 1000 };
        assert_eq!(qc3b_command(&low), "qc3b 8000 8500 1000 22000");
        // The config extremes pass the command allowlist.
        let sys = FakeSys::default();
        let high = Qc3b { vmax_mv: 9500, ibus_ma: 2500 };
        let all = Lease { mask: 7, ..LEASE };
        for command in [lease_command(&LEASE), lease_command(&all), lease_command(&small), qc3b_command(&low), qc3b_command(&high)] {
            assert!(control(&sys, &command).is_ok(), "{command}");
        }
        for command in ["qc3b off", "qc3b-info", "version"] {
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
        for missing in ["-22", "-2"] {
            reply(&sys, INFO, Some(missing));
            assert_eq!(qc3b_info(&sys).unwrap(), None, "{missing}");
        }
        for bad in [Some("-1"), Some(""), Some("x"), Some("4294967296"), None] {
            reply(&sys, INFO, bad);
            assert!(qc3b_info(&sys).is_err(), "{bad:?}");
        }
        let texts: Vec<_> = (0..=24).map(reason_text).collect();
        assert_eq!(texts, [
            "暂无数据", "未租约", "非 B 类或非平台 QC", "签名不符，不调压", "电荷泵未在调节", "原厂本轮已调压",
            "调压间隔未到", "读数失败", "升压中", "电流或功率到上限，降压", "电池电压或电流到上限，降压",
            "已到上限，保持", "退回基准电压", "VBUS 与记录不符", "电压记录已到上限", "充电器电流已到上限",
            "功率已到上限", "电池电流已到上限", "电池电压接近满充", "充电器不跟随升压，本次插入不再升",
            "电压记录偏高，已按实测校正", "降压请求无响应，本次插入停止辅助",
            "已退出电荷泵，交给普通充电（本次插入不再升压）", "电量已到 85 %，不再升压", "未知原因（24）",
        ]);
    }

    #[test]
    fn decodes_the_version_reply() {
        let sys = FakeSys::default();
        reply(&sys, VERSION_LINE, Some("200\n"));
        assert_eq!(version(&sys).unwrap(), Some(200));
        for missing in ["-22", "-2"] {
            reply(&sys, VERSION_LINE, Some(missing));
            assert_eq!(version(&sys).unwrap(), None, "{missing}");
        }
        for bad in [Some(""), Some("v2"), Some("-1"), None] {
            reply(&sys, VERSION_LINE, bad);
            assert!(version(&sys).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn off_follows_the_list_or_else_the_last_known_state() {
        let sys = FakeSys::default();
        off_and_check(&sys, None, &["kpm list"]);
        reply(&sys, "kpm list", Some("other\nouc\n"));
        off_and_check(&sys, Some(false), &["kpm list", OFF]);
        // ksud fails (or lacks KPM support): the last known state decides.
        reply(&sys, "kpm list", None);
        off_and_check(&sys, Some(false), &["kpm list"]);
        off_and_check(&sys, Some(true), &["kpm list", OFF]);
        off_and_check(&sys, None, &["kpm list", OFF]);
        // Unknown: best effort, so a refused off is no error.
        reply(&sys, OFF, Some("-108"));
        off_and_check(&sys, None, &["kpm list", OFF]);
        assert!(super::off(&sys, Some(true)).is_err());
        reply(&sys, "kpm list", Some("ouc"));
        assert!(super::off(&sys, Some(false)).is_err());
    }

    fn off_and_check(sys: &FakeSys, known: Option<bool>, want: &[&str]) {
        super::off(sys, known).unwrap();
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
        assert_eq!(kpm.known_loaded(), Some(false));
        let report = kpm.report(&off("协议提升未开启"), false, 100.0);
        assert!(!report.loaded && !report.lease && report.values.is_none() && !report.outdated);
        assert!(report.sig_ok.is_none() && report.hooked.is_none() && report.version.is_none());
        assert_eq!(report.reason, "协议提升未开启");
        assert_eq!(report.qc3b, Qc3bStatus { reason: "协议提升未开启".into(), ..Qc3bStatus::default() });
    }

    #[test]
    fn a_failed_list_keeps_the_last_known_state() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", None);
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &off("协议提升未开启"), false, 0.0);
        for now in 1..100 {
            kpm.tick(&sys, &off("协议提升未开启"), false, f64::from(now));
        }
        assert_eq!(calls(&sys), ["kpm list"]);
        assert_eq!(kpm.known_loaded(), None);
        // Unknown is not "not loaded": no load attempt.
        kpm.tick(&sys, &lease, true, 100.0);
        assert_eq!(calls(&sys), ["kpm list"]);
        assert_eq!(kpm.report(&lease, true, 100.0).reason, "ksud 调用失败，按原厂策略");
        reply(&sys, "kpm list", Some(""));
        reply(&sys, "kpm load /data/adb/modules/ouc/ouc.kpm", None);
        kpm.tick(&sys, &lease, true, 130.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm"]);
        // A failed load may have timed out after loading: unknown until the
        // list on the next tick.
        assert_eq!(kpm.known_loaded(), None);
        kpm.tick(&sys, &lease, true, 131.0);
        assert_eq!(calls(&sys), ["kpm list"]);
        assert_eq!(kpm.known_loaded(), Some(false));
        reply(&sys, "kpm list", None);
        kpm.tick(&sys, &lease, true, 161.0);
        assert_eq!(calls(&sys), ["kpm list"]);
        assert_eq!(kpm.known_loaded(), Some(false));
    }

    #[test]
    fn loads_leases_renews_every_four_seconds_and_turns_off_once() {
        let sys = FakeSys::default();
        reply(&sys, STATUS, Some("7"));
        v2(&sys);
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &off("等待充电器类型稳定（30 秒）"), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm", VERSION_LINE, OFF,
            STATUS, INFO]);
        assert_eq!(kpm.boosted_at(), None);
        kpm.tick(&sys, &lease, true, 1.0);
        assert_eq!(calls(&sys), [LEASE_LINE, STATUS, INFO]);
        assert_eq!(kpm.boosted_at(), Some(1.0));
        let report = kpm.report(&lease, true, 1.0);
        assert!(report.loaded && report.enabled && report.lease && !report.outdated);
        assert_eq!((report.sig_ok, report.hooked, report.version), (Some(true), Some(true), Some(200)));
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
        assert_eq!(calls(&sys), [OFF, STATUS, INFO]);
        let report = kpm.report(&off("未连接有线充电器"), true, 8.0);
        assert!(report.loaded && !report.lease && report.values.is_none());
        assert_eq!(report.reason, "未连接有线充电器");
        // Idle status polls are slow.
        for now in 9..38 {
            kpm.tick(&sys, &off("未连接有线充电器"), true, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, INFO]);
        assert_eq!(kpm.boosted_at(), Some(1.0));
    }

    #[test]
    fn a_loaded_kpm_gets_off_at_startup_and_no_polls_while_boost_is_off() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc\n"));
        reply(&sys, STATUS, Some("3"));
        v2(&sys);
        let mut kpm = Client::default();
        kpm.tick(&sys, &off("协议提升未开启"), false, 0.0);
        kpm.tick(&sys, &off("协议提升未开启"), false, 1.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, STATUS, INFO]);
        let report = kpm.report(&off("协议提升未开启"), false, 1.0);
        assert!(report.loaded && !report.enabled && !report.lease);
        assert_eq!((report.sig_ok, report.hooked), (Some(true), Some(true)));
        for now in 2..100 {
            kpm.tick(&sys, &off("协议提升未开启"), false, f64::from(now));
        }
        assert!(calls(&sys).is_empty());
        // Turning boost on polls once at once, then on the idle cadence.
        for now in 100..131 {
            kpm.tick(&sys, &off("等待充电器类型稳定（30 秒）"), true, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, INFO, STATUS, INFO]);
        kpm.tick(&sys, &buck(LEASE), true, 131.0);
        assert_eq!(calls(&sys), [LEASE_LINE, STATUS, INFO]);
        // Turned off again: "off", one poll, then polls only while the KPM
        // is still stepping VBUS back.
        reply(&sys, STATUS, Some(&(3 | 128).to_string()));
        kpm.tick(&sys, &off("协议提升未开启"), false, 132.0);
        assert_eq!(calls(&sys), [OFF, STATUS, INFO]);
        for now in 133..138 {
            kpm.tick(&sys, &off("协议提升未开启"), false, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, INFO]);
        reply(&sys, STATUS, Some("3"));
        for now in 138..300 {
            kpm.tick(&sys, &off("协议提升未开启"), false, f64::from(now));
        }
        assert_eq!(calls(&sys), [STATUS, INFO]);
    }

    #[test]
    fn refused_lease_and_failed_load_back_off() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, LEASE_LINE, Some("-22"));
        v2(&sys);
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, LEASE_LINE, OFF]);
        let report = kpm.report(&lease, true, 0.0);
        assert!(!report.lease);
        assert_eq!(report.reason, "KPM 未接受续租，按原厂策略");
        kpm.tick(&sys, &lease, true, 1.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, STATUS, INFO]);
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
        assert!(!report.loaded && !report.lease && report.sig_ok.is_none() && report.version.is_none());
        assert_eq!(report.reason, "KPM 加载失败，按原厂策略");
        for now in 11..70 {
            kpm.tick(&sys, &lease, true, f64::from(now));
        }
        // Listed right after the failed load, then at 41 s; the load waits
        // for 70 s and lists first.
        assert_eq!(calls(&sys), ["kpm list", "kpm list"]);
        kpm.tick(&sys, &lease, true, 70.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm"]);
        assert_eq!(kpm.report(&assist(ASSIST), true, 70.0).qc3b.reason, "KPM 加载失败，按原厂策略");
    }

    #[test]
    fn a_timed_out_load_is_listed_before_any_retry() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some(""));
        // Timed out, though the KPM did load.
        reply(&sys, "kpm load /data/adb/modules/ouc/ouc.kpm", None);
        reply(&sys, STATUS, Some("3"));
        reply(&sys, LEASE_LINE, Some("0"));
        v2(&sys);
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", "kpm load /data/adb/modules/ouc/ouc.kpm"]);
        assert_eq!(kpm.known_loaded(), None);
        assert_eq!(kpm.report(&lease, true, 0.0).reason, "KPM 加载失败，按原厂策略");
        // The next tick lists; a failed list does not lead to a load either.
        reply(&sys, "kpm list", None);
        for now in 1..31 {
            kpm.tick(&sys, &lease, true, f64::from(now));
        }
        assert_eq!(calls(&sys), ["kpm list"]);
        // `ouc` is listed: no second load.
        reply(&sys, "kpm list", Some("ouc"));
        kpm.tick(&sys, &lease, true, 31.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, LEASE_LINE, STATUS, INFO]);
        let report = kpm.report(&lease, true, 31.0);
        assert!(report.loaded && report.lease);
        for now in 32..200 {
            kpm.tick(&sys, &lease, true, f64::from(now));
        }
        let later = calls(&sys);
        assert!(later.iter().all(|line| !line.starts_with("kpm list") && !line.starts_with("kpm load")), "{later:?}");
    }

    #[test]
    fn signature_mismatch_shows_in_the_reason() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("2"));
        v2(&sys);
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        let report = kpm.report(&lease, true, 0.0);
        assert!(report.lease);
        assert_eq!((report.sig_ok, report.hooked), (Some(false), Some(true)));
        assert_eq!(report.reason, "KPM 签名校验未通过，提升不生效");
    }

    #[test]
    fn outdated_kpm_gets_the_old_caps_and_no_qc3b() {
        for old in [Some("-22"), Some("150")] {
            let sys = FakeSys::default();
            reply(&sys, "kpm list", Some("ouc"));
            reply(&sys, STATUS, Some("7"));
            reply(&sys, VERSION_LINE, old);
            let mut kpm = Client::default();
            kpm.tick(&sys, &buck(LEASE), true, 0.0);
            // No qc3b-info query either.
            assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, CAPPED_LINE, STATUS], "{old:?}");
            let report = kpm.report(&buck(LEASE), true, 0.0);
            assert!(report.lease && report.outdated);
            assert_eq!(report.version, old.and_then(|text| text.parse().ok()));
            assert_eq!(report.values, Some(capped(LEASE).values));
            assert_eq!(report.reason, "已提升 PD 固定档：输入 2000 mA，充电 3600 mA（KPM 版本过旧，按旧上限）");
            let plan = assist(ASSIST);
            kpm.tick(&sys, &plan, true, 1.0);
            assert_eq!(calls(&sys), [OFF, STATUS]);
            assert_eq!(kpm.report(&plan, true, 1.0).qc3b.reason, QC3B_OUTDATED);
            assert!(!kpm.leased(1.0));
        }
    }

    #[test]
    fn a_failed_version_query_is_retried_and_the_full_lease_follows() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("7"));
        reply(&sys, VERSION_LINE, None);
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, CAPPED_LINE, STATUS]);
        let report = kpm.report(&lease, true, 0.0);
        assert!(report.outdated && report.version.is_none());
        for now in 1..5 {
            kpm.tick(&sys, &lease, true, f64::from(now));
        }
        assert_eq!(calls(&sys), [CAPPED_LINE]);
        v2(&sys);
        kpm.tick(&sys, &lease, true, 5.0);
        assert_eq!(calls(&sys), [VERSION_LINE, LEASE_LINE, STATUS, INFO]);
        let report = kpm.report(&lease, true, 5.0);
        assert!(!report.outdated && report.version == Some(200) && report.values == Some(FULL));
    }

    #[test]
    fn a_newer_kpm_is_not_outdated() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("7"));
        reply(&sys, VERSION_LINE, Some("201\n")); // 0.2.1
        let mut kpm = Client::default();
        kpm.tick(&sys, &buck(LEASE), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, LEASE_LINE, STATUS, INFO]);
        let report = kpm.report(&buck(LEASE), true, 0.0);
        assert!(!report.outdated && report.version == Some(201) && report.values == Some(FULL));
    }

    #[test]
    fn qc3b_needs_kpm_0_2_4_for_the_safe_exit() {
        let plan = assist(ASSIST);
        for old in ["200", "203"] {
            let sys = FakeSys::default();
            reply(&sys, "kpm list", Some("ouc"));
            reply(&sys, STATUS, Some("3"));
            reply(&sys, INFO, Some(&info_word(1, 0, 0, 0)));
            reply(&sys, VERSION_LINE, Some(old));
            let mut kpm = Client::default();
            kpm.tick(&sys, &plan, true, 0.0);
            // No qc3b command, ever.
            assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, STATUS, INFO], "{old}");
            let report = kpm.report(&plan, true, 0.0);
            assert_eq!((report.qc3b.reason.as_str(), report.outdated), (QC3B_OUTDATED, false), "{old}");
            assert!(!kpm.leased(0.0) && !report.qc3b.lease);
            for now in 1..20 {
                kpm.tick(&sys, &plan, true, f64::from(now));
            }
            assert!(calls(&sys).is_empty(), "{old}");
            // The Buck lease keeps the 0.2.0 threshold: full values.
            kpm.tick(&sys, &buck(LEASE), true, 20.0);
            assert_eq!(calls(&sys), [LEASE_LINE, STATUS, INFO], "{old}");
        }

        // Unknown until the version query answers.
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, VERSION_LINE, None);
        let mut kpm = Client::default();
        kpm.tick(&sys, &plan, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, STATUS]);
        assert_eq!(kpm.report(&plan, true, 0.0).qc3b.reason, QC3B_OUTDATED);
        safe_exit(&sys);
        reply(&sys, INFO, Some(&info_word(1, 0, 0, 0)));
        kpm.tick(&sys, &plan, true, 5.0);
        assert_eq!(calls(&sys), [VERSION_LINE, QC3B_LINE, STATUS, INFO]);
        let report = kpm.report(&plan, true, 5.0);
        assert_eq!((report.version, report.qc3b.reason.as_str()), (Some(204), "未租约"));
        assert!(kpm.leased(5.0));
        // The 0.2.4 safe exit as the KPM reports it.
        reply(&sys, INFO, Some(&info_word(22, 0, 0, 0)));
        kpm.tick(&sys, &plan, true, 10.0);
        assert_eq!(calls(&sys), [QC3B_LINE, STATUS, INFO]);
        assert_eq!(kpm.report(&plan, true, 10.0).qc3b.reason, "已退出电荷泵，交给普通充电（本次插入不再升压）");
    }

    #[test]
    fn the_safe_exit_is_reported_with_its_poll_time_and_the_qc3_lease_follows() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some(&info_word(9, 0, 0, 0)));
        safe_exit(&sys);
        let mut kpm = Client::default();
        let plan = assist(ASSIST);
        kpm.tick(&sys, &plan, true, 0.0);
        assert_eq!(kpm.qc3b_exit_at(), None);
        reply(&sys, INFO, Some(&info_word(22, 0, 185, 0)));
        kpm.tick(&sys, &plan, true, 5.0);
        assert_eq!(kpm.qc3b_exit_at(), Some(5.0));
        calls(&sys);
        // boost latched the exit: the QC3 Buck lease, the assist released.
        let exited = Plan {
            lease: Decision::Lease(Lease { mask: QC3, values: FULL, qc3b: true }),
            qc3b: Assist::Off("已退出电荷泵，交给普通充电（本次插入不再升压）".into()),
            exited: true,
        };
        kpm.tick(&sys, &exited, true, 6.0);
        assert_eq!(calls(&sys), [
            "kpm control ouc lease 8000 4 3000 4000 1800 4000 2000", "kpm control ouc qc3b off", STATUS, INFO,
        ]);
        let report = kpm.report(&exited, true, 6.0);
        assert!(report.lease && report.qc3b.exited && !report.qc3b.lease);
        assert_eq!(report.reason, "QC3 B 已退出电荷泵，按 QC3 普通充电提升：输入 2000 mA");
        assert_eq!(report.qc3b.reason, "已退出电荷泵，交给普通充电（本次插入不再升压）");
        assert_eq!(kpm.qc3b_exit_at(), Some(6.0));
        assert!(!kpm.report(&plan, true, 6.0).qc3b.exited);
        // A failed status poll drops the report.
        reply(&sys, STATUS, None);
        kpm.tick(&sys, &exited, true, 11.0);
        assert_eq!(kpm.qc3b_exit_at(), None);

        // Code 22 means the safe exit only from a 0.2.4 KPM.
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some(&info_word(22, 0, 0, 0)));
        reply(&sys, VERSION_LINE, Some("203"));
        let mut kpm = Client::default();
        kpm.tick(&sys, &plan, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, STATUS, INFO]);
        assert_eq!(kpm.qc3b_exit_at(), None);
    }

    #[test]
    fn qc3b_lease_renews_every_four_seconds_and_turns_off_once() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc\n"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some(&info_word(4, 0, 0, 0)));
        safe_exit(&sys);
        let mut kpm = Client::default();
        kpm.tick(&sys, &off("等待充电器类型稳定（20 秒）"), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, STATUS, INFO]);

        let plan = assist(ASSIST);
        reply(&sys, STATUS, Some(&(3 | 64 | 128).to_string()));
        reply(&sys, INFO, Some(&info_word(8, 92, 170, 30)));
        kpm.tick(&sys, &plan, true, 1.0);
        assert_eq!(calls(&sys), [QC3B_LINE, STATUS, INFO]);
        assert_eq!(kpm.boosted_at(), Some(1.0));
        let report = kpm.report(&plan, true, 1.0);
        assert!(report.loaded && !report.lease && report.values.is_none());
        assert_eq!(report.reason, "QC3 B 类走电荷泵，由 QC3 B 类升压处理");
        assert_eq!(report.qc3b, Qc3bStatus {
            lease: true, active: true, delta_mv: Some(600), vbus_mv: Some(8500), ibus_ma: Some(2300),
            reason: "升压中".into(), exited: false,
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
        assert_eq!(kpm.boosted_at(), Some(1.0)); // same delta: no step
        // New settings go out at once.
        kpm.tick(&sys, &assist(Qc3b { vmax_mv: 9500, ibus_ma: 2500 }), true, 7.0);
        assert_eq!(calls(&sys), ["kpm control ouc qc3b 8000 9500 2500 22000"]);

        // Leaving eligibility: one "qc3b off" (not "off"), then fast polls
        // while the KPM steps VBUS back to its base.
        reply(&sys, STATUS, Some(&(3 | 128).to_string()));
        reply(&sys, INFO, Some(&info_word(12, 0, 172, 10)));
        let gone = off("未连接有线充电器");
        kpm.tick(&sys, &gone, true, 8.0);
        assert_eq!(calls(&sys), ["kpm control ouc qc3b off", STATUS, INFO]);
        assert_eq!(kpm.boosted_at(), Some(8.0)); // stepped down
        let report = kpm.report(&gone, true, 8.0);
        assert_eq!(report.qc3b, Qc3bStatus {
            lease: false, active: true, delta_mv: Some(200), vbus_mv: Some(8600), ibus_ma: Some(0),
            reason: "未连接有线充电器".into(), exited: false,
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
    fn kpm_without_qc3b_support_rejects_it_once_and_keeps_the_buck_lease() {
        for missing in ["-22", "-2"] {
            let sys = FakeSys::default();
            reply(&sys, "kpm list", Some("ouc"));
            reply(&sys, STATUS, Some("3"));
            reply(&sys, QC3B_LINE, Some(missing));
            reply(&sys, INFO, Some(missing));
            safe_exit(&sys);
            let mut kpm = Client::default();
            let plan = assist(ASSIST);
            kpm.tick(&sys, &plan, true, 0.0);
            assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, QC3B_LINE, STATUS], "{missing}");
            let report = kpm.report(&plan, true, 0.0);
            assert_eq!(report.qc3b, Qc3bStatus { reason: UNSUPPORTED.into(), ..Qc3bStatus::default() });
            assert!(!kpm.leased(0.0) && !report.outdated);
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
    }

    #[test]
    fn missing_qc3b_found_by_the_info_query_until_a_kpm_is_listed_again() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some("-22"));
        safe_exit(&sys);
        let mut kpm = Client::default();
        kpm.tick(&sys, &off("等待充电器类型稳定（20 秒）"), true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, STATUS, INFO]);
        let plan = assist(ASSIST);
        kpm.tick(&sys, &plan, true, 20.0);
        assert!(calls(&sys).is_empty());
        assert_eq!(kpm.report(&plan, true, 20.0).qc3b.reason, UNSUPPORTED);
        // The status poll fails (unloaded), the next list finds a KPM again:
        // it may be a newer build.
        reply(&sys, STATUS, None);
        kpm.tick(&sys, &plan, true, 30.0);
        assert_eq!(calls(&sys), [STATUS]);
        let report = kpm.report(&plan, true, 30.0);
        // Still listed as far as oucd knows, but no status word this cycle.
        assert!(report.loaded && report.sig_ok.is_none() && report.hooked.is_none());
        reply(&sys, STATUS, Some("67"));
        reply(&sys, INFO, Some(&info_word(1, 0, 0, 0)));
        kpm.tick(&sys, &plan, true, 31.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, QC3B_LINE, STATUS, INFO]);
        let report = kpm.report(&plan, true, 31.0);
        assert!(report.qc3b.lease && !report.qc3b.active && kpm.leased(31.0));
        assert_eq!((report.qc3b.reason.as_str(), report.qc3b.vbus_mv), ("未租约", Some(0)));
    }

    #[test]
    fn failed_qc3b_command_backs_off_four_eight_sixteen_thirty_seconds() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, Some("3"));
        reply(&sys, INFO, Some(&info_word(0, 0, 0, 0)));
        reply(&sys, QC3B_LINE, None); // ksud failed or timed out
        safe_exit(&sys);
        let mut kpm = Client::default();
        let plan = assist(ASSIST);
        kpm.tick(&sys, &plan, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, OFF, QC3B_LINE, STATUS, INFO]);
        let report = kpm.report(&plan, true, 0.0);
        assert_eq!((report.qc3b.reason.as_str(), report.qc3b.vbus_mv), ("ksud 调用失败", None));
        assert!(!kpm.leased(0.0));
        let mut attempts = Vec::new();
        for now in 1..=100 {
            kpm.tick(&sys, &plan, true, f64::from(now));
            if calls(&sys).iter().any(|line| line == QC3B_LINE) {
                attempts.push(now);
            }
        }
        assert_eq!(attempts, [4, 12, 28, 58, 88]);
        assert_eq!(kpm.report(&plan, true, 100.0).qc3b.reason, "ksud 调用失败");
        reply(&sys, QC3B_LINE, Some("0"));
        kpm.tick(&sys, &plan, true, 118.0);
        assert_eq!(calls(&sys), [QC3B_LINE, STATUS, INFO]);
        assert_eq!(kpm.report(&plan, true, 118.0).qc3b.reason, "等待 KPM 数据");
        assert!(kpm.leased(118.0));
        // A KPM reply other than -EINVAL / -ENOENT backs off the same way.
        reply(&sys, QC3B_LINE, Some("-16"));
        kpm.tick(&sys, &plan, true, 122.0);
        assert_eq!(calls(&sys), [QC3B_LINE, "kpm control ouc qc3b off"]);
        assert_eq!(kpm.report(&plan, true, 122.0).qc3b.reason, "ksud 调用失败");
    }

    #[test]
    fn a_failing_status_poll_keeps_the_kpm_and_relists_on_the_poll_cadence() {
        let sys = FakeSys::default();
        reply(&sys, "kpm list", Some("ouc"));
        reply(&sys, STATUS, None);
        v2(&sys);
        let mut kpm = Client::default();
        let lease = buck(LEASE);
        kpm.tick(&sys, &lease, true, 0.0);
        assert_eq!(calls(&sys), ["kpm list", VERSION_LINE, LEASE_LINE, STATUS]);
        let report = kpm.report(&lease, true, 0.0);
        assert!(report.loaded && report.lease && report.sig_ok.is_none() && report.hooked.is_none());
        assert_eq!(kpm.known_loaded(), Some(true));
        let mut lists = Vec::new();
        for now in 1..=10 {
            kpm.tick(&sys, &lease, true, f64::from(now));
            if calls(&sys).iter().any(|line| line == "kpm list") {
                lists.push(now);
            }
        }
        // One list after each failed poll (5 s apart while leased), not every tick.
        assert_eq!(lists, [1, 6]);
        assert!(kpm.report(&lease, true, 10.0).lease);
        // The status word comes back.
        reply(&sys, STATUS, Some("7"));
        kpm.tick(&sys, &lease, true, 15.0);
        let report = kpm.report(&lease, true, 15.0);
        assert_eq!((report.sig_ok, report.hooked), (Some(true), Some(true)));
    }
}
