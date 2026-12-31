//! How much one person may load through the server: a burst, then a steady pace, and the same
//! again for each website, so that nobody gets the server's address turned away there. A little
//! over the pace waits, so a heavy page only loads slower; far over is refused. The numbers are in
//! `config/browser/browser-limits.json`. Kept in memory: a restart starts everyone afresh.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use webagent_browser::limits::PageLimits;

/// The longest a request waits for its turn; beyond it, it is refused.
const MAX_WAIT: Duration = Duration::from_secs(8);
/// Requests one person, and everybody together, may have going at once.
const PERSON_AT_ONCE: usize = 48;
const ALL_AT_ONCE: usize = 384;
/// Live connections of everybody together.
const ALL_LIVE: usize = 256;
/// Buckets untouched this long are full again, and are dropped.
const FORGET: Duration = Duration::from_secs(600);

struct Bucket {
    left: f64,
    at: Instant,
}

#[derive(Default)]
struct State {
    buckets: HashMap<(String, Option<String>), Bucket>,
    /// The day (since 1970) and the bytes of it, per person.
    days: HashMap<String, (u64, u64)>,
    requests: HashMap<String, usize>,
    live: HashMap<String, usize>,
    swept: Option<Instant>,
}

#[derive(Clone, Default)]
pub(crate) struct Limiter(Arc<Mutex<State>>);

/// The app's one limiter.
pub(crate) fn shared() -> &'static Limiter {
    static SHARED: LazyLock<Limiter> = LazyLock::new(Limiter::default);
    &SHARED
}

/// One running request or live connection; its place is free again when this is dropped.
pub(crate) struct Place {
    limiter: Limiter,
    user: String,
    live: bool,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut state = self.limiter.state();
        let map = if self.live {
            &mut state.live
        } else {
            &mut state.requests
        };
        if let Some(count) = map.get_mut(&self.user) {
            *count -= 1;
            if *count == 0 {
                map.remove(&self.user);
            }
        }
    }
}

fn today() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86_400
}

impl Limiter {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How long this request of `user` to `host` waits first; `None` when it is refused.
    pub(crate) fn ask(&self, user: &str, host: &str, limits: &PageLimits) -> Option<Duration> {
        self.ask_at(user, host, limits, Instant::now())
    }

    fn ask_at(
        &self,
        user: &str,
        host: &str,
        limits: &PageLimits,
        now: Instant,
    ) -> Option<Duration> {
        let mut state = self.state();
        if state
            .swept
            .is_none_or(|at| now.saturating_duration_since(at) > FORGET)
        {
            let day = today();
            state
                .buckets
                .retain(|_, bucket| now.saturating_duration_since(bucket.at) < FORGET);
            state.days.retain(|_, (at, _)| *at == day);
            state.swept = Some(now);
        }
        if state
            .days
            .get(user)
            .is_some_and(|(day, bytes)| *day == today() && *bytes > limits.bytes_per_day)
        {
            return None;
        }
        let keys = [
            (
                (user.to_owned(), None),
                limits.requests_burst,
                limits.requests_per_second,
            ),
            (
                (user.to_owned(), Some(host.to_owned())),
                limits.site_burst,
                limits.site_per_second,
            ),
        ];
        let mut wait = 0.0_f64;
        for (key, burst, pace) in &keys {
            let (burst, pace) = (f64::from(*burst), f64::from(*pace));
            let bucket = state.buckets.entry(key.clone()).or_insert(Bucket {
                left: burst,
                at: now,
            });
            let gained = now.saturating_duration_since(bucket.at).as_secs_f64() * pace;
            bucket.left = (bucket.left + gained).min(burst) - 1.0;
            bucket.at = now;
            wait = wait.max(-bucket.left / pace);
        }
        if wait <= MAX_WAIT.as_secs_f64() {
            return Some(Duration::from_secs_f64(wait.max(0.0)));
        }
        for (key, _, _) in &keys {
            if let Some(bucket) = state.buckets.get_mut(key) {
                bucket.left += 1.0;
            }
        }
        None
    }

    /// Counts `bytes` against the person's day.
    pub(crate) fn spent(&self, user: &str, bytes: usize) {
        let mut state = self.state();
        let day = today();
        let entry = state.days.entry(user.to_owned()).or_insert((day, 0));
        if entry.0 != day {
            *entry = (day, 0);
        }
        entry.1 = entry.1.saturating_add(bytes as u64);
    }

    /// A place for one request, or for one live connection when `live` says how many a person may
    /// have; `None` when there is none left.
    pub(crate) fn place(&self, user: &str, live: Option<usize>) -> Option<Place> {
        let mut state = self.state();
        let (map, own, all) = match live {
            Some(most) => (&mut state.live, most, ALL_LIVE),
            None => (&mut state.requests, PERSON_AT_ONCE, ALL_AT_ONCE),
        };
        if map.get(user).copied().unwrap_or(0) >= own || map.values().sum::<usize>() >= all {
            return None;
        }
        *map.entry(user.to_owned()).or_default() += 1;
        Some(Place {
            limiter: self.clone(),
            user: user.to_owned(),
            live: live.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> PageLimits {
        PageLimits {
            requests_burst: 4,
            requests_per_second: 1,
            site_burst: 2,
            site_per_second: 1,
            live_connections: 2,
            bytes_per_day: 100,
        }
    }

    #[test]
    fn a_little_over_waits_and_far_over_is_refused() {
        let (limiter, limits, now) = (Limiter::default(), limits(), Instant::now());
        let ask = |user, host, at| limiter.ask_at(user, host, &limits, at);
        assert_eq!(ask("a", "x", now), Some(Duration::ZERO));
        assert_eq!(ask("a", "x", now), Some(Duration::ZERO));
        for seconds in 1..=8 {
            assert_eq!(ask("a", "x", now), Some(Duration::from_secs(seconds)));
        }
        assert_eq!(ask("a", "x", now), None);
        // A refused request took nothing: the next second has room for exactly one more.
        let later = now + Duration::from_secs(1);
        assert_eq!(ask("a", "x", later), Some(Duration::from_secs(8)));
        assert_eq!(ask("a", "x", later), None);
        // Another person is not held back.
        assert_eq!(ask("b", "x", now), Some(Duration::ZERO));
    }

    #[test]
    fn a_day_has_its_limit() {
        let (limiter, limits, now) = (Limiter::default(), limits(), Instant::now());
        limiter.spent("a", 100);
        assert!(limiter.ask_at("a", "x", &limits, now).is_some());
        limiter.spent("a", 1);
        assert!(limiter.ask_at("a", "x", &limits, now).is_none());
        assert!(limiter.ask_at("b", "x", &limits, now).is_some());
    }

    #[test]
    fn a_place_is_free_again_after_use() {
        let limiter = Limiter::default();
        let first = limiter.place("a", Some(2));
        let second = limiter.place("a", Some(2));
        assert!(first.is_some() && second.is_some());
        assert!(limiter.place("a", Some(2)).is_none());
        assert!(limiter.place("b", Some(2)).is_some());
        assert!(limiter.place("a", None).is_some());
        drop(first);
        assert!(limiter.place("a", Some(2)).is_some());
    }
}
