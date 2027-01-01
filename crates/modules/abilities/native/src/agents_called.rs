//! Agents by the names people use: a tool takes an agent's short name or its exact display name as
//! well as its id, and the lists of agents can be searched by words. Rows are those of the agent
//! list (`GET /api/v3/models/agents`).
use serde_json::Value;

/// Agents named in a refusal at most.
const LISTED: usize = 10;
const DESCRIPTION: usize = 120;

fn text<'a>(agent: &'a Value, field: &str) -> &'a str {
    agent[field].as_str().unwrap_or_default().trim()
}

/// Keep the agents whose name, short name and description together have every word of `find`.
pub fn keep(agents: &mut Vec<Value>, find: &str) {
    let words: Vec<String> = find.split_whitespace().map(str::to_lowercase).collect();
    agents.retain(|agent| {
        let all = ["name", "short_name", "description"].map(|field| text(agent, field));
        let all = all.join("\n").to_lowercase();
        words.iter().all(|word| all.contains(word))
    });
}

/// The id of the agent among `agents` that `wanted` names: by id, by short name, else by exact
/// display name. The refusal says which agents share the name, or where to look.
pub fn pick(agents: &[Value], wanted: &str) -> Result<String, String> {
    let wanted = wanted.trim();
    for field in ["id", "short_name"] {
        if let Some(found) = agents.iter().find(|agent| text(agent, field) == wanted) {
            return Ok(text(found, "id").to_owned());
        }
    }
    let named: Vec<&Value> = agents
        .iter()
        .filter(|agent| text(agent, "name") == wanted)
        .collect();
    match named[..] {
        [] => Err(format!(
            "No agent here is called \"{wanted}\". Use its short name or exact name from the list of agents"
        )),
        [one] => Ok(text(one, "id").to_owned()),
        _ => {
            let mut lines = format!("{} agents are called \"{wanted}\". Use the short name:", named.len());
            for agent in named.iter().take(LISTED) {
                let about: String = text(agent, "description").chars().take(DESCRIPTION).collect();
                lines.push_str(&format!("\n- {}: {about}", text(agent, "short_name")));
            }
            Err(lines)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn agents() -> Vec<Value> {
        vec![
            json!({"id":"agent-1","name":"Basil","short_name":"basil-bcdfgh","description":"Takes orders"}),
            json!({"id":"agent-2","name":"Basil","short_name":"basil-jkmnpq","description":"Plans the kitchen"}),
            json!({"id":"agent-3","name":"Ember & Co","short_name":"ember-co-rstvwx","description":""}),
        ]
    }

    #[test]
    fn an_agent_is_found_by_id_short_name_or_exact_name() {
        let agents = agents();
        for (wanted, id) in [
            ("agent-2", "agent-2"),
            ("basil-jkmnpq", "agent-2"),
            (" Ember & Co ", "agent-3"),
        ] {
            assert_eq!(pick(&agents, wanted).as_deref(), Ok(id));
        }
        assert!(pick(&agents, "ember").unwrap_err().contains("No agent"));
        let shared = pick(&agents, "Basil").unwrap_err();
        for part in [
            "basil-bcdfgh: Takes orders",
            "basil-jkmnpq: Plans the kitchen",
        ] {
            assert!(shared.contains(part), "{shared}");
        }
    }

    #[test]
    fn a_list_keeps_the_agents_with_every_word() {
        for (find, count) in [
            ("", 3),
            ("basil", 2),
            ("KITCHEN basil", 1),
            ("ember orders", 0),
        ] {
            let mut list = agents();
            keep(&mut list, find);
            assert_eq!(list.len(), count, "{find}");
        }
    }
}
