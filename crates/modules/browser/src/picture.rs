//! A picture of a page that came from the person's device (docs/browser-page.md, "A picture of
//! the page"): what its bytes really are and how large, before it is kept or shown to anybody.

/// The longest side of a picture, in pixels.
const LONGEST: u32 = 4096;
/// The most characters and bytes of a name the agent gives a picture; a file's name has 255 bytes.
const LABEL_CHARS: usize = 80;
const LABEL_BYTES: usize = 240;

/// What `bytes` are, as a media type and a file ending: a PNG or JPEG with sides of 1 to
/// [`LONGEST`] pixels. `None` for anything else.
pub fn kind(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    let (kind, width, height) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let header = bytes.get(12..24)?.strip_prefix(b"IHDR")?;
        let side = |at: usize| Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?));
        (("image/png", "png"), side(0)?, side(4)?)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let (width, height) = jpeg_size(bytes)?;
        (("image/jpeg", "jpg"), width, height)
    } else {
        return None;
    };
    let fits = |side: u32| (1..=LONGEST).contains(&side);
    (fits(width) && fits(height)).then_some(kind)
}

/// Width and height from the frame header of a JPEG, which stands before its picture data.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        let &[0xFF, marker, high, low] = bytes.get(at..at + 4)? else {
            return None;
        };
        // C4, C8 and CC are tables in the range of the frame headers.
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let &[high, low, wide, narrow] = bytes.get(at + 5..at + 9)? else {
                return None;
            };
            let side = |high, low| u32::from(u16::from_be_bytes([high, low]));
            return Some((side(wide, narrow), side(high, low)));
        }
        // The picture data, or its end, without a frame header.
        if matches!(marker, 0xD0..=0xDA) {
            return None;
        }
        at += 2 + usize::from(u16::from_be_bytes([high, low]));
    }
}

/// The agent's name `label` for a picture as a file name without its ending, or `None` when
/// nothing of it can be used: the same characters as in the server browser.
pub fn name(label: &str) -> Option<String> {
    let mut bytes = 0;
    let name: String = label
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_.,()·:".contains(*c))
        .take(LABEL_CHARS)
        .take_while(|c| {
            bytes += c.len_utf8();
            bytes <= LABEL_BYTES
        })
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xC0, 0, 11, 8];
        bytes.extend(height.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes
    }

    #[test]
    fn only_a_real_picture_of_a_usual_size_is_one() {
        assert_eq!(kind(&png(1280, 800)), Some(("image/png", "png")));
        assert_eq!(kind(&jpeg(640, 1400)), Some(("image/jpeg", "jpg")));
        for (bytes, why) in [
            (b"<svg onload=alert(1)>".to_vec(), "another kind"),
            (Vec::new(), "nothing"),
            (png(1280, 800)[..20].to_vec(), "cut off"),
            (jpeg(640, 480)[..14].to_vec(), "cut off"),
            (png(0, 10), "no width"),
            (png(4097, 10), "too wide"),
            (jpeg(10, u16::MAX), "too tall"),
            (vec![0xFF, 0xD8, 0xFF, 0xDA, 0, 2], "no frame header"),
            (vec![0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF], "past the end"),
        ] {
            assert_eq!(kind(&bytes), None, "{why}");
        }
    }

    #[test]
    fn a_label_names_the_file() {
        assert_eq!(name(" Home · phone ").as_deref(), Some("Home · phone"));
        assert_eq!(name("../a\\b\n").as_deref(), Some("..ab"));
        assert_eq!(
            name("é".repeat(200).as_str()).map(|n| n.chars().count()),
            Some(80)
        );
        assert_eq!(name("𠀀".repeat(80).as_str()).map(|n| n.len()), Some(240));
        assert_eq!(name("/\n"), None);
    }
}
