//! A chat's one request for a person from the agent's team, as pure rules over its document
//! `shared_help:{sid}` (docs/shared-conversations.md). No storage, no alerts.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Longest reason the agent may give, in characters.
pub const REASON_CHARACTERS: usize = 300;
const DAY: u64 = 86_400;

/// Where a request stands. The last three are the end: asking again makes a new request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelpStatus {
    /// The agent asked, but the chat's owner has to let staff in first. Nobody is alerted.
    Asking,
    /// Staff are alerted and may join.
    Pending,
    /// A staff member joined.
    Taken,
    Closed,
    Cancelled,
    Expired,
}

impl HelpStatus {
    /// The word stored and sent.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asking => "asking",
            Self::Pending => "pending",
            Self::Taken => "taken",
            Self::Closed => "closed",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }

    /// Whether the request is not at its end.
    #[must_use]
    pub fn is_open(self) -> bool {
        matches!(self, Self::Asking | Self::Pending | Self::Taken)
    }

    /// Whether a request may go from here to `next`.
    #[must_use]
    pub fn may_become(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Asking,
                Self::Pending | Self::Cancelled | Self::Expired
            ) | (Self::Pending, Self::Taken | Self::Cancelled | Self::Expired)
                | (Self::Taken, Self::Closed)
        )
    }
}

/// Why a request was not made or changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpRefused {
    /// The request does not stand where this change needs it.
    Changed,
    /// The chat had its number of requests today.
    TooManyToday,
}
impl std::fmt::Display for HelpRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Changed => "This request changed",
            Self::TooManyToday => "Help was asked for many times in this chat today",
        })
    }
}
impl std::error::Error for HelpRefused {}

/// How a new request starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpStart {
    /// The chat's owner is asked first.
    Asking,
    /// Staff may join now; `opened_private`: a private chat its owner opened for this request.
    Pending { opened_private: bool },
}

/// A request to make.
#[derive(Clone, Copy, Debug)]
pub struct NewHelp<'a> {
    pub id: &'a str,
    /// The person who asked, or whose run did.
    pub requested_by: &'a str,
    pub asked_by_run: Option<&'a str>,
    /// Only the agent gives one; cut to [`REASON_CHARACTERS`].
    pub reason: Option<&'a str>,
    pub start: HelpStart,
}

/// The document `shared_help:{sid}`: the chat's newest request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelpRequest {
    pub id: String,
    pub status: HelpStatus,
    pub requested_by: String,
    /// When it was made, or when the chat's owner let staff in for it.
    pub requested_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_by_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub opened_private: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<u64>,
    /// Who ended it; absent when time did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
    /// The day (UTC, days since 1970) of the count beside it.
    #[serde(default)]
    pub asked_day: u64,
    /// Requests of this chat made on `asked_day`, this one included.
    #[serde(default)]
    pub asked_count: u32,
}

impl HelpRequest {
    /// The stored request; `None` when there is none or it cannot be read, which lets nobody in.
    #[must_use]
    pub fn read(document: &Value) -> Option<Self> {
        Self::deserialize(document).ok()
    }

    /// A new request after `previous`, at most `per_day` of the chat in one day. The caller gives
    /// an open one back instead of asking again; here it is refused.
    pub fn ask(
        previous: Option<&Self>,
        new: &NewHelp<'_>,
        per_day: u32,
        now: u64,
    ) -> Result<Self, HelpRefused> {
        if previous.is_some_and(|previous| previous.status.is_open()) {
            return Err(HelpRefused::Changed);
        }
        let today = now / DAY;
        let earlier = previous
            .filter(|previous| previous.asked_day == today)
            .map_or(0, |previous| previous.asked_count);
        if earlier >= per_day {
            return Err(HelpRefused::TooManyToday);
        }
        let (status, opened_private) = match new.start {
            HelpStart::Asking => (HelpStatus::Asking, false),
            HelpStart::Pending { opened_private } => (HelpStatus::Pending, opened_private),
        };
        Ok(Self {
            id: new.id.to_owned(),
            status,
            requested_by: new.requested_by.to_owned(),
            requested_at: now,
            asked_by_run: new.asked_by_run.map(str::to_owned),
            reason: new
                .reason
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
                .map(|reason| reason.chars().take(REASON_CHARACTERS).collect()),
            opened_private,
            taken_by: None,
            taken_at: None,
            closed_by: None,
            closed_at: None,
            asked_day: today,
            asked_count: earlier + 1,
        })
    }

    fn become_status(&mut self, next: HelpStatus) -> Result<(), HelpRefused> {
        if !self.status.may_become(next) {
            return Err(HelpRefused::Changed);
        }
        self.status = next;
        Ok(())
    }

    /// The chat's owner lets staff in for a request the agent made: its time starts now.
    pub fn allow(&mut self, opened_private: bool, now: u64) -> Result<(), HelpRefused> {
        self.become_status(HelpStatus::Pending)?;
        self.opened_private = opened_private;
        self.requested_at = now;
        Ok(())
    }

    /// Staff member `user` joined for it.
    pub fn take(&mut self, user: &str, now: u64) -> Result<(), HelpRefused> {
        self.become_status(HelpStatus::Taken)?;
        self.taken_by = Some(user.to_owned());
        self.taken_at = Some(now);
        Ok(())
    }

    /// Ends it as `end`, by `user` or (`None`) by itself.
    pub fn finish(
        &mut self,
        end: HelpStatus,
        user: Option<&str>,
        now: u64,
    ) -> Result<(), HelpRefused> {
        if end.is_open() {
            return Err(HelpRefused::Changed);
        }
        self.become_status(end)?;
        self.closed_by = user.map(str::to_owned);
        self.closed_at = Some(now);
        Ok(())
    }

    /// How an open request ends by age at `now`, `None` while its time runs: one nobody took
    /// `open_days` after it was asked, a taken one when nobody wrote in the chat for that long.
    #[must_use]
    pub fn ran_out(&self, session: &Value, open_days: u32, now: u64) -> Option<HelpStatus> {
        let (since, end) = match self.status {
            HelpStatus::Asking | HelpStatus::Pending => (self.requested_at, HelpStatus::Expired),
            HelpStatus::Taken => {
                let written = session["last_active_at"].as_u64().unwrap_or(0);
                (self.taken_at.unwrap_or(0).max(written), HelpStatus::Closed)
            }
            _ => return None,
        };
        (now.saturating_sub(since) >= u64::from(open_days) * DAY).then_some(end)
    }
}

/// Field of the chat's record with how its request stands, for the live updates: they read the
/// record anyway. The request's own document decides everything.
pub const SHOWN: &str = "help_state";

/// Writes how `help` stands into the chat's record. The revision keeps it through a save of an
/// older copy of the record.
pub fn show(session: &mut Value, help: &HelpRequest) {
    let revision = session[SHOWN]["revision"].as_u64().unwrap_or(0) + 1;
    session[SHOWN] =
        serde_json::json!({"revision": revision, "id": help.id, "status": help.status});
}

/// `{id, status}` of the chat's request for the live updates; null when there is none, and for
/// everybody but the chat's owner while the agent waits for the owner's answer.
#[must_use]
pub fn shown(session: &Value, to_owner: bool) -> Value {
    let help = &session[SHOWN];
    if help["id"].is_null() || (help["status"] == HelpStatus::Asking.as_str() && !to_owner) {
        return Value::Null;
    }
    serde_json::json!({"id": help["id"], "status": help["status"]})
}

/// Whether staff may be in the chat at `now`: never once its owner sent them away, always when it
/// is reviewable, and in a private chat only while a request its owner opened it for runs.
/// The caller checks who is staff; joining also needs an active chat ([`staff_may_join`]).
#[must_use]
pub fn open_to_staff(
    session: &Value,
    help: Option<&HelpRequest>,
    open_days: u32,
    now: u64,
) -> bool {
    if webagent_access::chat_people::staff_closed(session) {
        return false;
    }
    session["conversation_privacy"] == "operator_reviewable"
        || help.is_some_and(|help| {
            help.opened_private
                && matches!(help.status, HelpStatus::Pending | HelpStatus::Taken)
                && help.ran_out(session, open_days, now).is_none()
        })
}

/// Whether staff may join the chat at `now`. A website's page cannot tell its visitor that staff
/// may come in, so there they join only for a request.
#[must_use]
pub fn staff_may_join(
    session: &Value,
    help: Option<&HelpRequest>,
    open_days: u32,
    now: u64,
) -> bool {
    let asked = help.is_some_and(|help| {
        matches!(help.status, HelpStatus::Pending | HelpStatus::Taken)
            && help.ran_out(session, open_days, now).is_none()
    });
    session["status"] == "active"
        && (asked || session["website"] != true)
        && open_to_staff(session, help, open_days, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 20_000 * DAY + 100;

    fn new(start: HelpStart) -> NewHelp<'static> {
        NewHelp {
            id: "h1",
            requested_by: "ana",
            asked_by_run: None,
            reason: None,
            start,
        }
    }
    fn pending(opened_private: bool) -> HelpRequest {
        let start = HelpStart::Pending { opened_private };
        HelpRequest::ask(None, &new(start), 5, NOW).unwrap()
    }

    #[test]
    fn staff_join_a_website_chat_only_for_a_request() {
        let mut chat = json!({"status":"active","conversation_privacy":"operator_reviewable"});
        assert!(staff_may_join(&chat, None, 7, NOW));
        chat["website"] = json!(true);
        assert!(!staff_may_join(&chat, None, 7, NOW));
        let mut help = pending(false);
        assert!(staff_may_join(&chat, Some(&help), 7, NOW));
        assert!(!staff_may_join(&chat, Some(&help), 7, NOW + 7 * DAY));
        help.finish(HelpStatus::Cancelled, Some("ana"), NOW)
            .unwrap();
        assert!(!staff_may_join(&chat, Some(&help), 7, NOW));
        // Who joined for the request stays in the chat until they leave.
        assert!(open_to_staff(&chat, Some(&help), 7, NOW));
    }

    #[test]
    fn only_the_listed_changes_are_allowed() {
        use HelpStatus::{Asking, Cancelled, Closed, Expired, Pending, Taken};
        let all = [Asking, Pending, Taken, Closed, Cancelled, Expired];
        let allowed = [
            (Asking, Pending),
            (Asking, Cancelled),
            (Asking, Expired),
            (Pending, Taken),
            (Pending, Cancelled),
            (Pending, Expired),
            (Taken, Closed),
        ];
        for from in all {
            assert_eq!(json!(from), from.as_str());
            for to in all {
                assert_eq!(
                    from.may_become(to),
                    allowed.contains(&(from, to)),
                    "{from:?} to {to:?}"
                );
            }
        }
    }

    #[test]
    fn a_request_goes_from_the_agents_question_to_its_end() {
        let long = format!("  {}  ", "é".repeat(REASON_CHARACTERS + 5));
        let question = NewHelp {
            asked_by_run: Some("run"),
            reason: Some(&long),
            ..new(HelpStart::Asking)
        };
        let mut help = HelpRequest::ask(None, &question, 5, NOW).unwrap();
        assert_eq!(
            help.reason.as_deref().unwrap(),
            "é".repeat(REASON_CHARACTERS)
        );
        assert_eq!(help.take("sam", NOW), Err(HelpRefused::Changed));
        help.allow(true, NOW + 60).unwrap();
        assert!(help.opened_private);
        assert_eq!(help.requested_at, NOW + 60);
        help.take("sam", NOW + 70).unwrap();
        // Somebody else joining does not take it again, and it can't be cancelled any more.
        assert_eq!(help.take("eve", NOW + 80), Err(HelpRefused::Changed));
        let before = help.clone();
        for end in [HelpStatus::Cancelled, HelpStatus::Pending] {
            assert_eq!(
                help.finish(end, Some("ana"), NOW + 90),
                Err(HelpRefused::Changed)
            );
        }
        assert_eq!(help, before);
        help.finish(HelpStatus::Closed, Some("ana"), NOW + 90)
            .unwrap();
        assert_eq!(HelpRequest::read(&json!(help)).as_ref(), Some(&help));
        assert_eq!(
            json!(help),
            json!({"id":"h1","status":"closed","requested_by":"ana","requested_at":NOW + 60,
                "asked_by_run":"run","reason":"é".repeat(REASON_CHARACTERS),"opened_private":true,
                "taken_by":"sam","taken_at":NOW + 70,"closed_by":"ana","closed_at":NOW + 90,
                "asked_day":20_000,"asked_count":1})
        );
    }

    #[test]
    fn only_the_owner_sees_live_that_the_agent_asks() {
        let mut session = json!({});
        assert_eq!(shown(&session, true), Value::Null);
        let mut help = HelpRequest::ask(None, &new(HelpStart::Asking), 5, NOW).unwrap();
        show(&mut session, &help);
        assert_eq!(shown(&session, true), json!({"id":"h1","status":"asking"}));
        assert_eq!(shown(&session, false), Value::Null);
        help.allow(true, NOW).unwrap();
        show(&mut session, &help);
        assert_eq!(
            shown(&session, false),
            json!({"id":"h1","status":"pending"})
        );
        assert_eq!(session[SHOWN]["revision"], 2);
    }

    #[test]
    fn what_cannot_be_read_is_no_request() {
        for damaged in [
            Value::Null,
            json!({"status":"none"}),
            json!({"id":"h","status":"unknown","requested_by":"ana","requested_at":1}),
            json!({"id":"h","status":"pending","requested_by":"ana"}),
        ] {
            assert_eq!(HelpRequest::read(&damaged), None);
        }
    }

    #[test]
    fn a_chat_asks_only_so_many_times_a_day() {
        let start = new(HelpStart::Pending {
            opened_private: false,
        });
        let mut last: Option<HelpRequest> = None;
        for count in 1..=2 {
            let mut help = HelpRequest::ask(last.as_ref(), &start, 2, NOW).unwrap();
            assert_eq!(help.asked_count, count);
            assert_eq!(
                HelpRequest::ask(Some(&help), &start, 9, NOW),
                Err(HelpRefused::Changed)
            );
            help.finish(HelpStatus::Cancelled, Some("ana"), NOW)
                .unwrap();
            last = Some(help);
        }
        assert_eq!(
            HelpRequest::ask(last.as_ref(), &start, 2, NOW),
            Err(HelpRefused::TooManyToday)
        );
        let tomorrow = HelpRequest::ask(last.as_ref(), &start, 2, NOW + DAY).unwrap();
        assert_eq!(tomorrow.asked_count, 1);
    }

    #[test]
    fn a_request_runs_out_by_age_and_a_taken_one_by_silence() {
        let quiet = json!({"last_active_at": 1});
        let mut help = pending(true);
        let end = NOW + 7 * DAY;
        assert_eq!(help.ran_out(&quiet, 7, end - 1), None);
        assert_eq!(help.ran_out(&quiet, 7, end), Some(HelpStatus::Expired));
        help.take("sam", NOW + DAY).unwrap();
        assert_eq!(help.ran_out(&quiet, 7, end), None);
        assert_eq!(help.ran_out(&quiet, 7, end + DAY), Some(HelpStatus::Closed));
        let busy = json!({"last_active_at": end});
        assert_eq!(help.ran_out(&busy, 7, end + DAY), None);
        help.finish(HelpStatus::Closed, None, end + DAY).unwrap();
        assert_eq!(help.ran_out(&quiet, 7, u64::MAX), None);
    }

    #[test]
    fn a_private_chat_is_open_only_while_its_owners_request_runs() {
        let private = json!({"status":"active","conversation_privacy":"private"});
        let open = |help: Option<&HelpRequest>, now: u64| open_to_staff(&private, help, 7, now);
        assert!(!open(None, NOW));
        assert!(!open(Some(&pending(false)), NOW));
        let mut help = pending(true);
        assert!(open(Some(&help), NOW));
        assert!(!open(Some(&help), NOW + 7 * DAY));
        help.take("sam", NOW).unwrap();
        assert!(open(Some(&help), NOW));
        assert!(!open(Some(&help), NOW + 7 * DAY));
        help.finish(HelpStatus::Closed, Some("ana"), NOW).unwrap();
        assert!(!open(Some(&help), NOW));
        let question = HelpRequest::ask(None, &new(HelpStart::Asking), 5, NOW).unwrap();
        assert!(!open(Some(&question), NOW));
    }

    #[test]
    fn staff_sent_away_stay_out_and_only_active_chats_are_joined() {
        let mut chat = json!({"status":"active","conversation_privacy":"operator_reviewable"});
        assert!(staff_may_join(&chat, None, 7, NOW));
        chat["status"] = json!("archived");
        assert!(open_to_staff(&chat, None, 7, NOW) && !staff_may_join(&chat, None, 7, NOW));
        chat["status"] = json!("active");
        chat["staff_closed"] = json!(true);
        assert!(!open_to_staff(&chat, None, 7, NOW));
        assert!(!staff_may_join(&chat, Some(&pending(true)), 7, NOW));
    }
}
