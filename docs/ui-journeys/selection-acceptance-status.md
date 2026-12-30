---
title: "Selection acceptance status"
status: living (route registry)
summary: "Selection acceptance status, a part of UI journeys"
index: false
---

# Selection acceptance status

Part of [UI journeys](../ui-journeys.md).

The selection table module was imported and exercised in a detached DOM against a mocked API (primary assignment, separate backup records, reorder, unlink without delete, agent switch). This is not live acceptance. The combined Rust snapshot must pass its build/tests and be explicitly authorized for development deployment before the authenticated journey above. Capture both themes and mobile, verify reload persistence and failure feedback, and share a final screenshot. Do not authorize a provider account on behalf of the user or copy v2 credentials.

- DeepSeek: `/app?tab=agents&agent=shared_default&agentView=agent-models`. Open Add model connection, choose DeepSeek, verify `deepseek-flash` and `deepseek-v4-pro` suggestions, create a disposable connection, and expand it. Verify DeepSeek provider metadata and masked API-key control, with no ChatGPT authorization button. Check invalid-key feedback and persisted connection after reload, both themes and narrow layout. Key-save confirmation means encrypted storage only; a paid live-provider request requires a user-supplied key and separate bounded workload.
- DeepSeek live tool loop (API journey, development session): with the session model set to a connected DeepSeek model at the default thinking effort, send one message that makes the agent call a tool (the task gate files the user request before the first tool call, so a `task_list_read` server row joins the history mid-loop). The second model call must succeed and publish a reply — this exercises reasoning replay on server-added rows, which DeepSeek's thinking mode requires on every assistant message.
