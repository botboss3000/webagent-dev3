---
status: current
summary: The Account ability (Core group): a signed-in person's own account from a conversation or an outside agent. Which agents have it (agent_access), what its five tools read and change, and what stays on the account pages.
covers: abilities/Core/account/*, crates/modules/accounts/host/account_tools.rs
---

# Account ability

A signed-in person looks after their own account by asking an agent, in the app or from an outside agent
connected at `/mcp` ([outside-agents.md](outside-agents.md)).

## Who has it

- Everyone signed in (Member and Operator levels) on the app's own agent.
- On any other agent only its **owner**. Invited operators and administrators who do not own the agent never have it
  there, and visitors never have it anywhere.
- Never on the agents the app makes itself besides its own agent (the Designer, the Build Auditor and the Broker
  Steward): they do one fixed job and count as nobody's own.
- It is on by default. Whoever manages an agent can switch it off on the Abilities page like any other ability.

The limit is the manifest's `agent_access: ["own", "app"]`, checked beside `role_access` and `owner_tier` on every call
([drop-in-abilities.md](drop-in-abilities.md)). In a chat with several people only the chat's owner has the tools.

## Tools

Each tool calls the handler its page calls, as the person who wrote the message
(`crates/modules/accounts/host/account_tools.rs`), so the page's own checks apply. An administrator too reads and
changes only their own account here.

| Tool | Does |
| --- | --- |
| `read_account` | `details`; `plan` (tier, end, the billing summary with the balance); `usage` (1 to 366 days by model, chat or agent); `agents` the person manages, with name, short name and description, all or those with every word of `find`; `sign_ins`; `connections` of outside agents |
| `change_account` | display name, time zone |
| `end_account_access` | ends one sign-in or one outside agent's connection |
| `list_models` | the models and efforts one of the person's chats, or an agent they manage, can use |
| `change_model` | the model and effort of one of the person's chats, or the default model of an agent they manage |

The three changing tools are critical tools (`record` `ledger_guarded`): the ledger keeps every call, and the Critical Tool Guard and the ordinary
permissions decide whether one asks first ([tool-policy.md](tool-policy.md)).

- **An agent is named** by its short name, its exact name or its id (`agents_called.rs`, used by the Agent Management tools too).
  When several have the name, the refusal lists them with short name and description. `start_session`, `start_spawn` and
  `delegate_to_agent` point to `list_delegatable_agents` instead, because their check may show only fixed texts.
- **An agent's model** goes through the Model page's draft and Publish. When unpublished changes wait there, the tool
  refuses, so it never publishes somebody's unfinished work.
- **Ending the connection a call came through** ends it at once, so the answer still arrives. What it left running is
  stopped by the minute pass.
- Usage of the app's own models shows tokens, but its cost only to administrators, as on the Models page.

## Not here

Username, password, e-mail address, two-step sign-in, payments, new access tokens and approvals stay on the person's
own pages.
