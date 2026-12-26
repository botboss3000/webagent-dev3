//! Whether the build broker is asleep (build-service/README.md "Sleep when idle").
//!
//! With nothing to build, the broker's supervisor ends the broker process and leaves
//! [`MARKER`] beside the broker's socket until it starts it again. Any request wakes the
//! broker, so the app's background watches must not ask it anything meanwhile: it sleeps
//! only when it has nothing for them. What a person or an agent asks for is always sent.
use std::path::Path;

/// The file beside `build.sock` that exists while the broker sleeps.
pub const MARKER: &str = "asleep.json";

/// Whether the broker listening on `socket` is asleep; `false` when that cannot be told.
#[must_use]
pub fn asleep(socket: &Path) -> bool {
    socket.with_file_name(MARKER).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_marker_beside_the_socket_means_asleep() {
        let folder = std::env::temp_dir().join(format!("broker-sleep-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let socket = folder.join("build.sock");
        assert!(!asleep(&socket));
        std::fs::write(folder.join(MARKER), b"{}").unwrap();
        assert!(asleep(&socket));
        assert!(!asleep(&folder.join("missing").join("build.sock")));
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(!asleep(&socket));
    }
}
