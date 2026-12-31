// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::fixtures::{activate, fixture};

const AT: u64 = 1_800_000_000;

fn draft<'a>(tier: Option<&'a str>, text: &'a str, reference: &'a str) -> Draft<'a> {
    Draft {
        tier,
        author: "admin",
        subject: "Prices",
        text,
        reference,
    }
}

async fn sent(store: &StoreCore, draft: &Draft<'_>) -> std::result::Result<Sent, Refusal> {
    send(store, draft, AT).await.unwrap()
}

#[tokio::test]
async fn who_gets_one_is_fixed_when_it_is_sent() {
    let f = fixture().await;
    activate(&f.store, &f.bob, "pro").await;
    // Neither a guest, an account that waits for approval, nor the writer is counted.
    f.store.create_guest_account().await.unwrap();
    f.store
        .create_user_account("eve", &"h".repeat(20))
        .await
        .unwrap();
    let people = audience(&f.store, "admin").await.unwrap();
    assert_eq!(people.values().sum::<usize>(), 2, "{people:?}");
    assert_eq!(people["pro"], 1);

    let Ok(Sent::To(everyone, 2)) = sent(&f.store, &draft(None, "Hi all", "r1")).await else {
        panic!("everybody gets it");
    };
    let pro = draft(Some("pro"), "Hi Pro", "r2");
    let Ok(Sent::To(number, 1)) = sent(&f.store, &pro).await else {
        panic!("one person is on Pro");
    };
    assert_eq!(
        sent(&f.store, &draft(Some("gone"), "Hi", "r3")).await,
        Ok(Sent::Nobody)
    );

    // Plans change: nobody is added or removed, also when the same announcement is sent again.
    activate(&f.store, &f.bob, "free").await;
    activate(&f.store, &f.ann, "pro").await;
    assert_eq!(sent(&f.store, &pro).await, Ok(Sent::To(number, 1)));
    let numbers = |user: String| {
        let store = &f.store;
        async move {
            let list = of_user(store, &user).await.unwrap();
            list.iter().map(|item| item.number).collect::<Vec<_>>()
        }
    };
    assert_eq!(numbers(f.ann.clone()).await, [everyone]);
    assert_eq!(numbers(f.bob.clone()).await, [number, everyone]);
    assert_eq!(one_of_user(&f.store, &f.ann, number).await.unwrap(), None);
    assert!(!mark_read(&f.store.app_pool, &f.ann, number, AT)
        .await
        .unwrap());

    // The same reference with other content or for other people is refused.
    for other in [draft(Some("pro"), "Bye", "r2"), draft(None, "Hi Pro", "r2")] {
        assert_eq!(sent(&f.store, &other).await, Err(Refusal::ReferenceUsed));
    }
    for bad in [draft(None, " ", "r4"), draft(None, "Hi", "")] {
        assert_eq!(sent(&f.store, &bad).await, Err(Refusal::Invalid));
    }
}

#[tokio::test]
async fn answers_open_one_private_conversation_each_and_reading_is_counted() {
    let f = fixture().await;
    let Ok(Sent::To(number, 2)) = sent(&f.store, &draft(None, "Hi", "r1")).await else {
        panic!("two people");
    };
    let (count, newest) = unread(&f.store, &f.ann).await.unwrap();
    assert_eq!((count, newest.unwrap().subject.as_str()), (1, "Prices"));
    for at in [AT + 1, AT + 2] {
        assert!(mark_read(&f.store.app_pool, &f.ann, number, at)
            .await
            .unwrap());
    }
    assert_eq!(unread(&f.store, &f.ann).await.unwrap(), (0, None));

    // Answering works where users may not start conversations, and uses the day's messages.
    let limits = Settings {
        user_conversations_per_day: 0,
        user_messages_per_day: 2,
        ..Settings::default()
    };
    let say = |text: &'static str, reference: &'static str| {
        answer(&f.store, &f.ann, number, (text, reference), &limits, AT + 3)
    };
    let first = say("Why?", "a1").await.unwrap().unwrap();
    // Sent again after a lost answer: the same message.
    let again = say("Why?", "a1").await.unwrap().unwrap();
    assert_eq!((again.number, again.new), (first.number, false));
    let second = say("When?", "a2").await.unwrap().unwrap();
    assert_eq!(second.conversation, first.conversation);
    assert_eq!(say("Hm", "a3").await.unwrap(), Err(Refusal::MessagesPerDay));
    let (conversation, _) = store::read(&f.store, &first.conversation, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(conversation.state, "waiting_for_us");
    assert_eq!(
        (conversation.user, conversation.subject.as_str()),
        (f.ann.clone(), "Prices")
    );
    let refused = answer(&f.store, "stranger", number, ("Hi", "s1"), &limits, AT)
        .await
        .unwrap();
    assert_eq!(refused, Err(Refusal::NotFound));

    let list = listed(&f.store).await.unwrap();
    assert_eq!((list[0].people, list[0].read, list[0].answers), (2, 1, 1));

    // A deleted account is no recipient any more; an old announcement goes, its answers stay.
    let pool = &f.store.app_pool;
    store::forget_person(pool, &f.bob).await.unwrap();
    assert_eq!(listed(&f.store).await.unwrap()[0].people, 1);
    assert_eq!(prune(pool, 7, AT + 7 * DAY).await.unwrap(), 0);
    assert_eq!(prune(pool, 7, AT + 7 * DAY + 1).await.unwrap(), 1);
    assert!(of_user(&f.store, &f.ann).await.unwrap().is_empty());
    let kept = store::read(&f.store, &first.conversation, None)
        .await
        .unwrap();
    assert!(kept.is_some());
}

#[tokio::test]
async fn an_unreadable_account_is_left_out_and_the_others_get_the_announcement() {
    let f = fixture().await;
    sqlx::query("UPDATE user_accounts SET value=x'00' WHERE user_id=?")
        .bind(&f.bob)
        .execute(&f.store.accounts_pool)
        .await
        .unwrap();
    assert!(f.store.account_by_id(&f.bob).await.is_err());
    let people = audience(&f.store, "admin").await.unwrap();
    assert_eq!(people.values().sum::<usize>(), 1, "{people:?}");
    let Ok(Sent::To(number, 1)) = sent(&f.store, &draft(None, "Hi", "r1")).await else {
        panic!("one person gets it");
    };
    assert!(one_of_user(&f.store, &f.ann, number)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn more_unread_ones_than_the_list_shows_can_all_be_opened() {
    let f = fixture().await;
    for n in 0..=LISTED {
        sent(&f.store, &draft(None, "Hi", &format!("r{n}")))
            .await
            .unwrap();
    }
    assert_eq!(unread(&f.store, &f.ann).await.unwrap().0, LISTED + 1);
    for left in [1, 0] {
        for item in of_user(&f.store, &f.ann).await.unwrap() {
            mark_read(&f.store.app_pool, &f.ann, item.number, AT)
                .await
                .unwrap();
        }
        assert_eq!(unread(&f.store, &f.ann).await.unwrap().0, left);
    }
}
