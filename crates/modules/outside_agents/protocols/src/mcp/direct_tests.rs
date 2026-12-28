use super::*;

#[test]
fn a_tool_is_described_with_what_a_caller_has_to_know_and_nothing_else() {
    let offered = json!({"name":"file_write","description":"Write a file.","strict":true,
        "effect":"write","critical":true,"asks_person":true,"has_guide":true,
        "parameters":{"type":"object","properties":{"path":{"type":"string"}},
            "required":["path"],"additionalProperties":false}});
    let tool = entry(offered);
    assert_eq!(tool["name"], "file_write");
    assert_eq!(tool["title"], "File write");
    assert_eq!(
        tool["description"],
        "Write a file. Has a guide. A person is asked first."
    );
    assert_eq!(tool["annotations"], hints(false, true, false, true));
    let schema = &tool["inputSchema"];
    assert_eq!(schema["required"], json!(["path"]));
    assert!(schema["properties"]["path"].is_object());
    assert_eq!(schema["properties"][CONVERSATION]["maxLength"], 64);
    let mut fields: Vec<&str> = tool
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        ["annotations", "description", "inputSchema", "name", "title"]
    );

    let bare = entry(json!({"name":"get_time","description":"The time","effect":"read"}));
    assert_eq!(bare["description"], "The time.");
    assert_eq!(bare["annotations"], hints(true, false, false, true));
    assert_eq!(bare["inputSchema"]["type"], "object");
}

#[test]
fn the_conversation_label_never_reaches_the_tool() {
    let sent = json!({"path":"a",CONVERSATION:"customer 7"});
    assert_eq!(
        split(&sent),
        Ok(("customer 7".to_owned(), json!({"path":"a"})))
    );
    for sent in [json!(null), json!({}), json!({CONVERSATION:null})] {
        assert_eq!(split(&sent), Ok((String::new(), json!({}))));
    }
    // Counted in characters.
    let longest = "\u{e4}".repeat(LABEL_CHARS);
    assert_eq!(split(&json!({CONVERSATION:longest})).unwrap().0, longest);
    for label in [json!(""), json!("x".repeat(LABEL_CHARS + 1)), json!(7)] {
        assert!(split(&json!({CONVERSATION:label})).unwrap_err().error);
    }
    assert!(split(&json!([])).unwrap_err().error);
}

#[test]
fn words_of_the_person_stand_in_a_block_of_their_own() {
    let message = |text: &str, files: &[&str]| Message {
        id: "m".into(),
        text: text.into(),
        files: files.iter().map(|&name| name.to_owned()).collect(),
        notice: false,
        through: false,
    };
    assert_eq!(listed("From:", &[]), None);
    assert_eq!(
        listed(
            "From:",
            &[message("One", &[]), message("Two", &["a.txt", "b.txt"])]
        )
        .unwrap(),
        "From:\n\nOne\n\nTwo\n(With files, which stay in the chat in the app: a.txt, b.txt)"
    );
    let answer = Said {
        more: vec!["From:\n\nOne".to_owned()],
        ..said("The output")
    };
    assert_eq!(
        answer.result(),
        json!({"content":[{"type":"text","text":"The output"},
            {"type":"text","text":"From:\n\nOne"}],"isError":false})
    );
}
