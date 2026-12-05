// SPDX-License-Identifier: GPL-2.0-only
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const DATA: &str = "/data/adb/ouc";
pub const RUNTIME: &str = "/dev/ouc";
pub const RUNTIME_FALLBACK: &str = "/data/adb/ouc/run";
pub const OVERRIDE_DIR: &str = "/data/vendor/thermal/config";
pub const THERMAL_MSG: &str = "/sys/class/thermal/thermal_message";
pub const ICHG: &str = "/sys/class/xm_power/charger/charge_interface/ichg_limit";
pub const ENABLE: &str = "/sys/class/xm_power/charger/charge_interface/charge_enable";
pub const ICHG_REAL: &str = "/sys/devices/platform/soc/soc:mca_charge_interface/ichg_limit";
pub const ENABLE_REAL: &str = "/sys/devices/platform/soc/soc:mca_charge_interface/charge_enable";
pub const DIAG_PREFIX: &str = "/sdcard/Download/ouc-diag-";
pub const KSUD: &str = "/data/adb/ksud";
pub const KPM_FILE: &str = "/data/adb/modules/ouc/ouc.kpm";
const OP_LOCK: &str = "/data/adb/ouc/operation.lock";
// The KPM SDK keeps one ctl0 argument buffer per module, so every ksud call
// (the shell helpers' too) is serialized on this lock.
const KPM_LOCK: &str = "/data/adb/ouc/kpm.lock";
// KPM caps (kpm/ouc-control.h, docs/13 §2.1): mask, then pd_in pd_chg qc2_in qc2_chg qc3_in.
const LEASE_CAPS: [u32; 6] = [7, 3000, 4000, 2000, 4000, 2000];
const LEASE_MIN_MA: u32 = 500;
// QC3 class B assist (docs/13 §2.3): the only VBUS tiers and IBUS range oucd
// sends. TTL (8000 ms) and the power cap (20000 mW) are fixed.
const QC3B_VMAX_MV: [u32; 3] = [8500, 9000, 9500];
const QC3B_IBUS_MA: [u32; 2] = [1000, 2500];

pub enum Attributes<'a> {
    Private,
    FromDirectory(&'a str),
    FromFile(&'a str),
}

pub enum Mutation<'a> {
    Vote(&'a str),
    Atomic {
        bytes: &'a [u8],
        durable: bool,
        attributes: Attributes<'a>,
    },
    Directory,
    Touch,
    Remove,
}

pub trait Sys {
    fn read_bytes(&self, path: &str) -> io::Result<Vec<u8>>;
    fn list(&self, directory: &str) -> Vec<String>;
    fn exists(&self, path: &str) -> bool;
    fn mtime(&self, path: &str) -> Option<SystemTime>;
    fn now(&self) -> f64;
    fn monotonic(&self) -> f64;
    fn command(&self, program: &str, args: &[&str]) -> io::Result<String>;
    fn mutate(&self, path: &str, op: Mutation<'_>) -> io::Result<()>;

    fn read(&self, path: &str) -> Option<String> {
        String::from_utf8(self.read_bytes(path).ok()?).ok()
    }
}

pub fn read_num<T: std::str::FromStr>(sys: &impl Sys, path: &str) -> Option<T> {
    sys.read(path)?.trim().parse().ok()
}

pub fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn atomic(sys: &impl Sys, path: &str, bytes: &[u8], durable: bool) -> io::Result<()> {
    sys.mutate(path, Mutation::Atomic { bytes, durable, attributes: Attributes::Private })
}

pub fn remove(sys: &impl Sys, path: &str) -> io::Result<()> {
    optional(sys.mutate(path, Mutation::Remove)).map(|_| ())
}

pub fn invalid(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "路径或写入内容不在 OUC 允许列表内")
}

fn command_denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "命令不在 OUC 允许列表内")
}

fn sysfs_target(path: &str) -> Option<&'static str> {
    match path {
        ICHG | ICHG_REAL => Some(ICHG_REAL),
        ENABLE | ENABLE_REAL => Some(ENABLE_REAL),
        _ => None,
    }
}

pub fn decimal(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return None;
    }
    value.parse().ok()
}

fn allowed_vote(target: &str, vote: &str) -> bool {
    let mut words = vote.split(' ');
    match (target, words.next(), words.next(), words.next(), words.next()) {
        (ICHG_REAL, Some("ouc"), Some("buck"), Some(value), None) => {
            matches!(decimal(value), Some(0 | 500..=4000))
        }
        (ICHG_REAL, Some("ouc"), Some("quick"), Some(value), None) => value
            .split_once('#')
            .is_some_and(|(a, b)| a == b && matches!(decimal(a), Some(2000..=13500 | 22000))),
        (ENABLE_REAL, Some("ouc"), Some("all"), Some("0" | "1"), None) => true,
        _ => false,
    }
}

fn service_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

// "lease 8000 <mask> <pd_in> <pd_chg> <qc2_in> <qc2_chg> <qc3_in>" as one argv word.
fn allowed_lease(command: &str) -> bool {
    let Some(rest) = command.strip_prefix("lease 8000 ") else { return false };
    let words: Vec<_> = rest.split(' ').collect();
    words.len() == LEASE_CAPS.len() && words.iter().zip(LEASE_CAPS).enumerate().all(|(i, (word, cap))| {
        let min = if i == 0 { 1 } else { LEASE_MIN_MA };
        decimal(word).is_some_and(|value| (min..=cap).contains(&value))
    })
}

// "qc3b 8000 <vmax_mv> <ibus_ma> 20000" as one argv word.
fn allowed_qc3b(command: &str) -> bool {
    let words: Vec<_> = command.split(' ').collect();
    match words.as_slice() {
        ["qc3b", "8000", vmax, ibus, "20000"] => {
            decimal(vmax).is_some_and(|mv| QC3B_VMAX_MV.contains(&mv))
                && decimal(ibus).is_some_and(|ma| (QC3B_IBUS_MA[0]..=QC3B_IBUS_MA[1]).contains(&ma))
        }
        _ => false,
    }
}

fn allowed_command(program: &str, args: &[&str]) -> bool {
    match (program, args) {
        ("date", ["-u", "+%Y%m%dT%H%M%SZ"]) | ("ls", ["-lZ", OVERRIDE_DIR]) | ("getprop", []) => true,
        ("getprop", [property]) => property.strip_prefix("init.svc.").is_some_and(service_name),
        ("setprop", ["ctl.restart", name]) => service_name(name),
        (KSUD, ["kpm", "list"]) | (KSUD, ["kpm", "load", KPM_FILE]) => true,
        (KSUD, ["kpm", "control", "ouc", "off" | "status" | "qc3b off" | "qc3b-info"]) => true,
        (KSUD, ["kpm", "control", "ouc", command]) => allowed_lease(command) || allowed_qc3b(command),
        _ => false,
    }
}

fn inside(path: &str, parent: &str) -> bool {
    path.strip_prefix(parent).is_some_and(|tail| tail.starts_with('/') && tail.len() > 1)
}

fn check_mutation(path: &str, op: &Mutation<'_>) -> io::Result<()> {
    if !path.starts_with('/')
        || path.contains('\\') || path.contains('\0')
        || path.split('/').skip(1).any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(denied());
    }
    if let Mutation::Vote(value) = op {
        return match sysfs_target(path) {
            Some(target) if allowed_vote(target, value) => Ok(()),
            _ => Err(denied()),
        };
    }
    let private = inside(path, DATA) || inside(path, RUNTIME);
    let thermal = inside(path, OVERRIDE_DIR);
    let diag = path.strip_prefix(DIAG_PREFIX).is_some_and(|tail| {
        !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    });
    let allowed = match op {
        Mutation::Directory => private || matches!(path, DATA | RUNTIME),
        Mutation::Touch => private,
        Mutation::Atomic { .. } | Mutation::Remove => private || thermal || diag,
        Mutation::Vote(_) => false,
    };
    if allowed { Ok(()) } else { Err(denied()) }
}

pub struct RealSys {
    start: Instant,
}

impl Default for RealSys {
    fn default() -> Self {
        Self { start: Instant::now() }
    }
}

impl RealSys {
    pub fn lock(&self, path: &str, wait: bool) -> io::Result<File> {
        self.mutate(path, Mutation::Touch)?;
        let file = File::open(checked_file(path, false)?)?;
        let flags = libc::LOCK_EX | if wait { 0 } else { libc::LOCK_NB };
        loop {
            // The open file description holds the lock until File is dropped.
            if unsafe { libc::flock(file.as_raw_fd(), flags) } == 0 {
                return Ok(file);
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }

    pub fn operation_lock(&self, wait: bool) -> io::Result<File> {
        self.mutate(DATA, Mutation::Directory)?;
        self.lock(OP_LOCK, wait)
    }
}

impl Sys for RealSys {
    fn read_bytes(&self, path: &str) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    fn list(&self, directory: &str) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(directory)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        names.sort_unstable();
        names
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn mtime(&self, path: &str) -> Option<SystemTime> {
        fs::metadata(path).ok()?.modified().ok()
    }

    fn now(&self) -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
    }

    fn monotonic(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn command(&self, program: &str, args: &[&str]) -> io::Result<String> {
        if !allowed_command(program, args) {
            return Err(command_denied());
        }
        let _serial = if program == KSUD { Some(self.lock(KPM_LOCK, true)?) } else { None };
        let output = Command::new(program).args(args).output()?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(io::Error::other(format!("{program}：{}", String::from_utf8_lossy(&output.stderr).trim())))
        }
    }

    // All device mutations, including temporary files, locks and metadata, enter here.
    fn mutate(&self, path: &str, op: Mutation<'_>) -> io::Result<()> {
        check_mutation(path, &op)?;
        if let Mutation::Vote(value) = op {
            let resolved = fs::canonicalize(path)?;
            if Some(resolved.as_path()) != sysfs_target(path).map(Path::new) {
                return Err(denied());
            }
            return OpenOptions::new().write(true).open(resolved)?.write_all(value.as_bytes());
        }
        let checked = checked_file(path, matches!(op, Mutation::Directory))?;
        match op {
            Mutation::Directory => match fs::DirBuilder::new().mode(0o700).create(&checked) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists && checked.is_dir() => Ok(()),
                Err(err) => Err(err),
            },
            Mutation::Touch => {
                if !checked.exists() {
                    OpenOptions::new().create(true).append(true).mode(0o600)
                        .custom_flags(libc::O_NOFOLLOW).open(checked)?;
                }
                Ok(())
            }
            Mutation::Remove => {
                fs::remove_file(&checked)?;
                sync_parent(&checked)
            }
            Mutation::Atomic { bytes, durable, attributes } => {
                write_atomic(path, &checked, bytes, durable, attributes)
            }
            Mutation::Vote(_) => unreachable!(),
        }
    }
}

fn checked_file(path: &str, directory: bool) -> io::Result<PathBuf> {
    let path = Path::new(path);
    let parent = path.parent().ok_or_else(denied)?;
    let real_parent = fs::canonicalize(parent)?;
    let expected = if parent == Path::new("/sdcard/Download") {
        fs::canonicalize("/sdcard")?.join("Download")
    } else {
        parent.to_owned()
    };
    if real_parent != expected {
        return Err(denied());
    }
    let real = real_parent.join(path.file_name().ok_or_else(denied)?);
    if let Some(meta) = optional(fs::symlink_metadata(&real))? {
        if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
            return Err(denied());
        }
    }
    Ok(real)
}

fn sync_parent(path: &Path) -> io::Result<()> {
    File::open(path.parent().ok_or_else(denied)?)?.sync_all()
}

fn write_atomic(
    logical: &str,
    path: &Path,
    bytes: &[u8],
    durable: bool,
    attributes: Attributes<'_>,
) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let tmp = format!("{logical}.tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    check_mutation(&tmp, &Mutation::Atomic { bytes, durable, attributes: Attributes::Private })?;
    let tmp = checked_file(&tmp, false)?;
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        apply_attributes(&file, attributes)?;
        if durable {
            file.sync_all()?;
        }
        fs::rename(&tmp, path)?;
        if durable {
            sync_parent(path)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn apply_attributes(file: &File, attributes: Attributes<'_>) -> io::Result<()> {
    let (source, mask) = match attributes {
        Attributes::Private => return Ok(()),
        // A regular config file inherits read/write bits; directory search bits don't apply.
        Attributes::FromDirectory(dir) => (dir, 0o666),
        Attributes::FromFile(path) => (path, 0o777),
    };
    let meta = fs::metadata(source)?;
    // The descriptor belongs to the newly created staging file.
    if unsafe { libc::fchown(file.as_raw_fd(), meta.uid(), meta.gid()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    file.set_permissions(fs::Permissions::from_mode(meta.mode() & mask))?;
    #[cfg(target_os = "android")]
    copy_selinux_context(file, source)?;
    Ok(())
}

#[cfg(target_os = "android")]
fn copy_selinux_context(file: &File, source: &str) -> io::Result<()> {
    use std::ffi::CString;

    let source = CString::new(source).map_err(|_| denied())?;
    let name = b"security.selinux\0".as_ptr().cast();
    let mut label = [0u8; 1024];
    // The xattr label is copied as bytes, with the length returned by getxattr.
    let len = unsafe { libc::getxattr(source.as_ptr(), name, label.as_mut_ptr().cast(), label.len()) };
    if len <= 0 {
        return Err(io::Error::last_os_error());
    }
    let result = unsafe {
        libc::fsetxattr(file.as_raw_fd(), name, label.as_ptr().cast(), len as usize, 0)
    };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(test)]
#[derive(Default)]
pub struct FakeSys {
    files: std::cell::RefCell<std::collections::BTreeMap<String, (Vec<u8>, u64)>>,
    pub time: std::cell::Cell<u64>,
    pub votes: std::cell::RefCell<Vec<(String, String)>>,
    pub commands: std::cell::RefCell<Vec<String>>,
    // Scripted output by full command line; None makes the command fail.
    replies: std::cell::RefCell<std::collections::BTreeMap<String, Option<String>>>,
}

#[cfg(test)]
impl FakeSys {
    pub fn put(&self, path: &str, contents: impl AsRef<[u8]>) {
        self.files.borrow_mut().insert(path.to_owned(), (contents.as_ref().to_vec(), self.time.get()));
    }

    pub fn reply(&self, command: &str, output: Option<&str>) {
        self.replies.borrow_mut().insert(command.to_owned(), output.map(str::to_owned));
    }
}

#[cfg(test)]
impl Sys for FakeSys {
    fn read_bytes(&self, path: &str) -> io::Result<Vec<u8>> {
        self.files.borrow().get(path).map(|(bytes, _)| bytes.clone())
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn list(&self, directory: &str) -> Vec<String> {
        let prefix = format!("{directory}/");
        self.files.borrow().keys()
            .filter_map(|path| path.strip_prefix(&prefix))
            .filter_map(|tail| tail.split('/').next())
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    fn exists(&self, path: &str) -> bool {
        self.files.borrow().contains_key(path)
    }

    fn mtime(&self, path: &str) -> Option<SystemTime> {
        self.files.borrow().get(path).map(|(_, ts)| UNIX_EPOCH + std::time::Duration::from_secs(*ts))
    }

    fn now(&self) -> f64 {
        self.time.get() as f64
    }

    fn monotonic(&self) -> f64 {
        self.now()
    }

    fn command(&self, program: &str, args: &[&str]) -> io::Result<String> {
        if !allowed_command(program, args) {
            return Err(command_denied());
        }
        let line = format!("{program} {}", args.join(" "));
        self.commands.borrow_mut().push(line.clone());
        if let Some(reply) = self.replies.borrow().get(&line) {
            return reply.clone().ok_or_else(|| io::Error::other(format!("{program}：失败")));
        }
        // Services count as running, as on a booted phone.
        let service = program == "getprop" && args.first().is_some_and(|arg| arg.starts_with("init.svc."));
        Ok(if service { "running\n".to_owned() } else { String::new() })
    }

    fn mutate(&self, path: &str, op: Mutation<'_>) -> io::Result<()> {
        check_mutation(path, &op)?;
        match op {
            Mutation::Vote(value) => self.votes.borrow_mut().push((path.to_owned(), value.to_owned())),
            Mutation::Atomic { bytes, .. } => self.put(path, bytes),
            Mutation::Remove => { self.files.borrow_mut().remove(path); }
            Mutation::Directory | Mutation::Touch => {}
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "allowlist_tests.rs"]
mod allowlist_tests;
