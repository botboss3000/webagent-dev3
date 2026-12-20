//! Tests of `webagent_storage_host::agent_memberships` that open the whole app's `Store`.
use super::*;
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;

#[cfg(test)]
mod security_tests {
    use super::*;
    #[tokio::test]
    async fn app_admin_has_no_agent_authority_and_explicit_appointments_override_login() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .create_admin_account("owner", "fixture-hash", "fixture-generation")
            .await
            .unwrap();
        for (id, role, tier) in [
            ("outsider", "administrator", "administrator"),
            ("alice", "user", "free"),
        ] {
            let account = json!({"user_id":id,"username":id,"role":role,"tier_id":tier,"status":"active","access_revision":1,"generation":"fixture","is_approved":true});
            sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)")
                .bind(id)
                .bind(id)
                .bind(store.seal(&account).unwrap())
                .execute(&store.app_pool)
                .await
                .unwrap();
        }
        assert_eq!(
            store
                .agent_authority("outsider", "shared_default")
                .await
                .unwrap()["can_manage"],
            false
        );
        let repo = store.access_repository();
        assert!(repo
            .manage_agent_member(
                "outsider",
                "alice",
                "shared_default",
                Some("operator"),
                false,
                0
            )
            .await
            .is_err());
        assert!(repo
            .manage_agent_member("admin", "admin", "shared_default", None, true, 1)
            .await
            .is_err());
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&store.agent_pool)
                .await
                .unwrap();
        let mut metadata = store.unseal_agent(&raw).unwrap();
        metadata["member_access"] = json!({"app_login_members":true,"visitor_access":true,"conversation_privacy":"private"});
        sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
            .bind(store.seal_agent(&metadata).unwrap())
            .execute(&store.agent_pool)
            .await
            .unwrap();
        assert_eq!(
            repo.resolved_membership("alice", "shared_default")
                .await
                .unwrap()
                .unwrap()["capability_level_id"],
            "member"
        );
        repo.manage_agent_member(
            "admin",
            "alice",
            "shared_default",
            Some("visitor"),
            false,
            0,
        )
        .await
        .unwrap();
        assert_eq!(
            repo.resolved_membership("alice", "shared_default")
                .await
                .unwrap()
                .unwrap()["capability_level_id"],
            "visitor"
        );
        repo.manage_agent_member("admin", "alice", "shared_default", None, true, 1)
            .await
            .unwrap();
        assert_eq!(
            repo.resolved_membership("alice", "shared_default")
                .await
                .unwrap()
                .unwrap()["relationship"],
            "revoked"
        );
        repo.manage_agent_member("admin", "alice", "shared_default", None, false, 2)
            .await
            .unwrap();
        assert_eq!(
            repo.resolved_membership("alice", "shared_default")
                .await
                .unwrap()
                .unwrap()["capability_level_id"],
            "member"
        );
        repo.manage_agent_member(
            "admin",
            "alice",
            "shared_default",
            Some("operator"),
            false,
            3,
        )
        .await
        .unwrap();
        assert_eq!(
            store
                .agent_authority("alice", "shared_default")
                .await
                .unwrap()["can_manage"],
            true
        );
        // Only the owner appoints Operators, even when a delegated Operator asks.
        assert!(repo
            .manage_agent_member(
                "alice",
                "outsider",
                "shared_default",
                Some("operator"),
                false,
                0,
            )
            .await
            .is_err());
        repo.manage_agent_member(
            "admin",
            "outsider",
            "shared_default",
            Some("operator"),
            false,
            0,
        )
        .await
        .unwrap();
        assert_eq!(
            store
                .agent_authority("outsider", "shared_default")
                .await
                .unwrap()["can_manage"],
            true
        );
        repo.manage_agent_member("admin", "alice", "shared_default", Some("member"), false, 4)
            .await
            .unwrap();
        assert_eq!(
            store
                .agent_authority("alice", "shared_default")
                .await
                .unwrap()["can_manage"],
            false
        );
        drop(store);
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened
                .agent_authority("outsider", "shared_default")
                .await
                .unwrap()["can_manage"],
            true
        );
    }
}
