//! Diagnostics as an ability plugin. It reads nothing itself: each call becomes one
//! declared host request (`diagnostics.*`, `review.*`) that the app answers for the call's
//! own session and run, checking administrator authority where the action needs it. The
//! app's finished tool result comes back as `{"tool_result": ...}` and reaches the agent
//! unchanged.
use serde_json::{json, Value};
use std::future::Future;

/// Tools this plugin runs.
pub const TOOLS: [&str; 3] = ["read_diagnostics", "agent_review", "test_login"];

/// The app, as one plugin call sees it.
pub trait Host {
    /// Make the declared request `name` with `params` and a JSON `body`.
    fn request(
        &self,
        name: &str,
        params: Value,
        body: Value,
    ) -> impl Future<Output = Result<Value, String>> + Send;
}

/// One tool call and the facts the host supplies with it.
pub struct Call<'a> {
    pub tool: &'a str,
    pub arguments: &'a Value,
    /// Stable for this call and its retries.
    pub request_id: &'a str,
    pub now_ms: u64,
}

/// The argument names `tool` accepts; any other is refused like its tool.json does.
pub fn arguments(tool: &str) -> Option<&'static [&'static str]> {
    match tool {
        "read_diagnostics" => Some(&["run_id", "issues", "scope", "user_id", "since"]),
        "agent_review" => Some(&[
            "tool",
            "class",
            "kind",
            "template",
            "note",
            "action",
            "title",
            "detail",
            "severity",
            "evidence",
            "subject_session_id",
            "release_id",
        ]),
        "test_login" => Some(&["tier"]),
        _ => None,
    }
}

/// The host request one call makes: its name, params and body.
fn route(tool: &str, arguments: &Value) -> Result<(&'static str, Value, Value), String> {
    let allowed = self::arguments(tool).ok_or("Unknown Diagnostics tool")?;
    if let Some(unknown) = arguments
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys())
        .find(|key| !allowed.contains(&key.as_str()))
    {
        return Err(format!("Unknown argument: {unknown}"));
    }
    Ok(match tool {
        "read_diagnostics" if arguments["issues"] == true => {
            ("diagnostics.issues", Value::Null, arguments.clone())
        }
        "read_diagnostics" => (
            "diagnostics.progress",
            json!({"run_id": arguments.get("run_id").cloned().unwrap_or(Value::Null)}),
            Value::Null,
        ),
        "agent_review" => {
            let name = match arguments["action"].as_str() {
                Some("resolve") => "review.resolve",
                Some("open") => "review.open",
                _ => "review.note",
            };
            (name, Value::Null, arguments.clone())
        }
        // The app signs the call's own browser in; the cookie never comes back here.
        "test_login" => ("testing.login", Value::Null, arguments.clone()),
        _ => return Err("Unknown Diagnostics tool".into()),
    })
}

/// Run one tool call.
pub async fn call<H: Host + Sync>(host: &H, call: Call<'_>) -> Result<Value, String> {
    let (name, params, body) = route(call.tool, call.arguments)?;
    let result = host.request(name, params, body).await?;
    Ok(json!({"tool_result": result}))
}

/// Drives one call to completion; host requests answer synchronously over stdio.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::sync::Mutex;

    /// Requests as `(name, params, body)`.
    type Seen = Vec<(String, Value, Value)>;

    /// Records each request and answers with a fixed result.
    struct Fake(Mutex<Seen>);

    impl Host for Fake {
        fn request(
            &self,
            name: &str,
            params: Value,
            body: Value,
        ) -> impl Future<Output = Result<Value, String>> + Send {
            self.0.lock().unwrap().push((name.to_owned(), params, body));
            std::future::ready(Ok(json!({"status":"denied","output":"x"})))
        }
    }

    fn run(tool: &str, arguments: Value) -> (Result<Value, String>, Seen) {
        let host = Fake(Mutex::new(Vec::new()));
        let result = block_on(call(
            &host,
            Call {
                tool,
                arguments: &arguments,
                request_id: "r",
                now_ms: 0,
            },
        ));
        (result, host.0.into_inner().unwrap())
    }

    #[test]
    fn each_call_is_one_request_and_relays_the_app_result() {
        let (result, seen) = run("read_diagnostics", json!({"run_id":"current"}));
        assert_eq!(
            result.unwrap(),
            json!({"tool_result":{"status":"denied","output":"x"}})
        );
        assert_eq!(
            seen,
            vec![(
                "diagnostics.progress".to_owned(),
                json!({"run_id":"current"}),
                Value::Null
            )]
        );
        let (_, seen) = run("read_diagnostics", json!({}));
        assert_eq!(seen[0].1, json!({"run_id":null}));
        let filter = json!({"issues":true,"scope":"all"});
        let (_, seen) = run("read_diagnostics", filter.clone());
        assert_eq!(seen[0].0, "diagnostics.issues");
        assert_eq!(seen[0].2, filter);
        for (action, name) in [
            (json!("resolve"), "review.resolve"),
            (json!("open"), "review.open"),
            (json!("note"), "review.note"),
            (Value::Null, "review.note"),
        ] {
            let arguments = json!({"action":action,"note":"n"});
            let (_, seen) = run("agent_review", arguments.clone());
            assert_eq!((seen[0].0.as_str(), &seen[0].2), (name, &arguments));
        }
    }

    #[test]
    fn test_login_is_one_testing_login_request() {
        let arguments = json!({"tier":"free"});
        let (result, seen) = run("test_login", arguments.clone());
        assert!(result.is_ok());
        assert_eq!(
            seen,
            vec![("testing.login".to_owned(), Value::Null, arguments)]
        );
        let (result, seen) = run("test_login", json!({"tier":"free","cookie":"x"}));
        assert!(result.is_err());
        assert!(seen.is_empty());
    }

    #[test]
    fn unknown_tools_make_no_request() {
        let (result, seen) = run("file_read", json!({}));
        assert!(result.is_err());
        assert!(seen.is_empty());
    }

    /// This ability's folder, or its copy under `V3_ABILITIES_ROOT` when that is set.
    fn ability_folder() -> std::path::PathBuf {
        std::env::var_os("V3_ABILITIES_ROOT").map_or_else(
            || std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            |root| std::path::PathBuf::from(root).join("Administrator/diagnostics"),
        )
    }

    /// The `parameters.properties` names of `tool`'s tool.json in [`ability_folder`].
    fn declared(tool: &str) -> std::collections::BTreeSet<String> {
        let path = ability_folder()
            .join("tools")
            .join(tool)
            .join(format!("{tool}.tool.json"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let json: Value = serde_json::from_str(&text).expect("tool.json parses");
        json["parameters"]["properties"]
            .as_object()
            .map(|properties| properties.keys().cloned().collect())
            .unwrap_or_default()
    }

    #[test]
    fn tools_accept_exactly_their_declared_arguments() {
        // A packaged plugin build carries only the plugin's source, not the ability's tools/
        // folder; the check runs wherever the tool definitions sit next to the plugin.
        if !ability_folder().join("tools").is_dir() {
            use std::io::Write as _;
            // Straight to stderr: the test harness hides a passing test's `eprintln!`.
            let _ = writeln!(std::io::stderr(), "skipped: tools_accept_exactly_their_declared_arguments: the tool definitions are not next to this build");
            return;
        }
        for tool in TOOLS {
            let accepted: std::collections::BTreeSet<String> = arguments(tool)
                .expect("every tool has an allowlist")
                .iter()
                .map(|name| (*name).to_owned())
                .collect();
            assert_eq!(
                accepted,
                declared(tool),
                "{tool}: allowlist and tool.json differ"
            );
        }
    }
}
