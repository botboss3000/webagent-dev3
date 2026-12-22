//! The boot planner makes itself non-dumpable (`serve`), so it needs a launcher whose filter
//! allows `PR_SET_DUMPABLE` 0 (Host Admin `boot_launcher_update`). Under an older launcher that
//! refuses the call it must refuse to start rather than run dumpable; this is also why reverting
//! the launcher after this change fails the boot host's health check (docs/security-spec.md DATA-10).
#![allow(clippy::unwrap_used)]
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

/// Run `program` with a seccomp filter that refuses only `prctl(PR_SET_DUMPABLE, ..)` with
/// EPERM (what the old launcher's filter does to that call), close its input at once, and
/// return its exit status: a service past its isolation sees end of input and exits cleanly.
pub fn status_under_old_filter(program: &str) -> std::process::ExitStatus {
    let filter: Vec<libc::sock_filter> = vec![
        libc::sock_filter {
            code: 0x20,
            jt: 0,
            jf: 0,
            k: 0,
        }, // syscall number
        libc::sock_filter {
            code: 0x15,
            jt: 0,
            jf: 3,
            k: 157,
        }, // prctl? else allow
        libc::sock_filter {
            code: 0x20,
            jt: 0,
            jf: 0,
            k: 16,
        }, // option
        libc::sock_filter {
            code: 0x15,
            jt: 0,
            jf: 1,
            k: 4,
        }, // PR_SET_DUMPABLE? else allow
        libc::sock_filter {
            code: 0x06,
            jt: 0,
            jf: 0,
            k: 0x0005_0001,
        }, // EPERM
        libc::sock_filter {
            code: 0x06,
            jt: 0,
            jf: 0,
            k: 0x7fff_0000,
        }, // allow
    ];
    let mut command = Command::new(program);
    command
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: only prctl system calls between fork and exec, on a filter vector allocated in
    // the parent and kept alive by the closure; nothing is allocated in the child.
    unsafe {
        command.pre_exec(move || {
            let program = libc::sock_fprog {
                len: filter.len() as u16,
                filter: filter.as_ptr() as *mut libc::sock_filter,
            };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &program as *const libc::sock_fprog,
                ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.status().unwrap()
}

#[test]
fn boot_planner_refuses_to_start_when_its_launcher_refuses_the_dumpable_call() {
    let status = status_under_old_filter(env!("CARGO_BIN_EXE_webagent-boot-service"));
    assert!(!status.success(), "boot planner ran without becoming non-dumpable: {status}");
}
