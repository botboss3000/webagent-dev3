// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};

/// Plain JSON instead of the store's encryption: these tests are about the key, not the codec.
struct Plain;

impl Sealer for Plain {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(value)?)
    }
    fn unseal(&self, data: &[u8]) -> Result<Value> {
        Ok(serde_json::from_slice(data)?)
    }
}

async fn pool() -> SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL)")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn the_key_is_made_once_and_replaced_only_on_request() {
    let pool = pool().await;
    let first = current(&pool, &Plain).await.unwrap();
    assert_eq!(first.public.len(), 65);
    assert_eq!(first.public[0], 4);
    assert_eq!(first.id().len(), 16);
    let (again, also) = tokio::join!(current(&pool, &Plain), current(&pool, &Plain));
    assert_eq!(again.unwrap().id(), first.id());
    assert_eq!(also.unwrap().id(), first.id());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    let replaced = replace(&pool, &Plain).await.unwrap();
    assert_ne!(replaced.id(), first.id());
    assert_eq!(current(&pool, &Plain).await.unwrap().id(), replaced.id());
}

#[tokio::test]
async fn a_later_first_use_keeps_the_stored_key() {
    let pool = pool().await;
    let first = current(&pool, &Plain).await.unwrap();
    // A first use that lost the race inserts its own key: the stored one stays.
    insert_first(&pool, &seal(&Plain, &generate().unwrap()).unwrap())
        .await
        .unwrap();
    assert_eq!(current(&pool, &Plain).await.unwrap().id(), first.id());
}

#[tokio::test]
async fn an_unreadable_key_is_an_error_not_a_new_key() {
    let pool = pool().await;
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
        .bind(KEY_DOC)
        .bind(br#"{"pkcs8":"bm90IGEga2V5"}"#.to_vec())
        .execute(&pool)
        .await
        .unwrap();
    assert!(current(&pool, &Plain).await.is_err());
}

fn decode(part: &str) -> Value {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
}

#[tokio::test]
async fn a_token_is_signed_for_one_origin_and_verifies() {
    let key = current(&pool().await, &Plain).await.unwrap();
    let token = key
        .token("https://fcm.googleapis.com", "https://app.example", 1_000)
        .unwrap();
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(decode(parts[0]), json!({"typ":"JWT","alg":"ES256"}));
    assert_eq!(
        decode(parts[1]),
        json!({"aud":"https://fcm.googleapis.com","exp":1_000 + 12 * 3600,"sub":"https://app.example"})
    );
    let signature = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    assert_eq!(signature.len(), 64);
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &key.public)
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
        .unwrap();
}

#[tokio::test]
async fn tokens_are_kept_per_origin_and_key_for_six_hours() {
    let pool = pool().await;
    let key = current(&pool, &Plain).await.unwrap();
    let sub = "https://app.example";
    let one = "https://wns2-par02p.notify.windows.com";
    let two = "https://wns2-bl2p.notify.windows.com";
    let first = authorization(&key, one, sub, 10_000).unwrap();
    assert!(first.starts_with("vapid t="));
    assert!(first.ends_with(&format!(", k={}", key.public())));
    assert_eq!(authorization(&key, one, sub, 10_000 + 3600).unwrap(), first);
    // Two Microsoft hosts get two tokens.
    assert_ne!(authorization(&key, two, sub, 10_000).unwrap(), first);
    // After six hours, or after it was forgotten, a fresh token.
    let later = authorization(&key, one, sub, 10_000 + 6 * 3600).unwrap();
    assert_ne!(later, first);
    forget(&key, one);
    let refreshed = authorization(&key, one, sub, 10_000 + 6 * 3600).unwrap();
    assert_ne!(refreshed, later);
    // A token made while the clock was fast is not used once the clock is corrected.
    assert_ne!(
        authorization(&key, one, sub, 10_000 + 5 * 3600).unwrap(),
        refreshed
    );
    // Another key for the same origin gets its own token.
    let other = replace(&pool, &Plain).await.unwrap();
    assert_ne!(
        authorization(&other, one, sub, 10_000 + 6 * 3600).unwrap(),
        later
    );
}
