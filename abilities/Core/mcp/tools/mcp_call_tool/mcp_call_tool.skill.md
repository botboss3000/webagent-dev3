# mcp_call_tool

Call one permitted remote tool: take `connection_id`, `expected_revision` and the exact `tool`
name from mcp_list_tools, and pass the remote tool's own `arguments` object.

- It is a critical tool. Every call, reads included, is checked against what the user asked: the
  remote tool and its arguments must match their request, or the call waits for their approval,
  also in Auto. Saved approvals never cover it.
- A refusal that says the connection is unavailable, changed or the tool is not permitted, and
  an error the reply marks as not sent, changed nothing: list the tools again and retry. A remote
  tool's own error shows its reason, but whether it changed something first is not known: check
  before trying again. Any other failure (interrupted, timed out, plugin unavailable or changed
  during the call) is an unknown outcome: check its effect before repeating it.
- An automation that should call it unattended names it in `critical_tools` with `only` fixing
  both `connection_id` and `tool`.
