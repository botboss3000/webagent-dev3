//! The two agents of the build broker, made by the app when absent: `build_auditor`, which judges releases
//! (docs/build-audit-modes.md), and `broker_steward`, which clears what the broker could not
//! (docs/broker-steward.md). An administrator may change their models, texts and tools afterwards; nothing here
//! writes over that. They are private (`webagent_access::membership::private`).
use crate::built_in::{BROKER_STEWARD, BUILD_AUDITOR};
use serde_json::{json, Map, Value};

/// One build agent as the app makes it.
pub struct BuildAgent {
    pub id: &'static str,
    /// The ability it cannot work without; an app that ships without that ability gets no such agent.
    pub ability: &'static str,
    pub description: &'static str,
    /// The agent metadata it starts with, for its owner.
    pub setup: fn(&str) -> Value,
}

pub const ALL: [BuildAgent; 2] = [
    BuildAgent {
        id: BUILD_AUDITOR,
        ability: "prebuild_audit",
        description: "Judges changes: before release, in a dispute, and after a release nobody audited. Reads only.",
        setup: auditor,
    },
    BuildAgent {
        id: BROKER_STEWARD,
        ability: "broker_steward",
        description: "Clears build problems the broker could not clear itself, and writes a fix for someone else to review.",
        setup: steward,
    },
];

const TEXTS: &str = include_str!("build_auditor_setup.md");

/// What each agent starts with switched off. The auditor reads only, and nobody is there to answer an approval question;
/// a Steward run may have only the tools of `webagent_administration::steward::RUN_TOOLS`.
const OFF: &str = include_str!("build_agents.json");

/// The abilities build agent `agent` keeps switched off on every level.
#[must_use]
pub fn abilities_off(agent: &str) -> Vec<String> {
    off(agent, "abilities_off").keys().cloned().collect()
}

fn off(agent: &str, what: &str) -> Map<String, Value> {
    let all: Value = serde_json::from_str(OFF).unwrap_or_default();
    all[agent][what]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|id| (id.to_owned(), json!("off")))
        .collect()
}

/// The part of the shipped texts under `## <title>`.
fn part(title: &str) -> &'static str {
    let heading = format!("\n## {title}\n");
    let start = TEXTS
        .find(&heading)
        .map_or(TEXTS.len(), |at| at + heading.len());
    let end = TEXTS[start..]
        .find("\n## ")
        .map_or(TEXTS.len(), |at| start + at);
    TEXTS[start..end].trim()
}

/// The shipped guidance of the auditor's mode for a release that is live, for a brief when the agent has none saved.
pub fn postbuild_guidance() -> &'static str {
    part("Mode: postbuild")
}

/// Every level starts with the agent's switched-off abilities saved off, so no manifest default
/// (`default_policy`) loads one of them; `operator` then names what the agent works with.
fn levels(agent: &str, operator: Value, tools: &Map<String, Value>) -> Value {
    let level = |id: &str, name: &str, own: &Value| {
        let mut exposure = off(agent, "abilities_off");
        exposure.extend(
            own.as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        json!({"id": id, "name": name, "revision": 1, "ability_exposure": exposure,
            "ability_permissions": {}, "tool_permissions": tools})
    };
    json!({"revision": 1, "order": ["operator", "member", "visitor"], "levels": {
        "operator": level("operator", "Operator", &operator),
        "member": level("member", "Member", &json!({})),
        "visitor": level("visitor", "Visitor", &json!({})),
    }})
}

fn metadata(owner: &str, agent: &str, levels: Value) -> Value {
    json!({
        "owner_id": owner,
        "ability_modes": off(agent, "abilities_off"),
        "skill_modes": {},
        "tool_modes": off(agent, "tools_off"),
        "ability_revision": 0,
        "member_access": {"visitor_access": false, "conversation_privacy": "operator_reviewable", "share_link": false},
        "capability_levels": levels,
    })
}

fn auditor(owner: &str) -> Value {
    let mode = |id: &str, label: &str, description: &str| {
        json!({"id": id, "label": label, "description": description, "turn_label": "Auditor:",
            "prompt": part(&format!("Mode: {id}")), "turn_guidance": part(&format!("Step reminder: {id}"))})
    };
    let mut value = metadata(
        owner,
        BUILD_AUDITOR,
        levels(
            BUILD_AUDITOR,
            json!({"prebuild_audit": "loaded", "codebase_admin": "loaded", "issue_reporting": "loaded",
                "task_progress": "off"}),
            &off(BUILD_AUDITOR, "tools_off"),
        ),
    );
    value["execution_modes"] = json!([
        mode(
            "prebuild",
            "Pre-build audit",
            "Judges a change before it goes live by looking for what it breaks. Reads only."
        ),
        mode(
            "dispute",
            "Dispute check",
            "Checks whether contested audit findings are true. Reads only."
        ),
        mode(
            "postbuild",
            "Late audit",
            "Checks a live release that nobody audited. Reads only."
        ),
    ]);
    // Nobody answers an approval question in an audit's chat.
    value["default_execution_mode"] = json!("auto");
    value
}

fn steward(owner: &str) -> Value {
    metadata(
        owner,
        BROKER_STEWARD,
        levels(
            BROKER_STEWARD,
            json!({"broker_steward": "loaded", "agent_management": "loaded", "codebase_admin": "loaded",
                "host_admin": "loaded", "task_progress": "off"}),
            &Map::new(),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_build_agent_starts_private_with_levels_the_app_reads() {
        for agent in ALL {
            let value = (agent.setup)("admin");
            assert!(crate::built_in::fixed_name(agent.id).is_some());
            assert!(webagent_access::membership::private(agent.id));
            assert_eq!(value["owner_id"], "admin");
            serde_json::from_value::<webagent_access::capabilities::CapabilityLevels>(
                value["capability_levels"].clone(),
            )
            .unwrap()
            .validate()
            .unwrap();
            let own = &value["capability_levels"]["levels"]["operator"]["ability_exposure"];
            assert_eq!(own[agent.ability], "loaded");
            assert_eq!(value["ability_modes"]["web_search"], "off");
            assert_eq!(value["tool_modes"]["shell"], "off");
        }
    }

    #[test]
    fn the_auditor_has_the_three_modes_the_broker_starts_and_cannot_write() {
        let value = auditor("admin");
        crate::modes::normalize(&value["execution_modes"]).unwrap();
        let modes = value["execution_modes"].as_array().unwrap();
        let ids: Vec<&str> = modes
            .iter()
            .map(|mode| mode["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["prebuild", "dispute", "postbuild"]);
        for mode in modes {
            let prompt = mode["prompt"].as_str().unwrap();
            assert!(
                prompt.starts_with("You are the Build Auditor in"),
                "{prompt}"
            );
            assert!(!prompt.contains("## "), "{prompt}");
            assert!(mode["turn_guidance"]
                .as_str()
                .unwrap()
                .starts_with("Read only."));
        }
        for level in ["operator", "member", "visitor"] {
            let tools = &value["capability_levels"]["levels"][level]["tool_permissions"];
            for tool in [
                "file_write",
                "file_edit",
                "checkout_edit",
                "shell",
                "set_execution_mode",
            ] {
                assert_eq!(tools[tool], "off", "{level} {tool}");
            }
            for tool in ["task_view", "verdict", "dispute_result"] {
                let tool = format!("prebuild_audit_{tool}");
                assert!(tools.get(&tool).is_none(), "{level} {tool}");
                assert!(value["tool_modes"].get(&tool).is_none(), "{tool}");
            }
        }
    }
}
