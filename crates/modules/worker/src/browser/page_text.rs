//! Typed vault values leave the page's text here, in the worker, before anything is cut, compared
//! or returned. Cutting first would return part of a value, and a page script would have to be
//! given the value to do it, on whatever website is open.
use serde_json::Value;
use std::collections::BTreeSet;

/// What stands in place of a value.
pub const GONE: &str = "[redacted]";
/// Shorter values are found only as they are: with spaces skipped they would match by chance.
const MIN_SPREAD: usize = 4;
/// The shortest group of digits a code is shown in that a label is searched for.
const MIN_DIGITS: usize = 3;
/// A label this long may be cut, so it need not end where a text of the page does.
const LONG_LABEL: usize = 20;

/// One text of the page, with what the `TEXTS` script says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// The sum of [`ASKED`], [`SEEN`], [`SMALL`] and [`TOLD`].
    pub kind: u64,
    pub text: String,
}

/// The caller asked for its part of the page.
pub const ASKED: u64 = 1;
/// Not hidden in any way the browser knows of.
pub const SEEN: u64 = 2;
/// It seems too small or too far out to be seen, as text for screen readers is. A page can make
/// drawn text look so: it is skipped between two others, and never taken for hidden by itself.
pub const SMALL: u64 = 4;
/// In what the browser calls the text of an element, so in labels.
pub const TOLD: u64 = 8;

/// What is read as one text: everything, what a person sees, the same with what seems too small,
/// and what labels are made of. Each as the bits asked about and how they must be.
const VIEWS: [(u64, u64); 4] = [(0, 0), (SEEN | SMALL, SEEN), (SEEN, SEEN), (TOLD, TOLD)];

impl Piece {
    const fn in_view(&self, (bits, are): (u64, u64)) -> bool {
        self.kind & bits == are
    }

    const fn asked(&self) -> bool {
        self.kind & ASKED != 0
    }
}

/// The pieces the `TEXTS` script returned, and whether the page has more; `None` when malformed.
pub fn pieces(raw: &Value) -> Option<(Vec<Piece>, bool)> {
    let list = raw.get("texts")?.as_array()?;
    let mut pieces = Vec::with_capacity(list.len());
    for item in list {
        pieces.push(Piece {
            kind: item.get(0)?.as_u64()?,
            text: item.get(1)?.as_str()?.to_owned(),
        });
    }
    Some((pieces, raw.get("truncated")?.as_bool()?))
}

/// Where the page's text was cut off, a value may be cut with it: nothing that near the end is
/// asked for any more.
pub fn drop_cut_end(pieces: &mut [Piece], values: &BTreeSet<String>) {
    let longest = values.iter().map(|value| value.chars().count()).max();
    let mut left = longest.unwrap_or(0);
    for piece in pieces.iter_mut().rev() {
        if left == 0 {
            break;
        }
        piece.kind &= !ASKED;
        left = left.saturating_sub(flat(&piece.text).chars().count());
    }
}

fn folded(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Characters that take no room, so a value looks whole with them inside.
const fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
}

/// `text` without spaces and unseen characters, in lower case.
fn flat(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !unseen(*c))
        .map(folded)
        .collect()
}

/// A character of the page, its text and its place there.
type At = (char, usize, usize);

fn mark(marks: &mut [Vec<bool>], all: &[At], values: &BTreeSet<String>) {
    let dense: Vec<At> = all
        .iter()
        .filter(|(c, _, _)| !c.is_whitespace())
        .map(|(c, piece, at)| (folded(*c), *piece, *at))
        .collect();
    for value in values {
        let spread: Vec<char> = flat(value).chars().collect();
        let exact: Vec<char> = value.chars().filter(|c| !unseen(*c)).collect();
        let (needle, hay) = if spread.len() >= MIN_SPREAD {
            (spread, dense.as_slice())
        } else {
            (exact, all)
        };
        if needle.is_empty() {
            continue;
        }
        for window in hay.windows(needle.len()) {
            if window.iter().zip(&needle).all(|((c, _, _), n)| c == n) {
                for (_, piece, at) in window {
                    marks[*piece][*at] = true;
                }
                // What stands between its characters goes too: it would tell how long it is.
                for pair in window.windows(2) {
                    if let [(_, from, start), (_, to, end)] = pair {
                        if from == to {
                            marks[*from][*start..*end].fill(true);
                        }
                    }
                }
            }
        }
    }
}

/// Marks every character that belongs to one of `values`, whatever case, spaces or elements the
/// page shows it in: in all texts together and in each of the other [`VIEWS`] alone, as what is
/// hidden between two texts is not seen.
fn marks(pieces: &[Piece], values: &BTreeSet<String>) -> Vec<Vec<bool>> {
    let mut marks: Vec<Vec<bool>> = pieces
        .iter()
        .map(|piece| vec![false; piece.text.chars().count()])
        .collect();
    if values.is_empty() {
        return marks;
    }
    let all: Vec<At> = pieces
        .iter()
        .enumerate()
        .flat_map(|(index, piece)| {
            let chars = piece.text.chars().enumerate();
            chars.map(move |(at, c)| (c, index, at))
        })
        .filter(|(c, _, _)| !unseen(*c))
        .collect();
    let mut done: Vec<Vec<bool>> = Vec::new();
    for view in VIEWS {
        let held: Vec<bool> = pieces.iter().map(|piece| piece.in_view(view)).collect();
        if done.contains(&held) {
            continue;
        }
        let texts: Vec<At> = all.iter().filter(|at| held[at.1]).copied().collect();
        mark(&mut marks, &texts, values);
        done.push(held);
    }
    marks
}

fn without_marked(text: &str, marked: &[bool]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gone = false;
    for (c, hidden) in text.chars().zip(marked) {
        if !hidden {
            gone = false;
            out.push(c);
        } else if !gone {
            out.push_str(GONE);
            gone = true;
        }
    }
    out
}

/// `text` without any of `values`.
pub fn without(text: &str, values: &BTreeSet<String>) -> String {
    let piece = Piece {
        kind: ASKED | SEEN | TOLD,
        text: text.to_owned(),
    };
    let marked = marks(std::slice::from_ref(&piece), values);
    without_marked(text, &marked[0])
}

/// The asked pieces without any of `values`, one line each. A value spread over several elements
/// is found also when only one of them was asked for, and named once: how many elements it takes
/// would tell how long it is.
pub fn lines(pieces: &[Piece], values: &BTreeSet<String>) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for (piece, marked) in pieces.iter().zip(marks(pieces, values)) {
        if !piece.asked() {
            continue;
        }
        let text = without_marked(&piece.text, &marked);
        let mut line = text.trim();
        if lines.last().is_some_and(|last| last.ends_with(GONE)) {
            line = line.strip_prefix(GONE).unwrap_or(line).trim_start();
        }
        if !line.is_empty() {
            lines.push(line.to_owned());
        }
    }
    lines
}

/// Whether the page draws one of `values`, or may: text that only seems too small counts.
pub fn shows(pieces: &[Piece], values: &BTreeSet<String>) -> bool {
    pieces
        .iter()
        .zip(marks(pieces, values))
        .any(|(piece, marked)| piece.kind & SEEN != 0 && marked.contains(&true))
}

/// Whether the asked pieces hold `wanted`, once `values` are out of them: the answer is the same
/// whether or not the page repeats a value the agent is guessing at. Spaces count as one.
pub fn holds(pieces: &[Piece], values: &BTreeSet<String>, wanted: &str) -> bool {
    let spaced = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let wanted = spaced(wanted);
    // Words around a value never join.
    let shown: Vec<String> = pieces
        .iter()
        .zip(marks(pieces, values))
        .filter(|(piece, _)| piece.asked())
        .map(|(piece, marked)| without_marked(&piece.text, &marked).replace(GONE, "\0"))
        .collect();
    // Two elements may stand in one word or in two lines.
    spaced(&shown.concat()).contains(&wanted) || spaced(&shown.join(" ")).contains(&wanted)
}

/// Where the page shows typed values, for the labels of its controls: a label is what stands in one
/// element, so the part of a value there is found by its place, however short it is.
#[derive(Debug, Default)]
pub struct Shown {
    /// The page's characters in order, each with whether it belongs to a value, starts a text and
    /// ends one, in each of the [`VIEWS`].
    views: [Vec<(char, bool, bool, bool)>; 4],
    /// What single texts show of the values, where that is long enough to tell.
    parts: BTreeSet<String>,
    /// The same for groups of digits, which count as a word of their own.
    digits: BTreeSet<String>,
}

impl Shown {
    pub fn new(pieces: &[Piece], values: &BTreeSet<String>) -> Self {
        let mut shown = Self::default();
        for (piece, marked) in pieces.iter().zip(marks(pieces, values)) {
            let mut text: Vec<(char, bool, bool, bool)> = piece
                .text
                .chars()
                .zip(marked)
                .filter(|(c, _)| !c.is_whitespace() && !unseen(*c))
                .map(|(c, hidden)| (folded(c), hidden, false, false))
                .collect();
            if let Some(first) = text.first_mut() {
                first.2 = true;
            }
            if let Some(last) = text.last_mut() {
                last.3 = true;
            }
            let part: String = text.iter().filter(|c| c.1).map(|c| c.0).collect();
            if part.len() >= MIN_DIGITS && part.chars().all(|c| c.is_ascii_digit()) {
                shown.digits.insert(part.clone());
            }
            if part.chars().count() >= MIN_SPREAD {
                shown.parts.insert(part);
            }
            for (texts, view) in shown.views.iter_mut().zip(VIEWS) {
                if piece.in_view(view) {
                    texts.extend_from_slice(&text);
                }
            }
        }
        shown
    }

    /// Whether `label`, already without whole values, still holds a part of one.
    pub fn tells(&self, label: &str) -> bool {
        // What a whole value was taken out of is looked for piece by piece, wherever it stands.
        let whole = !label.contains(GONE);
        let mut words = label.split(|c: char| !c.is_alphanumeric());
        if words.any(|word| self.digits.contains(word)) {
            return true;
        }
        label.split(GONE).any(|piece| {
            let wanted: Vec<char> = flat(piece).chars().collect();
            if wanted.is_empty() {
                return false;
            }
            let text: String = wanted.iter().collect();
            self.parts.iter().any(|part| text.contains(part.as_str()))
                || self.views.iter().any(|view| {
                    view.windows(wanted.len()).any(|at| {
                        (!whole || (at[0].2 && (at[at.len() - 1].3 || at.len() >= LONG_LABEL)))
                            && at.iter().zip(&wanted).all(|(c, n)| c.0 == *n)
                            && at.iter().any(|c| c.1)
                    })
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|value| (*value).to_owned()).collect()
    }

    fn page(texts: &[(&str, bool)]) -> Vec<Piece> {
        texts
            .iter()
            .map(|(text, asked)| Piece {
                kind: SEEN | TOLD | u64::from(*asked),
                text: (*text).to_owned(),
            })
            .collect()
    }

    #[test]
    fn a_value_goes_in_any_case_spacing_or_element() {
        let typed = values(&["Blue-Horse7"]);
        for shown in [
            "You typed Blue-Horse7.",
            "You typed BLUE-HORSE7.",
            "You typed B l u e - H o r s e 7.",
        ] {
            assert_eq!(without(shown, &typed), "You typed [redacted].", "{shown}");
        }
        let split = page(&[
            ("You typed Blue-", true),
            ("Hor", true),
            ("se7 today", true),
        ]);
        assert_eq!(lines(&split, &typed), ["You typed [redacted]", "today"]);
        assert_eq!(without("Blue horses", &typed), "Blue horses");
        // A short one only as it is.
        assert_eq!(
            without("1 2 3, 123", &values(&["123"])),
            "1 2 3, [redacted]"
        );
        assert_eq!(without("anything", &values(&[])), "anything");
    }

    #[test]
    fn asking_for_one_element_of_a_split_value_returns_none_of_it() {
        let typed = values(&["Blue-Horse7"]);
        let one = page(&[("Blue-", false), ("Hor", true), ("se7", false)]);
        assert_eq!(lines(&one, &typed), ["[redacted]"]);
        let shown = Shown::new(&one, &typed);
        assert!(shown.tells("Hor") && shown.tells("Show Blue-") && shown.tells("Blue-Hor"));
        assert!(
            !shown.tells("Hors d'oeuvre"),
            "a short part is in many words"
        );
        assert!(!shown.tells("Send") && !shown.tells(GONE) && !shown.tells(""));
    }

    #[test]
    fn a_guess_at_part_of_a_value_is_answered_as_if_the_page_did_not_show_it() {
        let typed = values(&["Blue-Horse7"]);
        let with = page(&[("Welcome back", true), ("Blue-Horse7", true)]);
        let bare = page(&[("Welcome back", true)]);
        let value = "Blue-Horse7";
        for from in 0..value.len() {
            for to in from + 1..=value.len() {
                let guess = &value[from..to];
                assert_eq!(
                    holds(&with, &typed, guess),
                    holds(&bare, &typed, guess),
                    "{guess}"
                );
            }
        }
        assert!(holds(&with, &typed, "Welcome  back"));
        assert!(!holds(&page(&[("Undone", true)]), &typed, "Done"));
        let apart = page(&[("no ", true), ("results", true), ("Next", true)]);
        assert!(holds(&apart, &typed, "no results") && holds(&apart, &typed, "results Next"));
        assert!(!holds(&with, &typed, "redacted"));
        assert!(shows(&with, &typed) && !shows(&bare, &typed));
    }

    #[test]
    fn what_is_hidden_or_takes_no_room_does_not_split_a_value() {
        let typed = values(&["Blue-Horse7"]);
        let mut split = page(&[("Blue-", true), ("copy", false), ("Horse7", true)]);
        split[1].kind = 0;
        assert_eq!(lines(&split, &typed), ["[redacted]"]);
        assert!(shows(&split, &typed));
        assert_eq!(without("Blue-\u{200b}Hor\u{ad}se7!", &typed), "[redacted]!");
        let mut hidden = page(&[("Blue-Horse7", false)]);
        hidden[0].kind = 0;
        assert!(!shows(&hidden, &typed), "no picture shows it");
        hidden[0].kind = SEEN | SMALL;
        assert!(
            shows(&hidden, &typed),
            "a page can make drawn text look too small"
        );
    }

    #[test]
    fn a_value_drawn_letter_by_letter_does_not_tell_its_length() {
        let typed = values(&["Blue-Horse7"]);
        let letters: Vec<Piece> = "Blue-Horse7"
            .chars()
            .map(|c| Piece {
                kind: ASKED | SEEN | TOLD,
                text: c.to_string(),
            })
            .collect();
        assert_eq!(lines(&letters, &typed), ["[redacted]"]);
    }

    #[test]
    fn nothing_near_a_cut_is_returned() {
        let typed = values(&["Blue-Horse7"]);
        let mut cut = page(&[
            ("Welcome to the shop", true),
            ("and", true),
            ("Blue-Ho", true),
        ]);
        drop_cut_end(&mut cut, &typed);
        assert_eq!(lines(&cut, &typed), Vec::<String>::new());
        let mut far = page(&[("Small", true), ("many other words here", false)]);
        drop_cut_end(&mut far, &typed);
        assert_eq!(lines(&far, &typed), ["Small"]);
    }

    #[test]
    fn a_label_of_short_pieces_tells_nothing() {
        let code = values(&["483926"]);
        let digits: Vec<(String, bool)> = "483926".chars().map(|c| (c.to_string(), true)).collect();
        let digits: Vec<(&str, bool)> = digits
            .iter()
            .map(|(c, asked)| (c.as_str(), *asked))
            .collect();
        let shown = Shown::new(&page(&digits), &code);
        assert!(shown.tells("483") && shown.tells("9 2 6"));
        assert!(!shown.tells("Menu 48"));
        let typed = values(&["Blue-Horse7"]);
        let button = page(&[
            ("Show ", true),
            ("Blu", true),
            ("e-Horse7", true),
            ("Blush", true),
        ]);
        let shown = Shown::new(&button, &typed);
        assert!(shown.tells("Show Blu") && shown.tells("Show [redacted] Show Blu"));
        assert!(!shown.tells("Show") && !shown.tells("Blush") && !shown.tells("Blu-ray"));
        // A label cut off within the part, and a group of digits named beside other words.
        let long = page(&[
            ("Delivery to the safe place ", true),
            ("Blue-Hor", true),
            ("se7", true),
        ]);
        assert!(Shown::new(&long, &typed).tells("Delivery to the safe place Blu"));
        let groups = Shown::new(&page(&[("483", true), ("926", true)]), &code);
        assert!(groups.tells("Copy 483") && !groups.tells("Copy 4830"));
        // Text for screen readers is in a label, hidden text is not.
        let mut mixed = page(&[
            ("Digits", true),
            ("old", true),
            ("483", true),
            ("926", true),
        ]);
        mixed[0].kind |= SMALL;
        mixed[1].kind = 0;
        assert!(Shown::new(&mixed, &code).tells("Digits 483"));
        mixed[0].kind = TOLD;
        assert!(Shown::new(&mixed, &code).tells("Digits 483"));
    }
}
