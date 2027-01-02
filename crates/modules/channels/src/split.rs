//! An answer, split into messages the messaging app takes: at a paragraph, else a line, else a
//! space, else anywhere, never inside a character. At most `max_parts` parts; a longer answer
//! ends its last part with a line that the rest is in the app.

/// The parts of `text` for messages of at most `longest` characters. `more` is the line put at
/// the end when the answer does not fit into `max_parts` parts.
#[must_use]
pub fn parts(text: &str, longest: usize, max_parts: usize, more: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() || longest == 0 || max_parts == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if out.len() + 1 == max_parts && rest.chars().count() > longest {
            // Room for the last part and the line after it.
            let tail = format!("\n\n{more}");
            let room = longest.saturating_sub(tail.chars().count()).max(1);
            let (head, _) = cut(rest, room);
            out.push(format!("{}{tail}", head.trim_end()));
            return out;
        }
        let (head, tail) = cut(rest, longest);
        out.push(head.trim_end().to_owned());
        rest = tail.trim_start();
    }
    out
}

/// `text` cut after at most `most` characters, at the best place.
fn cut(text: &str, most: usize) -> (&str, &str) {
    let Some((end, _)) = text.char_indices().nth(most) else {
        return (text, "");
    };
    let window = &text[..end];
    let at = ["\n\n", "\n", " "]
        .iter()
        .find_map(|mark| window.rfind(mark).filter(|&at| at > 0))
        .unwrap_or(end);
    (&text[..at], &text[at..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_answer_is_one_part() {
        assert_eq!(parts("  Hello  ", 10, 5, "…"), ["Hello"]);
        assert!(parts("   ", 10, 5, "…").is_empty());
    }

    #[test]
    fn it_splits_at_paragraphs_then_lines_then_spaces() {
        assert_eq!(parts("aaa bbb\n\nccc", 9, 5, "…"), ["aaa bbb", "ccc"]);
        assert_eq!(parts("aaa\nbbb ccc", 9, 5, "…"), ["aaa", "bbb ccc"]);
        assert_eq!(parts("aaaa bbbb cccc", 9, 5, "…"), ["aaaa", "bbbb cccc"]);
        assert_eq!(parts("abcdefghij", 4, 5, "…"), ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn every_part_fits_and_no_character_is_cut() {
        let text = "ça va? ".repeat(2_000);
        for part in parts(&text, 4_096, 20, "more") {
            assert!(part.chars().count() <= 4_096);
        }
    }

    #[test]
    fn a_very_long_answer_ends_with_the_line() {
        let text = "word ".repeat(100);
        let got = parts(&text, 20, 3, "Rest in the app");
        assert_eq!(got.len(), 3);
        assert!(got[2].ends_with("Rest in the app"));
        assert!(got.iter().all(|part| part.chars().count() <= 20));
    }
}
