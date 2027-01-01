//! How much may be loaded through the server: a burst, then a steady pace, and the same again for
//! each website, so that nobody gets the server's address turned away there. A little over the
//! pace waits, so a heavy page only loads slower; far over is refused. A request goes into one
//! count for a person with an account, and into several for a visitor ([`Counts`]). The numbers are in
//! `config/browser/browser-limits.json`. Kept in memory: a restart starts everyone afresh.
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use webagent_browser::limits::{Limits, PageLimits, SharedLimits};

/// The longest a request waits for its turn; beyond it, it is refused.
const MAX_WAIT: Duration = Duration::from_secs(8);
/// Requests that may be going at once: of one person, of one visitor, of the visitors at one
/// address, with one agent, with the agents of one owner and all together, and of everybody. One
/// owner has half of the visitors' places, so that a flood at one leaves room for the others.
const PERSON_AT_ONCE: usize = 48;
const VISITOR_AT_ONCE: usize = 24;
const ADDRESS_AT_ONCE: usize = 48;
const AGENT_AT_ONCE: usize = 64;
const OWNER_AT_ONCE: usize = 96;
const VISITORS_AT_ONCE: usize = 192;
const ALL_AT_ONCE: usize = 384;
/// Windows of one visitor that may wait for the agent's calls at once.
const WAITS_AT_ONCE: usize = 6;
/// Live connections of everybody together.
const ALL_LIVE: usize = 256;
/// A shared count's burst, in seconds of its pace: a few people opening a page at once.
const SHARED_BURST: u32 = 20;
/// Buckets untouched this long are full again, and are dropped.
const FORGET: Duration = Duration::from_secs(600);

struct Bucket {
    left: f64,
    at: Instant,
}

/// Requests, or live connections, going at once.
#[derive(Default)]
struct Going {
    each: HashMap<String, usize>,
    all: usize,
}

#[derive(Default)]
struct State {
    buckets: HashMap<(String, Option<String>), Bucket>,
    /// The day (since 1970) and the bytes of it, per count.
    days: HashMap<String, (u64, u64)>,
    requests: Going,
    live: Going,
    swept: Option<Instant>,
}

/// One thing a request counts for, and what it may use.
#[derive(Clone, Debug)]
struct Count {
    key: String,
    /// Burst and requests per second, for all websites and for each.
    pace: Option<(u32, u32)>,
    site: Option<(u32, u32)>,
    at_once: usize,
    live: usize,
    bytes_per_day: u64,
}

/// Everything one request counts for. It needs room in each.
#[derive(Clone, Debug)]
pub(crate) struct Counts(Vec<Count>);

/// Who a visitor's requests count for besides the visitor.
pub(crate) struct Shared<'a> {
    pub(crate) agent: &'a str,
    pub(crate) owner: &'a str,
    /// The client's address; `None` when the server cannot tell it.
    pub(crate) address: Option<IpAddr>,
}

impl Counts {
    /// Somebody with an account.
    pub(crate) fn person(user: &str, limits: &PageLimits) -> Self {
        Self(vec![Self::one(user, limits, PERSON_AT_ONCE)])
    }

    /// A visitor waiting for the agent's calls (work.rs), each of their windows once. One owner's
    /// visitors leave room for the others here too.
    pub(crate) fn waiting(user: &str, owner: &str, limits: &PageLimits) -> Self {
        let mut of_owner = Self::one(user, limits, ALL_AT_ONCE / 2);
        of_owner.key = format!("owner:{owner}");
        Self(vec![Self::one(user, limits, WAITS_AT_ONCE), of_owner])
    }

    fn one(user: &str, limits: &PageLimits, at_once: usize) -> Count {
        Count {
            key: format!("person:{user}"),
            pace: Some((limits.requests_burst, limits.requests_per_second)),
            site: Some((limits.site_burst, limits.site_per_second)),
            at_once,
            live: limits.live_connections,
            bytes_per_day: limits.bytes_per_day,
        }
    }

    /// A visitor: also what they share with others, since anybody can become a new visitor.
    pub(crate) fn visitor(user: &str, shared: &Shared<'_>, limits: &Limits) -> Self {
        let limits = &limits.visitors;
        let together = |key: String, limits: &SharedLimits, at_once| Count {
            key,
            pace: Some((
                limits.requests_per_second.saturating_mul(SHARED_BURST),
                limits.requests_per_second,
            )),
            site: None,
            at_once,
            live: limits.live_connections,
            bytes_per_day: limits.bytes_per_day,
        };
        let mut counts = vec![
            Self::one(user, &limits.each, VISITOR_AT_ONCE),
            together(
                format!("agent:{}", shared.agent),
                &limits.agent,
                AGENT_AT_ONCE,
            ),
            Count {
                key: format!("owner:{}", shared.owner),
                pace: None,
                site: None,
                at_once: OWNER_AT_ONCE,
                live: (limits.all.live_connections / 2).max(1),
                bytes_per_day: limits.owner_bytes_per_day,
            },
            together("visitors".to_owned(), &limits.all, VISITORS_AT_ONCE),
        ];
        if let Some(address) = shared.address {
            let address = webagent_accounts::client_group(address);
            counts.push(together(
                format!("address:{address}"),
                &limits.address,
                ADDRESS_AT_ONCE,
            ));
        }
        Self(counts)
    }
}

#[derive(Clone, Default)]
pub(crate) struct Limiter(Arc<Mutex<State>>);

/// The app's one limiter.
pub(crate) fn shared() -> &'static Limiter {
    static SHARED: LazyLock<Limiter> = LazyLock::new(Limiter::default);
    &SHARED
}

/// Who waits for the agent's calls, counted apart from the requests to websites.
pub(crate) fn waits() -> &'static Limiter {
    static WAITS: LazyLock<Limiter> = LazyLock::new(Limiter::default);
    &WAITS
}

/// One running request or live connection; its place is free again when this is dropped.
pub(crate) struct Place {
    limiter: Limiter,
    keys: Vec<String>,
    live: bool,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut state = self.limiter.state();
        let going = if self.live {
            &mut state.live
        } else {
            &mut state.requests
        };
        going.all = going.all.saturating_sub(1);
        for key in &self.keys {
            if let Some(count) = going.each.get_mut(key) {
                *count -= 1;
                if *count == 0 {
                    going.each.remove(key);
                }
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

    /// How long this request to `host` waits first; `None` when it is refused.
    pub(crate) fn ask(&self, counts: &Counts, host: &str) -> Option<Duration> {
        self.ask_at(counts, host, Instant::now())
    }

    /// The same for the app's own pages in a draft check: asked on this computer, so no website turns
    /// the server away and there is no pace; the day's data still counts.
    pub(crate) fn ask_app(&self, counts: &Counts) -> Option<Duration> {
        self.day_left(counts).then_some(Duration::ZERO)
    }

    fn ask_at(&self, counts: &Counts, host: &str, now: Instant) -> Option<Duration> {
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
        if !state.day_left(counts) {
            return None;
        }
        let mut keys = Vec::new();
        for count in &counts.0 {
            keys.extend(count.pace.map(|pace| ((count.key.clone(), None), pace)));
            let site = |pace| ((count.key.clone(), Some(host.to_owned())), pace);
            keys.extend(count.site.map(site));
        }
        // First only worked out: a refused request leaves nothing behind, so that nobody fills the
        // memory with names of websites.
        let mut wait = 0.0_f64;
        let mut after = Vec::with_capacity(keys.len());
        for (key, (burst, pace)) in keys {
            let (burst, pace) = (f64::from(burst), f64::from(pace));
            let had = state.buckets.get(&key).map_or(burst, |bucket| {
                let gained = now.saturating_duration_since(bucket.at).as_secs_f64() * pace;
                (bucket.left + gained).min(burst)
            });
            wait = wait.max((1.0 - had) / pace);
            after.push((key, had - 1.0));
        }
        if wait > MAX_WAIT.as_secs_f64() {
            return None;
        }
        for (key, left) in after {
            state.buckets.insert(key, Bucket { left, at: now });
        }
        Some(Duration::from_secs_f64(wait.max(0.0)))
    }

    /// Whether every one of `counts` has something of its day left.
    pub(crate) fn day_left(&self, counts: &Counts) -> bool {
        self.state().day_left(counts)
    }

    /// Counts `bytes` against the day.
    pub(crate) fn spent(&self, counts: &Counts, bytes: usize) {
        let mut state = self.state();
        let day = today();
        for count in &counts.0 {
            let entry = state.days.entry(count.key.clone()).or_insert((day, 0));
            if entry.0 != day {
                *entry = (day, 0);
            }
            entry.1 = entry.1.saturating_add(bytes as u64);
        }
    }

    /// A place for one request, or for one `live` connection; `None` when there is none left.
    pub(crate) fn place(&self, counts: &Counts, live: bool) -> Option<Place> {
        let mut state = self.state();
        let (going, all) = if live {
            (&mut state.live, ALL_LIVE)
        } else {
            (&mut state.requests, ALL_AT_ONCE)
        };
        let full = |count: &Count| {
            let most = if live { count.live } else { count.at_once };
            going.each.get(&count.key).copied().unwrap_or(0) >= most
        };
        if going.all >= all || counts.0.iter().any(full) {
            return None;
        }
        going.all += 1;
        let keys: Vec<String> = counts.0.iter().map(|count| count.key.clone()).collect();
        for key in &keys {
            *going.each.entry(key.clone()).or_default() += 1;
        }
        Some(Place {
            limiter: self.clone(),
            keys,
            live,
        })
    }
}

impl State {
    fn day_left(&self, counts: &Counts) -> bool {
        let day = today();
        counts.0.iter().all(|count| {
            self.days
                .get(&count.key)
                .is_none_or(|(at, bytes)| *at != day || *bytes <= count.bytes_per_day)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use webagent_browser::limits::VisitorLimits;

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

    fn person(user: &str) -> Counts {
        Counts::person(user, &limits())
    }

    /// `user` at `address` with `agent`, all agents of one owner.
    fn visitor(user: &str, address: &str, agent: &str, limits: &VisitorLimits) -> Counts {
        let shared = Shared {
            agent,
            owner: "owner",
            address: address.parse().ok(),
        };
        let limits = Limits {
            visitors: *limits,
            ..Limits::default()
        };
        Counts::visitor(user, &shared, &limits)
    }

    #[test]
    fn one_owners_visitors_leave_places_for_the_others() {
        let (limiter, limits) = (Limiter::default(), VisitorLimits::default());
        let of = |user: usize, owner: &str| {
            let shared = Shared {
                agent: &format!("{owner}-{}", user % 4),
                owner,
                address: None,
            };
            Counts::visitor(&user.to_string(), &shared, &Limits::default())
        };
        let mut held = Vec::new();
        for user in 0..200 {
            held.extend(limiter.place(&of(user, "loud"), false));
        }
        assert_eq!(held.len(), OWNER_AT_ONCE);
        assert!(limiter.place(&of(900, "quiet"), false).is_some());
        let live = (0..200).filter_map(|user| limiter.place(&of(user, "loud"), true));
        assert_eq!(
            live.collect::<Vec<_>>().len(),
            limits.all.live_connections / 2
        );
        let waiting = Limiter::default();
        let wait = |user: usize, owner: &str| {
            let counts = Counts::waiting(&user.to_string(), owner, &limits.each);
            waiting.place(&counts, false)
        };
        let mine: Vec<_> = (0..9).filter_map(|_| wait(0, "loud")).collect();
        assert_eq!(mine.len(), WAITS_AT_ONCE);
        let crowd: Vec<_> = (1..500).filter_map(|user| wait(user, "loud")).collect();
        assert_eq!(mine.len() + crowd.len(), ALL_AT_ONCE / 2);
        assert!(wait(900, "quiet").is_some());
    }

    #[test]
    fn a_little_over_waits_and_far_over_is_refused() {
        let (limiter, limits, now) = (Limiter::default(), limits(), Instant::now());
        let ask = |user, host, at| limiter.ask_at(&Counts::person(user, &limits), host, at);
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
        // Nor, with the pace for all websites used up, does it leave the name of its website.
        while ask("a", "o", later).is_some() {}
        let kept = limiter.state().buckets.len();
        for host in ["p", "q", "r"] {
            assert_eq!(ask("a", host, later), None);
        }
        assert_eq!(limiter.state().buckets.len(), kept);
        // Another person is not held back.
        assert_eq!(ask("b", "x", now), Some(Duration::ZERO));
    }

    #[test]
    fn a_day_has_its_limit() {
        let (limiter, now) = (Limiter::default(), Instant::now());
        limiter.spent(&person("a"), 100);
        assert!(limiter.ask_at(&person("a"), "x", now).is_some());
        limiter.spent(&person("a"), 1);
        assert!(limiter.ask_at(&person("a"), "x", now).is_none());
        assert!(limiter.ask_at(&person("b"), "x", now).is_some());
    }

    #[test]
    fn a_place_is_free_again_after_use() {
        let limiter = Limiter::default();
        let first = limiter.place(&person("a"), true);
        let second = limiter.place(&person("a"), true);
        assert!(first.is_some() && second.is_some());
        assert!(limiter.place(&person("a"), true).is_none());
        assert!(limiter.place(&person("b"), true).is_some());
        assert!(limiter.place(&person("a"), false).is_some());
        drop(first);
        assert!(limiter.place(&person("a"), true).is_some());
    }
    #[test]
    fn a_guest_made_again_gets_no_new_day_and_no_new_pace() {
        let mut limits = VisitorLimits::default();
        (limits.each.bytes_per_day, limits.address.bytes_per_day) = (100, 150);
        let (limiter, now) = (Limiter::default(), Instant::now());
        let ask = |counts: &Counts| limiter.ask_at(counts, "x", now).is_some();
        let first = visitor("first", "192.0.2.1", "one", &limits);
        assert!(ask(&first));
        limiter.spent(&first, 151);
        assert!(!ask(&first));
        for (address, open) in [
            ("192.0.2.1", false),
            ("::ffff:192.0.2.1", false),
            ("192.0.2.2", true),
        ] {
            let again = visitor("again", address, "two", &limits);
            assert_eq!(ask(&again), open, "{address}");
        }
        // One subscriber has a whole IPv6 network.
        limiter.spent(&visitor("six", "2001:db8::1", "one", &limits), 151);
        assert!(!ask(&visitor("seven", "2001:db8::2:1", "one", &limits)));

        // The pace too: new visitors one after another share the address's.
        limits.address.requests_per_second = 1;
        let next = |n| visitor(&format!("v{n}"), "192.0.2.9", "one", &limits);
        let served = (0..100)
            .filter(|n| limiter.ask_at(&next(*n), "x", now).is_some())
            .count();
        assert_eq!(served, 28, "a burst of 20 and 8 that wait");
    }

    #[test]
    fn visitors_have_limits_together() {
        let limiter = Limiter::default();
        let now = Instant::now();
        let mut limits = VisitorLimits::default();
        limits.agent.bytes_per_day = 100;
        limits.owner_bytes_per_day = 200;
        limits.all.bytes_per_day = 300;
        let ask = |user: &str, agent: &str| {
            let counts = visitor(user, "", agent, &limits);
            limiter.ask_at(&counts, "x", now).is_some()
        };
        let spend = |user: &str, agent: &str| {
            limiter.spent(&visitor(user, "", agent, &limits), 101);
        };
        spend("a", "one");
        assert!(!ask("b", "one") && ask("b", "two"), "one agent");
        spend("b", "two");
        assert!(!ask("c", "three"), "all agents of the owner");
        let other = |user: &str| {
            let shared = Shared {
                agent: "elsewhere",
                owner: "other",
                address: None,
            };
            let limits = Limits {
                visitors: limits,
                ..Limits::default()
            };
            Counts::visitor(user, &shared, &limits)
        };
        assert!(limiter.ask_at(&other("d"), "x", now).is_some());
        limiter.spent(&other("d"), 99);
        assert!(!limiter.day_left(&other("e")), "all visitors");
        // People with an account are not held back by visitors.
        assert!(limiter.day_left(&person("z")) && limiter.day_left(&person("owner")));
    }

    #[test]
    fn the_apps_own_pages_have_no_pace_but_count_for_the_day() {
        let (limiter, counts) = (Limiter::default(), person("a"));
        for _ in 0..10_000 {
            assert_eq!(limiter.ask_app(&counts), Some(Duration::ZERO));
        }
        limiter.spent(&counts, 101);
        assert_eq!(limiter.ask_app(&counts), None);
    }

    #[test]
    fn live_connections_of_visitors_are_counted_for_each_and_together() {
        let limiter = Limiter::default();
        let mut limits = VisitorLimits::default();
        (
            limits.each.live_connections,
            limits.address.live_connections,
        ) = (1, 2);
        let place = |user: &str, address: &str| {
            limiter.place(&visitor(user, address, "one", &limits), true)
        };
        let first = place("a", "192.0.2.1");
        assert!(first.is_some() && place("a", "192.0.2.7").is_none());
        let second = place("b", "192.0.2.1");
        assert!(second.is_some() && place("c", "192.0.2.1").is_none());
        // A refused one took nothing anywhere.
        drop((first, second));
        assert_eq!(limiter.state().live.all, 0);
        assert!(limiter.state().live.each.is_empty());
        assert!(place("c", "192.0.2.1").is_some());
    }
}
