//! The addresses outside agents connect to: `<origin>/a/<agent>/<way>`.
use crate::Way;
use webagent_access::valid_agent_id;

impl Way {
    /// Every way in.
    pub const ALL: [Self; 3] = [Self::A2a, Self::McpAgent, Self::McpTools];

    /// The last part of this way's address.
    #[must_use]
    pub fn path(self) -> &'static str {
        match self {
            Self::A2a => "a2a",
            Self::McpAgent => "mcp",
            Self::McpTools => "mcp-tools",
        }
    }
}

/// The address of one agent and way, which is also what its tokens are for.
#[must_use]
pub fn resource_address(origin: &str, agent: &str, way: Way) -> String {
    format!("{origin}/a/{agent}/{}", way.path())
}

/// The agent and way of `a/<agent>/<way>`. Says nothing about whether the agent exists.
#[must_use]
pub fn resource_of_path(path: &str) -> Option<(&str, Way)> {
    let (agent, last) = path.strip_prefix("a/")?.split_once('/')?;
    let way = Way::ALL.into_iter().find(|way| way.path() == last)?;
    valid_agent_id(agent).then_some((agent, way))
}

/// The agent and way of a complete address of this app; scheme and host ignore letter case.
#[must_use]
pub fn resource_of_address(origin: &str, address: &str) -> Option<(String, Way)> {
    let url = url::Url::parse(address).ok()?;
    let path = url.as_str().strip_prefix(origin)?.strip_prefix('/')?;
    resource_of_path(path).map(|(agent, way)| (agent.to_owned(), way))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_way_of_an_agent_has_one_address() {
        let addresses = Way::ALL.map(|way| resource_address("https://app.example", "helper", way));
        assert_eq!(
            addresses,
            [
                "https://app.example/a/helper/a2a",
                "https://app.example/a/helper/mcp",
                "https://app.example/a/helper/mcp-tools",
            ]
        );
        for (address, way) in addresses.iter().zip(Way::ALL) {
            let path = address.strip_prefix("https://app.example/").unwrap();
            assert_eq!(resource_of_path(path), Some(("helper", way)));
            let found = resource_of_address("https://app.example", address);
            assert_eq!(found, Some(("helper".to_owned(), way)));
        }
        for path in [
            "",
            "a/helper",
            "a/helper/",
            "a//mcp",
            "a/helper/mcp/",
            "a/helper/MCP",
            "a/helper/x/mcp",
            "a/Helper/mcp",
            "a/../mcp",
            "/a/helper/mcp",
            "b/helper/mcp",
        ] {
            assert_eq!(resource_of_path(path), None, "{path}");
        }
    }
}
