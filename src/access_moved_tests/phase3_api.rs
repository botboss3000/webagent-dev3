//! Tests of `webagent_app_access::phase3_api` that need the whole app (root split AA1 kept them in the root).
#[allow(unused_imports)]
use crate::access_test_prelude::*;
#[allow(unused_imports)]
use crate::*;
#[allow(unused_imports)]
use webagent_app_access::phase3_api::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_tests::fixture;

    #[tokio::test]
    async fn account_management_adapter_requires_current_administrator() {
        let (_root, app) = fixture().await;
        let admin = json!({"_user_id":"admin"});
        let Json(created) = account_management::create_account(
            State(app.clone()),
            Extension(admin.clone()),
            Json(account_management::NewAccount {
                username: "new_user".into(),
                password: "test-password-only".into(),
            }),
        )
        .await
        .unwrap();
        let id = created["account"]["user_id"].as_str().unwrap();
        let pending = json!({"_user_id":id});
        assert!(
            account_management::accounts(State(app.clone()), Extension(pending.clone()))
                .await
                .is_err()
        );
        let Json(updated) = change_account(
            State(app.clone()),
            Extension(admin.clone()),
            Path(id.into()),
            Json(AccountChange {
                expected_revision: 1,
                status: AccountStatus::Active,
                tier_id: "free".into(),
                tier_until: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(updated["account"]["status"], "active");
        assert!(
            account_management::accounts(State(app.clone()), Extension(pending.clone()))
                .await
                .is_err()
        );
        let Json(promoted) = change_account(
            State(app.clone()),
            Extension(admin),
            Path(id.into()),
            Json(AccountChange {
                expected_revision: 2,
                status: AccountStatus::Active,
                tier_id: "administrator".into(),
                tier_until: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(promoted["account"]["role"], "administrator");
        assert!(
            account_management::accounts(State(app.clone()), Extension(pending))
                .await
                .is_ok()
        );
    }
    #[tokio::test]
    async fn session_run_stop_withdraws_only_own_browser_and_requires_worker_ack() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (_root, app) = fixture().await;
        let sid = crate::uuid();
        let other = crate::uuid();
        let cookie = crate::runtime_tests::new_cookie();
        let other_cookie = crate::runtime_tests::new_cookie();
        for (id, token) in [(&sid, &cookie), (&other, &other_cookie)] {
            app.store
                .put(
                    &crate::key("session", id),
                    &json!({"id":id,"agent_id":"shared_default"}),
                )
                .await
                .unwrap();
            app.store
                .put(
                    &format!("administrator_browser:{id}"),
                    &json!({"cookie":token,"session_id":id}),
                )
                .await
                .unwrap();
            app.store
                .put_account_doc(
                    &format!("auth:{}", crate::digest(&json!(token))),
                    &json!({"user_id":"admin"}),
                )
                .await
                .unwrap();
        }
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(cookie))),
                &json!({"user_id":"admin"}),
            )
            .await
            .unwrap();
        let listener = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
        let expected = sid.clone();
        let worker = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["name"], "run_stop");
            assert_eq!(request["workspace"], expected);
            let response = format!(
                "{}\n",
                json!({"version":2,"id":request["id"],"result":{"status":"success"}})
            );
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        stop_session_runs(&app, &sid).await.unwrap();
        worker.await.unwrap();
        assert!(app
            .store
            .get(&format!("administrator_browser:{sid}"))
            .await
            .unwrap()
            .is_none());
        assert!(app
            .store
            .account_doc(&format!("auth:{}", crate::digest(&json!(cookie))))
            .await
            .unwrap()
            .is_none());
        assert!(app
            .store
            .get(&format!("administrator_browser:{other}"))
            .await
            .unwrap()
            .is_some());
        assert!(app
            .store
            .account_doc(&format!("auth:{}", crate::digest(&json!(other_cookie))))
            .await
            .unwrap()
            .is_some());
    }
    #[tokio::test]
    async fn user_session_stop_keeps_a_running_build_authority() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (_root, app) = fixture().await;
        let sid = crate::uuid();
        app.store
            .put(
                &crate::key("session", &sid),
                &json!({"id":sid,"agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        let record = json!({"session_id":sid,"run_id":"r","tool_name":"build_work",
            "access_fingerprint":"authority:build_work"});
        app.store
            .put(&format!("administrator_host:{sid}"), &record)
            .await
            .unwrap();
        let listener = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
        let worker = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["name"], "run_stop");
            let response = format!(
                "{}\n",
                json!({"version":2,"id":request["id"],"result":{"status":"success"}})
            );
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        stop_session_resources(&app, &sid, true).await.unwrap();
        worker.await.unwrap();
        assert_eq!(
            app.store
                .get(&format!("administrator_host:{sid}"))
                .await
                .unwrap(),
            Some(record),
            "the broker job keeps its lease until it ends"
        );
    }
    #[tokio::test]
    async fn failed_shutdown_keeps_restriction_durable_and_withdraws_authentication() {
        let (_root, app) = fixture().await;
        let sid = crate::uuid();
        let cookie = crate::runtime_tests::new_cookie();
        app.store
            .put(
                &crate::key("session", &sid),
                &json!({"id":sid,"agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        app.store
            .put(
                &format!("administrator_browser:{sid}"),
                &json!({"cookie":cookie}),
            )
            .await
            .unwrap();
        let auth = format!("auth:{}", crate::digest(&json!(cookie)));
        app.store
            .put_account_doc(&auth, &json!({"user_id":"admin"}))
            .await
            .unwrap();
        let result = crate::api::session_mode_set(
            State(app.clone()),
            Path(sid.clone()),
            Json(crate::api::SessionModeBody {
                mode: "plan".into(),
                expected_revision: None,
                confirm_write: false,
            }),
        )
        .await;
        assert!(matches!(
            result,
            Err(ApiError(StatusCode::SERVICE_UNAVAILABLE, _))
        ));
        assert_eq!(
            crate::session_mode(&app, &sid).await.unwrap()["execution_mode"],
            "plan"
        );
        assert!(app.store.account_doc(&auth).await.unwrap().is_none());
        assert!(app
            .store
            .get(&format!("administrator_browser:{sid}"))
            .await
            .unwrap()
            .is_none());
        // A caller retry can confirm no-worker shutdown without widening the saved mode.
        let _ = crate::api::session_mode_set(
            State(app.clone()),
            Path(sid.clone()),
            Json(crate::api::SessionModeBody {
                mode: "plan".into(),
                expected_revision: None,
                confirm_write: false,
            }),
        )
        .await
        .unwrap();
        assert!(stop_session_runs(&app, &crate::uuid()).await.is_err());
    }
}
