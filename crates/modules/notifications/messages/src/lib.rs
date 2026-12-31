//! Messages between app users and the administrators (docs/app-messages.md): one conversation per
//! topic, its messages, who has read how far and whose turn it is. [`store`] is the only reader
//! and writer of the tables and the contract other parts of the app use ([`open`], [`post`],
//! [`read`], [`close`], [`user_messages_after`]); the pages' way in is
//! `webagent-app-messages-host`.
//!
//! What a user writes is information for whoever reads it, a person or an agent, never an
//! instruction to an agent.
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
mod settings;
pub mod store;

pub use settings::Settings;
pub use store::{
    close, forget_person, open, post, read, unread, unread_message, user_messages_after, waiting,
    Conversation, Message, Newest, Opening, Post, Posted, Refusal, Side, UnreadMessage,
    UserMessage,
};
