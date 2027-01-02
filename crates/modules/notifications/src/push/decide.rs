//! What a notification says and when it may go (`docs/push-notifications-implementation.md`,
//! "The sender"). Pure rules over facts the
//! sender read just before: no storage, no clock.
use serde_json::Value;

/// What a completed run turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The run asks the person something (switch: Needs you).
    Question,
    /// The agent could not do it, or stopped with steps left (switch: Failed or stopped).
    CouldNot { left_open: bool },
    /// Finished, long enough to tell (switch: Finished).
    Finished { background: bool },
    /// A reminder or scheduled task, at any length (switch: Reminders and scheduled tasks).
    Scheduled { reminder: bool },
}

/// What a completed run's facts decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completed {
    /// Nothing is sent; the job's result word.
    Drop(&'static str),
    /// Look again after this many seconds (the status flag is still being asked for).
    Wait(i64),
    Send(Outcome),
}

/// Who started a completed run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    Person,
    /// A scheduled task (`reminder: false`) or a reminder.
    Automation {
        reminder: bool,
    },
    /// Another agent.
    Agent,
    /// A background update; `helper_approvals_only` when every notice that started it says a
    /// helper chat waits for an approval (the helper chat sent its own).
    Background {
        helper_approvals_only: bool,
    },
}

/// The facts about one completed run.
#[derive(Clone, Copy, Debug)]
pub struct CompletedFacts<'a> {
    /// A sub-agent chat or one that reports to another chat.
    pub helper: bool,
    pub started: Started,
    /// The run's `closing` status (its flag), `Null` while none is recorded.
    pub closing: &'a Value,
    /// The status call is still running.
    /// What code settled when the reply was published (`{"flag", ...}`), kept until the status is
    /// recorded; null once it is.
    pub closing_pending: &'a Value,
    /// Seconds since the event.
    pub age: i64,
    /// The reply's last non-empty line ends in "?".
    pub ends_in_question: bool,
    /// Seconds from the run's creation to the event.
    pub run_seconds: i64,
    /// Seconds from the person's own last message in the chat to the event, if any.
    pub since_own_message: Option<i64>,
    /// The `finished_after_seconds` setting.
    pub finished_after: i64,
}

/// Seconds after the event within which a pending status is waited for.
const STATUS_WAIT: i64 = 75;

/// The status model's own flag: `model_flag`, else `flag` when it is neither a fallback nor
/// set by code. `None` means there is no model answer.
fn model_flag(closing: &Value) -> Option<&str> {
    closing["model_flag"].as_str().or_else(|| {
        if closing["fallback"] == true || closing["code_flag"] == true {
            None
        } else {
            closing["flag"].as_str()
        }
    })
}

/// The rules for a completed run, in their order.
#[must_use]
pub fn completed(facts: &CompletedFacts<'_>) -> Completed {
    if facts.helper {
        return Completed::Drop("helper");
    }
    if facts.started
        == (Started::Background {
            helper_approvals_only: true,
        })
    {
        return Completed::Drop("helper");
    }
    if !facts.closing_pending.is_null() && facts.age < STATUS_WAIT {
        return Completed::Wait(5);
    }
    let flag = model_flag(facts.closing);
    // An open form from this run, or the app closed while the agent needed it: code sets `needs_input`
    // only for these.
    // Without a status after the wait (a restart cut the call short), what was settled then counts.
    let settled = if facts.closing.is_null() {
        &facts.closing_pending["flag"]
    } else {
        &Value::Null
    };
    let form_open = settled == "needs_input"
        || (facts.closing["code_flag"] == true && facts.closing["flag"] == "needs_input");
    if form_open || flag == Some("needs_input") || (flag.is_none() && facts.ends_in_question) {
        return Completed::Send(Outcome::Question);
    }
    let left_open = facts.closing["flag"] == "incomplete" || settled == "incomplete";
    if flag == Some("failed") || left_open {
        return Completed::Send(Outcome::CouldNot { left_open });
    }
    if flag == Some("waiting") {
        return Completed::Drop("waiting");
    }
    match facts.started {
        Started::Agent => Completed::Drop("agent"),
        Started::Automation { reminder } => Completed::Send(Outcome::Scheduled { reminder }),
        Started::Person if facts.run_seconds >= facts.finished_after => {
            Completed::Send(Outcome::Finished { background: false })
        }
        Started::Background { .. }
            if facts
                .since_own_message
                .is_some_and(|seconds| seconds >= facts.finished_after) =>
        {
            Completed::Send(Outcome::Finished { background: true })
        }
        _ => Completed::Drop("short"),
    }
}

/// The switch a notification goes out under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    NeedsYou,
    Stopped,
    Resumed,
    Finished,
    Scheduled,
    ModelProblem,
    Messages,
}

impl Outcome {
    #[must_use]
    pub fn switch(self) -> Switch {
        match self {
            Self::Question => Switch::NeedsYou,
            Self::CouldNot { .. } => Switch::Stopped,
            Self::Finished { .. } => Switch::Finished,
            Self::Scheduled { .. } => Switch::Scheduled,
        }
    }
}

/// What the waiting rules decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    Send,
    /// Not before this time.
    Until(i64),
    /// The person has seen it: dropped as `seen`.
    Seen,
    /// An approval or decision seen but still open: the one reminder goes now.
    Remind,
}

/// The facts the waiting rules read.
#[derive(Clone, Copy, Debug)]
pub struct WaitFacts {
    pub event_at: i64,
    pub now: i64,
    /// An approval or decision (still open: the sender checked).
    pub needs_you: bool,
    /// A finished run started by a background update.
    pub background: bool,
    /// Continued, or waiting for a limit.
    pub limit: bool,
    /// The person's last look at this chat.
    pub last_look: Option<i64>,
    /// The person's last activity in the app on another of their devices.
    pub elsewhere: Option<i64>,
    /// When a notification was last sent to this device at this place.
    pub last_at_place: Option<i64>,
}

/// A look counts as seen only this many seconds after the event.
const SEEN_AFTER: i64 = 3;
/// A seen approval is reminded of once, this long after the event.
const REMIND_AFTER: i64 = 15 * 60;

/// The waiting rules, all counted from the event time, so a restart changes nothing.
#[must_use]
pub fn wait(facts: &WaitFacts) -> Wait {
    let event = facts.event_at;
    let looking_now = facts.last_look.is_some_and(|at| at > facts.now - 30);
    if facts.last_look.is_some_and(|at| at >= event + SEEN_AFTER) {
        if !facts.needs_you {
            return Wait::Seen;
        }
        let remind = event + REMIND_AFTER;
        if facts.now < remind {
            return Wait::Until(remind);
        }
        // Looking just then: once more in five minutes, then the reminder goes anyway.
        if looking_now && facts.now < remind + 300 {
            return Wait::Until(facts.now + 300);
        }
        return Wait::Remind;
    }
    let mut earliest = event;
    if facts
        .last_look
        .is_some_and(|at| at >= event - 30 && at < event + SEEN_AFTER)
    {
        earliest = earliest.max(event + 20);
    }
    if facts
        .elsewhere
        .is_some_and(|at| at > facts.now - 120 && at >= event - 120)
    {
        earliest = earliest.max(event + if facts.needs_you { 60 } else { 300 });
    }
    if facts.background {
        earliest = earliest.max(event + 120);
        if let Some(last) = facts.last_at_place {
            earliest = earliest.max(last + 600);
        }
    }
    if facts.limit {
        earliest = earliest.max(event + 120);
    }
    if facts.now < earliest {
        Wait::Until(earliest)
    } else {
        Wait::Send
    }
}

fn bidi_or_control(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// One line without Markdown, HTML tags, control or text-direction characters.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_tag = false;
    for c in line.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if in_tag => {}
            '*' | '_' | '`' | '~' => {}
            c if bidi_or_control(c) => {}
            c => out.push(c),
        }
    }
    let trimmed = out
        .trim()
        .trim_start_matches(['#', '>', '-', '+', ' '])
        .trim();
    trimmed.to_owned()
}

/// The first non-empty line of a reply, plain.
#[must_use]
pub fn first_line(text: &str) -> String {
    text.lines()
        .map(plain)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
}

/// The question in a reply: its last line ending in "?", else its first line.
#[must_use]
pub fn question_line(text: &str) -> String {
    text.lines()
        .rev()
        .map(plain)
        .find(|line| line.ends_with('?'))
        .unwrap_or_else(|| first_line(text))
}

/// Whether the reply's last non-empty line ends in "?".
#[must_use]
pub fn ends_in_question(text: &str) -> bool {
    text.lines()
        .rev()
        .map(plain)
        .find(|line| !line.is_empty())
        .is_some_and(|line| line.ends_with('?'))
}

/// A tool's name in plain words (`send_email` → "Send email"). Never its arguments.
#[must_use]
pub fn tool_words(name: &str) -> String {
    let words = name
        .rsplit(['.', ':', '/'])
        .next()
        .unwrap_or(name)
        .replace(['_', '-'], " ");
    let words = words.trim();
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "An action".to_owned(),
    }
}

/// What a waiting call carries beside its tool and input, and what therefore is read in the app
/// before anybody approves it.
const READ_FIRST: [&str; 6] = [
    "repeat_of",
    "guard",
    "guard_hold",
    "new_intent_confirmation",
    "messaging_binding",
    "automation_tools",
];

/// Most characters of an approval's text on a device: all of it must be seen there.
const WHOLE: usize = 150;

/// What a waiting call does, when a notification can say all of it: `Approve Send email? to: …`.
/// `None` for one that is read in the app first.
#[must_use]
pub fn whole_approval(pending: &Value) -> Option<String> {
    let tool = pending["name"].as_str()?;
    let input = pending["arguments"].as_object()?;
    let more = READ_FIRST
        .iter()
        .any(|field| !matches!(pending[*field], Value::Null | Value::Bool(false)));
    if more || tool == "set_execution_mode" {
        return None;
    }
    let parts: Vec<String> = input
        .iter()
        .map(|(name, value)| match value {
            Value::Null => format!("{name}: (empty)"),
            Value::String(text) if text.is_empty() => format!("{name}: (empty)"),
            Value::String(text) => format!("{name}: {text}"),
            other => format!("{name}: {other}"),
        })
        .collect();
    let text = format!("Approve {}? {}", tool_words(tool), parts.join(", "));
    let text = text.trim_end();
    (text.chars().count() <= WHOLE && !text.chars().any(bidi_or_control)).then(|| text.to_owned())
}

/// The question of a card with option buttons as the text above them, when it fits whole. `None` for
/// one that is read in the chat.
#[must_use]
pub fn whole_question(prompt: &str) -> Option<String> {
    let prompt = prompt.trim();
    let text = format!("Asks you: {prompt}");
    (!prompt.is_empty() && text.chars().count() <= WHOLE && !text.chars().any(bidi_or_control))
        .then_some(text)
}

/// The text of a notification that stands for `count` of one agent, the newest about `chat`.
#[must_use]
pub fn together(kind: &str, count: i64, chat: &str, newest: &str) -> String {
    let all = match kind {
        crate::choices::FINISHED => format!("Finished {count} tasks."),
        _ => format!("{count} tasks stopped or paused."),
    };
    format!("{all} Newest: {chat}. {newest}")
}

/// "A", "A and B", "A, B and C", "A, B, C and 2 more".
#[must_use]
pub fn names(titles: &[String]) -> String {
    match titles {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] if titles.len() <= 3 => format!("{} and {last}", first.join(", ")),
        _ => format!("{} and {} more", titles[..3].join(", "), titles.len() - 3),
    }
}

/// What the notification says.
#[derive(Clone, Copy, Debug)]
pub enum Text<'a> {
    Approval {
        tool: &'a str,
        line: &'a str,
    },
    Reminder {
        tool: &'a str,
    },
    Decision {
        tool: &'a str,
    },
    Failed {
        reason: &'a str,
    },
    Stopped {
        reason: &'a str,
    },
    Completed {
        outcome: Outcome,
        line: &'a str,
    },
    /// `titles` continue by themselves; `by_hand` wait until someone continues them (a
    /// participant's run in another person's shared chat is not resumed at the day's turn).
    Limited {
        daily: bool,
        titles: &'a [String],
        by_hand: &'a [String],
    },
    /// Chats that wait for their payer's balance, with the sentence their reader gets when it is
    /// the same for all of them.
    Waiting {
        titles: &'a [String],
        sentence: Option<&'a str>,
    },
    Resumed {
        titles: &'a [String],
        /// They waited for a usage limit, not for a balance.
        limit: bool,
    },
    /// Somebody asks for a person of the agent's team. Who and why stay out: staff read a chat
    /// only after joining it.
    Help {
        reminder: bool,
    },
    /// A model is not working.
    ModelProblem {
        name: &'a str,
    },
    /// A message, by its conversation's subject; never its text.
    Message {
        subject: &'a str,
        /// For an administrator: a user wrote.
        to_team: bool,
        answer_needed: bool,
    },
}

/// The text of a notification (the title is the chat title, or the agent's name when somebody asks
/// for help); the sender clips it to 160
/// characters.
#[must_use]
pub fn body(text: Text<'_>) -> String {
    let joined = |head: &str, line: &str| {
        if line.is_empty() {
            head.to_owned()
        } else {
            format!("{head} {line}")
        }
    };
    match text {
        Text::Approval { tool, line } => joined(&format!("Needs your approval: {tool}."), line),
        Text::Reminder { tool } => format!("Still needs your approval: {tool}."),
        Text::Decision { tool } => {
            format!("Please check: it is not known whether '{tool}' went through.")
        }
        Text::Failed { reason } => format!("Failed: {reason}"),
        Text::Stopped { reason } => format!("Stopped: {reason}"),
        Text::Completed { outcome, line } => match outcome {
            Outcome::Question => joined("Asks you:", line),
            Outcome::CouldNot { left_open: false } => joined("Could not do it:", line),
            Outcome::CouldNot { left_open: true } => joined("Stopped with work left:", line),
            Outcome::Finished { .. } => joined("Finished:", line),
            Outcome::Scheduled { reminder: true } => joined("Reminder:", line),
            Outcome::Scheduled { reminder: false } => joined("Scheduled task:", line),
        },
        Text::Limited {
            daily,
            titles,
            by_hand,
        } => {
            let head = if daily {
                "Daily usage limit reached."
            } else {
                "The model's usage limit is reached."
            };
            let mut parts = vec![head.to_owned()];
            if !titles.is_empty() {
                let chats = if titles.len() == 1 {
                    "1 chat continues by itself".to_owned()
                } else {
                    format!("{} chats continue by themselves", titles.len())
                };
                parts.push(format!("{chats}: {}.", names(titles)));
            }
            if !by_hand.is_empty() {
                let chats = if by_hand.len() == 1 {
                    "1 chat waits until you continue it".to_owned()
                } else {
                    format!("{} chats wait until you continue them", by_hand.len())
                };
                parts.push(format!("{chats}: {}.", names(by_hand)));
            }
            parts.join(" ")
        }
        Text::Help { reminder: false } => "Someone in a chat asks for a person.".to_owned(),
        Text::Help { reminder: true } => {
            "Someone in a chat is still waiting for a person.".to_owned()
        }
        Text::ModelProblem { name } => format!("Model problem: {name} is not working."),
        Text::Message {
            subject,
            to_team,
            answer_needed,
        } => {
            let head = match (to_team, answer_needed) {
                (true, _) => "Message for the team:",
                (false, true) => "The team needs your answer:",
                (false, false) => "New message from the team:",
            };
            joined(head, &first_line(subject))
        }
        Text::Waiting { titles, sentence } => {
            let sentence = sentence.unwrap_or("Open them to see why.");
            match titles {
                [one] => format!("{one}: {sentence}"),
                _ => format!(
                    "{} chats are paused: {}. {sentence}",
                    titles.len(),
                    names(titles)
                ),
            }
        }
        Text::Resumed { titles, limit } => {
            let chats = if titles.len() == 1 {
                "1 chat continued by itself".to_owned()
            } else {
                format!("{} chats continued by themselves", titles.len())
            };
            let after = if limit { " after the usage limit" } else { "" };
            format!("{chats}{after}: {}.", names(titles))
        }
    }
}

/// What the Notifications page says about one chat that waits for a usage limit.
#[must_use]
pub fn paused(daily: bool, by_itself: bool) -> String {
    let why = if daily {
        "Paused: the daily usage limit is reached."
    } else {
        "Paused: the model's usage limit is reached."
    };
    let next = if by_itself {
        "It continues by itself."
    } else {
        "It waits until you continue it."
    };
    format!("{why} {next}")
}

/// And about one that goes on.
#[must_use]
pub fn went_on(limit: bool) -> &'static str {
    if limit {
        "Continued by itself after the usage limit."
    } else {
        "Continued by itself."
    }
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
