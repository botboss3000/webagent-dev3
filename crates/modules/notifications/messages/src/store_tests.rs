// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;

const AT: u64 = 1_800_000_000;

struct Fixture {
    _root: tempfile::TempDir,
    store: StoreCore,
}

async fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let store = webagent_host_core::test_support::store_core(root.path(), "admin").await;
    Fixture { _root: root, store }
}

fn from_user<'a>(user: &'a str, text: &'a str, reference: &'a str) -> Post<'a> {
    Post {
        side: Side::User,
        author: Some(user),
        text,
        answer_needed: false,
        reference,
    }
}

fn from_team<'a>(text: &'a str, answer_needed: bool, reference: &'a str) -> Post<'a> {
    Post {
        side: Side::Administrators,
        author: Some("admin"),
        text,
        answer_needed,
        reference,
    }
}

fn about<'a>(user: &'a str, source_type: &'a str, subject: &'a str) -> Opening<'a> {
    Opening {
        user,
        source_type,
        source_id: "s1",
        subject,
    }
}

impl Fixture {
    async fn open(
        &self,
        opening: &Opening<'_>,
        first: &Post<'_>,
        at: u64,
    ) -> std::result::Result<Posted, Refusal> {
        open(&self.store, opening, first, &Settings::default(), at)
            .await
            .unwrap()
    }
    async fn post(
        &self,
        id: &str,
        message: &Post<'_>,
        at: u64,
    ) -> std::result::Result<Posted, Refusal> {
        post(&self.store, id, message, &Settings::default(), at)
            .await
            .unwrap()
    }
    async fn state(&self, id: &str) -> String {
        read(&self.store, id, None).await.unwrap().unwrap().0.state
    }
}

#[tokio::test]
async fn a_conversation_goes_back_and_forth_and_says_whose_turn_it_is() {
    let f = fixture().await;
    let first = from_team("Which plan?", true, "r1");
    let opened = f
        .open(&about("ann", "requests", " Plan "), &first, AT)
        .await
        .unwrap();
    let id = opened.conversation.as_str();
    assert_eq!(f.state(id).await, "waiting_for_user");
    let (count, newest) = unread(&f.store, "ann").await.unwrap();
    let newest = newest.unwrap();
    assert_eq!((count, newest.number), (1, opened.number));
    assert_eq!(newest.subject, "Plan");
    assert_eq!(waiting(&f.store).await.unwrap(), (0, None));

    // Reading never goes past what is there, so a message that arrives now still counts.
    assert!(mark_read(&f.store.app_pool, id, Some("ann"), i64::MAX)
        .await
        .unwrap());
    assert_eq!(unread(&f.store, "ann").await.unwrap(), (0, None));
    let answer = f
        .post(id, &from_user("ann", "Pro", "r2"), AT + 1)
        .await
        .unwrap();
    assert_eq!(f.state(id).await, "waiting_for_us");
    let (count, newest) = waiting(&f.store).await.unwrap();
    assert_eq!((count, newest.unwrap().number), (1, answer.number));
    f.post(id, &from_team("Done", false, "r3"), AT + 2)
        .await
        .unwrap();
    assert_eq!(f.state(id).await, "open");
    assert_eq!(unread(&f.store, "ann").await.unwrap().0, 1);

    let (_, messages) = read(&f.store, id, Some("ann")).await.unwrap().unwrap();
    let told: Vec<_> = messages
        .iter()
        .map(|m| (m.side.as_str(), m.text.as_str(), m.answer_needed))
        .collect();
    assert_eq!(
        told,
        [
            ("administrators", "Which plan?", true),
            ("user", "Pro", false),
            ("administrators", "Done", false)
        ]
    );
    // Another part of the app finds the answer after the last number it handled, once.
    let found = user_messages_after(&f.store, "requests", opened.number)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].text.as_str(), found[0].source_id.as_str()),
        ("Pro", "s1")
    );
    for (source, after) in [("requests", answer.number), ("contact", 0)] {
        assert!(user_messages_after(&f.store, source, after)
            .await
            .unwrap()
            .is_empty());
    }
}

#[tokio::test]
async fn nobody_reaches_somebody_elses_conversation() {
    let f = fixture().await;
    let id = f
        .open(
            &about("ann", "contact", "Help"),
            &from_user("ann", "Hi", "r1"),
            AT,
        )
        .await
        .unwrap()
        .conversation;
    assert!(read(&f.store, &id, Some("bob")).await.unwrap().is_none());
    assert!(!mark_read(&f.store.app_pool, &id, Some("bob"), 1)
        .await
        .unwrap());
    for (user, id) in [("bob", id.as_str()), ("ann", "missing")] {
        assert_eq!(
            f.post(id, &from_user(user, "Hi", "r2"), AT).await,
            Err(Refusal::NotFound)
        );
    }
    assert!(of_user(&f.store, "bob").await.unwrap().is_empty());
    assert_eq!(of_user(&f.store, "ann").await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_repeated_reference_adds_nothing_and_other_content_is_refused() {
    let f = fixture().await;
    let opening = about("ann", "contact", "Help");
    let first = f
        .open(&opening, &from_user("ann", "Hi", "r1"), AT)
        .await
        .unwrap();
    let again = f
        .open(&opening, &from_user("ann", "Hi", "r1"), AT + 5)
        .await
        .unwrap();
    assert_eq!(
        again,
        Posted {
            new: false,
            ..first.clone()
        }
    );
    let id = first.conversation.as_str();
    let answer = from_user("ann", "More", "r2");
    // Two sends of the same message at the same moment leave one.
    let (one, two) = tokio::join!(f.post(id, &answer, AT), f.post(id, &answer, AT));
    assert_eq!(one.unwrap().number, two.unwrap().number);
    assert_eq!(read(&f.store, id, None).await.unwrap().unwrap().1.len(), 2);
    for refused in [
        f.open(&opening, &from_user("ann", "Other", "r1"), AT).await,
        f.open(
            &about("ann", "contact", "Else"),
            &from_user("ann", "Hi", "r1"),
            AT,
        )
        .await,
        f.post(id, &from_user("ann", "Other", "r2"), AT).await,
    ] {
        assert_eq!(refused, Err(Refusal::ReferenceUsed));
    }
}

#[tokio::test]
async fn an_answer_opens_a_closed_conversation_unless_answers_are_off() {
    let f = fixture().await;
    let id = f
        .open(
            &about("ann", "contact", "Help"),
            &from_user("ann", "Hi", "r1"),
            AT,
        )
        .await
        .unwrap()
        .conversation;
    assert!(close(&f.store.app_pool, &id, true, AT + 1).await.unwrap());
    f.post(&id, &from_user("ann", "Still there?", "r2"), AT + 2)
        .await
        .unwrap();
    assert_eq!(f.state(&id).await, "waiting_for_us");
    assert!(close(&f.store.app_pool, &id, false, AT + 3).await.unwrap());
    assert_eq!(
        f.post(&id, &from_user("ann", "Hello?", "r3"), AT + 4).await,
        Err(Refusal::RepliesOff)
    );
    assert_eq!(f.state(&id).await, "closed");
    // The team writes again: answers are on again.
    f.post(&id, &from_team("One more thing", true, "r4"), AT + 5)
        .await
        .unwrap();
    f.post(&id, &from_user("ann", "Yes", "r5"), AT + 6)
        .await
        .unwrap();
    assert!(!close(&f.store.app_pool, "missing", true, AT).await.unwrap());
}

#[tokio::test]
async fn users_have_daily_limits_and_the_team_has_none() {
    let f = fixture().await;
    let mut id = String::new();
    for n in 0..3 {
        let reference = format!("c{n}");
        id = f
            .open(
                &about("ann", "contact", "Help"),
                &from_user("ann", "Hi", &reference),
                AT,
            )
            .await
            .unwrap()
            .conversation;
    }
    let more = from_user("ann", "Hi", "c3");
    let opening = about("ann", "contact", "Help");
    assert_eq!(
        f.open(&opening, &more, AT + 1).await,
        Err(Refusal::ConversationsPerDay)
    );
    for n in 3..20 {
        f.post(&id, &from_user("ann", "Hi", &format!("m{n}")), AT + 1)
            .await
            .unwrap();
    }
    let last = from_user("ann", "Hi", "m20");
    assert_eq!(
        f.post(&id, &last, AT + 2).await,
        Err(Refusal::MessagesPerDay)
    );
    // Somebody else, the team, and the next day are not held back.
    f.open(
        &about("bob", "contact", "Help"),
        &from_user("bob", "Hi", "b1"),
        AT + 2,
    )
    .await
    .unwrap();
    f.post(&id, &from_team("Hello", false, "t1"), AT + 2)
        .await
        .unwrap();
    f.open(&opening, &more, AT + 2 + DAY).await.unwrap();
    f.post(&id, &last, AT + 2 + DAY).await.unwrap();
}

#[tokio::test]
async fn texts_and_subjects_have_a_length() {
    let f = fixture().await;
    let long = "é".repeat(MAX_TEXT + 1);
    let fits = "é".repeat(MAX_TEXT);
    let subject = "s".repeat(MAX_SUBJECT + 1);
    for (subject, text) in [
        ("Help", "  "),
        ("Help", &*long),
        ("", "Hi"),
        (&*subject, "Hi"),
    ] {
        let refused = f
            .open(
                &about("ann", "contact", subject),
                &from_user("ann", text, "r1"),
                AT,
            )
            .await;
        assert_eq!(refused, Err(Refusal::Invalid));
    }
    f.open(
        &about("ann", "contact", "Help"),
        &from_user("ann", &fits, "r1"),
        AT,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn only_old_closed_conversations_and_deleted_people_are_cleaned_up() {
    let f = fixture().await;
    let mut ids = Vec::new();
    for (user, reference) in [("ann", "a"), ("ann", "b"), ("ann", "c"), ("bob", "d")] {
        ids.push(
            f.open(
                &about(user, "contact", "Help"),
                &from_user(user, "Hi", reference),
                AT,
            )
            .await
            .unwrap()
            .conversation,
        );
    }
    let pool = &f.store.app_pool;
    close(pool, &ids[0], true, AT).await.unwrap();
    close(pool, &ids[1], true, AT + 20 * DAY).await.unwrap();
    assert_eq!(prune(pool, 30, AT + 31 * DAY).await.unwrap(), 1);
    assert!(read(&f.store, &ids[0], None).await.unwrap().is_none());
    // Open since longer than that, and closed more recently: kept.
    assert_eq!(of_user(&f.store, "ann").await.unwrap().len(), 2);
    forget_person(pool, "ann").await.unwrap();
    assert!(of_user(&f.store, "ann").await.unwrap().is_empty());
    let left: Vec<String> = sqlx::query_scalar("SELECT conversation_id FROM app_message")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(left, [ids[3].clone()]);
}

#[tokio::test]
async fn subjects_and_texts_are_stored_sealed() {
    let f = fixture().await;
    f.open(
        &about("ann", "contact", "Private subject"),
        &from_user("ann", "Private text", "r1"),
        AT,
    )
    .await
    .unwrap();
    let (subject, body): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT c.subject,m.body FROM app_conversation c,app_message m")
            .fetch_one(&f.store.app_pool)
            .await
            .unwrap();
    for bytes in [subject, body] {
        assert!(!String::from_utf8_lossy(&bytes).contains("Private"));
    }
}

/// An active account on the plan `tier`.
async fn account(f: &Fixture, user: &str, tier: &str) {
    let account = json!({"user_id":user,"username":user,"status":"active","tier_id":tier,
        "access_revision":1,"generation":"g"});
    sqlx::query(
        "INSERT INTO user_accounts(user_id,username,value,is_test_account) VALUES(?,?,?,0)",
    )
    .bind(user)
    .bind(user)
    .bind(f.store.seal(&account).unwrap())
    .execute(&f.store.accounts_pool)
    .await
    .unwrap();
}

/// A device of `person` that is on.
async fn device(f: &Fixture, id: &str, person: &str) {
    sqlx::query(
        "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,status,\
         generation,auth_key,auth_expires,created_at,opened_at) \
         VALUES(?,?,'google',?,x'00','k','p','on','g','auth',1,1,1)",
    )
    .bind(id)
    .bind(person)
    .bind(id)
    .execute(&f.store.app_pool)
    .await
    .unwrap();
}

/// The devices with a waiting notification about message `number`.
async fn told(f: &Fixture, number: i64) -> Vec<String> {
    sqlx::query_scalar("SELECT device_id FROM push_job WHERE event_id=? ORDER BY device_id")
        .bind(push::message::event_id(number))
        .fetch_all(&f.store.app_pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_message_notifies_the_other_side_until_it_is_read() {
    let f = fixture().await;
    f.store.accounts_repository().initialize().await.unwrap();
    let ann = "ann";
    for (user, tier) in [("admin", "administrator"), (ann, "free"), ("bob", "free")] {
        account(&f, user, tier).await;
    }
    for (id, person) in [("d-admin", "admin"), ("d-ann", ann), ("d-bob", "bob")] {
        device(&f, id, person).await;
    }
    let asked = f
        .open(
            &about(ann, "contact", "Help"),
            &from_user(ann, "Hi", "r1"),
            AT,
        )
        .await
        .unwrap();
    let id = asked.conversation.as_str();
    assert_eq!(told(&f, asked.number).await, ["d-admin"]);
    let news = unread_message(&f.store, id, asked.number)
        .await
        .unwrap()
        .unwrap();
    assert!(news.to_team && news.subject == "Help" && news.user == ann);

    let answer = from_team("Which one?", true, "r2");
    let answered = f.post(id, &answer, AT).await.unwrap();
    assert_eq!(told(&f, answered.number).await, ["d-ann"]);
    // The same message again tells nobody again.
    f.post(id, &answer, AT).await.unwrap();
    assert_eq!(told(&f, answered.number).await.len(), 1);
    let still = |number| unread_message(&f.store, id, number);
    assert!(still(answered.number).await.unwrap().unwrap().answer_needed);
    // A newer message of the same side takes over; reading it ends that one too.
    let more = f
        .post(id, &from_team("Hello?", true, "r3"), AT)
        .await
        .unwrap();
    assert!(still(answered.number).await.unwrap().is_none());
    assert!(still(more.number).await.unwrap().is_some());
    mark_read(&f.store.app_pool, id, Some(ann), more.number)
        .await
        .unwrap();
    assert!(still(more.number).await.unwrap().is_none());
    // Answered or closed: nobody has to look at the user's message any more.
    assert!(still(asked.number).await.unwrap().is_none());
    let last = f.post(id, &from_user(ann, "Yes", "r4"), AT).await.unwrap();
    assert!(still(last.number).await.unwrap().is_some());
    close(&f.store.app_pool, id, true, AT).await.unwrap();
    assert!(still(last.number).await.unwrap().is_none());
}

#[tokio::test]
async fn an_unreadable_account_stops_neither_the_message_nor_the_others_notifications() {
    let f = fixture().await;
    f.store.accounts_repository().initialize().await.unwrap();
    for user in ["admin", "broken"] {
        account(&f, user, "administrator").await;
        device(&f, &format!("d-{user}"), user).await;
    }
    sqlx::query("UPDATE user_accounts SET value=x'00' WHERE user_id='broken'")
        .execute(&f.store.accounts_pool)
        .await
        .unwrap();
    assert!(f.store.account_by_id("broken").await.is_err());
    let asked = f
        .open(
            &about("ann", "contact", "Help"),
            &from_user("ann", "Hi", "r1"),
            AT,
        )
        .await
        .unwrap();
    assert_eq!(told(&f, asked.number).await, ["d-admin"]);
}

#[tokio::test]
async fn the_administrators_to_notify_are_read_once_a_minute() {
    let f = fixture().await;
    f.store.accounts_repository().initialize().await.unwrap();
    for (user, tier) in [
        ("admin", "administrator"),
        ("later", "administrator"),
        ("bob", "free"),
    ] {
        account(&f, user, tier).await;
    }
    device(&f, "d-admin", "admin").await;
    device(&f, "d-bob", "bob").await;
    let opening = about("ann", "contact", "Help");
    let asked = f
        .open(&opening, &from_user("ann", "Hi", "r1"), AT)
        .await
        .unwrap();
    assert_eq!(told(&f, asked.number).await, ["d-admin"]);
    // A device added meanwhile shows whether the accounts were read again.
    device(&f, "d-later", "later").await;
    let id = asked.conversation.as_str();
    for (reference, at, devices) in [
        ("r2", AT + 59, &["d-admin"][..]),
        ("r3", AT + 60, &["d-admin", "d-later"][..]),
    ] {
        let more = f
            .post(id, &from_user("ann", "More", reference), at)
            .await
            .unwrap();
        assert_eq!(told(&f, more.number).await, devices);
    }
}
