//! Which chats an outside agent waits in at this moment for an answer of its person. The page
//! behind its link then says that it goes on by itself, instead of asking the person to go back
//! and tell it. A guess that helps the wording only, so it is kept in memory.
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long after one call ends the next may follow: an assistant thinks in between.
const PAUSE: Duration = Duration::from_secs(20);

/// By chat: the calls that wait now, and when the last one began or ended.
static CHATS: Mutex<Option<HashMap<String, (usize, Instant)>>> = Mutex::new(None);

/// A call that waits; it counts until this is dropped, and [`PAUSE`] longer.
#[must_use]
pub struct Following(String);

/// An outside agent now waits in chat `sid`.
pub fn following(sid: &str) -> Following {
    with(|chats| {
        chats.retain(|_, (calls, at)| *calls > 0 || at.elapsed() < PAUSE);
        chats
            .entry(sid.to_owned())
            .and_modify(|(calls, _)| *calls += 1)
            .or_insert((1, Instant::now()));
    });
    Following(sid.to_owned())
}

impl Drop for Following {
    fn drop(&mut self) {
        with(|chats| {
            if let Some((calls, at)) = chats.get_mut(&self.0) {
                *calls = calls.saturating_sub(1);
                *at = Instant::now();
            }
        });
    }
}

/// Whether the outside agent of chat `sid` waits, or did a moment ago.
pub(crate) fn followed(sid: &str) -> bool {
    with(|chats| {
        chats
            .get(sid)
            .is_some_and(|(calls, at)| *calls > 0 || at.elapsed() < PAUSE)
    })
}

fn with<T>(act: impl FnOnce(&mut HashMap<String, (usize, Instant)>) -> T) -> T {
    let mut chats = CHATS.lock().unwrap_or_else(PoisonError::into_inner);
    act(chats.get_or_insert_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_is_followed_while_a_call_waits_and_a_moment_longer() {
        assert!(!followed("following-test"));
        let (first, second) = (following("following-test"), following("following-test"));
        drop(first);
        assert!(followed("following-test"));
        drop(second);
        assert!(followed("following-test"), "the next call is on its way");
        assert!(!followed("another-chat"));
    }
}
