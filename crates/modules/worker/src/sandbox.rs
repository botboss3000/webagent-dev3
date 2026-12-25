//! The Landlock and seccomp boundary for workspace commands, ported from `sandbox.py`.
//! The command may read the given paths, read and write its workspace, bind only its
//! claimed preview ports, never signal or reach processes outside its domain, and never
//! create Unix sockets. The supervisor builds the ruleset and filter; the child only applies
//! them between fork and exec, with raw system calls and no allocation.
use rustix::fs::{Mode, OFlags, ResolveFlags};
use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Execute, read file, read directory.
const READ: u64 = (1 << 0) | (1 << 2) | (1 << 3);
/// Write, remove and create rights, without device-node creation or device ioctl.
const WRITE: u64 = (1 << 1)
    | (1 << 4)
    | (1 << 5)
    | (1 << 7)
    | (1 << 8)
    | (1 << 9)
    | (1 << 10)
    | (1 << 12)
    | (1 << 13)
    | (1 << 14);
/// The rights Landlock accepts on a file rather than a directory.
const FILE_RIGHTS: u64 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 14);
const CREATE_RULESET: libc::c_long = 444;
const ADD_RULE: libc::c_long = 445;
const RESTRICT_SELF: libc::c_long = 446;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneath {
    allowed_access: u64,
    parent_fd: i32,
}

#[repr(C)]
struct NetPort {
    allowed_access: u64,
    port: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Filter {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

#[repr(C)]
struct Program {
    len: u16,
    filter: *const Filter,
}

/// A ruleset, and for commands a system-call filter, ready to apply in a child.
pub struct Prepared {
    ruleset: OwnedFd,
    filter: Option<Vec<Filter>>,
}

fn checked(value: libc::c_long) -> io::Result<libc::c_long> {
    if value < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(value)
    }
}

fn unavailable(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// The Landlock ABI version, or an error when Landlock is missing.
///
/// # Errors
/// When the kernel has no Landlock.
pub fn abi() -> io::Result<i64> {
    // SAFETY: a version query passes no memory and creates nothing.
    checked(unsafe {
        libc::syscall(
            CREATE_RULESET,
            std::ptr::null::<RulesetAttr>(),
            0_usize,
            1_u32,
        )
    })
}

/// Opens the folder `path` for a fence, refusing a link in its place. The Landlock rule and
/// the child's start folder are both made from this descriptor, never from the path again, so
/// a folder of the workspace swapped for a link in between cannot widen the fence. The part of
/// `path` above its last name must be out of the reach of workspace commands.
///
/// # Errors
/// When `path` is a link, not a folder or cannot be opened.
pub(crate) fn folder(path: &Path) -> io::Result<OwnedFd> {
    let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    Ok(rustix::fs::open(path, flags, Mode::empty())?)
}

/// Opens the folder `path` (empty: `dir` itself) beneath `dir`; the kernel refuses a link at
/// any step.
///
/// # Errors
/// As [`folder`], or when `path` leaves `dir`.
pub(crate) fn folder_beneath(dir: &OwnedFd, path: &Path) -> io::Result<OwnedFd> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    Ok(rustix::fs::openat2(
        dir,
        path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
    )?)
}

/// Makes the opened `folder` the calling process's current folder. Call between fork and exec
/// (`pre_exec`), before the boundary is applied.
///
/// # Errors
/// When the folder may not be entered; the program then never executes.
pub(crate) fn enter(folder: &OwnedFd) -> io::Result<()> {
    // SAFETY: fchdir takes a plain descriptor, which `folder` keeps open; async-signal-safe.
    if unsafe { libc::fchdir(folder.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Builds the boundary for a child in `base` that may also read `read_paths` and bind
/// `ports` (at most four, 20000–29999). `deny_unix` adds the Unix socket fence commands
/// get; ability plugins run without it, as before. Commands under the fence also connect
/// over TCP only to web ports, their own preview ports and the ephemeral range (test
/// fixtures), so they cannot reach the app API, SSH or other host and session services.
///
/// # Errors
/// When Landlock ABI 6 is unavailable, a rule cannot be added, the ports are invalid or the
/// ephemeral port range overlaps the preview range. A command never starts unconfined.
pub fn prepare(
    base: &OwnedFd,
    read_paths: &[&Path],
    ports: &[u16],
    deny_unix: bool,
) -> io::Result<Prepared> {
    let ruleset = ruleset(if deny_unix { 1 | 2 } else { 1 })?;
    allow_command_files(&ruleset, base, read_paths)?;
    let allow = |path: &Path, rights: u64| allow(&ruleset, path, rights);
    allow(Path::new("/opt/rust"), READ)?;
    for path in [
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/ssl/certs",
    ] {
        allow(Path::new(path), READ)?;
    }
    // The worker assigns unique workspace preview ports; a command cannot bind another
    // workspace's port, even while a listener is being replaced.
    if ports.len() > 4 || ports.iter().any(|port| !(20000..=29999).contains(port)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid trusted workspace listen ports",
        ));
    }
    // Ephemeral listeners used by test fixtures stay outside the reserved preview range.
    let range = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")?;
    let mut bounds = range
        .split_whitespace()
        .map(|value| value.parse::<u16>().ok());
    let (Some(Some(lower)), Some(Some(upper))) = (bounds.next(), bounds.next()) else {
        return Err(unavailable("ephemeral port range unreadable"));
    };
    if lower <= 29999 {
        return Err(unavailable("ephemeral ports overlap workspace previews"));
    }
    // Bind (1) port 0 and the previews; with the fence, connect (2) to web ports, the
    // previews and the ephemeral range only.
    let connect: Vec<(u16, u64)> = if deny_unix {
        [80, 443]
            .into_iter()
            .chain(lower..=upper)
            .map(|port| (port, 2))
            .collect()
    } else {
        Vec::new()
    };
    let previews = ports
        .iter()
        .map(|port| (*port, if deny_unix { 1 | 2 } else { 1 }));
    for (port, access) in std::iter::once((0, 1)).chain(previews).chain(connect) {
        let rule = NetPort {
            allowed_access: access,
            port: u64::from(port),
        };
        // SAFETY: `rule` outlives the call.
        checked(unsafe {
            libc::syscall(
                ADD_RULE,
                ruleset.as_raw_fd(),
                2_u32,
                &rule as *const NetPort,
                0_u32,
            )
        })?;
    }
    Ok(Prepared {
        ruleset,
        filter: if deny_unix {
            Some(unix_socket_filter()?.to_vec())
        } else {
            None
        },
    })
}

/// What every workspace command reads: the system folders the shell and Python need, the
/// loader cache, user and group names and the random devices. It writes `base` and
/// `/dev/null`, and reads `read_paths`.
fn allow_command_files(ruleset: &OwnedFd, base: &OwnedFd, read_paths: &[&Path]) -> io::Result<()> {
    for path in ["/usr", "/bin", "/lib", "/lib64"] {
        allow(ruleset, Path::new(path), READ)?;
    }
    for path in [
        "/etc/ld.so.cache",
        "/etc/passwd",
        "/etc/group",
        "/dev/random",
        "/dev/urandom",
        "/dev/zero",
    ] {
        allow(ruleset, Path::new(path), READ)?;
    }
    allow(ruleset, Path::new("/dev/null"), (1 << 1) | (1 << 2))?;
    grant(ruleset, base, READ | WRITE)?;
    for path in read_paths {
        allow(ruleset, path, READ)?;
    }
    Ok(())
}

/// Builds the Sandbox ability's boundary for a child in `base` that may also read
/// `read_paths` and the opened folder `saved`: the command files above and nothing else (no
/// checkout, `/proc`, `/etc` network files or `/opt/rust`), no TCP bind or connect at all, and a filter refusing
/// every `socket` (any family, so UDP and raw sockets too, which Landlock does not
/// mediate) and every io_uring call (it can open sockets without `socket`).
///
/// # Errors
/// When Landlock ABI 6 is unavailable or a rule cannot be added; the command then never
/// starts unconfined.
pub fn prepare_strict(
    base: &OwnedFd,
    read_paths: &[&Path],
    saved: Option<&OwnedFd>,
) -> io::Result<Prepared> {
    let ruleset = ruleset(1 | 2)?;
    allow_command_files(&ruleset, base, read_paths)?;
    if let Some(saved) = saved {
        grant(&ruleset, saved, READ)?;
    }
    Ok(Prepared {
        ruleset,
        filter: Some(no_network_filter()?.to_vec()),
    })
}

/// Refuses `socket` and the three io_uring calls with EPERM; x32 and foreign-architecture
/// calls are killed first, as in [`unix_socket_filter`].
fn no_network_filter() -> io::Result<[Filter; 12]> {
    let (architecture, socket) = if cfg!(target_arch = "x86_64") {
        (0xc000_003e, 41)
    } else if cfg!(target_arch = "aarch64") {
        (0xc000_00b7, 198)
    } else {
        return Err(unavailable(
            "Sandbox network fence requires a supported native architecture",
        ));
    };
    // io_uring_setup, io_uring_enter and io_uring_register share these numbers on both.
    let f = |code, jt, jf, k| Filter { code, jt, jf, k };
    Ok([
        f(0x20, 0, 0, 4),
        f(0x15, 1, 0, architecture),
        f(0x06, 0, 0, 0x8000_0000),
        f(0x20, 0, 0, 0),
        f(0x35, 0, 1, 0x4000_0000),
        f(0x06, 0, 0, 0x8000_0000),
        f(0x15, 4, 0, socket),
        f(0x15, 3, 0, 425),
        f(0x15, 2, 0, 426),
        f(0x15, 1, 0, 427),
        f(0x06, 0, 0, 0x7fff_0000),
        f(0x06, 0, 0, 0x0005_0001),
    ])
}

/// A new ruleset handling every filesystem right through ABI 8 and `net` rights, with
/// signals and abstract Unix sockets scoped to its domain.
fn ruleset(net: u64) -> io::Result<OwnedFd> {
    if abi()? < 6 {
        return Err(unavailable(
            "workspace sandbox requires Landlock ABI 6 or newer",
        ));
    }
    let attr = RulesetAttr {
        handled_access_fs: (1 << 16) - 1,
        handled_access_net: net,
        scoped: 3,
    };
    // SAFETY: `attr` outlives the call and its size is passed with it.
    let fd = checked(unsafe {
        libc::syscall(
            CREATE_RULESET,
            &attr as *const RulesetAttr,
            std::mem::size_of::<RulesetAttr>(),
            0_u32,
        )
    })?;
    let fd = i32::try_from(fd).map_err(|_| unavailable("invalid ruleset descriptor"))?;
    // SAFETY: the kernel just returned this descriptor and nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Grants `rights` beneath `path` (file rights only for a file); a missing path is skipped.
fn allow(ruleset: &OwnedFd, path: &Path, rights: u64) -> io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
        .open(path)?;
    let rights = if path.is_dir() {
        rights
    } else {
        rights & FILE_RIGHTS
    };
    grant(ruleset, &file, rights)
}

/// Grants `rights` beneath the opened `file`, whatever its path now names.
fn grant(ruleset: &OwnedFd, file: &impl AsRawFd, rights: u64) -> io::Result<()> {
    let rule = PathBeneath {
        allowed_access: rights,
        parent_fd: file.as_raw_fd(),
    };
    // SAFETY: `rule` and the descriptor it names outlive the call.
    checked(unsafe {
        libc::syscall(
            ADD_RULE,
            ruleset.as_raw_fd(),
            1_u32,
            &rule as *const PathBeneath,
            0_u32,
        )
    })?;
    Ok(())
}

/// Builds the boundary for one session's chromedriver and Chromium: read the system and
/// font files, read and write `profile` (also its home) and `temporary`, and nothing else,
/// so a compromised browser cannot read another session's cookies or the app's files.
/// `/proc` stays readable, and writable for Chromium's own sandbox (its user namespace
/// `uid_map`/`gid_map`); Landlock still refuses ptrace, `/proc/<pid>/root` and other
/// processes' files outside this domain. Network is left to the egress proxy.
///
/// # Errors
/// When Landlock ABI 6 is unavailable or a rule cannot be added; the browser then never
/// starts unconfined.
pub fn prepare_browser(profile: &Path, temporary: &Path) -> io::Result<Prepared> {
    let profile = std::fs::canonicalize(profile)?;
    let temporary = std::fs::canonicalize(temporary)?;
    let ruleset = ruleset(0)?;
    allow(&ruleset, Path::new("/proc"), READ | (1 << 1))?;
    for path in [
        "/usr",
        "/bin",
        "/lib",
        "/lib64",
        "/sys",
        "/var/cache/fontconfig",
        "/etc/fonts",
        "/etc/chromium",
        "/etc/chromium.d",
        "/etc/ssl",
        "/etc/ca-certificates",
        "/etc/ld.so.cache",
        "/etc/localtime",
        "/etc/passwd",
        "/etc/group",
        "/etc/nsswitch.conf",
        "/etc/hosts",
        "/etc/resolv.conf",
        "/etc/host.conf",
        "/etc/gai.conf",
        "/etc/machine-id",
        "/etc/mime.types",
        "/etc/xdg",
        "/dev/random",
        "/dev/urandom",
    ] {
        allow(&ruleset, Path::new(path), READ)?;
    }
    allow(&ruleset, Path::new("/dev/null"), (1 << 1) | (1 << 2))?;
    allow(&ruleset, &profile, READ | WRITE)?;
    allow(&ruleset, &temporary, READ | WRITE)?;
    Ok(Prepared {
        ruleset,
        filter: None,
    })
}

/// Denies `socket(AF_UNIX, ...)`: file confinement alone does not mediate `connect`. The
/// architecture is checked and x32 calls refused before the socket domain is inspected.
fn unix_socket_filter() -> io::Result<[Filter; 11]> {
    let (architecture, socket) = if cfg!(target_arch = "x86_64") {
        (0xc000_003e, 41)
    } else if cfg!(target_arch = "aarch64") {
        (0xc000_00b7, 198)
    } else {
        return Err(unavailable(
            "Command socket fence requires a supported native architecture",
        ));
    };
    let f = |code, jt, jf, k| Filter { code, jt, jf, k };
    Ok([
        f(0x20, 0, 0, 4),
        f(0x15, 1, 0, architecture),
        f(0x06, 0, 0, 0x8000_0000),
        f(0x20, 0, 0, 0),
        f(0x35, 0, 1, 0x4000_0000),
        f(0x06, 0, 0, 0x8000_0000),
        f(0x15, 0, 3, socket),
        f(0x20, 0, 0, 16),
        f(0x15, 0, 1, 1),
        f(0x06, 0, 0, 0x0005_0001),
        f(0x06, 0, 0, 0x7fff_0000),
    ])
}

/// Keeps a process tree in its process group: `setsid` and `setpgid` fail with EPERM, so
/// stopping the group stops every process in it. The git tool adds it to the command
/// boundary; x32 and foreign-architecture calls are killed first, as in
/// [`unix_socket_filter`].
pub struct OneGroup(Vec<Filter>);

impl OneGroup {
    /// # Errors
    /// On an architecture the filter does not support.
    pub fn new() -> io::Result<Self> {
        let (architecture, setsid, setpgid) = if cfg!(target_arch = "x86_64") {
            (0xc000_003e, 112, 109)
        } else if cfg!(target_arch = "aarch64") {
            (0xc000_00b7, 157, 154)
        } else {
            return Err(unavailable(
                "Git process fence requires a supported native architecture",
            ));
        };
        let f = |code, jt, jf, k| Filter { code, jt, jf, k };
        Ok(Self(vec![
            f(0x20, 0, 0, 4),
            f(0x15, 1, 0, architecture),
            f(0x06, 0, 0, 0x8000_0000),
            f(0x20, 0, 0, 0),
            f(0x35, 0, 1, 0x4000_0000),
            f(0x06, 0, 0, 0x8000_0000),
            f(0x15, 1, 0, setsid),
            f(0x15, 0, 1, setpgid),
            f(0x06, 0, 0, 0x0005_0001),
            f(0x06, 0, 0, 0x7fff_0000),
        ]))
    }

    /// Adds the filter to the calling process. Call only between fork and exec, after
    /// [`Prepared::apply`], which sets no_new_privs.
    ///
    /// # Safety
    /// A raw system call on memory prepared before the fork, so it is safe in a forked child
    /// of a multi-threaded process.
    ///
    /// # Errors
    /// When the kernel refuses the filter; the program then never executes.
    pub unsafe fn apply(&self) -> io::Result<()> {
        let program = Program {
            // Ten instructions.
            len: self.0.len() as u16,
            filter: self.0.as_ptr(),
        };
        // SAFETY: prctl on a filter program that outlives the call.
        if unsafe { libc::prctl(libc::PR_SET_SECCOMP, 2, &program as *const Program, 0, 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Prepared {
    /// Confines the calling process. Call only between fork and exec (`pre_exec`).
    ///
    /// # Safety
    /// Every step is a raw system call on memory prepared before the fork, so it is safe
    /// in a forked child of a multi-threaded process.
    ///
    /// # Errors
    /// When any step fails; the command then never executes.
    pub unsafe fn apply(&self) -> io::Result<()> {
        // SAFETY: plain prctl/syscall calls on prepared, live memory (see above).
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            checked(libc::syscall(
                RESTRICT_SELF,
                self.ruleset.as_raw_fd(),
                0_u32,
            ))?;
            if let Some(filter) = &self.filter {
                let program = Program {
                    // The filters above have 11 or 12 instructions.
                    len: filter.len() as u16,
                    filter: filter.as_ptr(),
                };
                if libc::prctl(libc::PR_SET_SECCOMP, 2, &program as *const Program, 0, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }
}
