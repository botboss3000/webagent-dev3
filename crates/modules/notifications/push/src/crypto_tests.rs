// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;

fn b64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text).unwrap()
}

/// RFC 8291 section 5 and appendix A, from the shared ECDH secret onward (ring cannot load a
/// fixed private key for key agreement).
#[test]
fn the_rfc_8291_example_from_its_shared_secret() {
    let shared = b64("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs");
    let auth = b64("BTBZMqHH6r4Tts7J_aSIgg");
    let receiver = b64(
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
    );
    let sender = b64(
        "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
    );
    let salt: [u8; 16] = b64("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
    let body = seal(
        &shared,
        &auth,
        &receiver,
        &sender,
        &salt,
        b"When I grow up, I want to be a watermelon",
    )
    .unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.encode(&body),
        concat!(
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml",
            "mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT",
            "pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
        )
    );
}

/// What a browser does with a body: the receiving side of RFC 8291.
fn open(receiver: EphemeralPrivateKey, p256dh: &[u8], auth: &[u8], body: &[u8]) -> Vec<u8> {
    let salt = &body[..16];
    assert_eq!(&body[16..20], &4096u32.to_be_bytes());
    assert_eq!(body[20], 65);
    let sender = &body[21..86];
    let mut ikm = [0u8; 32];
    agree_ephemeral(
        receiver,
        &UnparsedPublicKey::new(&ECDH_P256, sender),
        |shared| {
            expand(
                &Salt::new(HKDF_SHA256, auth).extract(shared),
                &[b"WebPush: info\0", p256dh, sender],
                &mut ikm,
            )
        },
    )
    .unwrap()
    .unwrap();
    let prk = Salt::new(HKDF_SHA256, salt).extract(&ikm);
    let mut key = [0u8; 16];
    expand(&prk, &[b"Content-Encoding: aes128gcm\0"], &mut key).unwrap();
    let mut nonce = [0u8; 12];
    expand(&prk, &[b"Content-Encoding: nonce\0"], &mut nonce).unwrap();
    let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).unwrap());
    let mut record = body[86..].to_vec();
    let text = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut record,
        )
        .unwrap();
    assert_eq!(text.last(), Some(&2));
    text[..text.len() - 1].to_vec()
}

#[test]
fn a_full_round_trip_with_fresh_keys_and_salt() {
    let rng = SystemRandom::new();
    let receiver = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
    let p256dh = receiver.compute_public_key().unwrap().as_ref().to_vec();
    let mut auth = [0u8; 16];
    rng.fill(&mut auth).unwrap();
    let text = br#"{"web_push":8030,"notification":{"title":"A chat"}}"#;
    let body = encrypt(&p256dh, &auth, text).unwrap();
    assert_eq!(body.len(), 86 + text.len() + 1 + 16);
    // Every message has its own salt and key, each checked on its own.
    let other = encrypt(&p256dh, &auth, text).unwrap();
    assert_ne!(body[..16], other[..16]);
    assert_ne!(body[..16], [0u8; 16]);
    assert_ne!(body[21..86], other[21..86]);
    assert_eq!(open(receiver, &p256dh, &auth, &body), text);
}

#[test]
fn long_texts_and_bad_browser_keys_are_refused() {
    let rng = SystemRandom::new();
    let receiver = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
    let p256dh = receiver.compute_public_key().unwrap().as_ref().to_vec();
    let auth = [7u8; 16];
    assert!(encrypt(&p256dh, &auth, &[b'x'; MAX_TEXT]).is_ok());
    assert!(encrypt(&p256dh, &auth, &[b'x'; MAX_TEXT + 1]).is_err());
    let mut wrong = p256dh.clone();
    wrong[0] = 3;
    assert!(encrypt(&wrong, &auth, b"x").is_err());
    assert!(encrypt(&[4u8; 65], &auth, b"x").is_err());
}
