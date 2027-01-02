//! Passes made by the code the settings page gives a website's developer
//! (`web/pages/agent/embedding/website-sign-in-code.js`), run with the real libraries.
use super::*;
use crate::Limits;
use webagent_platform::secret::SecretBytes;

/// The library, when it made the pass, and the pass in pieces.
const MADE: [(&str, u64, &str); 3] = [
    (
        "jsonwebtoken 9.0.3 (Node)",
        1_798_856_781,
        concat!(
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCIsImtp",
            "ZCI6ImtpZGZvcnNhbXBsZXMwMDEifQ",
            ".",
            "eyJuYW1lIjoiQW5uIMOWJ0JyaWVuIiwiaWF0IjoxNzk4ODU2NzgxLCJleHAiOjE3OTg4NT",
            "cwODEsImF1ZCI6ImNvbm5lY3Rpb24tZm9yLXNhbXBsZXMiLCJzdWIiOiI0MiJ9",
            ".",
            "zXXgRcXJF9v4esCvXEBcp7ivBjyTTAz7vFx4O_MBJqs",
        ),
    ),
    (
        "firebase/php-jwt 7.3.1 (PHP)",
        1_798_856_782,
        concat!(
            "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzI1NiIsImtp",
            "ZCI6ImtpZGZvcnNhbXBsZXMwMDEifQ",
            ".",
            "eyJzdWIiOiI0MiIsImF1ZCI6ImNvbm5lY3Rpb24tZm9yLXNhbXBsZXMiLCJpYXQiOjE3OT",
            "g4NTY3ODIsImV4cCI6MTc5ODg1NzA4MiwibmFtZSI6IkFubiBcdTAwZDYnQnJpZW4ifQ",
            ".",
            "_cqPb7s40Miu1Jy_qB_SMnxm0X2kikK_svJRyqg4OCw",
        ),
    ),
    (
        "PyJWT 2.13.0 (Python)",
        1_798_856_782,
        concat!(
            "eyJhbGciOiJIUzI1NiIsImtpZCI6ImtpZGZvcnNh",
            "bXBsZXMwMDEiLCJ0eXAiOiJKV1QifQ",
            ".",
            "eyJzdWIiOiI0MiIsImF1ZCI6ImNvbm5lY3Rpb24tZm9yLXNhbXBsZXMiLCJpYXQiOjE3OT",
            "g4NTY3ODIsImV4cCI6MTc5ODg1NzA4MiwibmFtZSI6IkFubiBcdTAwZDYnQnJpZW4ifQ",
            ".",
            "GaXTaBgqYnD1WNchBRVaO7-uTXgR19kWwruRtXIF7-U",
        ),
    ),
];

#[test]
fn the_code_given_to_developers_makes_passes_that_are_accepted() {
    let secret = format!("{}A", "s".repeat(42));
    let key = Key::from_stored(
        "kidforsamples001".into(),
        "connection-for-samples".into(),
        SecretBytes::new(secret.into_bytes()),
    )
    .unwrap();
    let limits = Limits::default().validate().unwrap();
    for (library, made, pass) in MADE {
        let person = check(pass, &key, &limits, made + 1).expect(library);
        assert_eq!(person.subject, "42", "{library}");
        assert_eq!(
            person.name.as_deref(),
            Some("Ann \u{d6}'Brien"),
            "{library}"
        );
        // Five minutes, and the minute two clocks may differ.
        assert!(check(pass, &key, &limits, made + 361).is_err(), "{library}");
    }
}
