//! Pictures a chat look may paint behind its elements: which links a look may name, which files
//! count as pictures, and what is taken out of them before they are kept.
//!
//! A look stores only a link. `/chat-images/<agent>/<id>.<ext>` is a picture kept with that agent
//! (the root adapter `chat/host/chat_images.rs` stores and serves it); `/web/chat-images/<name>.<ext>`
//! is a file shipped with the app, for the app's own look. Spec: `docs/web-chat-config.md`.
use serde::Deserialize;

/// The folder inside an agent's data folder that holds its pictures.
pub const FOLDER: &str = "chat_images";
const AGENT_PREFIX: &str = "/chat-images/";
const APP_PREFIX: &str = "/web/chat-images/";
const LIMITS_FILE: &str = "config/web/chat-images.json";
/// The largest limit the settings file may set; the add route's body limit follows from it.
const MAX_LIMIT_KB: usize = 8192;
/// Bytes the add request may hold: the largest picture in base64, and the JSON around it.
pub const BODY_LIMIT: usize = MAX_LIMIT_KB * 1024 / 3 * 4 + 4096;

/// A picture format a browser paints as a CSS background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Webp,
    Gif,
    Avif,
    Svg,
}

impl Kind {
    const ALL: [Self; 6] = [
        Self::Png,
        Self::Jpeg,
        Self::Webp,
        Self::Gif,
        Self::Avif,
        Self::Svg,
    ];

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
            Self::Avif => "avif",
            Self::Svg => "svg",
        }
    }

    #[must_use]
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
            Self::Avif => "image/avif",
            Self::Svg => "image/svg+xml",
        }
    }

    /// The format of a stored file name (`<id>.<ext>`), or `None` when the name is not one.
    #[must_use]
    pub fn of_file(name: &str) -> Option<Self> {
        let (id, extension) = name.split_once('.')?;
        let kind = Self::ALL
            .into_iter()
            .find(|kind| kind.extension() == extension)?;
        id_ok(id).then_some(kind)
    }

    /// The format the bytes really are, whatever the sender called them.
    fn of_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(Self::Gif)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(Self::Webp)
        } else if matches!(bytes.get(4..12), Some(b"ftypavif" | b"ftypavis")) {
            Some(Self::Avif)
        } else {
            let text = std::str::from_utf8(bytes).ok()?;
            svg_root(text).then_some(Self::Svg)
        }
    }
}

/// A stored picture's id: 32 lowercase hex digits, random or from random ids, so a link cannot be guessed.
#[must_use]
pub fn id_ok(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Where an id tells a picture the Designer agent made (8) from one a person added: a random UUID
/// always has 4 here, so the two never mix.
const MAKER_DIGIT: usize = 12;

/// The id of a picture the Designer made, from the hex digest of the call that made it: a repeated
/// call names the same file. `None` when `digest` is not one.
#[must_use]
pub fn designer_id(digest: &str) -> Option<String> {
    let mut id = digest.get(..32)?.to_owned();
    id.replace_range(MAKER_DIGIT..=MAKER_DIGIT, "8");
    id_ok(&id).then_some(id)
}

/// Whether the Designer made the picture with this file name.
#[must_use]
pub fn designer_made(file: &str) -> bool {
    Kind::of_file(file).is_some() && file.as_bytes()[MAKER_DIGIT] == b'8'
}

/// The link a look uses for a stored picture.
#[must_use]
pub fn link(agent: &str, file: &str) -> String {
    format!("{AGENT_PREFIX}{agent}/{file}")
}

fn name_ok(name: &str, longest: usize) -> bool {
    !name.is_empty()
        && name.len() <= longest
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Whether a look may name `text`: one of the two link forms exactly, so a value can never leave
/// this app or add CSS.
#[must_use]
pub fn link_ok(text: &str) -> bool {
    if let Some((agent, file)) = text
        .strip_prefix(AGENT_PREFIX)
        .and_then(|rest| rest.split_once('/'))
    {
        return name_ok(agent, 128) && Kind::of_file(file).is_some();
    }
    text.strip_prefix(APP_PREFIX)
        .and_then(|file| file.split_once('.'))
        .is_some_and(|(name, extension)| {
            name_ok(name, 64) && Kind::ALL.iter().any(|kind| kind.extension() == extension)
        })
}

/// How large and how many an agent's pictures may be (`config/web/chat-images.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Limits {
    pub max_image_kb: usize,
    pub max_svg_kb: usize,
    pub max_per_agent: usize,
}

/// The limits in force, read live.
pub fn limits_live() -> anyhow::Result<Limits> {
    let bytes = webagent_configuration::live::read(LIMITS_FILE, 64 * 1024, |bytes| {
        parse_limits(bytes).map(|_| ())
    })?;
    parse_limits(&bytes)
}

fn parse_limits(bytes: &[u8]) -> anyhow::Result<Limits> {
    let limits: Limits = serde_json::from_slice(bytes)?;
    for (name, value, most) in [
        ("max_image_kb", limits.max_image_kb, MAX_LIMIT_KB),
        ("max_svg_kb", limits.max_svg_kb, MAX_LIMIT_KB),
        ("max_per_agent", limits.max_per_agent, 1000),
    ] {
        anyhow::ensure!(
            (1..=most).contains(&value),
            "{LIMITS_FILE}: {name} must be from 1 to {most}"
        );
    }
    Ok(limits)
}

/// Check a new picture and return its format with the bytes to keep, or why it is refused.
pub fn accept(bytes: Vec<u8>, limits: Limits) -> Result<(Kind, Vec<u8>), String> {
    let kind = Kind::of_bytes(&bytes)
        .ok_or("Not a picture this chat can use: send PNG, JPEG, WebP, GIF, AVIF or SVG")?;
    let most = if kind == Kind::Svg {
        limits.max_svg_kb
    } else {
        limits.max_image_kb
    };
    if bytes.len() > most * 1024 {
        return Err(format!(
            "The picture is {} KB; the most is {most} KB. Send a smaller one",
            bytes.len().div_ceil(1024)
        ));
    }
    match kind {
        Kind::Svg => {
            if let Some(problem) = std::str::from_utf8(&bytes).ok().and_then(svg_problem) {
                return Err(problem.to_owned());
            }
            Ok((kind, bytes))
        }
        // Phone photos are JPEGs that carry where they were taken, and a look's pictures reach
        // every visitor of the chat.
        // shortcut: only JPEG, extend when cameras commonly save another format accepted here.
        Kind::Jpeg => Ok((kind, without_jpeg_metadata(&bytes))),
        _ => Ok((kind, bytes)),
    }
}

/// Whether the first element is `<svg>`, after any XML declaration, comments and doctype.
fn svg_root(text: &str) -> bool {
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        let end = if rest.starts_with("<!--") {
            "-->"
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            ">"
        } else {
            break;
        };
        let Some(at) = rest.find(end) else {
            return false;
        };
        rest = rest[at + end.len()..].trim_start();
    }
    rest.strip_prefix("<svg")
        .is_some_and(|after| after.starts_with(|c: char| c.is_whitespace() || c == '>'))
}

/// Why an SVG cannot be a background, if it cannot. A browser runs no script and loads no other
/// file for a background picture, and the served file is sandboxed besides; this refuses such
/// files at the door and says so, rather than showing them with parts missing.
fn svg_problem(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let active = [
        "<script",
        "<foreignobject",
        "<iframe",
        "<object",
        "<embed",
        "javascript:",
        "<!entity",
    ];
    let event = lower
        .split(|c: char| c.is_whitespace() || matches!(c, '<' | '/' | '"' | '\''))
        .any(|word| word.starts_with("on") && word.contains('='));
    if event || active.iter().any(|refused| lower.contains(refused)) {
        return Some("The SVG holds scripts or embedded pages; use plain drawing markup");
    }
    let outside = ["href", "url("].iter().any(|mark| {
        lower.split(mark).skip(1).any(|after| {
            let value = after
                .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '=' | '"' | '\''));
            !value.starts_with('#') && !value.starts_with("data:")
        })
    });
    (outside || lower.contains("@import"))
        .then_some("The SVG points to other files or pages; put everything it needs inside it")
}

/// A JPEG without its camera and editing details (location included). The turn a phone records
/// instead of rotating the picture is kept, or the picture would lie on its side.
fn without_jpeg_metadata(bytes: &[u8]) -> Vec<u8> {
    const START_OF_SCAN: u8 = 0xDA;
    let mut kept = bytes[..2].to_vec();
    let mut at = 2;
    while let Some(&[0xFF, marker, high, low]) = bytes.get(at..at + 4) {
        if marker == 0xFF {
            at += 1; // a fill byte before the marker
            continue;
        }
        let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
        let Some(segment) = bytes.get(at..end).filter(|_| marker != START_OF_SCAN) else {
            break;
        };
        match marker {
            // Exif and XMP, then Photoshop details, then comments.
            0xE1 => {
                if let Some(turn) = exif_turn(segment) {
                    kept.extend_from_slice(b"\xFF\xE1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01");
                    kept.extend_from_slice(b"\x01\x12\0\x03\0\0\0\x01\0");
                    kept.extend_from_slice(&[turn, 0, 0, 0, 0, 0, 0]);
                }
            }
            0xED | 0xFE => {}
            _ => kept.extend_from_slice(segment),
        }
        at = end;
    }
    kept.extend_from_slice(&bytes[at.min(bytes.len())..]);
    kept
}

/// The orientation (2 to 8) an Exif segment records; `None` for upright or none recorded.
fn exif_turn(segment: &[u8]) -> Option<u8> {
    const ORIENTATION: usize = 0x0112;
    let tiff = segment.get(4..)?.strip_prefix(b"Exif\0\0")?;
    let little = tiff.starts_with(b"II");
    let number = |at: usize, width: usize| -> Option<usize> {
        let bytes = tiff.get(at..at.checked_add(width)?)?;
        let join = |sum: usize, byte: &u8| sum << 8 | usize::from(*byte);
        Some(if little {
            bytes.iter().rev().fold(0, join)
        } else {
            bytes.iter().fold(0, join)
        })
    };
    let first = number(4, 4)?;
    let entries = number(first, 2)?;
    let entry = (0..entries)
        .map(|index| first + 2 + index * 12)
        .find(|at| number(*at, 2) == Some(ORIENTATION))?;
    let turn = u8::try_from(number(entry + 8, 2)?).ok()?;
    (2..=8).contains(&turn).then_some(turn)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        max_image_kb: 1,
        max_svg_kb: 1,
        max_per_agent: 2,
    };
    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn a_look_may_name_only_this_apps_pictures() {
        for link in [
            format!("/chat-images/shared_default/{ID}.webp"),
            format!("/chat-images/agent-1/{ID}.svg"),
            "/web/chat-images/paper_grain.png".to_owned(),
        ] {
            assert!(link_ok(&link), "{link}");
        }
        for link in [
            String::new(),
            format!("https://x.test/chat-images/a/{ID}.png"),
            format!("//x.test/chat-images/a/{ID}.png"),
            format!("/chat-images/a/{ID}.html"),
            format!("/chat-images/../{ID}.png"),
            format!("/chat-images/a/b/{ID}.png"),
            format!("/chat-images/a/{ID}.png\") ; x"),
            format!("/chat-images/a/{}.png", ID.to_uppercase()),
            "/chat-images/a/short.png".to_owned(),
            "/web/chat-images/../secret.png".to_owned(),
            "/web/chat-images/a.b.png".to_owned(),
        ] {
            assert!(!link_ok(&link), "{link}");
        }
    }

    #[test]
    fn a_picture_the_designer_made_is_told_from_an_added_one() {
        let id = designer_id(&"a1b2c3d4".repeat(8)).expect("a digest names a picture");
        assert_eq!(id, "a1b2c3d4a1b283d4a1b2c3d4a1b2c3d4");
        assert!(designer_made(&format!("{id}.svg")));
        assert!(!designer_made(&format!("{id}.exe")));
        // A random (version 4) UUID, as an added picture gets.
        assert!(!designer_made("0b9e3c5a7d1f4e2a8c6b0d9f1a3e5c7b.svg"));
        for wrong in ["", "short", &"Z".repeat(64)] {
            assert_eq!(designer_id(wrong), None);
        }
    }

    #[test]
    fn the_bytes_decide_the_format_and_the_size_is_bounded() {
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        assert_eq!(accept(png.clone(), LIMITS), Ok((Kind::Png, png)));
        let webp = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        assert_eq!(accept(webp, LIMITS).map(|kept| kept.0), Ok(Kind::Webp));
        let avif = b"\0\0\0\x1cftypavif".to_vec();
        assert_eq!(accept(avif, LIMITS).map(|kept| kept.0), Ok(Kind::Avif));
        for other in [
            &b"<html><svg></svg></html>"[..],
            b"%PDF-1.7",
            b"",
            b"<svgx/>",
        ] {
            assert!(accept(other.to_vec(), LIMITS).is_err(), "{other:?}");
        }
        let mut large = b"GIF89a".to_vec();
        large.resize(1025, 0);
        assert!(accept(large, LIMITS)
            .expect_err("over the limit")
            .contains("the most is 1 KB"));
    }

    #[test]
    fn an_svg_is_plain_drawing_markup() {
        for good in [
            "<svg viewBox='0 0 4 4'><path d='M0 0h4'/></svg>",
            "\u{feff}<?xml version=\"1.0\"?>\n<!-- made by hand -->\n<!DOCTYPE svg PUBLIC \"a\" \"b\">\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            "<svg><style>.a{fill:url(#g)}</style><linearGradient id='g'/><use href=\"#g\"/></svg>",
            "<svg><image xlink:href='data:image/png;base64,AA'/><text>one more = two</text></svg>",
        ] {
            assert_eq!(
                accept(good.as_bytes().to_vec(), LIMITS).map(|kept| kept.0),
                Ok(Kind::Svg),
                "{good}"
            );
        }
        for bad in [
            "<svg><script>x</script></svg>",
            "<svg onload='x()'></svg>",
            "<svg><path d=\"\"onclick=\"x()\"/></svg>",
            "<svg><foreignObject/></svg>",
            "<!DOCTYPE svg [<!ENTITY a \"b\">]><svg/>",
            "<svg><image href = 'https://x.test/a.png'/></svg>",
            "<svg><rect fill=\"url(//x.test/a#b)\"/></svg>",
            "<svg><style>@import 'x.css';</style></svg>",
        ] {
            assert!(accept(bad.as_bytes().to_vec(), LIMITS).is_err(), "{bad}");
        }
    }

    /// A little-endian Exif segment with a maker tag, the orientation and a location pointer.
    fn exif(turn: u8) -> Vec<u8> {
        let mut body = b"Exif\0\0II*\0\x08\0\0\0\x03\0".to_vec();
        for (tag, value) in [(0x010Fu16, 7u8), (0x0112, turn), (0x8825, 99)] {
            body.extend(tag.to_le_bytes());
            body.extend([3, 0, 1, 0, 0, 0, value, 0, 0, 0]);
        }
        body.extend(b"\0\0\0\0LOCATION");
        let mut segment = vec![0xFF, 0xE1];
        segment.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        segment.extend(body);
        segment
    }

    #[test]
    fn a_photo_loses_its_location_and_keeps_its_turn() {
        let tables = b"\xFF\xDB\x00\x04ab";
        let scan = b"\xFF\xDA\x00\x02\xFF\xE1pixels\xFF\xD9";
        let photo = |turn: u8| {
            let mut bytes = vec![0xFF, 0xD8];
            bytes.extend(exif(turn));
            bytes.extend(b"\xFF\xFE\x00\x09COMMENT");
            bytes.push(0xFF);
            bytes.extend(tables);
            bytes.extend(scan);
            bytes
        };
        let kept = without_jpeg_metadata(&photo(6));
        let has = |needle: &[u8]| kept.windows(needle.len()).any(|part| part == needle);
        assert!(!has(b"LOCATION") && !has(b"COMMENT"));
        assert!(has(tables) && kept.ends_with(scan));
        let length = usize::from(u16::from_be_bytes([kept[4], kept[5]]));
        assert_eq!(exif_turn(&kept[2..4 + length]), Some(6));
        // Upright: no Exif at all.
        let upright = without_jpeg_metadata(&photo(1));
        assert_eq!(upright, [&[0xFF, 0xD8][..], tables, scan].concat());
        // Cut short anywhere, the walk ends without a panic.
        let whole = photo(6);
        for end in 2..whole.len() {
            let _ = without_jpeg_metadata(&whole[..end]);
        }
    }

    #[test]
    fn the_shipped_limits_are_valid() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../config/web/chat-images.json"
        );
        let bytes = std::fs::read(path).expect("limits file");
        assert!(parse_limits(&bytes).is_ok());
        assert!(
            parse_limits(br#"{"max_image_kb":9000,"max_svg_kb":1,"max_per_agent":1}"#).is_err()
        );
    }
}
