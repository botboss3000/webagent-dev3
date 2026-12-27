//! The addresses outside agents connect to. An agent is named by its short name
//! (`webagent_storage::agent_short_names`), never by its id; the common address names none, and
//! the person chooses the agent on the connect page.
use crate::Way;
use webagent_access::valid_agent_id;

/// One address of this app, which is also what its tokens are for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Address {
    /// `/mcp`, for every agent; the connection says which one was chosen.
    Common,
    /// `/a/<name>/mcp`, for both ways over MCP; the connection says which one was chosen.
    Mcp(String),
    /// `/a/<name>/a2a`.
    A2a(String),
}

impl Address {
    /// The address at `path`, without its first slash. Says nothing about whether the agent
    /// exists.
    #[must_use]
    pub fn of_path(path: &str) -> Option<Self> {
        if path == "mcp" {
            return Some(Self::Common);
        }
        let (name, last) = path.strip_prefix("a/")?.split_once('/')?;
        if !valid_agent_id(name) {
            return None;
        }
        match last {
            "mcp" => Some(Self::Mcp(name.to_owned())),
            "a2a" => Some(Self::A2a(name.to_owned())),
            _ => None,
        }
    }

    /// The address a complete link of this app names; scheme and host ignore letter case.
    #[must_use]
    pub fn of_url(origin: &str, address: &str) -> Option<Self> {
        let url = url::Url::parse(address).ok()?;
        Self::of_path(url.as_str().strip_prefix(origin)?.strip_prefix('/')?)
    }

    /// The address that the stored `resource` of a connection names.
    #[must_use]
    pub fn of_resource(resource: &str) -> Option<Self> {
        let url = url::Url::parse(resource).ok()?;
        Self::of_path(url.path().strip_prefix('/')?)
    }

    #[must_use]
    pub fn path(&self) -> String {
        match self {
            Self::Common => "mcp".into(),
            Self::Mcp(name) => format!("a/{name}/mcp"),
            Self::A2a(name) => format!("a/{name}/a2a"),
        }
    }

    #[must_use]
    pub fn url(&self, origin: &str) -> String {
        format!("{origin}/{}", self.path())
    }

    /// The short name of its agent; none for the common address.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Common => None,
            Self::Mcp(name) | Self::A2a(name) => Some(name),
        }
    }

    /// The ways in through it. The first one is chosen unless the person says otherwise.
    #[must_use]
    pub fn ways(&self) -> &'static [Way] {
        match self {
            Self::Common | Self::Mcp(_) => &[Way::McpAgent, Way::McpTools],
            Self::A2a(_) => &[Way::A2a],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_one_agent_or_none() {
        let origin = "https://app.example";
        for (address, url) in [
            (Address::Common, "https://app.example/mcp"),
            (
                Address::Mcp("helper".into()),
                "https://app.example/a/helper/mcp",
            ),
            (
                Address::A2a("helper".into()),
                "https://app.example/a/helper/a2a",
            ),
        ] {
            assert_eq!(address.url(origin), url);
            assert_eq!(Address::of_url(origin, url).as_ref(), Some(&address));
            assert_eq!(Address::of_path(&url[20..]).as_ref(), Some(&address));
            assert_eq!(Address::of_resource(url), Some(address));
        }
        assert!(Address::Common.name().is_none());
        assert!(!Address::Common.ways().contains(&Way::A2a));
    }

    #[test]
    fn anything_else_is_no_address() {
        for path in [
            "",
            "/mcp",
            "mcp/",
            "a/helper",
            "a/helper/",
            "a/helper/mcp-tools",
            "a/helper/mcp/",
            "a//mcp",
            "a/bad id/mcp",
            "b/helper/mcp",
        ] {
            assert_eq!(Address::of_path(path), None, "{path}");
        }
        let origin = "https://app.example";
        for url in [
            "https://other.example/mcp",
            "https://app.example/mcp?x",
            "https://app.example.evil/mcp",
            "https://user@app.example/mcp",
        ] {
            assert_eq!(Address::of_url(origin, url), None, "{url}");
        }
    }
}
