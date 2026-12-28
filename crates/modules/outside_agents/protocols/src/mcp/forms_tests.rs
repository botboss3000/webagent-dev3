#![allow(clippy::unwrap_used)]
use super::*;

fn form(fields: &Value) -> Value {
    json!({"id":"f","type":"form","title":"Table for tonight",
        "data":{"prompt":"We keep it\n for 15 minutes.","fields":fields}})
}

#[test]
fn a_choice_is_one_list_and_its_answer_names_the_option() {
    let card = json!({"id":"f","type":"choice","title":"Fruit?","data":{"prompt":"",
        "options":[{"id":"option-1","label":"Apple"},{"id":"option-2","label":"Pear"}]}});
    let asked = question(&card).unwrap();
    assert_eq!(asked["mode"], "form");
    assert_eq!(asked["message"], "Fruit?");
    let schema = &asked["requestedSchema"];
    assert_eq!(schema["required"], json!(["choice"]));
    assert_eq!(
        schema["properties"]["choice"]["enum"],
        json!(["Apple", "Pear"])
    );
    assert_eq!(
        answer_of(&card, &json!({"choice":"Pear"})),
        Ok(json!({"option_id":"option-2"}))
    );
    for wrong in [json!({}), json!(null), json!({"choice":"Plum"})] {
        assert!(answer_of(&card, &wrong).is_err(), "{wrong}");
    }
    let mut twice = card;
    twice["data"]["options"][1]["label"] = json!("Apple");
    assert!(question(&twice).is_none());
}

#[test]
fn every_type_of_field_goes_there_and_back_in_its_order() {
    let card = form(&json!([
        {"name":"zebra","label":"Name","type":"text","required":true,"hint":"As booked"},
        {"name":"guests","label":"Guests","type":"number","required":true},
        {"name":"mail","label":"Email","type":"email"},
        {"name":"room","label":"Room","type":"radio","options":["In","Out"],"other":true,
            "required":true,"comment":true},
        {"name":"diet","label":"Diet","type":"multi","options":["Vegan","No nuts"],"other":true},
        {"name":"time","label":"Time","type":"select","options":["18:00","20:00"]},
        {"name":"more","label":"More","type":"textarea"}
    ]));
    let asked = question(&card).unwrap();
    assert_eq!(
        asked["message"],
        "Table for tonight: We keep it for 15 minutes."
    );
    let schema = &asked["requestedSchema"];
    // Room is answered by either of its two fields, so neither alone is demanded.
    assert_eq!(schema["required"], json!(["q01", "q02"]));
    let fields = schema["properties"].as_object().unwrap();
    let titles: Vec<&str> = fields
        .values()
        .map(|field| field["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            "Name",
            "Guests",
            "Email",
            "Room",
            "Room: something else",
            "Diet",
            "Diet: something else",
            "Time",
            "More"
        ]
    );
    assert_eq!(fields["q01"]["description"], "As booked");
    assert_eq!(fields["q02"]["type"], "number");
    assert_eq!(fields["q03"]["format"], "email");
    assert_eq!(fields["q05"]["items"]["enum"], json!(["Vegan", "No nuts"]));

    let content = json!({"q01":"Ada","q02":4,"q03":"","q04_other":"Bar","q05":["Vegan"],
        "q05_other":"No salt","q06":"20:00"});
    assert_eq!(
        answer_of(&card, &content),
        Ok(
            json!({"values":{"zebra":"Ada","guests":"4","room":"Bar","diet":["Vegan","No salt"],
            "time":"20:00"}})
        )
    );
    assert_eq!(
        answer_of(&card, &json!({"q01":" ","q02":4,"q04":"In"})),
        Err("\"Name\" is missing.".to_owned())
    );
    assert_eq!(
        answer_of(&card, &json!({"q01":"Ada","q02":4})),
        Err("\"Room\" is missing.".to_owned())
    );
}

#[test]
fn a_form_that_takes_files_needs_the_app() {
    let field = json!({"name":"a","label":"A","type":"text","attach":true});
    assert!(question(&form(&json!([field]))).is_none());
    assert!(question(&json!({"type":"status","title":"x","data":{}})).is_none());
}
