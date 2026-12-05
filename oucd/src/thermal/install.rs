// SPDX-License-Identifier: GPL-2.0-only
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::io;
use std::time::SystemTime;

use serde::Serialize;

use super::conf::Conf;
use super::crypto::{self, Encoding};
use super::patch::{self, Envelope, Patched, SicMarker};
use super::{sha256, stock};
use crate::status::{EventLog, Level};
use crate::sys::{atomic, invalid, optional, remove, Attributes, Mutation, Sys, OVERRIDE_DIR};

pub const LIST: &str = "/data/adb/ouc/thermal_installed.list";
const BACKUP_PARENT: &str = "/data/adb/ouc/backup";
const BACKUPS: &str = "/data/adb/ouc/backup/thermal_config";
const DECRYPTED: &str = "/data/vendor/thermal/decrypt.txt";
const SERVICE_RC: &str = "/vendor/etc/init/hw/init.mi_thermald.rc";
const HEALTH_S: f64 = 60.0;
// mi_thermald dumps again about 30 s after a restart; allow for that write.
const VERIFY_S: f64 = 40.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Desired {
    Enabled,
    Stock,
    Disabled,
    Guard,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Verified,
    Pending,
    Failed,
    #[default]
    Removed,
    Disabled,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Verified => "已验证",
            Self::Pending => "等待验证",
            Self::Failed => "安装或回滚失败",
            Self::Removed => "已撤回",
            Self::Disabled => "随模块停用",
        }
    }
}

#[derive(Default, Serialize)]
pub struct Status {
    pub state: State,
    pub files: usize,
    pub key: Option<u8>,
    pub checked_ts: Option<u64>,
}

struct Record {
    written: String,
    stock: String,
    ts: u64,
}

type Records = BTreeMap<String, Record>;

fn checksum_ok(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn read_records(sys: &impl Sys) -> io::Result<Records> {
    let Some(bytes) = optional(sys.read_bytes(LIST))? else { return Ok(Records::new()) };
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid("覆盖登记编码无效"))?;
    let mut records = Records::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [name, written, origin, time] = fields.as_slice() else { return Err(invalid("覆盖登记格式无效")) };
        if !stock::valid_name(name) || !checksum_ok(written) || !checksum_ok(origin)
            || records.contains_key(*name)
        {
            return Err(invalid("覆盖登记的文件名或校验值无效"));
        }
        let ts = time.parse().map_err(|_| invalid("覆盖登记的时间戳无效"))?;
        records.insert((*name).to_owned(), Record { written: (*written).into(), stock: (*origin).into(), ts });
    }
    Ok(records)
}

fn write_records(sys: &impl Sys, records: &Records) -> io::Result<()> {
    if records.is_empty() {
        return remove(sys, LIST);
    }
    let mut text = String::new();
    for (name, record) in records {
        let _ = writeln!(text, "{name} {} {} {}", record.written, record.stock, record.ts);
    }
    atomic(sys, LIST, text.as_bytes(), true)
}

pub fn restart(sys: &impl Sys) -> io::Result<()> {
    let rc = sys.read(SERVICE_RC).unwrap_or_default();
    let name = rc.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("service") {
            return None;
        }
        fields.next().filter(|name| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
    }).unwrap_or("mi_thermald");
    // A service that is not running reads the files itself when init starts it.
    // This matters for uninstall.sh at post-fs-data, where ctl.restart would
    // start mi_thermald early. If getprop fails, restart anyway.
    if sys.command("getprop", &[&format!("init.svc.{name}")]).is_ok_and(|state| state.trim() != "running") {
        return Ok(());
    }
    sys.command("setprop", &["ctl.restart", name]).map(|_| ())
}

fn restore_one(sys: &impl Sys, name: &str, record: &Record, events: &mut EventLog) -> io::Result<bool> {
    let dest = format!("{OVERRIDE_DIR}/{name}");
    let backup = format!("{BACKUPS}/{name}");
    let present = optional(sys.read_bytes(&dest))?;
    if present.as_ref().is_some_and(|bytes| sha256::digest(bytes) != record.written) {
        events.add(sys, Level::Warn, "override_preserved", format!("{name} 已被外部修改，保留当前文件及备份"));
        return Ok(false);
    }

    if let Some(bytes) = optional(sys.read_bytes(&backup))? {
        sys.mutate(&dest, Mutation::Atomic {
            bytes: &bytes, durable: true, attributes: Attributes::FromFile(&backup),
        })?;
        remove(sys, &backup)?;
        events.add(sys, Level::Info, "override_backup_restored", format!("已恢复 {name} 的原有覆盖文件"));
        Ok(true)
    } else if present.is_some() {
        remove(sys, &dest)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn retire_records(
    sys: &impl Sys, records: &mut Records, names: Vec<String>, events: &mut EventLog,
) -> io::Result<bool> {
    if names.is_empty() {
        return Ok(false);
    }
    let mut changed = false;
    let mut first_error = Ok(());
    for name in names {
        match restore_one(sys, &name, &records[&name], events) {
            Ok(removed) => {
                records.remove(&name);
                changed |= removed;
            }
            Err(err) => {
                first_error = first_error.and(Err(io::Error::new(err.kind(), format!("{name}：{err}"))));
            }
        }
    }
    // Keep records for failed removals so a second restore can retry them.
    let saved = write_records(sys, records);
    first_error.and(saved).map(|()| changed)
}

pub fn remove_all(sys: &impl Sys, events: &mut EventLog) -> io::Result<bool> {
    let mut records = read_records(sys)?;
    let names = records.keys().cloned().collect();
    retire_records(sys, &mut records, names, events)
}

struct Prepared {
    name: String,
    encoding: Encoding,
    stock_hash: String,
    patch: Patched,
}

impl Prepared {
    fn read(sys: &impl Sys, name: String, source: &str, envelope: &Envelope) -> io::Result<Option<Self>> {
        let bytes = sys.read_bytes(source)?;
        let decoded = crypto::decode(&bytes)
            .map_err(|err| io::Error::new(io::ErrorKind::Unsupported, err.to_string()))?;
        let Some(patch) = patch::apply(decoded.text()?, &name, envelope)? else { return Ok(None) };
        Ok(Some(Self { name, encoding: decoded.encoding, stock_hash: sha256::digest(&bytes), patch }))
    }

    fn install(&self, sys: &impl Sys, records: &mut Records, events: &mut EventLog) -> io::Result<()> {
        let bytes = self.encoding.encode(self.patch.text.as_bytes());
        let written = sha256::digest(&bytes);
        let dest = format!("{OVERRIDE_DIR}/{}", self.name);
        let backup = format!("{BACKUPS}/{}", self.name);
        let mut present = optional(sys.read_bytes(&dest))?;

        if let Some(previous) = records.get(&self.name) {
            if present.as_ref().is_some_and(|existing| sha256::digest(existing) == previous.written) {
                if previous.written == written {
                    // The source hash can change without changing the patched bytes.
                    if previous.stock != self.stock_hash {
                        records.get_mut(&self.name).expect("record exists").stock.clone_from(&self.stock_hash);
                        write_records(sys, records)?;
                    }
                    return self.round_trip(sys, &dest, &written);
                }
                // Retire the previous owned generation before publishing the next
                // digest so a crash can always be recovered using the on-disk list.
                restore_one(sys, &self.name, previous, events)?;
                present = optional(sys.read_bytes(&dest))?;
            }
        }

        if let Some(existing) = present {
            sys.mutate(BACKUP_PARENT, Mutation::Directory)?;
            sys.mutate(BACKUPS, Mutation::Directory)?;
            sys.mutate(&backup, Mutation::Atomic {
                bytes: &existing, durable: true, attributes: Attributes::FromFile(&dest),
            })?;
            events.add(sys, Level::Warn, "override_backup", format!("已备份现有温控覆盖文件 {}", self.name));
        }
        records.insert(self.name.clone(), Record {
            written: written.clone(), stock: self.stock_hash.clone(), ts: sys.now() as u64,
        });
        // Journal the digest before the file can appear. Until the rename,
        // rollback will see either a missing file or a mismatched digest.
        write_records(sys, records)?;
        sys.mutate(&dest, Mutation::Atomic {
            bytes: &bytes, durable: true, attributes: Attributes::FromDirectory(OVERRIDE_DIR),
        })?;
        self.round_trip(sys, &dest, &written)
    }

    fn round_trip(&self, sys: &impl Sys, dest: &str, written: &str) -> io::Result<()> {
        let bytes = sys.read_bytes(dest)?;
        let decoded = crypto::decode(&bytes)?;
        if sha256::digest(&bytes) != written || decoded.encoding != self.encoding
            || decoded.bytes.as_slice() != self.patch.text.as_bytes()
        {
            return Err(invalid(format!("{} 写入后回读校验失败", self.name)));
        }
        Ok(())
    }
}

struct Work {
    envelope: Envelope,
    sources: VecDeque<(String, String)>,
    // Files mi_thermald may use but OUC cannot decode (unknown key); left stock.
    unreadable: Vec<String>,
}

struct Expected {
    encoding: Encoding,
    sic: Vec<SicMarker>,
}

struct Verification {
    deadline: f64,
    old_time: Option<SystemTime>,
    old_digest: Option<String>,
}

#[derive(Default)]
pub struct Installer {
    desired: Option<Desired>,
    records: Records,
    work: Option<Work>,
    verification: Option<Verification>,
    expected: BTreeMap<String, Expected>,
    status: Status,
    next_check: f64,
    cleanup_retry: bool,
    // Undecodable files are the same on every install: logged once per run.
    unreadable_logged: bool,
}

impl Installer {
    pub fn status(&self) -> &Status {
        &self.status
    }

    // Installing, verifying or retrying a cleanup: the daemon keeps 1 s ticks.
    pub fn busy(&self) -> bool {
        self.work.is_some() || self.verification.is_some() || self.cleanup_retry
    }

    pub fn tick(&mut self, sys: &impl Sys, desired: Desired, events: &mut EventLog) {
        let now = sys.monotonic();
        if self.desired != Some(desired) {
            self.desired = Some(desired);
            if desired == Desired::Enabled {
                if let Err(err) = self.begin(sys) {
                    self.fail(sys, events, err);
                }
            } else {
                self.cleanup(sys, events, false);
            }
        }

        if now >= self.next_check && self.cleanup_retry {
            self.cleanup(sys, events, desired == Desired::Enabled);
        }
        if desired != Desired::Enabled {
            return;
        }

        if self.status.state == State::Verified && now >= self.next_check {
            self.status.checked_ts = Some(sys.now() as u64);
            self.next_check = now + HEALTH_S;
            if let Some(name) = self.records.iter().find_map(|(name, rec)| {
                let path = format!("{OVERRIDE_DIR}/{name}");
                let matches = sys.read_bytes(&path).is_ok_and(|bytes| sha256::digest(&bytes) == rec.written);
                (!matches).then(|| name.clone())
            }) {
                events.add(sys, Level::Warn, "override_changed", format!("{name} 已变更或缺失，重新安装温控覆盖"));
                if let Err(err) = self.begin(sys) {
                    self.fail(sys, events, err);
                }
            }
        }

        let result = if self.verification.is_some() {
            self.verify(sys)
        } else if self.work.is_some() {
            self.install_batch(sys, events)
        } else {
            Ok(())
        };
        if let Err(err) = result {
            self.fail(sys, events, err);
        }
    }

    fn begin(&mut self, sys: &impl Sys) -> io::Result<()> {
        let envelope = Envelope::load(sys)?;
        self.records = read_records(sys)?;
        self.work = Some(Work { envelope, sources: stock::files(sys).into_iter().collect(), unreadable: Vec::new() });
        self.verification = None;
        self.expected.clear();
        self.status = Status { state: State::Pending, files: self.records.len(), ..Status::default() };
        self.cleanup_retry = false;
        Ok(())
    }

    fn install_batch(&mut self, sys: &impl Sys, events: &mut EventLog) -> io::Result<()> {
        let mut work = self.work.take().expect("installation pending");
        let start = sys.monotonic();
        // Bound install work between controller ticks; verification also polls
        // across ticks so the 40-second window never blocks thermal control.
        for _ in 0..16 {
            let Some((name, path)) = work.sources.pop_front() else { break };
            match Prepared::read(sys, name.clone(), &path, &work.envelope) {
                Ok(Some(prepared)) => {
                    prepared.install(sys, &mut self.records, events)?;
                    self.expected.insert(name, Expected { encoding: prepared.encoding, sic: prepared.patch.sic });
                }
                Ok(None) => {}
                Err(err) if err.kind() == io::ErrorKind::Unsupported => work.unreadable.push(name),
                Err(err) => events.add(sys, Level::Warn, "override_skipped", format!("跳过 {name}，{err}")),
            }
            if sys.monotonic() - start >= 0.15 {
                break;
            }
        }
        self.status.files = self.records.len();
        if !work.sources.is_empty() {
            self.work = Some(work);
            return Ok(());
        }

        if !work.unreadable.is_empty() && !self.unreadable_logged {
            self.unreadable_logged = true;
            events.add(sys, Level::Info, "override_unreadable", format!(
                "{} 个温控文件无法解密，保持原厂：{}", work.unreadable.len(), work.unreadable.join("、"),
            ));
        }
        let stale = self.records.keys().filter(|name| !self.expected.contains_key(*name)).cloned().collect();
        retire_records(sys, &mut self.records, stale, events)?;
        self.status.files = self.records.len();
        if self.expected.values().all(|file| file.sic.is_empty()) {
            return Err(invalid("没有可验证的 SIC 充电段"));
        }
        let old_time = sys.mtime(DECRYPTED);
        let old_digest = sys.read_bytes(DECRYPTED).ok().map(|bytes| sha256::digest(&bytes));
        restart(sys)?;
        self.verification = Some(Verification {
            deadline: sys.monotonic() + VERIFY_S, old_time, old_digest,
        });
        Ok(())
    }

    // decrypt.txt holds the last file mi_thermald decrypted. On the device that
    // is the base file thermal-normal.conf about 0.6 s and 30 s after a start
    // and whenever a file in the override directory changes, and the scene
    // file only after an sconfig switch. So it usually does not show the
    // current scene's own SIC section (e.g. MGAME-SIC-BAT for sconfig 19).
    // All files go through the same loader, so OUC's thresholds for any
    // installed file in a fresh dump prove that the directory, label and
    // encoding are accepted.
    fn verify(&mut self, sys: &impl Sys) -> io::Result<()> {
        let now = sys.monotonic();
        self.status.checked_ts = Some(sys.now() as u64);
        let dump = sys.read(DECRYPTED);
        let time = sys.mtime(DECRYPTED);
        let digest = dump.as_ref().map(|text| sha256::digest(text.as_bytes()));
        let verify = self.verification.as_ref().expect("verification pending");
        let deadline = verify.deadline;
        let fresh = time != verify.old_time
            || verify.old_digest.as_ref().map_or(true, |old| digest.as_ref() != Some(old));
        if let Some(dump) = dump.filter(|_| fresh) {
            let conf = Conf::parse(&dump);
            if let Some(expected) = self.expected.values().find(|file| matches_sic(&conf, &file.sic)) {
                self.status.key = expected.encoding.key_number();
                self.status.state = State::Verified;
                self.verification = None;
                self.next_check = now + HEALTH_S;
                return Ok(());
            }
        }
        if now >= deadline {
            Err(invalid("40 秒内未在 mi_thermald 的导出中读到 OUC 的 SIC 阈值，撤回温控覆盖"))
        } else {
            Ok(())
        }
    }

    fn fail(&mut self, sys: &impl Sys, events: &mut EventLog, err: io::Error) {
        events.add(sys, Level::Error, "override_failed", format!("温控覆盖失败，{err}"));
        self.cleanup(sys, events, true);
    }

    fn cleanup(&mut self, sys: &impl Sys, events: &mut EventLog, failed: bool) {
        self.work = None;
        self.verification = None;
        self.expected.clear();
        let removed = remove_all(sys, events);
        // Restart only when this call changed files (or something failed).
        // After `oucd ctl restore` the files are already gone and mi_thermald
        // was already restarted; a second ctl.restart within 5 s makes init
        // hold the service down until 5 s after its last start (seen on the
        // device: about 4.4 s without mi_thermald).
        let needs_restart = failed || self.cleanup_retry
            || removed.as_ref().map_or(true, |changed| *changed);
        let restarted = if needs_restart { restart(sys) } else { Ok(()) };
        self.cleanup_retry = removed.is_err() || restarted.is_err();
        if let Err(err) = removed {
            events.add(sys, Level::Error, "override_remove_error", format!("撤回温控覆盖失败，{err}"));
        }
        if let Err(err) = restarted {
            events.add(sys, Level::Error, "thermal_restart_error", format!("重启温控服务失败，{err}"));
        }
        self.records = read_records(sys).unwrap_or_default();
        self.status = Status {
            state: if failed || self.cleanup_retry {
                State::Failed
            } else if self.desired == Some(Desired::Disabled) {
                State::Disabled
            } else {
                State::Removed
            },
            files: self.records.len(), key: None, checked_ts: Some(sys.now() as u64),
        };
        self.next_check = sys.monotonic() + HEALTH_S;
    }
}

fn matches_sic(dump: &Conf<'_>, markers: &[SicMarker]) -> bool {
    markers.iter().any(|marker| dump.sections.iter().any(|section| {
        section.name == marker.section && section.value("trig").and_then(patch::integers)
            .is_some_and(|trig| trig == marker.trig)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;

    fn journal(sys: &impl Sys, name: &str, owned: &[u8]) {
        let mut records = Records::new();
        records.insert(name.into(), Record {
            written: sha256::digest(owned), stock: sha256::digest(b"stock"), ts: 123,
        });
        write_records(sys, &records).unwrap();
    }

    #[test]
    fn rollback_restores_backups_only_when_safe_and_is_repeatable() {
        let sys = FakeSys::default();
        let name = "thermal-synthetic.conf";
        let dest = format!("{OVERRIDE_DIR}/{name}");
        let backup = format!("{BACKUPS}/{name}");
        let mut events = EventLog::load(&sys);
        journal(&sys, name, b"installed");
        sys.put(&dest, b"third party changed this");
        sys.put(&backup, b"previous override");
        assert!(!remove_all(&sys, &mut events).unwrap());
        assert_eq!(sys.read(&dest).as_deref(), Some("third party changed this"));
        assert_eq!(sys.read(&backup).as_deref(), Some("previous override"));

        journal(&sys, name, b"installed");
        sys.put(&dest, b"installed");
        assert!(remove_all(&sys, &mut events).unwrap());
        assert_eq!(sys.read(&dest).as_deref(), Some("previous override"));
        assert!(!sys.exists(&backup));
        assert!(!remove_all(&sys, &mut events).unwrap());
    }

    const OUC_TRIG: &str = "trig 15000 38000 40500 42500 44000 45500 46000 46500";

    fn sic_file(header: &str) -> String {
        format!(
            "[{header}]\nalgo_type sic\nsensor VIRTUAL-SENSOR0\ndevice thermal_fcc_override\n\
             polling 1100\nproportion 1\ntrig 20000 30000\nclr 19000 29000\ntarget 30000 42000\n\
             ks 2 3\nki 1 2\nkc 1 2\nmax 9000 6000\nmin 7000 3000\n"
        )
    }

    // As on the device: the base file, a scene file with its own prefixed SIC
    // section, a file without charging sections and an undecodable one.
    // After the restart decrypt.txt shows the base file.
    fn device_like() -> FakeSys {
        let sys = FakeSys::default();
        sys.put("/odm/etc/thermal-normal.conf", sic_file("SIC-BAT"));
        sys.put("/odm/etc/thermal-mgame.conf", sic_file("MGAME-SIC-BAT"));
        sys.put("/odm/etc/thermal-phone.conf", "[OTHER]\nalgo_type virtual\nsensor X\n");
        sys.put("/odm/etc/thermal-locked.conf", b"\x01\x02 not decodable");
        sys.put("/odm/etc/thermal-map.conf", "[0:thermal-normal.conf]\n[5:thermal-phone.conf]\n[19:thermal-mgame.conf]\n");
        sys.put(DECRYPTED, "[SIC-BAT]\ntrig 20000 30000\n");
        sys
    }

    #[test]
    fn base_dump_verifies_whatever_the_scene() {
        let sys = device_like();
        let mut installer = Installer::default();
        let mut events = EventLog::load(&sys);
        installer.tick(&sys, Desired::Enabled, &mut events);
        installer.tick(&sys, Desired::Enabled, &mut events);
        events.flush(&sys).unwrap();
        let log = sys.read("/data/adb/ouc/events.log").unwrap();
        assert!(log.contains("override_unreadable") && !log.contains("override_skipped"), "{log}");
        assert_eq!(installer.status().state, State::Pending);
        assert!(sys.exists(&format!("{OVERRIDE_DIR}/thermal-mgame.conf")));
        // mi_thermald rewrites the base dump with OUC's thresholds; the scene's
        // MGAME-SIC-BAT section is not in it.
        sys.time.set(1);
        sys.put(DECRYPTED, format!("[SIC-BAT]\n{OUC_TRIG}\n"));
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Verified);
    }

    #[test]
    fn stock_dump_fails_after_the_window_and_rolls_back() {
        let sys = device_like();
        let mut installer = Installer::default();
        let mut events = EventLog::load(&sys);
        installer.tick(&sys, Desired::Enabled, &mut events);
        installer.tick(&sys, Desired::Enabled, &mut events);
        // A fresh dump that still shows stock thresholds proves nothing.
        sys.time.set(1);
        sys.put(DECRYPTED, "[SIC-BAT]\ntrig 20000 30000\nclr 19000 29000\n");
        installer.tick(&sys, Desired::Enabled, &mut events);
        sys.time.set(39);
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Pending);
        sys.time.set(41);
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Failed);
        assert!(!sys.exists(&format!("{OVERRIDE_DIR}/thermal-normal.conf")));
        assert!(!sys.exists(&format!("{OVERRIDE_DIR}/thermal-mgame.conf")));
        assert!(!sys.exists(LIST));
    }

    #[test]
    fn cleanup_after_an_external_restore_does_not_restart_again() {
        let restarts = |sys: &FakeSys| {
            sys.commands.borrow().iter().filter(|c| c.as_str() == "setprop ctl.restart mi_thermald").count()
        };
        let sys = device_like();
        let mut installer = Installer::default();
        let mut events = EventLog::load(&sys);
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(restarts(&sys), 1);
        sys.time.set(1);
        sys.put(DECRYPTED, format!("[SIC-BAT]\n{OUC_TRIG}\n"));
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Verified);
        // `oucd ctl restore` removed the files and restarted mi_thermald.
        assert!(remove_all(&sys, &mut events).unwrap());
        sys.commands.borrow_mut().clear();
        installer.tick(&sys, Desired::Stock, &mut events);
        assert_eq!(installer.status().state, State::Removed);
        assert_eq!(restarts(&sys), 0, "{:?}", sys.commands.borrow());
        // A cleanup that removes the files itself still restarts once.
        installer.tick(&sys, Desired::Enabled, &mut events);
        sys.time.set(2);
        sys.put(DECRYPTED, format!("[SIC-BAT]\n{OUC_TRIG}\n"));
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Verified);
        sys.commands.borrow_mut().clear();
        installer.tick(&sys, Desired::Stock, &mut events);
        assert!(!sys.exists(&format!("{OVERRIDE_DIR}/thermal-normal.conf")));
        assert_eq!(restarts(&sys), 1);
    }

    #[test]
    fn changed_override_reinstalls_and_needs_a_fresh_dump() {
        let sys = device_like();
        let mut installer = Installer::default();
        let mut events = EventLog::load(&sys);
        installer.tick(&sys, Desired::Enabled, &mut events);
        sys.time.set(1);
        sys.put(DECRYPTED, format!("[SIC-BAT]\n{OUC_TRIG}\n"));
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Verified);
        sys.time.set(63);
        sys.put(&format!("{OVERRIDE_DIR}/thermal-normal.conf"), b"external");
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Pending);
        // The dump still carries OUC values from before, but it is stale.
        sys.time.set(104);
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert_eq!(installer.status().state, State::Failed);
        assert_eq!(sys.read(&format!("{OVERRIDE_DIR}/thermal-normal.conf")).as_deref(), Some("external"));
    }

    #[test]
    fn undecodable_files_are_reported_once_per_run() {
        let sys = device_like();
        let mut installer = Installer::default();
        let mut events = EventLog::load(&sys);
        let normal = format!("{OVERRIDE_DIR}/thermal-normal.conf");
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert!(sys.exists(&normal) && installer.busy());
        installer.tick(&sys, Desired::Stock, &mut events);
        assert!(!sys.exists(&normal) && !installer.busy());
        installer.tick(&sys, Desired::Enabled, &mut events);
        assert!(sys.exists(&normal));
        events.flush(&sys).unwrap();
        let log = sys.read("/data/adb/ouc/events.log").unwrap();
        assert_eq!(log.matches("override_unreadable").count(), 1, "{log}");
    }
}
