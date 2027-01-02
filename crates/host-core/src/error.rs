//! The HTTP error every host API handler returns.
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

/// Public status and message; internal causes are logged, never returned.
#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub String);

/// Result of a JSON API handler.
pub type Api = Result<Json<Value>, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let retryable = matches!(
            self.0,
            StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS
        );
        let mut response = (self.0, Json(json!({"error": self.1}))).into_response();
        if retryable {
            // A capacity refusal is temporary: tell the client when to come back.
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("2"),
            );
        }
        response
    }
}

/// Every temporary capacity refusal in the error chain, where the refused step wrote nothing:
/// the account-database slot budget ([`webagent_storage::pool::Busy`], refused before the
/// database opens), a connection pool that timed out handing out a connection, or a thread that
/// could not be created ("Resource temporarily unavailable", os error 11). These are answered
/// 503 with a retry hint, never 500. A database that stayed locked past its busy timeout is not
/// in this list: it can fail a handler after earlier statements committed, and a client repeating
/// such a request could repeat those effects, so it stays a 500 (API-SLOT-WAIT).
pub fn retryable_capacity(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| match cause.downcast_ref::<sqlx::Error>() {
            Some(sqlx::Error::PoolTimedOut) => true,
            Some(sqlx::Error::Io(io)) => io.raw_os_error() == Some(11),
            _ => false,
        })
        || error.chain().any(|cause| {
            cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.raw_os_error() == Some(11))
        })
        || error
            .downcast_ref::<webagent_storage::pool::Busy>()
            .is_some()
}

impl From<anyhow::Error> for ApiError {
    /// The log line names the code line of the `?` that gave up, so a 500 can be traced.
    #[track_caller]
    fn from(error: anyhow::Error) -> Self {
        if error
            .downcast_ref::<webagent_chat::session::ArchivedSession>()
            .is_some()
        {
            return ApiError(StatusCode::NOT_FOUND, "Session not found".into());
        }
        if retryable_capacity(&error) {
            tracing::warn!(
                cause = %storage_cause(&error),
                "Request refused: capacity is busy, retryable"
            );
            return Self(
                StatusCode::SERVICE_UNAVAILABLE,
                "The server is busy; retry in a few seconds".into(),
            );
        }
        let cause = storage_cause(&error);
        // The request's 500 is filed by route with this type (file_server_errors).
        webagent_issue_reporting::system::note_error_type(&cause);
        // In the message, not a field: the filed issue is keyed by the event's field names.
        tracing::error!(
            %cause,
            "Request storage or execution operation failed at {}",
            std::panic::Location::caller()
        );
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Operation failed; check development logs".into(),
        )
    }
}

/// Middleware: a request answered 500 is filed as a detected issue by its route template and
/// error type, never its concrete path or content, for the account sign-in noted; whether it
/// counts is decided at filing (docs/issue-reporting.md, "System failures").
pub async fn file_server_errors(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let method = request.method().to_string();
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|path| path.as_str().to_owned());
    let (response, error_type, owner) =
        webagent_issue_reporting::system::with_request(next.run(request)).await;
    if response.status() == StatusCode::INTERNAL_SERVER_ERROR {
        webagent_issue_reporting::system::report_http_500(
            &method,
            route.as_deref().unwrap_or("(no matched route)"),
            error_type.as_deref().unwrap_or("unknown"),
            owner,
        );
    }
    response
}

/// Whether a request changes an account or how it signs in, so its warning mail and Notifications
/// page entry belong to it (docs/security-spec/authentication-and-sessions.md, AUTH-16).
fn changes_an_account(method: &axum::http::Method, path: &str) -> bool {
    !method.is_safe()
        && [
            "/api/v3/auth/",
            "/api/v3/admin/access/accounts/",
            "/api/v3/oauth/consent/approve",
            "/api/v3/outside-tokens",
            "/oauth/token",
        ]
        .iter()
        .any(|start| path.starts_with(start))
}

/// Middleware: a change to an account runs to its end although the client closed the connection,
/// so a saved change never goes without its Notifications page entry.
pub async fn finish_account_changes(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if changes_an_account(request.method(), request.uri().path()) {
        to_the_end(next.run(request)).await
    } else {
        next.run(request).await
    }
}

/// Run `work` in a task of its own, which goes on when the caller is dropped.
async fn to_the_end<F>(work: F) -> F::Output
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    match tokio::spawn(work).await {
        Ok(output) => output,
        Err(failed) => std::panic::resume_unwind(failed.into_panic()),
    }
}

/// A broker call that got no answer: connecting, sending or reading failed (#403: the broker
/// restarted for an install while a Builds page read was open). It carries only the transport's
/// fixed stage and code names; the adapter that sees the transport wraps its failure in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerUnreachable {
    pub stage: String,
    pub code: String,
}

impl std::fmt::Display for BrokerUnreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "broker call failed: {}/{}", self.stage, self.code)
    }
}

impl std::error::Error for BrokerUnreachable {}

/// The database or I/O cause in `error`'s chain, which names no user data. Other causes can
/// quote request content, so only their absence is logged.
pub(crate) fn storage_cause(error: &anyhow::Error) -> String {
    // Attached with `.context()` by the broker adapter: only `downcast_ref` finds a context value.
    if let Some(unreachable) = error.downcast_ref::<BrokerUnreachable>() {
        return unreachable.to_string();
    }
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<sqlx::Error>() {
            return match error {
                sqlx::Error::Database(_)
                | sqlx::Error::Io(_)
                | sqlx::Error::PoolTimedOut
                | sqlx::Error::PoolClosed
                | sqlx::Error::WorkerCrashed => error.to_string(),
                _ => "other database error".into(),
            };
        }
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            return format!(
                "I/O {:?} (os error {:?})",
                error.kind(),
                error.raw_os_error()
            );
        }
    }
    "not a database or I/O error".into()
}

// Module error conversions live here: the orphan rule allows them only in the
// crate that owns `ApiError` or the one that owns the module error.
impl From<webagent_models::api::Error> for ApiError {
    fn from(error: webagent_models::api::Error) -> Self {
        match error {
            webagent_models::api::Error::Public(status, message) => Self(status, message),
            webagent_models::api::Error::Internal(error) => error.into(),
        }
    }
}

impl From<webagent_accounts::api::Error> for ApiError {
    fn from(error: webagent_accounts::api::Error) -> Self {
        match error {
            webagent_accounts::api::Error::Public(status, message) => Self(status, message),
            webagent_accounts::api::Error::Storage(error) => Self::from(error),
        }
    }
}

/// 400 with a public message.
pub fn bad(message: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

/// 409 with a public message.
pub fn conflict(message: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_account_changes_run_to_their_end() {
        use axum::http::Method;
        for path in [
            "/api/v3/auth/passkeys/register/finish",
            "/api/v3/auth/password-reset/confirm",
            "/api/v3/admin/access/accounts/u1/second-factors",
            "/api/v3/outside-tokens",
        ] {
            assert!(changes_an_account(&Method::POST, path), "{path}");
            assert!(!changes_an_account(&Method::GET, path), "{path}");
        }
        assert!(!changes_an_account(&Method::POST, "/api/v3/sessions"));
    }

    #[tokio::test]
    async fn work_goes_on_when_its_caller_is_dropped() {
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let (done, finished) = tokio::sync::oneshot::channel();
        let mut caller = Box::pin(to_the_end(async move {
            let _ = wait.await;
            let _ = done.send("written");
        }));
        // The caller starts the work and goes away before it ends.
        tokio::select! {
            biased;
            () = &mut caller => unreachable!("the work still waits"),
            () = tokio::task::yield_now() => {}
        }
        drop(caller);
        go.send(()).unwrap();
        assert_eq!(finished.await.unwrap(), "written");
    }

    #[test]
    /// #403: a broker call with no answer names its fixed stage and code, nothing else.
    fn an_unreachable_broker_is_named_by_stage_and_code() {
        let error = anyhow::anyhow!("transport detail").context(BrokerUnreachable {
            stage: "ResponseRead".into(),
            code: "DisconnectedResponse".into(),
        });
        assert_eq!(
            storage_cause(&error),
            "broker call failed: ResponseRead/DisconnectedResponse"
        );
        assert_eq!(
            storage_cause(&anyhow::anyhow!("x")),
            "not a database or I/O error"
        );
    }

    #[test]
    /// Every temporary capacity failure is retried, and an ordinary failure is not.
    fn capacity_refusals_are_retryable_and_real_faults_are_not() {
        assert!(retryable_capacity(&anyhow::Error::new(
            webagent_storage::pool::Busy
        )));
        assert!(retryable_capacity(&anyhow::Error::from(
            std::io::Error::from_raw_os_error(11)
        )));
        assert!(!retryable_capacity(&anyhow::Error::from(
            std::io::Error::from_raw_os_error(2)
        )));
        assert!(!retryable_capacity(&anyhow::anyhow!(
            "not a database or I/O error"
        )));
        // A pool that handed out no connection refused before any statement ran.
        assert!(retryable_capacity(&anyhow::Error::from(
            sqlx::Error::PoolTimedOut
        )));
        // A closed pool is a fault, not capacity, and stays a 500.
        assert!(!retryable_capacity(&anyhow::Error::from(
            sqlx::Error::PoolClosed
        )));
    }

    #[test]
    /// A capacity refusal answers 503 with a retry hint; any other failure stays a 500.
    fn a_busy_server_answers_503_and_a_fault_answers_500() {
        let busy = ApiError::from(anyhow::Error::new(webagent_storage::pool::Busy)).into_response();
        assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            busy.headers()
                .get(axum::http::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()),
            Some("2")
        );
        let fault = ApiError::from(anyhow::anyhow!("not a database or I/O error")).into_response();
        assert_eq!(fault.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(fault
            .headers()
            .get(axum::http::header::RETRY_AFTER)
            .is_none());
    }
}
