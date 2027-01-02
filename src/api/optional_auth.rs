//! Optional sign-in for a public route that adds data for a signed-in caller and never refuses
//! anyone: a request without a person's valid browser sign-in (no cookie, an expired one, a
//! bearer as chat widgets send, an agent's read-only browser) continues unauthenticated, and a
//! person's sign-in runs the full identity layer first.
use super::{auth, now, App, Next, Request, Response, State};
use crate::access::identity::CredentialKind;
use axum::http::header::AUTHORIZATION;
use webagent_accounts_host::group_accounts::GroupAccounts;

pub(super) async fn optional(State(app): State<App>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if headers.contains_key(AUTHORIZATION) {
        return next.run(request).await;
    }
    let token = webagent_accounts::session_token(headers);
    let found = async {
        let accounts = GroupAccounts::of_cookie(&app.store, token).await?;
        accounts.repository().inspect_session(token, now()).await
    };
    let person = match found.await {
        Ok(Some(candidate)) => candidate.finish().is_some_and(|session| {
            matches!(
                CredentialKind::of_sign_in(&session.document),
                CredentialKind::Person | CredentialKind::TestPersona
            )
        }),
        _ => false,
    };
    if person {
        auth::auth(State(app), request, next).await
    } else {
        next.run(request).await
    }
}
