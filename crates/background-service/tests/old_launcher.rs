//! A secret-holding service must refuse to start when its launcher refuses
//! `prctl(PR_SET_DUMPABLE, 0)` (only the boot planner may keep the dumpable flag).
#![allow(clippy::unwrap_used)]
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

#[test]
fn service_refuses_to_start_when_the_dumpable_call_is_refused() {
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
    let mut command = Command::new(env!("CARGO_BIN_EXE_webagent-background-service"));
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
    let status = command.status().unwrap();
    assert!(
        !status.success(),
        "a secret-holding service started without clearing its dumpable flag"
    );
}
