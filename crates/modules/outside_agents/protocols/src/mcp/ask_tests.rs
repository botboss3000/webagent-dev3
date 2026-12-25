use super::*;

#[test]
fn a_long_answer_comes_in_parts_that_name_the_next_one() {
    assert_eq!(part("Hello", "r", 0, 5), Ok(("Hello".into(), true)));
    assert_eq!(part("", "r", 0, 5), Ok((String::new(), true)));

    // Counted in characters, so none is cut in two.
    let text = "aäbécö12345";
    let mut whole = String::new();
    let mut offset = 0;
    for number in 1..=3 {
        let (answer, last) = part(text, "r", offset, 5).unwrap();
        let (line, piece) = answer.split_once("\n\n").unwrap();
        assert!(line.starts_with(&format!("Part {number} of 3.")), "{line}");
        assert_eq!(last, number == 3);
        whole.push_str(piece);
        offset += 5;
        let next = format!("request_id \"r\" and offset {offset} for the next part.");
        assert_eq!(line.ends_with(&next), !last, "{line}");
    }
    assert_eq!(whole, text);
    assert!(part(text, "r", 11, 5).is_err());
    assert!(part("Hello", "r", 5, 5).is_err());
}
