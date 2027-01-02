//! Claims that are only displayed.
use serde_json::Value;

/// Characters of a name and an email address at most.
const MAX_NAME: usize = 80;
const MAX_EMAIL: usize = 254;

/// A person's name to display, trimmed; `None` when it cannot be shown.
pub fn shown_name(claim: Option<Value>) -> Option<String> {
    shown(claim, MAX_NAME)
}

/// An email address to display; `None` when it does not look like one. Not a verified address.
pub fn shown_email(claim: Option<Value>) -> Option<String> {
    let unfit = |c: char| c.is_whitespace() || joins(c);
    shown(claim, MAX_EMAIL).filter(|email| email.contains('@') && !email.contains(unfit))
}

/// The two joiners, which Persian and emoji need inside a name.
fn joins(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// Characters that turn the writing direction and could disguise what stands beside the text, and
/// characters nobody sees, which could make an empty name or hide a text in one.
fn hidden(c: char) -> bool {
    matches!(
        c as u32,
        0xad | 0x34f
            | 0x61c
            | 0x115f
            | 0x1160
            | 0x17b4
            | 0x17b5
            | 0x180e
            | 0x200b
            | 0x200e
            | 0x200f
            | 0x2028..=0x202e
            | 0x2060..=0x206f
            | 0x2800
            | 0x3164
            | 0xfeff
            | 0xffa0
            | 0xfff0..=0xfffb
            | 0x1bca0..=0x1bca3
            | 0x1d173..=0x1d17a
            | 0xe0000..=0xe00ff
            | 0xe01f0..=0xe0fff
    )
}

/// Variation selectors, the Mongolian ones included: they only change how the character before
/// them looks.
fn varies(c: char) -> bool {
    matches!(c as u32, 0x180b..=0x180d | 0x180f | 0xfe00..=0xfe0f | 0xe0100..=0xe01ef)
}

/// Whether `c` shows something by itself; joiners and variation selectors only change others.
fn visible(c: char) -> bool {
    !c.is_whitespace() && !joins(c) && !varies(c)
}

/// Whether a variation selector stands anywhere but right after a visible character. Several in a
/// row could carry a hidden text.
fn stray_selector(text: &str) -> bool {
    let mut after_visible = false;
    text.chars().any(|c| {
        let stray = varies(c) && !after_visible;
        after_visible = visible(c);
        stray
    })
}

/// A text to display, with something to see in it.
fn shown(claim: Option<Value>, max: usize) -> Option<String> {
    let Some(Value::String(text)) = claim else {
        return None;
    };
    let text = text.trim();
    let unfit = |c: char| c.is_control() || hidden(c);
    let fits = text.chars().count() <= max && text.chars().any(visible);
    (fits && !text.contains(unfit) && !stray_selector(text)).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_unusable_text_is_left_out() {
        assert_eq!(shown_name(None), None);
        for name in [
            json!(" "),
            json!(7),
            json!("a\nb"),
            json!("a\u{202e}b"),
            json!("x".repeat(81)),
        ] {
            assert_eq!(shown_name(Some(name.clone())), None, "{name}");
        }
        assert_eq!(shown_name(Some(json!(" Dana "))).as_deref(), Some("Dana"));
        assert!(shown_name(Some(json!("é".repeat(80)))).is_some());
        for email in [json!("dana"), json!("a b@example.test"), Value::Null] {
            assert_eq!(shown_email(Some(email.clone())), None, "{email}");
        }
        assert!(shown_email(Some(json!("dana@example.test"))).is_some());
    }

    #[test]
    fn hidden_and_turning_characters_are_refused() {
        let name = |text: String| shown_name(Some(json!(text)));
        for c in [
            0xad, 0x34f, 0x61c, 0x115f, 0x1160, 0x17b4, 0x17b5, 0x180e, 0x200b, 0x200e, 0x200f,
            0x2028, 0x2029, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2060, 0x2066, 0x2067, 0x2068,
            0x2069, 0x206f, 0x2800, 0x3164, 0xfeff, 0xffa0, 0xfff0, 0xfff8, 0xfff9, 0xfffb,
            0x1bca0, 0x1bca3, 0x1d173, 0x1d17a, 0xe0000, 0xe0041, 0xe007f, 0xe0080, 0xe00ff,
            0xe01f0, 0xe0fff,
        ] {
            let c = char::from_u32(c).unwrap_or('a');
            assert_eq!(name(format!("Da{c}na")), None, "{c:?}");
        }
        // Joiners and variation selectors are fine in a name, but are none by themselves.
        let kept = [
            "\u{645}\u{6cc}\u{200c}\u{62e}",
            "\u{1f469}\u{200d}\u{1f4bb}",
            "\u{2764}\u{fe0f}",
            "\u{1820}\u{180b}\u{1821}",
        ];
        for text in kept {
            assert_eq!(name(text.into()).as_deref(), Some(text));
        }
        for c in ['\u{200c}', '\u{200d}', '\u{fe0f}', '\u{e0100}'] {
            assert_eq!(name(c.into()), None, "{c:?}");
        }
        for c in ['\u{180b}', '\u{180d}', '\u{180f}', '\u{fe0f}', '\u{e01ef}'] {
            assert_eq!(name(c.into()), None, "{c:?}");
            assert!(name(format!("Dana{c}")).is_some(), "{c:?}");
            assert_eq!(name(format!("Dana{c}{c}")), None, "{c:?}");
            assert_eq!(name(format!("Dana\u{200d}{c}")), None, "{c:?}");
        }
        assert_eq!(shown_email(Some(json!("da\u{200d}na@example.test"))), None);
    }
}
