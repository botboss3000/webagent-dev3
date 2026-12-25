//! The pictures an agent's chat look paints as backgrounds: adding, listing and removing them for
//! the people who manage the agent, and serving them to everyone who sees the chat. They are plain
//! files in the agent's data folder, so they count toward its storage and go with the agent.
//! Which files and links are accepted is `webagent_webapp::chat_images`.
use crate::store::storage_limits::{AttachmentStoreExt, StorageUsageStoreExt};
use crate::{
    bad, conflict, json, Api, ApiError, App, Deserialize, HeaderValue, IntoResponse, Json, Path,
    Response, Result, State, StatusCode, Value,
};
use base64::Engine as _;
use std::path::PathBuf;
use webagent_chat::agent_config::WEB_DOCUMENT;
use webagent_webapp::chat_images::{self as images, Kind};

/// What a browser may do with a picture opened on its own: draw it, and nothing else.
const PICTURE_POLICY: &str =
    "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:";

/// One new picture: its bytes in base64, SVG text, or an image attached to the caller's chat.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum NewPicture {
    Data(String),
    Svg(String),
    AttachmentId(String),
}

struct Stored {
    file: String,
    bytes: u64,
    modified: std::time::SystemTime,
}

fn folder(app: &App, agent: &str) -> PathBuf {
    app.store
        .root
        .join("agent_data")
        .join(agent)
        .join(images::FOLDER)
}

/// The agent's pictures, newest first; an agent without any has no folder.
async fn stored(app: &App, agent: &str) -> Result<Vec<Stored>> {
    let folder = folder(app, agent);
    tokio::task::spawn_blocking(move || {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file = entry.file_name().to_string_lossy().into_owned();
            let details = entry.metadata()?;
            if details.is_file() && Kind::of_file(&file).is_some() {
                found.push(Stored {
                    file,
                    bytes: details.len(),
                    modified: details.modified()?,
                });
            }
        }
        found.sort_by_key(|picture| std::cmp::Reverse(picture.modified));
        Ok(found)
    })
    .await?
}

/// Everything saved that may name one of this agent's pictures: its look, the app's, its avatar.
async fn looks(app: &App, agent: &str) -> Result<String> {
    let own = crate::chat_config::record(&app.store, agent, WEB_DOCUMENT).await?;
    let app_look = webagent_webapp::web_config::load_live()?.base;
    let avatar: Option<String> = sqlx::query_scalar("SELECT avatar_image FROM agents WHERE id=?")
        .bind(agent)
        .fetch_optional(&app.store.for_agent(agent).await?.agent_pool)
        .await?;
    let avatar = avatar.unwrap_or_default();
    Ok(format!("{}{app_look} {avatar}", own["overlay"]))
}

fn view(agent: &str, picture: &Stored, looks: &str) -> Value {
    let src = images::link(agent, &picture.file);
    json!({
        "id": picture.file.split('.').next(),
        "in_use": looks.contains(&src),
        "src": src,
        "bytes": picture.bytes,
        "media_type": Kind::of_file(&picture.file).map(Kind::media_type),
    })
}

pub(crate) async fn list(State(app): State<App>, Path(agent): Path<String>) -> Api {
    crate::chat_config::managed(&app, &agent, WEB_DOCUMENT).await?;
    let looks = looks(&app, &agent).await?;
    let pictures: Vec<Value> = stored(&app, &agent)
        .await?
        .iter()
        .map(|picture| view(&agent, picture, &looks))
        .collect();
    let most = images::limits_live()?.max_per_agent;
    Ok(Json(json!({"images": pictures, "max_per_agent": most})))
}

/// The bytes of an image already sent in one of the caller's own chats.
async fn attached(app: &App, id: &str) -> std::result::Result<Vec<u8>, ApiError> {
    let missing = || bad("No sent attachment with this id in your chats");
    if !webagent_files::uploads::upload_id_ok(id) {
        return Err(missing());
    }
    let record = app.store.get(&webagent_files::attachment_key(id)).await?;
    let record = record
        .filter(|record| !record["run_id"].is_null())
        .ok_or_else(missing)?;
    Ok(app.store.attachment_bytes(&record).await?)
}

pub(crate) async fn add(
    State(app): State<App>,
    Path(agent): Path<String>,
    Json(picture): Json<NewPicture>,
) -> Api {
    crate::chat_config::managed(&app, &agent, WEB_DOCUMENT).await?;
    app.store
        .check_agent_folder(&agent)
        .await?
        .map_err(|message| ApiError(StatusCode::PAYLOAD_TOO_LARGE, message))?;
    let limits = images::limits_live()?;
    if stored(&app, &agent).await?.len() >= limits.max_per_agent {
        return Err(conflict(&format!(
            "This agent already keeps {} images; remove one first",
            limits.max_per_agent
        )));
    }
    let bytes = match picture {
        NewPicture::Data(data) => base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| bad("data must be the file in base64"))?,
        NewPicture::Svg(text) => text.into_bytes(),
        NewPicture::AttachmentId(id) => attached(&app, &id).await?,
    };
    let (kind, bytes) = images::accept(bytes, limits).map_err(|reason| bad(&reason))?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let file = format!("{id}.{}", kind.extension());
    let size = bytes.len();
    let folder = folder(&app, &agent);
    let path = folder.join(&file);
    // A finished file only ever appears under its own name: written beside it, then renamed.
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        use std::io::Write;
        std::fs::create_dir_all(&folder)?;
        let partial = path.with_extension("new");
        let mut output = std::fs::File::create(&partial)?;
        output.write_all(&bytes)?;
        output.sync_all()?;
        std::fs::rename(&partial, &path)
    })
    .await
    .map_err(anyhow::Error::from)?
    .map_err(anyhow::Error::from)?;
    Ok(Json(json!({
        "id": id,
        "src": images::link(&agent, &file),
        "bytes": size,
        "media_type": kind.media_type(),
        "in_use": false,
    })))
}

/// Remove a picture no saved look or avatar names, so neither loses one it shows.
pub(crate) async fn remove(
    State(app): State<App>,
    Path((agent, id)): Path<(String, String)>,
) -> Api {
    crate::chat_config::managed(&app, &agent, WEB_DOCUMENT).await?;
    let pictures = stored(&app, &agent).await?;
    let picture = pictures
        .iter()
        .find(|picture| picture.file.split('.').next() == Some(id.as_str()))
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Image not found".into()))?;
    if looks(&app, &agent)
        .await?
        .contains(&images::link(&agent, &picture.file))
    {
        return Err(conflict(
            "A saved chat look or the agent's avatar still shows this image; take it off there first",
        ));
    }
    tokio::fs::remove_file(folder(&app, &agent).join(&picture.file))
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Json(json!({"id": id, "removed": true})))
}

/// `GET /chat-images/{agent}/{file}`: one picture, to anyone who has its link. A look's links are
/// already public to whoever may open the agent's chat or website widget, signed in or not, and
/// the random file name keeps every other picture from being found.
pub(crate) async fn serve(
    State(app): State<App>,
    Path((agent, file)): Path<(String, String)>,
) -> std::result::Result<Response, ApiError> {
    let missing = || ApiError(StatusCode::NOT_FOUND, "Image not found".into());
    let kind = Kind::of_file(&file)
        .filter(|_| webagent_access::valid_agent_id(&agent))
        .ok_or_else(missing)?;
    // This route reads no database, so it looks for a stopped agent's mark itself.
    if webagent_storage::agent_stop::closed(&app.store.root, &agent) {
        return Err(missing());
    }
    let path = folder(&app, &agent).join(&file);
    let bytes = tokio::fs::read(path).await.map_err(|_| missing())?;
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert("content-type", HeaderValue::from_static(kind.media_type()));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(PICTURE_POLICY),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HeaderMap;
    use webagent_accounts_host::AccountsStore;

    const SVG: &str = "<svg viewBox='0 0 4 4'><path d='M0 0h4'/></svg>";

    async fn open(app: &App, uri: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
        use tower::ServiceExt;
        let request = axum::http::Request::builder().uri(uri);
        let response = crate::router(app.clone())
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap();
        (parts.status, parts.headers, bytes.to_vec())
    }

    #[tokio::test]
    async fn a_manager_adds_a_picture_visitors_see_it_and_a_shown_one_cannot_be_removed() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = || Path("shared_default".to_owned());
        let added = add(
            State(app.clone()),
            agent(),
            Json(NewPicture::Svg(SVG.into())),
        )
        .await
        .unwrap()
        .0;
        let (id, src) = (
            added["id"].as_str().unwrap().to_owned(),
            added["src"].as_str().unwrap().to_owned(),
        );
        // No sign-in: a website visitor's browser asks for the link in the look it was given.
        let (status, headers, bytes) = open(&app, &src).await;
        assert_eq!((status, bytes.as_slice()), (StatusCode::OK, SVG.as_bytes()));
        let header = |name: &str| headers[name].to_str().unwrap().to_owned();
        assert_eq!(header("content-type"), "image/svg+xml");
        assert_eq!(header("content-security-policy"), PICTURE_POLICY);
        assert_eq!(header("x-content-type-options"), "nosniff");
        assert!(header("cache-control").contains("immutable"));
        // The look takes the link, and the picture then stays while the look shows it.
        let look = |src: Value| json!({"bubble.agent":{"common":{"agent":{"surface":{"image":{"src":src}}}}}});
        let save = |patch: Value, revision: i64| {
            let body = json!({"patch": patch, "expected_revision": revision});
            crate::chat_config::patch(
                State(app.clone()),
                Path(("shared_default".to_owned(), WEB_DOCUMENT.to_owned())),
                Json(serde_json::from_value(body).unwrap()),
            )
        };
        let _ = save(look(json!(src)), 0).await.unwrap();
        let listed = list(State(app.clone()), agent()).await.unwrap().0;
        assert_eq!(listed["images"][0]["in_use"], true);
        let gone = || Path(("shared_default".to_owned(), id.clone()));
        let refused = remove(State(app.clone()), gone()).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::CONFLICT);
        let _ = save(look(Value::Null), 1).await.unwrap();
        // The avatar keeps its picture the same way.
        let avatar = |link: &str| {
            sqlx::query("UPDATE agents SET avatar_image=? WHERE id='shared_default'")
                .bind(link.to_owned())
                .execute(&app.store.agent_pool)
        };
        avatar(&src).await.unwrap();
        let refused = remove(State(app.clone()), gone()).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::CONFLICT);
        avatar("").await.unwrap();
        let _ = remove(State(app.clone()), gone()).await.unwrap();
        assert_eq!(open(&app, &src).await.0, StatusCode::NOT_FOUND);
        let listed = list(State(app.clone()), agent()).await.unwrap().0;
        assert_eq!(listed["images"], json!([]));
    }

    #[tokio::test]
    async fn other_files_and_other_people_are_refused() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = || Path("shared_default".to_owned());
        for picture in [
            NewPicture::Svg("<svg><script/></svg>".into()),
            NewPicture::Data("not base64!".into()),
            NewPicture::Data("PGh0bWw+".into()),
            NewPicture::AttachmentId("../secret".into()),
            NewPicture::AttachmentId(uuid::Uuid::new_v4().to_string()),
        ] {
            let refused = add(State(app.clone()), agent(), Json(picture))
                .await
                .unwrap_err();
            assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{}", refused.1);
        }
        let database = "/chat-images/shared_default/..%2Fshared_default.db";
        assert_eq!(open(&app, database).await.0, StatusCode::NOT_FOUND);
        let guest = app.store.create_guest_account().await.unwrap();
        let mut outsider = app.clone();
        outsider.store = app
            .store
            .for_user(guest["user_id"].as_str().unwrap())
            .await
            .unwrap();
        let refused = add(
            State(outsider.clone()),
            agent(),
            Json(NewPicture::Svg(SVG.into())),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
        let refused = list(State(outsider), agent()).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
    }
}
