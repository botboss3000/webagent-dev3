//! Who is looking at which chat, in the API process's memory only: the chat page reports a
//! look (`looking=` on its refresh) while it is visible, focused, on screen and touched within
//! three minutes, and deciding an approval counts too. A look is kept 30 minutes; after a
//! restart at most one unneeded notification appears. The sender reads it before each send
//! (`docs/push-notifications-implementation.md`, "Looking, and when to wait").
use std::collections::HashMap;
use std::sync::Mutex;

/// Seconds a look is kept.
const KEEP: i64 = 30 * 60;
/// Most people and chats kept before old looks are dropped.
const MAX_LOOKS: usize = 20_000;
/// Most devices kept per person; the oldest look is dropped first. The device id comes from
/// the page, so without this one person could grow the list without end.
const MAX_DEVICES: usize = 8;

#[derive(Default)]
struct Looks {
    /// `(person, chat)` → when they last looked.
    chats: HashMap<(String, String), i64>,
    /// person → `(device, when that device last reported a look)`, at most [`MAX_DEVICES`]
    /// (`1` = a page without a device of its own).
    devices: HashMap<String, Vec<(String, i64)>>,
}

static LOOKS: Mutex<Option<Looks>> = Mutex::new(None);

fn with<T>(apply: impl FnOnce(&mut Looks) -> T) -> T {
    let mut looks = LOOKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    apply(looks.get_or_insert_with(Looks::default))
}

/// `person` looked at `chat` at `now`, from `device` (its id, or `None` for a browser where
/// notifications are not on).
pub fn seen_at(person: &str, chat: &str, device: Option<&str>, now: i64) {
    with(|looks| {
        if looks.chats.len() + looks.devices.len() >= MAX_LOOKS {
            looks.chats.retain(|_, at| *at > now - KEEP);
            looks.devices.retain(|_, list| {
                list.retain(|(_, at)| *at > now - KEEP);
                !list.is_empty()
            });
        }
        looks
            .chats
            .insert((person.to_owned(), chat.to_owned()), now);
        let device = device.unwrap_or("1");
        let list = looks.devices.entry(person.to_owned()).or_default();
        match list.iter_mut().find(|(on, _)| on == device) {
            Some(entry) => entry.1 = now,
            None => {
                if list.len() >= MAX_DEVICES {
                    if let Some(oldest) = (0..list.len()).min_by_key(|index| list[*index].1) {
                        list.swap_remove(oldest);
                    }
                }
                list.push((device.to_owned(), now));
            }
        }
    });
}

/// [`seen_at`] now.
pub fn seen(person: &str, chat: &str, device: Option<&str>) {
    seen_at(person, chat, device, now());
}

/// When `person` last looked at `chat`, within the last 30 minutes.
#[must_use]
pub fn last_look(person: &str, chat: &str, now: i64) -> Option<i64> {
    with(|looks| {
        looks
            .chats
            .get(&(person.to_owned(), chat.to_owned()))
            .copied()
            .filter(|at| *at > now - KEEP)
    })
}

/// When `person` was last active in the app on a device other than `device`.
#[must_use]
pub fn active_elsewhere(person: &str, device: &str, now: i64) -> Option<i64> {
    with(|looks| {
        looks
            .devices
            .get(person)?
            .iter()
            .filter(|(on, at)| on != device && *at > now - KEEP)
            .map(|(_, at)| *at)
            .max()
    })
}

fn now() -> i64 {
    i64::try_from(crate::now()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_are_kept_per_chat_and_device_for_half_an_hour() {
        seen_at("presence-p", "c1", Some("d1"), 1_000);
        assert_eq!(last_look("presence-p", "c1", 1_010), Some(1_000));
        assert_eq!(last_look("presence-p", "c2", 1_010), None);
        assert_eq!(last_look("presence-p", "c1", 1_000 + KEEP), None);
        assert_eq!(active_elsewhere("presence-p", "d2", 1_010), Some(1_000));
        assert_eq!(active_elsewhere("presence-p", "d1", 1_010), None);
        seen_at("presence-p", "c1", None, 1_020);
        assert_eq!(active_elsewhere("presence-p", "d1", 1_030), Some(1_020));
        assert_eq!(active_elsewhere("presence-q", "d1", 1_030), None);
    }

    #[test]
    fn a_person_keeps_at_most_eight_devices_oldest_dropped() {
        for index in 0..20 {
            seen_at(
                "presence-many",
                "c",
                Some(&format!("d{index}")),
                2_000 + index,
            );
        }
        let kept = with(|looks| looks.devices["presence-many"].clone());
        assert_eq!(kept.len(), MAX_DEVICES);
        let mut names: Vec<_> = kept.iter().map(|(on, _)| on.clone()).collect();
        names.sort();
        let mut newest: Vec<_> = (12..20).map(|index| format!("d{index}")).collect();
        newest.sort();
        assert_eq!(names, newest);
        // A known device is refreshed in place, not added again.
        seen_at("presence-many", "c", Some("d19"), 2_100);
        assert_eq!(
            with(|looks| looks.devices["presence-many"].len()),
            MAX_DEVICES
        );
        assert_eq!(active_elsewhere("presence-many", "d0", 2_101), Some(2_100));
    }
}
