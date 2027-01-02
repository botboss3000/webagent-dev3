//! Commands a person types in the messaging app. They are handled before the agent, with no
//! model call, and never enter the chat or what the model reads. One word after `/`, without
//! hyphens; Telegram may add `@botname`.

/// Characters of a command's argument kept at most (a chat name).
const ARGUMENT: usize = 80;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    /// Telegram's first message, `/start`, with what followed it.
    Start(String),
    Help,
    Status,
    /// Start a new chat, optionally named.
    New(String),
    /// The list, or with a number the chat to switch to.
    Chats(String),
    Main,
    Rename(String),
    Mode,
    Model,
    Stop,
    Compact,
    Updates,
    Language(String),
    Forget,
    /// Account commands: release 2.
    Account(&'static str),
    /// Asking for the team: release 6.
    Human,
    Unknown(String),
}

impl Command {
    /// The command's one word, as the owner switches it off on the connection.
    #[must_use]
    pub fn word(&self) -> &str {
        match self {
            Self::Start(_) => "start",
            Self::Help => "help",
            Self::Status => "status",
            Self::New(_) => "new",
            Self::Chats(_) => "chats",
            Self::Main => "main",
            Self::Rename(_) => "rename",
            Self::Mode => "mode",
            Self::Model => "model",
            Self::Stop => "stop",
            Self::Compact => "compact",
            Self::Updates => "updates",
            Self::Language(_) => "language",
            Self::Forget => "forget",
            Self::Account(word) => word,
            Self::Human => "human",
            Self::Unknown(word) => word,
        }
    }
}

/// The command in `text`, or `None` for an ordinary message.
#[must_use]
pub fn parse(text: &str) -> Option<Command> {
    let text = text.trim();
    let rest = text.strip_prefix('/')?;
    let (head, argument) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let word = head.split_once('@').map_or(head, |(word, _)| word);
    if word.is_empty()
        || word.len() > 32
        || !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    let argument: String = argument
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(ARGUMENT)
        .collect();
    Some(match word.to_ascii_lowercase().as_str() {
        "start" => Command::Start(argument),
        "help" => Command::Help,
        "status" => Command::Status,
        "new" => Command::New(argument),
        "chats" => Command::Chats(argument),
        "main" => Command::Main,
        "rename" => Command::Rename(argument),
        "mode" => Command::Mode,
        "model" => Command::Model,
        "stop" => Command::Stop,
        "compact" => Command::Compact,
        "updates" => Command::Updates,
        "language" => Command::Language(argument.to_ascii_lowercase()),
        "forget" => Command::Forget,
        "login" => Command::Account("login"),
        "signup" => Command::Account("signup"),
        "pair" => Command::Account("pair"),
        "unpair" => Command::Account("unpair"),
        "human" => Command::Human,
        other => Command::Unknown(other.to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read_with_their_argument() {
        assert_eq!(parse("/help"), Some(Command::Help));
        assert_eq!(parse(" /HELP@my_bot "), Some(Command::Help));
        assert_eq!(
            parse("/new Kitchen quote"),
            Some(Command::New("Kitchen quote".into()))
        );
        assert_eq!(parse("/language PT"), Some(Command::Language("pt".into())));
        assert_eq!(parse("/start abc"), Some(Command::Start("abc".into())));
        assert_eq!(parse("/pair"), Some(Command::Account("pair")));
        assert_eq!(parse("/chats 2"), Some(Command::Chats("2".into())));
        assert_eq!(parse("/chats"), Some(Command::Chats(String::new())));
        assert_eq!(parse("/dance"), Some(Command::Unknown("dance".into())));
    }

    #[test]
    fn ordinary_messages_are_not_commands() {
        assert_eq!(parse("hello /help"), None);
        assert_eq!(parse("/etc/hosts is a file"), None);
        assert_eq!(parse("/"), None);
        assert_eq!(parse("/new-chat"), None);
    }
}
