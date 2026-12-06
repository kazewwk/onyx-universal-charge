// SPDX-License-Identifier: GPL-2.0-only
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
// Every external command (ksud, getprop, setprop, ...) is killed after this,
// and waiting for the KPM lock is bounded the same way.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);
// Except `ksud kpm load`: hook install plus RCU sync can take longer on a busy
// boot.
const LOAD_TIMEOUT: Duration = Duration::from_secs(10);
const KPM_LOCK_WAIT: Duration = Duration::from_secs(3);
// ctl transactions wait for the daemon tick holding the operation lock; a
// tick stuck on timed-out ksud calls can take several seconds.
const OP_LOCK_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);
// After the command exits, how long its output may still take to arrive.
const PIPE_GRACE: Duration = Duration::from_millis(200);
// KPM caps (kpm/ouc-control.h, docs/13 §2.1): mask, then pd_in pd_chg qc2_in qc2_chg qc3_in.
const LEASE_CAPS: [u32; 6] = [7, 3000, 4000, 2000, 4000, 2000];
const LEASE_MIN_MA: u32 = 500;
// QC3 class B assist (docs/13 §2.3): the only VBUS tiers and IBUS range oucd
// sends. TTL (8000 ms) and the power cap (22000 mW) are fixed.
const QC3B_VMAX_MV: [u32; 3] = [8500, 9000, 9500];
const QC3B_IBUS_MA: [u32; 2] = [1000, 2500];
// Read only, by the charge session log.
const KMSG: &str = "/dev/kmsg";
// A /dev/kmsg read returns one record and fails with EINVAL if the buffer
// cannot hold it; records are far shorter than this.
const KMSG_RECORD_MAX: usize = 8192;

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
    // Appends to a private file, created 0600 if missing.
    Append(&'a [u8]),
    Directory,
    Touch,
    Remove,
}

// The kernel log as the charge session log reads it.
pub trait Kmsg {
    // The next record: kernel timestamp (s) and message; None once drained.
    fn record(&mut self) -> io::Result<Option<(f64, String)>>;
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

    // Size of a regular file.
    fn size(&self, path: &str) -> Option<u64> {
        self.read_bytes(path).ok().map(|bytes| bytes.len() as u64)
    }

    // Up to `len` bytes from `offset`; empty at the end of the file.
    fn read_at(&self, path: &str, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let bytes = self.read_bytes(path)?;
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(bytes.len());
        Ok(bytes[start..bytes.len().min(start.saturating_add(len))].to_vec())
    }

    // Bytes an unprivileged writer may still use on the filesystem holding
    // `path`; None if unknown.
    fn free_bytes(&self, _path: &str) -> Option<u64> {
        None
    }

    // Seconds east of UTC at `ts` in the phone's time zone.
    fn local_offset(&self, _ts: f64) -> i64 {
        0
    }

    // The kernel log, positioned after its newest record.
    fn kmsg(&self) -> io::Result<Box<dyn Kmsg>> {
        Err(io::ErrorKind::Unsupported.into())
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

// "qc3b 8000 <vmax_mv> <ibus_ma> 22000" as one argv word.
fn allowed_qc3b(command: &str) -> bool {
    let words: Vec<_> = command.split(' ').collect();
    match words.as_slice() {
        ["qc3b", "8000", vmax, ibus, "22000"] => {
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
        (KSUD, ["kpm", "control", "ouc", "off" | "status" | "version" | "qc3b off" | "qc3b-info"]) => true,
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
        Mutation::Touch | Mutation::Append(_) => private,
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
    // Duration::ZERO tries once (WouldBlock while held); anything longer
    // retries until then and fails with TimedOut.
    pub fn lock(&self, path: &str, wait: Duration) -> io::Result<File> {
        self.mutate(path, Mutation::Touch)?;
        let file = File::open(checked_file(path, false)?)?;
        flock_within(&file, wait).map_err(|err| match err.kind() {
            io::ErrorKind::TimedOut => io::Error::new(err.kind(), format!("等待 {path} 超时")),
            _ => err,
        })?;
        Ok(file)
    }

    // `wait`: ctl transactions wait (bounded) for a running tick; the daemon
    // tick itself does not.
    pub fn operation_lock(&self, wait: bool) -> io::Result<File> {
        self.mutate(DATA, Mutation::Directory)?;
        self.lock(OP_LOCK, if wait { OP_LOCK_WAIT } else { Duration::ZERO })
    }
}

fn flock_within(file: &File, wait: Duration) -> io::Result<()> {
    let deadline = Instant::now() + wait;
    loop {
        // The open file description holds the lock until File is dropped.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        match err.kind() {
            io::ErrorKind::Interrupted => {}
            io::ErrorKind::WouldBlock if wait.is_zero() => return Err(err),
            io::ErrorKind::WouldBlock if Instant::now() < deadline => thread::sleep(POLL),
            io::ErrorKind::WouldBlock => return Err(io::ErrorKind::TimedOut.into()),
            _ => return Err(err),
        }
    }
}

fn timed_out(program: &str, limit: Duration) -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, format!("{program} 超过 {} 秒未返回", limit.as_secs_f64()))
}

// Reads a pipe to the end on its own thread, so a full pipe never stalls the
// child while it is being waited for.
fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> io::Result<mpsc::Receiver<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new().name("oucd-pipe".into()).spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        let _ = tx.send(bytes);
    })?;
    Ok(rx)
}

fn command_limit(program: &str, args: &[&str]) -> Duration {
    match (program, args) {
        (KSUD, ["kpm", "load", _]) => LOAD_TIMEOUT,
        _ => COMMAND_TIMEOUT,
    }
}

// Runs a command for at most `limit`: polled with try_wait, then killed and
// reaped, which fails with TimedOut.
fn run_within(program: &str, args: &[&str], limit: Duration) -> io::Result<String> {
    let deadline = Instant::now() + limit;
    let mut child = Command::new(program).args(args)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn()?;
    let reap = |child: &mut Child, err: io::Error| {
        let _ = child.kill();
        let _ = child.wait();
        Err(err)
    };
    let (stdout, stderr) = match drain(child.stdout.take()).and_then(|out| Ok((out, drain(child.stderr.take())?))) {
        Ok(pipes) => pipes,
        Err(err) => return reap(&mut child, err),
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            Ok(None) => return reap(&mut child, timed_out(program, limit)),
            Err(err) => return reap(&mut child, err),
        }
    };
    // A descendant can keep the pipes open after the command itself exits.
    let grace = deadline.saturating_duration_since(Instant::now()).max(PIPE_GRACE);
    let stdout = stdout.recv_timeout(grace).map_err(|_| timed_out(program, limit))?;
    let stderr = stderr.recv_timeout(PIPE_GRACE).unwrap_or_default();
    if status.success() {
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    } else {
        Err(io::Error::other(format!("{program}：{}", String::from_utf8_lossy(&stderr).trim())))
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
        let _serial = if program == KSUD { Some(self.lock(KPM_LOCK, KPM_LOCK_WAIT)?) } else { None };
        run_within(program, args, command_limit(program, args))
    }

    fn size(&self, path: &str) -> Option<u64> {
        let meta = fs::symlink_metadata(path).ok()?;
        meta.is_file().then(|| meta.len())
    }

    fn read_at(&self, path: &str, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::with_capacity(len.min(1 << 20));
        file.take(len as u64).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn free_bytes(&self, path: &str) -> Option<u64> {
        let path = std::ffi::CString::new(path).ok()?;
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // statvfs fills the struct when it returns 0.
        if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
            return None;
        }
        let stat = unsafe { stat.assume_init() };
        Some(u64::from(stat.f_bavail).saturating_mul(u64::from(stat.f_frsize)))
    }

    fn local_offset(&self, ts: f64) -> i64 {
        let time = ts as libc::time_t;
        let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
        // localtime_r fills `tm` when it returns non-null.
        if unsafe { libc::localtime_r(&time, tm.as_mut_ptr()) }.is_null() {
            return 0;
        }
        i64::from(unsafe { tm.assume_init() }.tm_gmtoff)
    }

    fn kmsg(&self) -> io::Result<Box<dyn Kmsg>> {
        let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(KMSG)?;
        // On /dev/kmsg SEEK_END moves past the newest record: only new lines.
        file.seek(SeekFrom::End(0))?;
        Ok(Box::new(DevKmsg { file, buf: vec![0; KMSG_RECORD_MAX] }))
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
            Mutation::Append(bytes) => {
                OpenOptions::new().create(true).append(true).mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW).open(checked)?.write_all(bytes)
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

// /dev/kmsg opened non-blocking: each read returns one record.
struct DevKmsg {
    file: File,
    buf: Vec<u8>,
}

impl Kmsg for DevKmsg {
    fn record(&mut self) -> io::Result<Option<(f64, String)>> {
        loop {
            match self.file.read(&mut self.buf) {
                Ok(0) => return Ok(None),
                Ok(n) => return Ok(Some(kmsg_record(&self.buf[..n]))),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                // EPIPE: records were overwritten before this read; the next
                // read continues with the oldest one still there.
                Err(err) if err.raw_os_error() == Some(libc::EPIPE) => {}
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }
}

// "<prio>,<seq>,<usec>,<flags>[,...];<message>\n" then optional " KEY=value"
// continuation lines.
pub fn kmsg_record(raw: &[u8]) -> (f64, String) {
    let text = String::from_utf8_lossy(raw);
    let (header, message) = text.split_once(';').unwrap_or(("", &*text));
    let message = message.split('\n').next().unwrap_or_default();
    let ts = header.split(',').nth(2).and_then(|usec| usec.parse::<u64>().ok()).map_or(0.0, |usec| usec as f64 / 1e6);
    (ts, message.to_owned())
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
    // free_bytes(); None: unknown.
    pub free: std::cell::Cell<Option<u64>>,
    // Records the next kmsg() reader returns; None: /dev/kmsg cannot be opened.
    pub kernel_log: std::rc::Rc<std::cell::RefCell<Option<std::collections::VecDeque<(f64, String)>>>>,
    // Appends fail as on a full disk.
    pub fail_appends: std::cell::Cell<bool>,
}

#[cfg(test)]
impl FakeSys {
    pub fn put(&self, path: &str, contents: impl AsRef<[u8]>) {
        self.files.borrow_mut().insert(path.to_owned(), (contents.as_ref().to_vec(), self.time.get()));
    }

    pub fn reply(&self, command: &str, output: Option<&str>) {
        self.replies.borrow_mut().insert(command.to_owned(), output.map(str::to_owned));
    }

    // /dev/kmsg can be opened; records logged before an open are skipped.
    pub fn kernel_log_on(&self) {
        *self.kernel_log.borrow_mut() = Some(Default::default());
    }

    pub fn printk(&self, ts: f64, message: &str) {
        if let Some(queue) = self.kernel_log.borrow_mut().as_mut() {
            queue.push_back((ts, message.to_owned()));
        }
    }
}

#[cfg(test)]
struct FakeKmsg(std::rc::Rc<std::cell::RefCell<Option<std::collections::VecDeque<(f64, String)>>>>);

#[cfg(test)]
impl Kmsg for FakeKmsg {
    fn record(&mut self) -> io::Result<Option<(f64, String)>> {
        Ok(self.0.borrow_mut().as_mut().and_then(std::collections::VecDeque::pop_front))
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
            Mutation::Append(_) if self.fail_appends.get() => {
                return Err(io::Error::other("No space left on device"));
            }
            Mutation::Append(bytes) => {
                let mut old = self.read_bytes(path).unwrap_or_default();
                old.extend_from_slice(bytes);
                self.put(path, old);
            }
            Mutation::Remove => { self.files.borrow_mut().remove(path); }
            Mutation::Directory | Mutation::Touch => {}
        }
        Ok(())
    }

    fn free_bytes(&self, _path: &str) -> Option<u64> {
        self.free.get()
    }

    fn kmsg(&self) -> io::Result<Box<dyn Kmsg>> {
        match self.kernel_log.borrow_mut().as_mut() {
            Some(queue) => queue.clear(),
            None => return Err(io::ErrorKind::NotFound.into()),
        }
        Ok(Box::new(FakeKmsg(self.kernel_log.clone())))
    }
}

#[cfg(test)]
#[path = "allowlist_tests.rs"]
mod allowlist_tests;

#[cfg(test)]
mod bounded_tests {
    use super::*;

    #[test]
    fn commands_return_their_output_and_time_out() {
        // More output than a pipe buffer holds: drained while waiting.
        let big = run_within("sh", &["-c", "yes x | head -c 200000"], COMMAND_TIMEOUT).unwrap();
        assert_eq!(big.len(), 200_000);
        let err = run_within("sh", &["-c", "echo nope >&2; exit 3"], COMMAND_TIMEOUT).unwrap_err();
        assert!(err.to_string().contains("nope"), "{err}");
        let start = Instant::now();
        let err = run_within("sleep", &["5"], Duration::from_millis(300)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        assert!(run_within("/nonexistent/oucd-test", &[], COMMAND_TIMEOUT).is_err());
    }

    #[test]
    fn kmsg_records_parse_timestamp_and_message() {
        let (ts, text) = kmsg_record(b"4,1234,5012345678,-;ouc: QC3 B safe exit (vbat, #1): vbus=9100\n SUBSYSTEM=x\n");
        assert_eq!((ts, text.as_str()), (5012.345678, "ouc: QC3 B safe exit (vbat, #1): vbus=9100"));
        let (ts, text) = kmsg_record(b"6,7,99,c,more;stop charge\n");
        assert_eq!((ts, text.as_str()), (0.000099, "stop charge"));
        assert_eq!(kmsg_record(b"garbage"), (0.0, "garbage".to_owned()));
    }

    #[test]
    fn only_the_kpm_load_gets_ten_seconds() {
        assert_eq!(command_limit(KSUD, &["kpm", "load", KPM_FILE]), Duration::from_secs(10));
        assert_eq!(command_limit(KSUD, &["kpm", "list"]), Duration::from_secs(3));
        assert_eq!(command_limit(KSUD, &["kpm", "control", "ouc", "status"]), Duration::from_secs(3));
        assert_eq!(command_limit("getprop", &["ro.product.device"]), Duration::from_secs(3));
    }

    #[test]
    fn lock_waits_are_bounded() {
        let path = std::env::temp_dir().join(format!("oucd-lock-test-{}", std::process::id()));
        let first = File::create(&path).unwrap();
        flock_within(&first, Duration::ZERO).unwrap();
        // A second open file description contends like another process.
        let second = File::open(&path).unwrap();
        assert_eq!(flock_within(&second, Duration::ZERO).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let start = Instant::now();
        let err = flock_within(&second, Duration::from_millis(200)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() >= Duration::from_millis(200));
        drop(first);
        flock_within(&second, Duration::from_millis(200)).unwrap();
        let _ = fs::remove_file(path);
    }
}
