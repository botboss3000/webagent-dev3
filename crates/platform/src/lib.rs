//! Unix file and path extension traits under the same names on every platform.
//!
//! On Unix these are the standard library's traits. Elsewhere (Windows) they are
//! stand-ins for a single-user install: the current user owns every file (owner and
//! group 0), modes follow the read-only flag, and device and inode numbers are 0, so
//! code that compares them treats every file alike. Code that needs the real Unix
//! security model (workspace sandbox, UID checks between processes) stays Unix-only.

pub mod egress;
pub mod secret;

pub mod fs {
    #[cfg(unix)]
    pub use std::os::unix::fs::{
        symlink, DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt,
    };

    #[cfg(not(unix))]
    pub use self::other::*;

    #[cfg(not(unix))]
    mod other {
        use std::time::UNIX_EPOCH;

        fn since_epoch(time: std::io::Result<std::time::SystemTime>) -> (i64, i64) {
            time.ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or((0, 0), |since| {
                    (since.as_secs() as i64, i64::from(since.subsec_nanos()))
                })
        }

        fn mode_of(directory: bool, readonly: bool) -> u32 {
            let kind = if directory { 0o040_000 } else { 0o100_000 };
            let access = match (directory, readonly) {
                (true, _) => 0o700,
                (false, true) => 0o400,
                (false, false) => 0o600,
            };
            kind | access
        }

        pub trait MetadataExt {
            fn dev(&self) -> u64;
            fn ino(&self) -> u64;
            fn mode(&self) -> u32;
            fn nlink(&self) -> u64;
            fn uid(&self) -> u32;
            fn gid(&self) -> u32;
            fn mtime(&self) -> i64;
            fn mtime_nsec(&self) -> i64;
            fn ctime(&self) -> i64;
            fn ctime_nsec(&self) -> i64;
        }

        impl MetadataExt for std::fs::Metadata {
            fn dev(&self) -> u64 {
                0
            }
            fn ino(&self) -> u64 {
                0
            }
            fn mode(&self) -> u32 {
                mode_of(self.is_dir(), self.permissions().readonly())
            }
            fn nlink(&self) -> u64 {
                1
            }
            fn uid(&self) -> u32 {
                0
            }
            fn gid(&self) -> u32 {
                0
            }
            fn mtime(&self) -> i64 {
                since_epoch(self.modified()).0
            }
            fn mtime_nsec(&self) -> i64 {
                since_epoch(self.modified()).1
            }
            fn ctime(&self) -> i64 {
                self.mtime()
            }
            fn ctime_nsec(&self) -> i64 {
                self.mtime_nsec()
            }
        }

        pub trait PermissionsExt {
            fn mode(&self) -> u32;
            fn set_mode(&mut self, mode: u32);
            fn from_mode(mode: u32) -> Self;
        }

        impl PermissionsExt for std::fs::Permissions {
            fn mode(&self) -> u32 {
                mode_of(false, self.readonly())
            }
            fn set_mode(&mut self, mode: u32) {
                self.set_readonly(mode & 0o200 == 0);
            }
            fn from_mode(mode: u32) -> Self {
                // `Permissions` has no constructor off Unix; a temporary file's carries
                // the platform default, then the read-only flag follows `mode`.
                let mut permissions = std::env::temp_dir()
                    .metadata()
                    .map(|info| info.permissions())
                    .expect("temporary folder metadata");
                permissions.set_readonly(mode & 0o200 == 0);
                permissions
            }
        }

        pub trait OpenOptionsExt {
            fn mode(&mut self, mode: u32) -> &mut Self;
            fn custom_flags(&mut self, flags: i32) -> &mut Self;
        }

        impl OpenOptionsExt for std::fs::OpenOptions {
            fn mode(&mut self, _mode: u32) -> &mut Self {
                self
            }
            fn custom_flags(&mut self, _flags: i32) -> &mut Self {
                self
            }
        }

        pub trait DirBuilderExt {
            fn mode(&mut self, mode: u32) -> &mut Self;
        }

        impl DirBuilderExt for std::fs::DirBuilder {
            fn mode(&mut self, _mode: u32) -> &mut Self {
                self
            }
        }

        pub trait FileTypeExt {
            fn is_socket(&self) -> bool;
        }

        impl FileTypeExt for std::fs::FileType {
            fn is_socket(&self) -> bool {
                false
            }
        }
    }
}

/// Make a folder's entries (a new or renamed file) durable. Unix syncs the folder;
/// Windows cannot open a folder as a file and NTFS journals its entries, so it does nothing.
pub fn sync_dir(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// The user this program acts as; `None` where the system has no such number.
#[must_use]
pub fn user_id() -> Option<u32> {
    #[cfg(unix)]
    {
        // SAFETY: geteuid takes no arguments and cannot fail.
        Some(unsafe { libc::geteuid() })
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Bytes this program may still write to the disk that holds `path`; `None` where the system does
/// not tell.
pub fn free_space(path: &std::path::Path) -> std::io::Result<Option<u64>> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: an all-zero `statvfs` is a valid value of this plain C struct.
        let mut found: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `path` ends with a NUL byte and `found` is writable for the whole call.
        if unsafe { libc::statvfs(path.as_ptr(), &mut found) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        #[allow(clippy::unnecessary_cast)] // The field types differ between systems.
        let bytes = (found.f_bavail as u64).saturating_mul(found.f_frsize as u64);
        Ok(Some(bytes))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(None)
    }
}

/// Give `original` a second name `link`, failing like `hard_link` (for example
/// `AlreadyExists`). Where links are forbidden (the Android app sandbox) the file is
/// copied instead; callers only use this for files that are not changed afterwards.
pub fn link_or_copy(original: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    match std::fs::hard_link(original, link) {
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
            ) =>
        {
            // Copy beside the target first, so a crash never leaves a partial file there.
            if link.exists() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            let mut partial = link.as_os_str().to_owned();
            partial.push(".partial");
            let partial = std::path::PathBuf::from(partial);
            std::fs::copy(original, &partial)?;
            if link.exists() {
                let _ = std::fs::remove_file(&partial);
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(&partial, link)
        }
        result => result,
    }
}

pub mod process {
    /// Raise this process's soft open-file limit to its hard limit and return the new soft
    /// limit. Each user's database holds files for every pooled connection (database, WAL and
    /// shared memory), so a server with hundreds of accounts needs far more than the 1024
    /// that containers start with; past it, opens fail with "unable to open database file".
    /// Returns `None` where the limit cannot be read or changed (and on non-Unix systems).
    #[cfg(unix)]
    pub fn raise_open_file_limit() -> Option<u64> {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit and setrlimit only read and write the struct passed to them.
        unsafe {
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
                return None;
            }
            if limit.rlim_cur < limit.rlim_max {
                let raised = libc::rlimit {
                    rlim_cur: limit.rlim_max,
                    rlim_max: limit.rlim_max,
                };
                if libc::setrlimit(libc::RLIMIT_NOFILE, &raised) == 0 {
                    limit.rlim_cur = limit.rlim_max;
                }
            }
        }
        // `rlim_t` is 32 bits on 32-bit targets, so the cast is needed there.
        #[allow(clippy::unnecessary_cast)]
        let soft = limit.rlim_cur as u64;
        Some(soft)
    }

    #[cfg(not(unix))]
    pub fn raise_open_file_limit() -> Option<u64> {
        None
    }

    /// Ask the child process `pid` to stop (SIGTERM), as a container stop asks the loop: it
    /// drains its runs and exits. The loop supervisor forwards a stop to its loops with it.
    #[cfg(unix)]
    pub fn request_stop(pid: u32) -> std::io::Result<()> {
        let pid = libc::pid_t::try_from(pid)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        // SAFETY: kill only sends a signal to the given process; no memory is shared.
        if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    #[cfg(not(unix))]
    pub fn request_stop(_pid: u32) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    /// Keep this process's memory (decrypted messages, keys, tokens) out of crash dumps.
    /// Sets the core-file limit to 0, soft and hard, so neither this process nor anything it
    /// starts can raise it again; with `non_dumpable` (Linux) also marks the process
    /// non-dumpable, which stops the kernel from dumping it at all, even to a piped
    /// `core_pattern` handler that ignores the core limit, and stops other processes of the
    /// same user from attaching to it or reading its memory through `/proc`. Non-dumpable
    /// makes `/proc/self/*` owned by root: the process can still read its own `status`,
    /// `fd`, `maps` and `smaps`, but no longer `io` or write `oom_score_adj`; a child keeps
    /// the flag until it runs `exec`. Call it as the first statement of `main`.
    #[cfg(unix)]
    pub fn keep_memory_out_of_dumps(non_dumpable: bool) -> std::io::Result<()> {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: setrlimit only reads the struct passed to it.
        if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            // prctl is variadic: pass full-width zeros, not 32-bit `0` literals whose upper
            // register half the calling convention leaves undefined.
            let zero: libc::c_ulong = 0;
            if non_dumpable {
                // SAFETY: prctl with constant integer options; it changes only this process's flag.
                let set = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, zero, zero, zero, zero) };
                if set != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let _ = non_dumpable;
        Ok(())
    }

    /// Take the secret environment variable `name` out of this process: its value is
    /// returned in a wiping holder, its bytes in the environment block (the copy
    /// `/proc/PID/environ` shows) are overwritten with zeros in place, and the variable is
    /// removed, so processes started later do not inherit it. `None` when it is not set.
    ///
    /// # Safety
    ///
    /// No other thread may exist: the environment is read and written without a lock any
    /// other thread would honour (call it at the top of `main`, before any runtime starts).
    #[cfg(unix)]
    pub unsafe fn take_environment_secret(
        name: &std::ffi::CStr,
    ) -> Option<crate::secret::SecretBytes> {
        use std::os::unix::ffi::OsStringExt;
        let key = std::ffi::OsStr::new(name.to_str().ok()?);
        let value = crate::secret::SecretBytes::new(std::env::var_os(key)?.into_vec());
        // SAFETY: single-threaded by the caller's contract. getenv points at the value's
        // NUL-terminated bytes inside the writable environment block (the initial block on
        // the stack, or libc's own copy after a setenv); the NUL is left in place.
        unsafe {
            let bytes = libc::getenv(name.as_ptr());
            if !bytes.is_null() {
                for offset in 0..libc::strlen(bytes) {
                    std::ptr::write_volatile(bytes.add(offset), 0);
                }
            }
            std::env::remove_var(key);
        }
        Some(value)
    }

    #[cfg(not(unix))]
    pub unsafe fn take_environment_secret(
        name: &std::ffi::CStr,
    ) -> Option<crate::secret::SecretBytes> {
        let key = name.to_str().ok()?;
        let value = std::env::var(key).ok()?;
        // SAFETY: single-threaded by the caller's contract.
        unsafe { std::env::remove_var(key) };
        Some(value.into())
    }

    /// No core files outside Unix; Windows error reporting is configured by the system.
    #[cfg(not(unix))]
    pub fn keep_memory_out_of_dumps(_non_dumpable: bool) -> std::io::Result<()> {
        Ok(())
    }

    #[cfg(all(test, target_os = "linux"))]
    mod tests {
        #![allow(clippy::unwrap_used)]
        use super::keep_memory_out_of_dumps;
        use std::process::Command;

        /// Set in the child test process that applies the setting to itself.
        const PROBE: &str = "WEBAGENT_PLATFORM_DUMP_PROBE";

        fn core_limit() -> (libc::rlim_t, libc::rlim_t) {
            let mut limit = libc::rlimit {
                rlim_cur: 1,
                rlim_max: 1,
            };
            // SAFETY: getrlimit only writes the struct passed to it.
            let read = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) };
            assert_eq!(read, 0);
            (limit.rlim_cur, limit.rlim_max)
        }

        /// Taking a secret variable returns its value, removes it, and leaves zeros, not
        /// the value, in this process's environment block; a started process does not get it.
        #[test]
        fn a_taken_environment_secret_is_gone_and_wiped() {
            const NAME: &std::ffi::CStr = c"WEBAGENT_PLATFORM_SECRET_PROBE";
            if std::env::var_os("WEBAGENT_PLATFORM_SECRET_CHILD").is_some() {
                // SAFETY: this child runs the one test with one test thread.
                let taken = unsafe { super::take_environment_secret(NAME) }.unwrap();
                assert_eq!(taken.expose(), b"synthetic-value-0123456789");
                assert!(std::env::var_os("WEBAGENT_PLATFORM_SECRET_PROBE").is_none());
                let environ = std::fs::read("/proc/self/environ").unwrap();
                assert!(!environ
                    .windows(b"synthetic-value".len())
                    .any(|w| w == b"synthetic-value"));
                let started = Command::new("/usr/bin/env").output().unwrap();
                assert!(!String::from_utf8_lossy(&started.stdout).contains("SECRET_PROBE"));
                // SAFETY: as above.
                assert!(unsafe { super::take_environment_secret(NAME) }.is_none());
                return;
            }
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "process::tests::a_taken_environment_secret_is_gone_and_wiped",
                    "--test-threads=1",
                ])
                .env("WEBAGENT_PLATFORM_SECRET_CHILD", "1")
                .env(
                    "WEBAGENT_PLATFORM_SECRET_PROBE",
                    "synthetic-value-0123456789",
                )
                .output()
                .unwrap();
            assert!(
                child.status.success(),
                "probe failed: {}{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        }

        /// The limits are applied in a separate process (this test binary run again with
        /// only this test), so the test harness and the other tests keep theirs. The child
        /// checks the core limit, the dumpable flag, that the reads the app makes of its own
        /// `/proc` still work, and that a process it starts inherits the core limit, hard
        /// limit included, so it cannot raise it again.
        #[test]
        fn a_started_process_has_no_core_file_and_is_not_dumpable() {
            if std::env::var_os(PROBE).is_some() {
                keep_memory_out_of_dumps(true).unwrap();
                assert_eq!(core_limit(), (0, 0));
                // SAFETY: PR_GET_DUMPABLE only returns the flag.
                let dumpable = unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) };
                assert_eq!(dumpable, 0);
                let status = std::fs::read_to_string("/proc/self/status").unwrap();
                assert!(status.contains("Threads:") && status.contains("RssAnon:"));
                assert!(std::fs::read_dir("/proc/self/fd").unwrap().count() > 0);
                let started = Command::new("/bin/sh")
                    .args(["-c", "ulimit -c; ulimit -H -c"])
                    .output()
                    .unwrap();
                assert_eq!(String::from_utf8_lossy(&started.stdout), "0\n0\n");
                return;
            }
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "process::tests::a_started_process_has_no_core_file_and_is_not_dumpable",
                    "--test-threads=1",
                ])
                .env(PROBE, "1")
                .output()
                .unwrap();
            assert!(
                child.status.success(),
                "probe failed: {}{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            // The probe really ran (a filter that matched nothing would also succeed).
            assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        }
    }
}

pub mod ffi {
    #[cfg(unix)]
    pub use std::os::unix::ffi::OsStrExt;

    /// The platform's encoded bytes (WTF-8 on Windows), equal to the Unix bytes for
    /// valid UTF-8 names.
    #[cfg(not(unix))]
    pub trait OsStrExt {
        fn as_bytes(&self) -> &[u8];
    }

    #[cfg(not(unix))]
    impl OsStrExt for std::ffi::OsStr {
        fn as_bytes(&self) -> &[u8] {
            self.as_encoded_bytes()
        }
    }
}

pub mod ipc {
    //! Local connections to a sibling process: Unix sockets on Unix, named pipes on
    //! Windows, where a socket path maps to the pipe [`pipe_name`] gives it.
    use std::{io, path::Path};

    #[cfg(unix)]
    pub type LocalStream = tokio::net::UnixStream;
    #[cfg(windows)]
    pub type LocalStream = tokio::net::windows::named_pipe::NamedPipeClient;

    #[cfg(unix)]
    pub async fn connect(path: &Path) -> io::Result<LocalStream> {
        tokio::net::UnixStream::connect(path).await
    }

    #[cfg(windows)]
    pub async fn connect(path: &Path) -> io::Result<LocalStream> {
        tokio::net::windows::named_pipe::ClientOptions::new().open(pipe_name(path))
    }

    /// The pipe standing for a socket path: `\\.\pipe\webagent-` and the path with every
    /// character outside `[A-Za-z0-9._-]` turned into `-`, cut to the 256-character limit.
    #[must_use]
    pub fn pipe_name(path: &Path) -> String {
        let flat: String = path
            .to_string_lossy()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let mut name = format!(r"\\.\pipe\webagent-{flat}");
        name.truncate(256);
        name
    }
}

pub mod signal {
    //! The service manager's stop request: SIGTERM on Unix. Windows has no such signal
    //! for a background app; its window or Ctrl-C (handled by callers) stops it.

    #[cfg(unix)]
    pub struct Terminate(tokio::signal::unix::Signal);
    #[cfg(not(unix))]
    pub struct Terminate;

    /// Starts listening for the stop request.
    pub fn terminate() -> std::io::Result<Terminate> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            Ok(Terminate(signal(SignalKind::terminate())?))
        }
        #[cfg(not(unix))]
        {
            Ok(Terminate)
        }
    }

    impl Terminate {
        /// Waits for the next stop request.
        pub async fn recv(&mut self) {
            #[cfg(unix)]
            {
                self.0.recv().await;
            }
            #[cfg(not(unix))]
            {
                std::future::pending::<()>().await;
            }
        }
    }
}

pub mod watch;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    #[cfg(unix)]
    #[test]
    // `rlim_t` is 32 bits on 32-bit targets, so the cast is needed there.
    #[allow(clippy::unnecessary_cast)]
    fn open_file_limit_is_raised_to_the_hard_limit() {
        let raised = super::process::raise_open_file_limit().expect("limit readable");
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit only writes the struct passed to it.
        let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
        assert_eq!(read, 0);
        assert_eq!(raised, limit.rlim_cur as u64);
        assert_eq!(limit.rlim_cur, limit.rlim_max);
    }

    #[test]
    fn link_or_copy_names_the_file_once() {
        let dir = std::env::temp_dir().join(format!("platform-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (original, link) = (dir.join("original"), dir.join("link"));
        std::fs::write(&original, b"bytes").unwrap();
        let _ = std::fs::remove_file(&link);
        super::link_or_copy(&original, &link).unwrap();
        assert_eq!(std::fs::read(&link).unwrap(), b"bytes");
        let again = super::link_or_copy(&original, &link).unwrap_err();
        assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
