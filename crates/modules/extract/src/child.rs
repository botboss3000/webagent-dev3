//! The child side, `webagent-v3 --extract KIND`: the very first thing `main` does for this
//! argument, before any app start-up (no settings, keys or database). The parent has already
//! cleared the environment, closed every other descriptor and set the resource limits; this
//! side shuts the process into a system-call allowlist before reading the first byte, so a
//! parser bug cannot open a file, a socket, a process or a program.
use std::io::{Read, Write};

/// Largest input read from stdin; the upload limit is lower.
const MAX_INPUT: u64 = 256 * 1024 * 1024;

/// Runs one extraction and returns the exit code the parent maps to a line.
pub fn run(kind: Option<String>) -> i32 {
    if confine().is_err() {
        return 2;
    }
    let Some(kind) = kind.as_deref().and_then(crate::Kind::from_arg) else {
        return 2;
    };
    let mut input = Vec::new();
    if std::io::stdin()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut input)
        .is_err()
        || input.len() as u64 > MAX_INPUT
    {
        return crate::Failure::TooLarge as i32;
    }
    match crate::extract(kind, &input) {
        Ok(text) => {
            let mut out = std::io::stdout().lock();
            if out
                .write_all(text.as_bytes())
                .and_then(|()| out.flush())
                .is_err()
            {
                return 3;
            }
            0
        }
        Err(failure) => failure as i32,
    }
}

/// No new privileges, then a seccomp allowlist: memory, reading stdin, writing stdout and
/// stderr, and ending. Any other call (open, socket, clone, fork, execve, ...) kills the process.
#[cfg(target_os = "linux")]
pub fn confine() -> std::io::Result<()> {
    use libc::{sock_filter, sock_fprog};
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;
    let allowed: &[libc::c_long] = &[
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_mprotect,
        libc::SYS_brk,
        libc::SYS_madvise,
        libc::SYS_futex,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_rt_sigreturn,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigaction,
        libc::SYS_sigaltstack,
        libc::SYS_getrandom,
        libc::SYS_clock_gettime,
        libc::SYS_sched_yield,
    ];
    let stmt = |code: u16, k: u32| sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    };
    let jump = |k: u32, jt: u8, jf: u8| sock_filter {
        code: 0x15,
        jt,
        jf,
        k,
    };
    let mut program = vec![
        stmt(0x20, 4), // arch
        jump(ARCH, 1, 0),
        stmt(0x06, 0x8000_0000), // kill process
        stmt(0x20, 0),           // syscall number
    ];
    let count = allowed.len();
    for (index, number) in allowed.iter().enumerate() {
        // Match: jump to the ALLOW at the end; else fall through to the next test.
        program.push(jump(*number as u32, (count - index) as u8, 0));
    }
    program.push(stmt(0x06, 0x8000_0000));
    program.push(stmt(0x06, 0x7fff_0000));
    let fprog = sock_fprog {
        len: program.len() as u16,
        filter: program.as_mut_ptr(),
    };
    // SAFETY: plain prctl calls; `fprog` and `program` outlive them.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &fprog as *const sock_fprog,
            ) != 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Fail closed: no extraction without the filter.
#[cfg(not(target_os = "linux"))]
pub fn confine() -> std::io::Result<()> {
    Err(std::io::Error::other("unsupported"))
}
