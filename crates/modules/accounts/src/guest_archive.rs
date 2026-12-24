//! The guest archive's rules (`docs/guest-accounts.md`, "Guest archive"): which expired guest
//! chats are archived for their agent's owner, what an archive keeps, its id, the owner's archive
//! space and the Markdown download. Storage, routes and the clean-up pass are in
//! `webagent-app-access` (`guest_archive`).
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The `account_due` kind whose time is an owner's next archive clean-up.
pub const GUEST_ARCHIVE_DUE: &str = "guest_archive_expiry";
/// The stored format. A later one (attachment files, say) adds fields; this one stays readable.
pub const FORMAT: u64 = 1;
/// The most JSON one archive keeps; past it the oldest messages are left out and counted.
pub const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
const DAY: u64 = 86_400;

/// The id of one guest chat's archive: the same chat always gets the same id, so a retry
/// overwrites its own file instead of making a second archive.
#[must_use]
pub fn archive_id(guest: &str, chat: &str) -> String {
    let digest = Sha256::digest(format!("guest-archive:v1\0{guest}\0{chat}"));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What the owner sees instead of a guest's id: "Guest" and the id's first 6 characters.
#[must_use]
pub fn guest_label(guest: &str) -> String {
    format!("Guest {}", guest.chars().take(6).collect::<String>())
}

/// Whether a guest's expired chats are archived: archiving is on (`days` above 0) and the guest
/// was created after guests started being told (`since`, the release's first start). The
/// guest's server-side creation time decides, never a chat's time.
#[must_use]
pub fn archives(guest_created_at: u64, since: Option<u64>, days: u32) -> bool {
    days > 0 && since.is_some_and(|since| guest_created_at >= since)
}

/// When an archive made at `now` is deleted for good.
#[must_use]
pub fn delete_after(now: u64, days: u32) -> u64 {
    now.saturating_add(u64::from(days).saturating_mul(DAY))
}

/// The owner's archive space: `percent` of their storage limit, or no limit when the plan sets none.
#[must_use]
pub fn space(storage_limit_bytes: Option<u64>, percent: u32) -> Option<u64> {
    storage_limit_bytes.map(|limit| limit / 100 * u64::from(percent.min(100)))
}

/// The only chat roles an archive keeps: what the guest and the agent said. Notices (run
/// failures, audit lines) and anything added later stay out: an allowlist, never a denylist.
pub const KEPT_ROLES: [&str; 2] = ["user", "assistant"];

/// One chat row as the archive keeps it: role, text and time, and for a guest's message its
/// attachments only by name, type and size (`kept: false`: the file itself is not kept). `None`
/// for a role outside [`KEPT_ROLES`].
#[must_use]
pub fn message(role: &str, content: &Value, at: i64, attachments: &Value) -> Option<Value> {
    if !KEPT_ROLES.contains(&role) {
        return None;
    }
    let text = match content {
        Value::String(text) => text.clone(),
        other => other["text"].as_str().unwrap_or_default().to_owned(),
    };
    let files: Vec<Value> = attachments
        .as_array()
        .into_iter()
        .flatten()
        .map(|file| {
            json!({"name":file["name"].as_str().unwrap_or("file"),
                "type":file["media_type"].as_str().unwrap_or(""),
                "size":file["bytes"].as_u64().or_else(|| file["size"].as_u64()).unwrap_or(0),
                "kept":false})
        })
        .collect();
    let mut kept = json!({"role":role,"text":text,"at":at});
    if !files.is_empty() {
        kept["attachments"] = json!(files);
    }
    Some(kept)
}

/// The archive document of one chat, at most [`MAX_ARCHIVE_BYTES`] of JSON: when the messages
/// do not fit, the newest that fit are kept and `omitted` counts the older ones left out.
#[must_use]
pub fn document(
    chat: &Value,
    guest: &str,
    archived_at: u64,
    mut messages: Vec<Value>,
) -> (Value, usize) {
    let sizes: Vec<usize> = messages
        .iter()
        .map(|item| serde_json::to_vec(item).map_or(0, |bytes| bytes.len() + 1))
        .collect();
    let mut total = 4096 + serde_json::to_vec(chat).map_or(0, |bytes| bytes.len());
    let mut keep_from = messages.len();
    while keep_from > 0 && total + sizes[keep_from - 1] <= MAX_ARCHIVE_BYTES {
        keep_from -= 1;
        total += sizes[keep_from];
    }
    let omitted = keep_from;
    let kept = messages.split_off(keep_from);
    let document = json!({"format":FORMAT,"guest":guest_label(guest),"chat":chat,
        "archived_at":archived_at,"omitted":omitted,"messages":kept});
    (document, omitted)
}

/// The Markdown download of an archive: the guest's and the agent's words as plain text under
/// one heading per message. Guest text is untrusted; it is served as a download, never shown as HTML.
#[must_use]
pub fn markdown(document: &Value) -> String {
    let chat = &document["chat"];
    let mut out = format!(
        "# {}\n\n{} with {}. Archived at {} (Unix time).\n",
        chat["title"].as_str().unwrap_or("Guest chat"),
        document["guest"].as_str().unwrap_or("Guest"),
        chat["agent_name"].as_str().unwrap_or("the agent"),
        document["archived_at"]
    );
    if document["omitted"].as_u64().unwrap_or(0) > 0 {
        out.push_str(&format!(
            "\n{} older messages did not fit and were not kept.\n",
            document["omitted"]
        ));
    }
    for item in document["messages"].as_array().into_iter().flatten() {
        let who = match item["role"].as_str() {
            Some("user") => "Guest",
            Some("assistant") => "Agent",
            _ => "Notice",
        };
        out.push_str(&format!("\n## {who} ({})\n\n", item["at"]));
        out.push_str(item["text"].as_str().unwrap_or_default());
        out.push('\n');
        for file in item["attachments"].as_array().into_iter().flatten() {
            out.push_str(&format!(
                "\n- Attachment (not kept): {} ({}, {} bytes)\n",
                file["name"].as_str().unwrap_or("file"),
                file["type"].as_str().unwrap_or(""),
                file["size"]
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_chat_has_one_stable_id_and_the_label_hides_the_guest_id() {
        let id = archive_id("guest-1", "chat-1");
        assert_eq!(id, archive_id("guest-1", "chat-1"));
        assert_ne!(id, archive_id("guest-1", "chat-2"));
        assert_ne!(id, archive_id("guest-2", "chat-1"));
        assert_eq!(id.len(), 64);
        assert_eq!(guest_label("3f9a2c-rest-of-id"), "Guest 3f9a2c");
    }

    #[test]
    fn only_guests_created_after_the_release_are_archived_and_zero_days_is_off() {
        assert!(archives(200, Some(100), 365));
        assert!(archives(100, Some(100), 365));
        assert!(!archives(99, Some(100), 365));
        assert!(!archives(200, None, 365));
        assert!(!archives(200, Some(100), 0));
        assert_eq!(delete_after(10, 1), 10 + DAY);
    }

    #[test]
    fn the_archive_space_is_a_share_of_the_storage_limit() {
        assert_eq!(space(Some(1_000), 10), Some(100));
        assert_eq!(space(Some(1_000), 250), Some(1_000));
        assert_eq!(space(None, 10), None);
    }

    #[test]
    fn a_message_keeps_its_text_and_only_the_names_of_its_attachments() {
        let files = json!([{"id":"a1","name":"cv.pdf","media_type":"application/pdf","bytes":12}]);
        let kept = message("user", &json!("hello"), 5, &files).unwrap();
        assert_eq!(kept["text"], "hello");
        assert_eq!(
            kept["attachments"],
            json!([{"name":"cv.pdf","type":"application/pdf","size":12,"kept":false}])
        );
        assert!(kept["attachments"][0].get("id").is_none());
        let reply = message("assistant", &json!({"text":"hi"}), 6, &json!(null)).unwrap();
        assert_eq!(reply["text"], "hi");
        assert!(reply.get("attachments").is_none());
        // Notices and any other role are left out.
        for role in ["notice", "tool", "system", ""] {
            let row = json!({"kind":"audit","text":"Run stopped"});
            assert!(message(role, &row, 7, &json!(null)).is_none(), "{role}");
        }
    }

    #[test]
    fn a_long_chat_keeps_its_newest_messages_and_counts_the_rest() {
        let big = "x".repeat(MAX_ARCHIVE_BYTES / 3);
        let messages: Vec<Value> = (0..5)
            .filter_map(|at| message("user", &json!(big), at, &json!(null)))
            .collect();
        let (document, omitted) = document(&json!({"title":"t"}), "g", 1, messages);
        assert_eq!(omitted, 3);
        assert_eq!(document["omitted"], 3);
        assert_eq!(document["messages"][0]["at"], 3);
        assert_eq!(document["format"], FORMAT);
        assert!(serde_json::to_vec(&document).unwrap().len() <= MAX_ARCHIVE_BYTES);
    }

    #[test]
    fn the_download_names_who_spoke_and_marks_attachments_not_kept() {
        let messages = vec![
            message(
                "user",
                &json!("<script>hi</script>"),
                1,
                &json!([{"name":"a.txt","media_type":"text/plain","bytes":3}]),
            )
            .unwrap(),
            message("assistant", &json!("Hello"), 2, &json!(null)).unwrap(),
        ];
        let (document, _) = document(
            &json!({"title":"Help","agent_name":"Sam"}),
            "3f9a2c00",
            9,
            messages,
        );
        let text = markdown(&document);
        assert!(text.starts_with("# Help\n\nGuest 3f9a2c with Sam."));
        assert!(text.contains("## Guest (1)\n\n<script>hi</script>\n"));
        assert!(text.contains("- Attachment (not kept): a.txt (text/plain, 3 bytes)"));
        assert!(text.contains("## Agent (2)\n\nHello\n"));
    }
}
