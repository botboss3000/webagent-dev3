//! issue_reporting: report a bug, improvement or friction; read the tracker; manage entries.
//! The database, duplicate search and field rules live in `webagent-issue-reporting`; this
//! adapter takes fresh run authority, applies the administrator gate and shapes results.
use crate::{Call, NativeHost};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_issue_reporting as issues;

/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &[issues::TOOL_WRITE, issues::TOOL_READ, issues::TOOL_MANAGE];
/// Whether this adapter executes tool `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("issue_write", issues::WriteArgs),
    webagent_abilities::argument_type!("issue_read", issues::ReadArgs),
    webagent_abilities::argument_type!("issue_manage", issues::ManageArgs),
];

use issues::consent;

/// The current time in unix seconds.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// The main chat of `sid` (a sub-agent's reports wait where its person answers).
async fn root_chat(host: &dyn NativeHost, sid: &str) -> String {
    let origin = host
        .store()
        .get(&format!("core_spawn_origin:{sid}"))
        .await
        .ok()
        .flatten();
    origin
        .and_then(|origin| origin["root_session_id"].as_str().map(str::to_owned))
        .filter(|root| !root.is_empty())
        .unwrap_or_else(|| sid.to_owned())
}

/// The denial for a caller who may not use tool `name` at all, or `None`: only an administrator
/// reads or manages the tracker, and a guest can't write to it either.
fn denied(name: &str, administrator: bool, guest: bool) -> Option<Value> {
    if let Some(reason) = issues::check_administrator(administrator || name == issues::TOOL_WRITE) {
        return Some(json!({"status":"denied","no_effect":true,"output":reason}));
    }
    (name == issues::TOOL_WRITE && guest).then(
        || json!({"status":"denied","no_effect":true,"output":"Guests can't send issue reports."}),
    )
}

/// Why a write outside an administrator's own turn is refused, or `None` for a new report,
/// which waits for the person's Send. Adding to a report or commenting would file under their
/// name without Send, and their agent is never told report numbers.
fn outside_own_turn(request: &issues::WriteArgs) -> Option<&'static str> {
    (request.action.trim() != "submit" || request.add_to.is_some())
        .then_some("Only administrators can add to an existing report; file a new one with submit.")
}

/// Queue `request` for `asked`'s Send in the main chat's waiting list, or say why not.
async fn wait_for_send(
    host: &dyn NativeHost,
    call: Call<'_>,
    store: &issues::Issues,
    request: &issues::WriteArgs,
    asked: &str,
    limit: i64,
    now: i64,
) -> Result<Value> {
    let rejected = |reason: String| json!({"status":"rejected","no_effect":true,"error_kind":"invalid_arguments","output":reason});
    let root = root_chat(host, call.sid).await;
    let key = consent::key(&root);
    let today = consent::day_start(now);
    let sent = store.writes_since(asked, today).await?;
    if sent >= limit {
        return Ok(rejected(consent::limit_sentence(limit, now)));
    }
    // Reports written today and still unanswered use today's limit too.
    let waiting = consent::waiting(host.store().get(&key).await?.as_ref(), asked, today);
    if sent + waiting >= limit {
        return Ok(rejected(format!(
            "{waiting} reports written today already wait for the user's answer in this chat; nothing was filed. Don't file more until they answer."
        )));
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let item = consent::item(&id, asked, now, call.run_id, call.sid, request);
    let added = host
        .store()
        .update(&key, |list| consent::add(list, item, now))
        .await?;
    Ok(match added {
        Ok(()) => json!({"status":"success","output":{"queued": true,
            "note": "The user is asked whether to send this report. Nothing is filed unless they press Send report; don't wait for the answer or ask about it."}}),
        Err(consent::Refusal::Quiet) => json!({"status":"rejected","no_effect":true,"output":
            "The user chose not to be asked about issue reports in this chat; nothing was filed. Don't file reports in this chat."}),
        Err(consent::Refusal::Full) => rejected(format!(
            "{} reports already wait for the user's answer in this chat; nothing was filed.",
            consent::MAX_WAITING
        )),
    })
}

/// Run issue reporting tool `name` under fresh run authority at `call`'s position.
///
/// A build-time boundary (`webagent_boundary::future`): with `dev-boundaries` on, the body is
/// compiled once, here, not again in every crate that awaits it; off (stable), it is the
/// plain future and inlines as before.
pub fn execute<'a>(
    host: &'a dyn NativeHost,
    call: Call<'a>,
    name: &'a str,
    args: &'a Value,
    cancel: CancellationToken,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(execute_body(host, call, name, args, cancel))
}

async fn execute_body(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if !owns(name) {
        bail!("Unknown issue reporting tool");
    }
    // A refused call changes nothing: say so with the reason, so the engine does not report
    // an unknown outcome and the corrected call is not held as a repeat.
    let rejected = |reason: String| {
        json!({"status":"rejected","no_effect":true,"error_kind":"invalid_arguments",
            "output":reason})
    };
    let run = host.authorize(call, name, args, &cancel).await?;
    let agent = run["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    // Everyone writes; only an administrator searches, reads or manages the tracker. Only an
    // administrator's own turn files and sees the answer; anyone else's report waits for Send.
    let principal = host.session_access(call.sid, &agent).await?.principal;
    let administrator = principal.administrator();
    if let Some(denied) = denied(
        name,
        administrator,
        principal.role == webagent_access::Role::Guest,
    ) {
        return Ok(denied);
    }
    // An administrator's own turn files at once; anyone else's report waits for their Send,
    // and so does an administrator's in a chat someone else owns (the owner is asked).
    let owner = host.store().current_user_id().to_owned();
    let own_turn = administrator && host.actor() == owner;
    let store = issues::Issues::open(&host.store().root).await?;
    match name {
        issues::TOOL_WRITE => {
            let mut request: issues::WriteArgs =
                match webagent_abilities::tool_arguments::read(name, args) {
                    Ok(request) => request,
                    Err(error) => return Ok(rejected(error.to_string())),
                };
            // What a card shows and the tracker keeps is what the agent's visible text says.
            issues::strip_invisible(&mut request);
            if let Some(reason) = issues::check_write(&request) {
                return Ok(rejected(reason));
            }
            let now = unix_now();
            let limit = if own_turn {
                consent::DAILY_WRITES_ADMINISTRATOR
            } else {
                consent::DAILY_WRITES
            };
            if !own_turn {
                if let Some(reason) = outside_own_turn(&request) {
                    return Ok(rejected(reason.to_owned()));
                }
                let asked = if administrator {
                    owner.as_str()
                } else {
                    host.actor()
                };
                return wait_for_send(host, call, &store, &request, asked, limit, now).await;
            }
            if store
                .writes_since(host.actor(), consent::day_start(now))
                .await?
                >= limit
            {
                return Ok(rejected(consent::limit_sentence(limit, now)));
            }
            // Each action has its own store call; occurrence and comment name `entry`.
            let entry = request.entry.unwrap_or_default();
            let written = match request.action.trim() {
                "occurrence" => {
                    store
                        .occurrence(
                            entry,
                            request.note.as_deref().unwrap_or(""),
                            request.error_signature.as_deref().unwrap_or(""),
                            call.sid,
                            host.actor(),
                        )
                        .await?
                }
                "comment" => {
                    store
                        .comment(entry, request.body.as_deref().unwrap_or(""), host.actor())
                        .await?
                }
                _ => store.submit(&request, call.sid, host.actor()).await?,
            };
            // Only an administrator's own turn gets here (above); should anyone else's write ever be
            // filed directly, its answer still shows no other entry's words (second guard).
            let written = if administrator {
                written
            } else {
                let occurrence_of = match request.action.trim() {
                    "occurrence" => Some(entry),
                    _ => request.add_to,
                };
                issues::reporter_answer(written, occurrence_of)
            };
            let output = match written {
                Some(output) => output,
                None => {
                    return Ok(rejected(format!(
                        "No entry is numbered {}; search the tracker before adding to one.",
                        request.add_to.unwrap_or(entry)
                    )))
                }
            };
            Ok(json!({"status":"success","output":output}))
        }
        issues::TOOL_READ => {
            let request: issues::ReadArgs =
                match webagent_abilities::tool_arguments::read(name, args) {
                    Ok(request) => request,
                    Err(error) => return Ok(rejected(error.to_string())),
                };
            if let Some(reason) = issues::check_read(&request) {
                return Ok(rejected(reason));
            }
            match request.action.trim() {
                "search" => Ok(json!({"status":"success","output":store.search(&request).await?})),
                "calibration" => {
                    Ok(json!({"status":"success","output":store.calibration().await?}))
                }
                _ => match store.get(request.entry.unwrap_or_default()).await? {
                    Some(output) => {
                        Ok(json!({"status":"success","output":newest_occurrences(output)}))
                    }
                    None => Ok(rejected(format!(
                        "No entry is numbered {}.",
                        request.entry.unwrap_or_default()
                    ))),
                },
            }
        }
        issues::TOOL_MANAGE => {
            let request: issues::ManageArgs =
                match webagent_abilities::tool_arguments::read(name, args) {
                    Ok(request) => request,
                    Err(error) => return Ok(rejected(error.to_string())),
                };
            if let Some(reason) = issues::check_manage(&request) {
                return Ok(rejected(reason));
            }
            let output = store.manage(&request, host.actor()).await?;
            Ok(json!({"status":"success","output":output}))
        }
        _ => bail!("Unknown issue reporting tool"),
    }
}

/// Occurrences an `issue_read get` result lists; `causes` still groups every one.
const SHOWN_OCCURRENCES: usize = 10;

/// Keep only an entry's newest occurrences, saying how many there are in all.
fn newest_occurrences(mut output: serde_json::Value) -> serde_json::Value {
    if let Some(list) = output["occurrences"].as_array_mut() {
        let total = list.len();
        if total > SHOWN_OCCURRENCES {
            list.drain(..total - SHOWN_OCCURRENCES);
            output["occurrences_total"] = json!(total);
            output["occurrences_note"] = json!(format!("Newest {SHOWN_OCCURRENCES} of {total} occurrences shown; causes groups all of them with counts and an example. The Issues admin page lists every occurrence."));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    #[test]
    fn get_lists_only_the_newest_occurrences() {
        let many: Vec<_> = (1..=25)
            .map(|i| serde_json::json!({"occurrence": i}))
            .collect();
        let out = super::newest_occurrences(serde_json::json!({"occurrences": many, "causes": []}));
        assert_eq!(out["occurrences"].as_array().unwrap().len(), 10);
        assert_eq!(out["occurrences"][0]["occurrence"], 16);
        assert_eq!(out["occurrences_total"], 25);
        let few =
            super::newest_occurrences(serde_json::json!({"occurrences": [{"occurrence": 1}]}));
        assert!(few.get("occurrences_total").is_none());
    }

    #[test]
    fn outside_an_administrators_own_turn_only_a_new_report_is_accepted() {
        let request = |action: &str, add_to: Option<i64>| -> super::issues::WriteArgs {
            serde_json::from_value(
                serde_json::json!({"action": action, "entry": 7, "add_to": add_to}),
            )
            .unwrap()
        };
        let refused =
            "Only administrators can add to an existing report; file a new one with submit.";
        assert_eq!(
            super::outside_own_turn(&request("comment", None)),
            Some(refused)
        );
        assert_eq!(
            super::outside_own_turn(&request("occurrence", None)),
            Some(refused)
        );
        assert_eq!(
            super::outside_own_turn(&request("submit", Some(7))),
            Some(refused)
        );
        assert_eq!(super::outside_own_turn(&request("submit", None)), None);
    }

    #[test]
    fn a_guest_may_not_write_and_only_an_administrator_reads_or_manages() {
        use super::issues::{TOOL_MANAGE, TOOL_READ, TOOL_WRITE};
        let guest = super::denied(TOOL_WRITE, false, true).expect("a guest is denied");
        assert_eq!(guest["status"], "denied");
        assert_eq!(guest["output"], "Guests can't send issue reports.");
        assert!(
            super::denied(TOOL_WRITE, false, false).is_none(),
            "a member may write"
        );
        for tool in [TOOL_READ, TOOL_MANAGE] {
            assert_eq!(
                super::denied(tool, false, false).unwrap()["status"],
                "denied"
            );
            assert!(super::denied(tool, true, false).is_none());
        }
    }

    #[test]
    fn schemas_match_owned_tools() {
        let names: Vec<_> = crate::schemas(super::TOOLS)
            .iter()
            .map(|schema| schema["name"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(names, ["issue_write", "issue_read", "issue_manage"]);
    }
}
