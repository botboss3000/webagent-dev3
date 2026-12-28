//! The picture of an app with a published document, read by this server from where that document
//! says it is, else from the document's host, so the connect page loads nothing from outside. It
//! proves nothing by itself: the page shows it only beside a checked host name.
use crate::clients::{admit_setup, MAX_DOCUMENT};
use crate::handover::own_page;
use crate::https;
use crate::routes::{failed, not_found, uncached, Door};
use crate::store::connection;
use anyhow::Result;
use axum::extract::{Extension, Path};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Mutex;
use webagent_app_state::{App, State};
use webagent_host_core::key;
use webagent_outside_agents::{document_address, logo_of_document, Asked};

/// Where sites keep a picture of themselves, the clearest first; asked after the app's document.
const PLACES: [&str; 3] = ["/apple-touch-icon.png", "/favicon.svg", "/favicon.ico"];
const MAX_BYTES: usize = 200 * 1024;
/// A picture, or that there is none, is known this long, in seconds.
const KEPT: u64 = 24 * 60 * 60;
const MAX_KEPT: usize = 100;

/// By document address: when it was read, and the picture as a data address.
static ICONS: Mutex<Option<HashMap<String, (u64, Option<String>)>>> = Mutex::new(None);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sent {
    query: String,
}

/// The kind of picture `bytes` are. A script in an SVG does not run inside an `img`.
fn kind(bytes: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [0, 0, 1, 0, ..] => Some("image/x-icon"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ if text.contains("<svg") && !text.contains("<html") => Some("image/svg+xml"),
        _ => None,
    }
}

impl Door<'_> {
    /// The picture of the app that asks; none for an app that registered itself.
    pub(crate) async fn icon(&self, query: &str) -> Result<Option<String>> {
        let Some((settings, origin)) = self.open()? else {
            return Ok(None);
        };
        let asked = Asked::read(query, origin).ok();
        let address = asked.and_then(|asked| document_address(&asked.client_id));
        self.of_document(address, settings.setups_per_minute, origin)
            .await
    }

    /// The same for the app behind connection `id`.
    async fn icon_of(&self, id: &str) -> Result<Option<String>> {
        let Some((settings, origin)) = self.open()? else {
            return Ok(None);
        };
        let client = connection(self.store, id).await?.map(|found| found.client);
        let address = client
            .filter(|client| client.checked)
            .and_then(|client| document_address(&client.client_id));
        self.of_document(address, settings.setups_per_minute, origin)
            .await
    }

    async fn of_document(
        &self,
        address: Option<url::Url>,
        most: u32,
        origin: &str,
    ) -> Result<Option<String>> {
        let Some(address) =
            address.filter(|address| address.origin().ascii_serialization() != origin)
        else {
            return Ok(None);
        };
        let id = address.as_str();
        let known = |icons: &mut HashMap<String, (u64, Option<String>)>| icons.get(id).cloned();
        if let Some((at, icon)) = with(known) {
            if self.now < at + KEPT {
                return Ok(icon);
            }
        }
        if admit_setup(self.attempts, most, self.now).await.is_err() {
            return Ok(None);
        }
        let document = https::read(&address, MAX_DOCUMENT).await.ok();
        let document = document.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let named = document
            .and_then(|document| logo_of_document(&address, &document))
            .filter(|logo| logo.origin().ascii_serialization() != origin);
        let usual = PLACES.iter().filter_map(|place| address.join(place).ok());
        let mut icon = None;
        for place in named.into_iter().chain(usual) {
            let Ok(bytes) = https::read(&place, MAX_BYTES).await else {
                continue;
            };
            if let Some(kind) = kind(&bytes) {
                icon = Some(format!("data:{kind};base64,{}", STANDARD.encode(bytes)));
                break;
            }
        }
        with(|icons| {
            if icons.len() >= MAX_KEPT {
                icons.clear();
            }
            icons.insert(id.to_owned(), (self.now, icon.clone()));
        });
        Ok(icon)
    }
}

fn with<T>(act: impl FnOnce(&mut HashMap<String, (u64, Option<String>)>) -> T) -> T {
    let mut icons = ICONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    act(icons.get_or_insert_default())
}

pub(crate) async fn icon(
    State(app): State<App>,
    headers: HeaderMap,
    Json(sent): Json<Sent>,
) -> Response {
    if !own_page(&app, &headers) {
        return crate::consent::refused(StatusCode::FORBIDDEN, "Invalid request origin");
    }
    let door = Door::live(&app);
    match door.open() {
        Ok(Some(_)) => {}
        Ok(None) => return not_found(),
        Err(error) => return failed(&error),
    }
    match door.icon(&sent.query).await {
        Ok(icon) => uncached(Json(json!({"icon": icon})).into_response()),
        Err(error) => failed(&error),
    }
}

/// The picture of the app of chat `sid`, for the page behind its link. Null for a chat that is not
/// an outside agent's or not this person's.
pub(crate) async fn chat_icon(
    // The app in this person's name; `State` holds the main administrator's.
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
) -> Response {
    let found = async {
        let chat = app.store.get(&key("session", &sid)).await?;
        let id = chat.as_ref().and_then(|chat| {
            let live = chat["status"] != "deleted";
            chat["outside_agent"]["connection_id"]
                .as_str()
                .filter(|_| live)
        });
        match id {
            Some(id) => Door::live(&app).icon_of(id).await,
            None => Ok(None),
        }
    };
    match found.await {
        Ok(icon) => uncached(Json(json!({"icon": icon})).into_response()),
        Err(error) => failed(&error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_picture_is_a_picture() {
        assert_eq!(kind(b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(
            kind(b"<?xml version='1.0'?><svg xmlns='x'/>"),
            Some("image/svg+xml")
        );
        assert_eq!(kind(b"RIFF\0\0\0\0WEBPVP8"), Some("image/webp"));
        for other in [
            &b"<!doctype html><html><svg></svg></html>"[..],
            b"",
            b"not found",
        ] {
            assert_eq!(kind(other), None);
        }
    }
}
