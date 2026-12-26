//! The built-in Designer agent `shared_designer` (docs/designer-agent.md): the setup the app creates it
//! with when it is absent. Created private, with its own tools only; an administrator may change it later,
//! and nothing here ever writes over a change or its model.
use serde_json::{json, Value};

/// The agent's id (also `webagent_configuration::designer::AGENT`).
pub const AGENT: &str = "shared_designer";
/// Its name on the pages.
pub const NAME: &str = "Designer";

/// The tools a Designer turn may use; every level allows them.
const TOOLS: [&str; 6] = [
    "designer_propose",
    "designer_read_element",
    "designer_add_picture",
    "list_skills",
    "load_skill",
    "generate_image",
];
const INSTRUCTIONS: &str = include_str!("designer_setup.md");
const TURN: &str = "Finish with one designer_propose call; nothing you write outside it is shown.";

/// The section of the shipped instructions under `## <title>`.
fn part(title: &str) -> &'static str {
    let start = INSTRUCTIONS
        .find(&format!("## {title}"))
        .and_then(|at| INSTRUCTIONS[at..].find('\n').map(|end| at + end + 1))
        .unwrap_or(INSTRUCTIONS.len());
    let end = INSTRUCTIONS[start..]
        .find("\n## ")
        .map_or(INSTRUCTIONS.len(), |at| start + at);
    INSTRUCTIONS[start..end].trim()
}

/// The agent metadata the Designer starts with, owned by `owner`: private, no members, visitors or share
/// link; the element and picture modes; Operator and Member allow only its tools, Image Generation on
/// request; Member 30 turns a day, 90 a week, one at a time; Visitor sees nothing; at most 6 steps.
#[must_use]
pub fn setup(owner: &str) -> Value {
    let common = part("Agent instructions (all modes)");
    let mode = |id: &str, label: &str, description: &str, own: &str| {
        json!({"id": id, "label": label, "description": description,
            "prompt": format!("{common}\n\n{}", part(own)), "turn_guidance": TURN, "turn_label": label})
    };
    let tools: serde_json::Map<String, Value> = TOOLS
        .iter()
        .map(|tool| ((*tool).to_owned(), json!("allow")))
        .collect();
    let exposure =
        json!({"designer": "loaded", "image_generation": "on_request", "task_progress": "off"});
    let runtime = json!({"max_steps": 6});
    json!({
        "owner_id": owner,
        "ability_modes": {"codebase_admin": "off"},
        "skill_modes": {},
        "tool_modes": {},
        "ability_revision": 0,
        "member_access": {"visitor_access": false, "app_login_members": false,
            "conversation_privacy": "private", "share_link": false},
        "execution_modes": [
            mode("element", "Element", "Change one clicked element's look (Ask tab and its chips).", "Mode: element"),
            mode("picture", "Picture", "Make an icon, avatar or background picture (Make with AI).", "Mode: picture"),
        ],
        "default_execution_mode": "element",
        "capability_levels": {"revision": 1, "order": ["operator", "member", "visitor"], "levels": {
            "operator": {"id": "operator", "name": "Operator", "revision": 1, "ability_exposure": exposure,
                "ability_permissions": {}, "tool_permissions": tools, "runtime": runtime},
            "member": {"id": "member", "name": "Member", "revision": 1, "ability_exposure": exposure,
                "ability_permissions": {}, "tool_permissions": tools, "runtime": runtime,
                "daily_turns": 30, "weekly_turns": 90, "runs_at_once": 1},
            "visitor": {"id": "visitor", "name": "Visitor", "revision": 1,
                "ability_exposure": {"designer": "off"}, "ability_permissions": {}, "tool_permissions": {}, "runtime": runtime},
        }},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setup_is_private_with_its_two_modes_and_own_tools() {
        let value = setup("admin");
        // Its levels read as the app reads them.
        serde_json::from_value::<webagent_access::capabilities::CapabilityLevels>(
            value["capability_levels"].clone(),
        )
        .unwrap()
        .validate()
        .unwrap();
        for id in ["operator", "member", "visitor"] {
            serde_json::from_value::<webagent_access::capabilities::CapabilityLevel>(
                value["capability_levels"]["levels"][id].clone(),
            )
            .unwrap_or_else(|error| panic!("{id}: {error}"))
            .validate()
            .unwrap_or_else(|error| panic!("{id}: {error}"));
        }
        assert_eq!(value["member_access"]["app_login_members"], false);
        assert_eq!(value["member_access"]["visitor_access"], false);
        assert_eq!(value["member_access"]["share_link"], false);
        let modes: Vec<&str> = value["execution_modes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|mode| mode["id"].as_str().unwrap())
            .collect();
        assert_eq!(modes, ["element", "picture"]);
        for mode in value["execution_modes"].as_array().unwrap() {
            let prompt = mode["prompt"].as_str().unwrap();
            assert!(prompt.starts_with("You are the Designer."), "{prompt}");
            assert!(!prompt.contains("## "), "{prompt}");
        }
        assert!(value["execution_modes"][0]["prompt"]
            .as_str()
            .unwrap()
            .contains("never repeat the same change for each screen"));
        let member = &value["capability_levels"]["levels"]["member"];
        assert_eq!(member["daily_turns"], 30);
        assert_eq!(member["weekly_turns"], 90);
        assert_eq!(member["tool_permissions"].as_object().unwrap().len(), 6);
        assert_eq!(member["ability_exposure"]["image_generation"], "on_request");
        crate::modes::normalize(&value["execution_modes"]).unwrap();
    }
}
