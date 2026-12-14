//! When a guest's chats and the guest itself expire (`docs/guest-accounts.md`, "Retention").
//! A chat is kept for its agent's retention days after its last use; a guest with no chat left
//! is removed once the app default (`request_limits.default_guest_retention_days`) has passed
//! since it was created.

/// The `account_due` kind whose time is a guest's next retention visit.
pub const GUEST_EXPIRY_DUE: &str = "guest_expiry";
const DAY: u64 = 86_400;

/// One of a guest's chats as the retention visit sees it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuestChat {
    /// Its newest message (or, with none, when it was created), Unix seconds.
    pub last_used: u64,
    /// Days its agent keeps it after that ([`retention_days`]).
    pub retention_days: u32,
}

impl GuestChat {
    /// When the chat expires: `retention_days` after its last use.
    #[must_use]
    pub fn expires_at(self) -> u64 {
        self.last_used
            .saturating_add(u64::from(self.retention_days).saturating_mul(DAY))
    }
}

/// Days a guest's chats with an agent are kept after last use: the owner's tier
/// `guest_retention_days`, or the app default when the owner is an administrator or the tier
/// sets none.
#[must_use]
pub fn retention_days(owner_tier_days: Option<u32>, administrator: bool, default: u32) -> u32 {
    owner_tier_days
        .filter(|_| !administrator)
        .unwrap_or(default)
}

/// What one retention visit does with a guest.
#[derive(Debug, Eq, PartialEq)]
pub struct Visit {
    /// Indexes (into the visit's chats) of the chats whose retention has passed.
    pub expired: Vec<usize>,
    /// Remove the account: no chat is left and the default has passed since it was created.
    pub delete_account: bool,
    /// When to look again; none once the account goes.
    pub next_due: Option<u64>,
}

/// Decide one visit at `now`: expired chats go; the guest goes once none is left and
/// `default_days` have passed since `created_at`; otherwise look again at the earliest expiry.
#[must_use]
pub fn visit(chats: &[GuestChat], created_at: u64, default_days: u32, now: u64) -> Visit {
    let expired: Vec<usize> = (0..chats.len())
        .filter(|at| chats[*at].expires_at() <= now)
        .collect();
    let kept = (0..chats.len())
        .filter(|at| !expired.contains(at))
        .map(|at| chats[at].expires_at())
        .min();
    if let Some(at) = kept {
        return Visit {
            expired,
            delete_account: false,
            next_due: Some(at),
        };
    }
    let account_end = created_at.saturating_add(u64::from(default_days).saturating_mul(DAY));
    Visit {
        expired,
        delete_account: account_end <= now,
        next_due: (account_end > now).then_some(account_end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000 * DAY;

    fn chat(days_ago: u64, retention_days: u32) -> GuestChat {
        GuestChat {
            last_used: NOW - days_ago * DAY,
            retention_days,
        }
    }

    #[test]
    fn retention_follows_the_owner_tier_and_the_default_otherwise() {
        assert_eq!(retention_days(Some(365), false, 30), 365);
        assert_eq!(retention_days(None, false, 30), 30);
        // An administrator's agent always takes the app default.
        assert_eq!(retention_days(Some(365), true, 30), 30);
    }

    #[test]
    fn chats_expire_by_their_own_tier_and_the_account_waits_for_the_next() {
        // A Free agent's chat idle 31 days goes; a Plus agent's chat idle 100 days stays.
        let chats = [chat(31, 30), chat(100, 365)];
        let visit = visit(&chats, NOW - 400 * DAY, 30, NOW);
        assert_eq!(visit.expired, vec![0]);
        assert!(!visit.delete_account);
        assert_eq!(visit.next_due, Some(NOW + 265 * DAY));
    }

    #[test]
    fn use_rolls_the_expiry_forward() {
        // The same chat used again yesterday is kept 30 days from yesterday.
        let visit = visit(&[chat(1, 30)], NOW - 400 * DAY, 30, NOW);
        assert!(visit.expired.is_empty());
        assert_eq!(visit.next_due, Some(NOW + 29 * DAY));
    }

    #[test]
    fn the_account_goes_only_after_its_last_chat() {
        let two = [chat(40, 30), chat(10, 30)];
        let first = visit(&two, NOW - 400 * DAY, 30, NOW);
        assert_eq!(
            (first.expired.clone(), first.delete_account),
            (vec![0], false)
        );
        let last = visit(&two[1..], NOW - 400 * DAY, 30, NOW + 21 * DAY);
        assert_eq!(last.expired, vec![0]);
        assert!(last.delete_account);
        assert_eq!(last.next_due, None);
    }

    #[test]
    fn a_guest_without_chats_lasts_the_default_from_creation() {
        let young = visit(&[], NOW - 10 * DAY, 30, NOW);
        assert!(!young.delete_account);
        assert_eq!(young.next_due, Some(NOW + 20 * DAY));
        assert!(visit(&[], NOW - 30 * DAY, 30, NOW).delete_account);
    }
}
