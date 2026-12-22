//! GATE-HOLD test support: lets a test act while a run step has let the gate go for a
//! read-only window of its preparation (`run.rs`, `release_window`), then lets it go on.
//! Compiled only for tests; production steps never wait here.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tokio::sync::{mpsc, oneshot};

use super::step_counters::Part;

/// One opened window: the part it opened in, and the acknowledgement the step waits for.
pub type Opened = (Part, oneshot::Sender<()>);

fn probes() -> &'static Mutex<HashMap<String, mpsc::UnboundedSender<Opened>>> {
    static PROBES: OnceLock<Mutex<HashMap<String, mpsc::UnboundedSender<Opened>>>> =
        OnceLock::new();
    PROBES.get_or_init(Mutex::default)
}

/// Report every window run `run_id` opens; each waits until its acknowledgement is sent or
/// dropped.
pub fn watch(run_id: &str) -> mpsc::UnboundedReceiver<Opened> {
    let (sender, receiver) = mpsc::unbounded_channel();
    probes()
        .lock()
        .expect("window probes")
        .insert(run_id.to_owned(), sender);
    receiver
}

/// Called by the step once the gate is let go for a window.
pub(crate) async fn opened(run_id: &str, part: Part) {
    let sender = probes().lock().expect("window probes").get(run_id).cloned();
    if let Some(sender) = sender {
        let (ack, wait) = oneshot::channel();
        if sender.send((part, ack)).is_ok() {
            let _ = wait.await;
        }
    }
}
