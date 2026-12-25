//! The `host_admin` tool: files host-action requests with the root host helper on behalf of
//! the calling chat, and reads their state. The helper holds every change until an
//! administrator decides it on the Builds page; this tool never decides anything.
use anyhow::{anyhow, bail, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Largest helper reply read back.
const MAX_REPLY: u64 = 2 * 1024 * 1024;

/// The helper's socket under the runtime root the app shares with the host.
fn socket() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("V3_RUNTIME_ROOT").unwrap_or_else(|_| "/runtime".into()))
        .join("host/helper.sock")
}

/// What became of one message to the helper.
enum Reply {
    /// The helper answered with success and this output.
    Done(Value),
    /// Nothing was filed or changed: the helper refused (its reason) or could not be reached.
    NotFiled(String),
}

/// One message to the helper's socket at `path`. Only a failure after the message was sent
/// leaves the outcome unknown (an `Err`); a refusal or an unreachable helper filed nothing.
async fn helper_at(path: &std::path::Path, message: &Value) -> Result<Reply> {
    let Ok(mut stream) = UnixStream::connect(path).await else {
        return Ok(Reply::NotFiled("The host helper is unavailable".into()));
    };
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    stream.write_all(&line).await?;
    let mut reply = Vec::new();
    BufReader::new(stream.take(MAX_REPLY))
        .read_until(b'\n', &mut reply)
        .await?;
    let value: Value = serde_json::from_slice(&reply)?;
    if value["status"] != "success" {
        return Ok(Reply::NotFiled(
            value["output"]
                .as_str()
                .unwrap_or("The host helper refused the request")
                .to_owned(),
        ));
    }
    Ok(Reply::Done(value["output"].clone()))
}

/// Where the run that filed host request `id` is kept while the request waits, when an outside
/// agent started that run: the helper itself only knows the chat.
pub fn origin_key(id: &str) -> String {
    format!("host_request_origin:{id}")
}

/// The helper message that cancels an approved install that has not started, recording `user`
/// as the canceller.
fn cancel_message(request_id: Option<String>, user: &str) -> Result<Value> {
    let id = request_id
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow!("cancel needs request_id"))?;
    Ok(json!({"op":"cancel","id":id,"by":user}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_sends_the_request_and_the_caller_to_the_helper() {
        assert_eq!(
            json!({"op":"cancel","id":"r1","by":"admin"}),
            cancel_message(Some("r1".into()), "admin").unwrap()
        );
        assert!(cancel_message(None, "admin").is_err());
    }

    /// A one-reply stub of the host helper at `dir/helper.sock`: answers the first message
    /// with `reply` and hands that message back.
    fn stub(dir: &std::path::Path, reply: Value) -> tokio::task::JoinHandle<Value> {
        let listener = tokio::net::UnixListener::bind(dir.join("helper.sock")).unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut line = Vec::new();
            BufReader::new(read)
                .read_until(b'\n', &mut line)
                .await
                .unwrap();
            let mut out = serde_json::to_vec(&reply).unwrap();
            out.push(b'\n');
            write.write_all(&out).await.unwrap();
            serde_json::from_slice(&line).unwrap()
        })
    }

    /// #52: a request the helper refuses was never filed, so the chat is told that (not an
    /// unknown outcome, and not to wait for a notice).
    #[tokio::test]
    async fn a_refused_request_reads_as_not_filed() {
        let dir = tempfile::tempdir().unwrap();
        let seen = stub(
            dir.path(),
            json!({"status":"error","output":"path not in the host profile"}),
        );
        let args = json!({"action":"request","host_action":"file_write",
            "host_args":{"path":"/home/ar/x.md","content":"x"}});
        let reply = call_at(&dir.path().join("helper.sock"), &args, "s1", "admin")
            .await
            .unwrap();
        assert_eq!(reply["status"], "rejected");
        assert_eq!(reply["error_kind"], "not_started");
        let output = reply["output"].as_str().unwrap();
        assert!(output.starts_with("Not filed") && output.contains("path not in the host profile"));
        assert_eq!(
            seen.await.unwrap()["requester"],
            json!({"session":"s1","user":"admin"})
        );
        let gone = call_at(&dir.path().join("missing.sock"), &args, "s1", "admin")
            .await
            .unwrap();
        assert_eq!(gone["status"], "rejected");
    }

    /// A filed request names this chat as requester and tells the agent the notice will come.
    #[tokio::test]
    async fn a_filed_request_waits_for_its_notice() {
        let dir = tempfile::tempdir().unwrap();
        let _seen = stub(
            dir.path(),
            json!({"status":"success","output":{"id":"r1","state":"pending"}}),
        );
        let args = json!({"action":"request","host_action":"noop"});
        let reply = call_at(&dir.path().join("helper.sock"), &args, "s1", "admin")
            .await
            .unwrap();
        assert_eq!(reply["status"], "success");
        assert!(reply["note"]
            .as_str()
            .unwrap()
            .contains("background notice"));
    }
}

/// `host_admin`'s arguments; `host_action`/`host_args` are for `request` only and
/// `request_id` for `check` and `cancel` only.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arguments {
    action: String,
    #[serde(default)]
    host_action: Option<String>,
    #[serde(default)]
    host_args: Option<Map<String, Value>>,
    #[serde(default)]
    request_id: Option<String>,
}

/// One `host_admin` call: `status` (read host status now), `request` (file `host_action`
/// with `host_args`) or `check` (a request's state by `request_id`). `user` and `sid` are
/// the trusted caller, recorded as the requester so the decision wakes this chat.
pub fn call<'a>(
    args: &'a Value,
    sid: &'a str,
    user: &'a str,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(call_body(args, sid, user))
}
async fn call_body(args: &Value, sid: &str, user: &str) -> Result<Value> {
    call_at(&socket(), args, sid, user).await
}
async fn call_at(path: &std::path::Path, args: &Value, sid: &str, user: &str) -> Result<Value> {
    let args: Arguments = Arguments::deserialize(args)
        .map_err(|error| anyhow!("host_admin: invalid arguments: {error}"))?;
    let requester = json!({"session": sid, "user": user});
    let message = match args.action.as_str() {
        "status" => json!({"op":"request","action":"host_status","args":{},"requester":requester}),
        "request" => {
            let action = args
                .host_action
                .filter(|a| !a.is_empty())
                .ok_or_else(|| anyhow!("request needs host_action"))?;
            let host_args = Value::Object(args.host_args.unwrap_or_default());
            json!({"op":"request","action":action,"args":host_args,"requester":requester})
        }
        "check" => {
            let id = args
                .request_id
                .ok_or_else(|| anyhow!("check needs request_id"))?;
            json!({"op":"status","id":id})
        }
        "cancel" => cancel_message(args.request_id, user)?,
        other => bail!("Unknown host_admin action {other:?}; use status, request, check or cancel"),
    };
    let filing = args.action == "request";
    let output = match helper_at(path, &message).await? {
        Reply::Done(output) => output,
        // #52: a refused request (for example a path outside the host profile) filed nothing,
        // so no decision or notice will follow; say so instead of an unknown outcome.
        Reply::NotFiled(reason) => {
            let output = if filing {
                format!("Not filed; nothing changed and no notice will follow. {reason}")
            } else {
                format!("Nothing changed. {reason}")
            };
            return Ok(json!({"status":"rejected","error_kind":"not_started","output":output}));
        }
    };
    let note = match output["state"].as_str() {
        Some("pending") => "Waiting for an administrator on the Builds page. End your turn; a background notice wakes this chat when it is decided and finished.",
        Some("running") => "Approved and running. A background notice wakes this chat when it finishes.",
        _ => "",
    };
    Ok(json!({"status":"success","output":output,"note":note}))
}
