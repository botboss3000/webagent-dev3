//! The caller's sidebar agent order, starred agents, starred-only filter and personally archived
//! agents, in their own database.
use super::*;
use crate::store::StoreRootExt;
use axum::Extension;
use webagent_webapp::preferences::validate_agent_ids;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    order: Vec<String>,
    starred: Vec<String>,
    #[serde(default)]
    archived: Vec<String>,
    hide_unstarred: bool,
    expected_revision: u64,
}
pub async fn read(State(app): State<App>, Extension(identity): Extension<Value>) -> Api {
    let user = identity["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Missing account identity"))?;
    Ok(Json(app.store.for_user(user).await?.agent_sidebar().await?))
}
pub async fn save(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<Update>,
) -> Api {
    let user = identity["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Missing account identity"))?;
    if !validate_agent_ids(&input.order)
        || !validate_agent_ids(&input.starred)
        || !validate_agent_ids(&input.archived)
    {
        return Err(bad("Invalid agent sidebar order or stars"));
    }
    let saved = app
        .store
        .for_user(user)
        .await?
        .save_agent_sidebar(
            &input.order,
            &input.starred,
            &input.archived,
            input.hide_unstarred,
            input.expected_revision,
        )
        .await?
        .ok_or_else(|| conflict("Agent sidebar changed; reload before saving"))?;
    Ok(Json(saved))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn update(order: &[&str], starred: &[&str], expected: u64) -> Json<Update> {
        Json(Update {
            order: order.iter().map(|s| s.to_string()).collect(),
            starred: starred.iter().map(|s| s.to_string()).collect(),
            archived: vec!["b".to_string()],
            hide_unstarred: true,
            expected_revision: expected,
        })
    }
    #[tokio::test]
    async fn sidebar_saves_per_user_and_refuses_stale_or_invalid_saves() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let admin = json!({"_user_id":"admin"});
        let fresh = read(State(app.clone()), Extension(admin.clone()))
            .await
            .unwrap()
            .0;
        assert_eq!(fresh["revision"], 0);
        assert_eq!(fresh["order"], json!([]));
        let saved = save(
            State(app.clone()),
            Extension(admin.clone()),
            update(&["b", "a"], &["a"], 0),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(saved["revision"], 1);
        let again = read(State(app.clone()), Extension(admin.clone()))
            .await
            .unwrap()
            .0;
        assert_eq!(again["order"], json!(["b", "a"]));
        assert_eq!(again["starred"], json!(["a"]));
        assert_eq!(again["hide_unstarred"], true);
        assert_eq!(again["archived"], json!(["b"]));
        assert_eq!(fresh["archived"], json!([]));
        // A stale revision, duplicate ids and bad characters are all refused.
        assert!(save(
            State(app.clone()),
            Extension(admin.clone()),
            update(&["a"], &[], 0)
        )
        .await
        .is_err());
        assert!(save(
            State(app.clone()),
            Extension(admin.clone()),
            update(&["a", "a"], &[], 1)
        )
        .await
        .is_err());
        assert!(save(
            State(app.clone()),
            Extension(admin.clone()),
            update(&["a/b"], &[], 1)
        )
        .await
        .is_err());
        // Another account sees its own empty sidebar, not the admin's.
        let other = app
            .store
            .create_user_account("sidebar-other", "long-placeholder-password-hash")
            .await
            .unwrap();
        let other_id = json!({"_user_id": other["user_id"].as_str().unwrap()});
        assert_eq!(
            read(State(app.clone()), Extension(other_id))
                .await
                .unwrap()
                .0["revision"],
            0
        );
        assert!(read(State(app), Extension(json!({"_user_id":"missing"})))
            .await
            .is_err());
    }
}
