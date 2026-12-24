//! The parent side: start `PROGRAM --extract KIND` with an empty environment, only
//! descriptors 0, 1 and 2, resource limits set before it runs, a 30 s wall clock, and at
//! most `MAX_OUTPUT + 1` bytes read back. Its stderr is drained, capped and never shown.
//! The result comes from the exit code alone; the child's own words are never used.
use crate::{Failure, Kind, MAX_OUTPUT};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const WALL: Duration = Duration::from_secs(30);
const CPU_SECONDS: u64 = 20;
const MEMORY: u64 = 512 * 1024 * 1024;
/// Readers running at once in this process (each may use `MEMORY`); a burst of uploads waits.
pub const AT_ONCE: usize = 2;
/// How long an upload waits for a free reader before it is stored as `busy`.
pub const QUEUE_WAIT: Duration = Duration::from_secs(20);

/// Running readers and the accounts they read for. A person reads one document at a time,
/// so one account cannot hold both places; waiting for one's own turn holds no place.
struct Readers {
    running: usize,
    owners: Vec<String>,
}
static READERS: std::sync::Mutex<Readers> = std::sync::Mutex::new(Readers {
    running: 0,
    owners: Vec::new(),
});
static FREED: std::sync::Condvar = std::sync::Condvar::new();

fn readers() -> std::sync::MutexGuard<'static, Readers> {
    READERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of the `AT_ONCE` reader places, held for `owner`; given back when dropped, on every
/// way out (a failed read, a panic, or a request the browser dropped).
pub struct Place(String);

impl Drop for Place {
    fn drop(&mut self) {
        let mut readers = readers();
        readers.running -= 1;
        if let Some(at) = readers.owners.iter().position(|o| *o == self.0) {
            readers.owners.swap_remove(at);
        }
        FREED.notify_all();
    }
}

/// Wait at most `wait` for a reader place for `owner`: a free place, and no other read of
/// `owner`'s running. After `wait` the document is stored as `busy`.
pub fn place(owner: &str, wait: Duration) -> Result<Place, Failure> {
    let deadline = Instant::now() + wait;
    let mut readers = readers();
    while readers.running >= AT_ONCE || readers.owners.iter().any(|o| o == owner) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Failure::Busy);
        }
        readers = FREED
            .wait_timeout(readers, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    readers.running += 1;
    readers.owners.push(owner.to_owned());
    Ok(Place(owner.to_owned()))
}

/// Extract `bytes` in an isolated child of this executable.
/// `owner` is the uploader's account id (one read at a time per account).
pub fn run(kind: Kind, bytes: &[u8], owner: &str) -> Result<String, Failure> {
    let _place = place(owner, QUEUE_WAIT)?;
    let program = std::env::current_exe().map_err(|_| Failure::Damaged)?;
    let arg = match kind {
        Kind::Pdf => "pdf",
        Kind::Docx => "docx",
        Kind::Odt => "odt",
        Kind::Sheet => "sheet",
        Kind::Xlsx => "xlsx",
    };
    let output = run_program(&program, &["--extract", arg], bytes)?;
    String::from_utf8(output).map_err(|_| Failure::Damaged)
}

/// Run `program args` confined as above and return its stdout on exit 0.
pub fn run_program(program: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>, Failure> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: only async-signal-safe calls (setrlimit, close_range) between fork and exec.
    unsafe {
        command.pre_exec(|| {
            let limit = |resource, value: u64| {
                let rl = libc::rlimit {
                    rlim_cur: value,
                    rlim_max: value,
                };
                if libc::setrlimit(resource, &rl) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            };
            limit(libc::RLIMIT_CPU, CPU_SECONDS)?;
            limit(libc::RLIMIT_AS, MEMORY)?;
            limit(libc::RLIMIT_FSIZE, 0)?;
            limit(libc::RLIMIT_CORE, 0)?;
            limit(libc::RLIMIT_NOFILE, 8)?;
            // Every descriptor above stderr goes, inherited or not.
            if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|_| Failure::Damaged)?;
    let mut stdin = child.stdin.take().ok_or(Failure::Damaged)?;
    let mut stdout = child.stdout.take().ok_or(Failure::Damaged)?;
    let mut stderr = child.stderr.take().ok_or(Failure::Damaged)?;
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = (&mut stdout)
            .take(MAX_OUTPUT as u64 + 1)
            .read_to_end(&mut out);
        out
    });
    let drain = std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = (&mut stderr).take(4096).read_to_end(&mut sink);
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= WALL => break None,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break None,
        }
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::TooLarge);
    };
    let _ = writer.join();
    let output = reader.join().unwrap_or_default();
    let _ = drain.join();
    if output.len() > MAX_OUTPUT {
        return Err(Failure::TooLarge);
    }
    match status.code() {
        Some(0) => Ok(output),
        Some(10) => Err(Failure::Damaged),
        Some(11) => Err(Failure::Encrypted),
        Some(12) => Err(Failure::NoText),
        Some(13) => Err(Failure::TooLarge),
        // Killed by the filter or a limit, or anything else: one plain line, never its text.
        _ => Err(Failure::Damaged),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_environment_and_open_files_are_not_visible_in_the_child() {
        // SAFETY: tests in this file do not read the environment concurrently.
        unsafe { std::env::set_var("EXTRACT_PARENT_SECRET", "visible") };
        let file = std::fs::File::open("/etc/hostname")
            .or_else(|_| std::fs::File::open("/proc/self/stat"))
            .unwrap();
        // A descriptor without close-on-exec, as a careless parent might hold.
        let leaked = unsafe { libc::dup(std::os::fd::AsRawFd::as_raw_fd(&file)) };
        assert!(leaked > 2);
        let out = run_program(
            Path::new("/bin/sh"),
            &[
                "-c",
                "printf 'env=%s\\n' \"$EXTRACT_PARENT_SECRET\"; ls /proc/self/fd",
            ],
            b"",
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("env=\n"), "{out}");
        let fds: Vec<&str> = out.lines().skip(1).collect();
        // ls itself opens one descriptor for the directory listing.
        assert!(
            fds.iter().all(|fd| fd.parse::<i32>().is_ok_and(|n| n <= 3)),
            "{out}"
        );
        assert!(
            !fds.contains(&leaked.to_string().as_str()) || leaked == 3,
            "{out}"
        );
        unsafe { libc::close(leaked) };
    }

    /// One test, since the places are process-wide and tests run side by side.
    #[test]
    fn reader_places_two_at_once_and_one_per_account() {
        let first = place("a", Duration::ZERO).unwrap();
        // Another person's document is read at once; the same person's second one waits.
        let second = place("b", Duration::ZERO).unwrap();
        drop(second);
        assert_eq!(
            place("a", Duration::from_millis(50)).err(),
            Some(Failure::Busy)
        );
        let own = std::thread::spawn(|| place("a", Duration::from_secs(5)).map(drop));
        std::thread::sleep(Duration::from_millis(50));
        // Waiting for one's own turn holds no place: "b" still gets one at once.
        let other = place("b", Duration::ZERO).unwrap();
        assert_eq!(
            place("c", Duration::from_millis(50)).err(),
            Some(Failure::Busy)
        );
        drop(first);
        assert_eq!(own.join().unwrap(), Ok(()));
        drop(other);
        // Three small files from one person are all read, one after another.
        let files: Vec<_> = (0..3)
            .map(|_| {
                std::thread::spawn(|| {
                    let held = place("p", Duration::from_secs(5))?;
                    std::thread::sleep(Duration::from_millis(30));
                    drop(held);
                    Ok::<(), Failure>(())
                })
            })
            .collect();
        for file in files {
            assert_eq!(file.join().unwrap(), Ok(()));
        }
        // A failed read gives its place back (Drop also runs when a reader panics).
        let failed = || -> Result<(), Failure> {
            let _held = place("f", Duration::ZERO)?;
            Err(Failure::Damaged)
        };
        assert_eq!(failed(), Err(Failure::Damaged));
        drop(place("f", Duration::ZERO).unwrap());
        assert_eq!(readers().running, 0);
    }

    #[test]
    fn output_past_the_cap_and_exit_codes_decide_the_result() {
        let big = format!("head -c {} /dev/zero", MAX_OUTPUT + 10);
        assert_eq!(
            run_program(Path::new("/bin/sh"), &["-c", &big], b""),
            Err(Failure::TooLarge)
        );
        assert_eq!(
            run_program(Path::new("/bin/sh"), &["-c", "exit 12"], b""),
            Err(Failure::NoText)
        );
        assert_eq!(
            run_program(Path::new("/bin/sh"), &["-c", "echo lies >&2; exit 99"], b""),
            Err(Failure::Damaged)
        );
    }
}
