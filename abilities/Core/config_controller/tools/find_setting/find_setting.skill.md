# find_setting

## Usage

- Find which setting a plain-language request means on a layer (the user's own, an agent the user manages, or the whole app) and what it would change. Changes nothing.
- `card`: one setting with `review.current`, `review.proposed` and `review.revision`. Say the description, the current and the proposed value, then save it with the tool for that layer.
- `pick`: close candidates, best first, each in `choices` with the value, `params` and `revision` a save needs. Ask which one the user means, then save it; no second lookup.
- `pick` with one candidate and `needs` asks for the value itself: ask the user for it, then save with that candidate's revision.
- `multiple`: several changes, one part each. Confirm and save each in turn.
- `other_page`: say which layer holds it and try that layer if the user agrees.
- `out_of_range`: tell the user the limit; never save past it.
- `no_match`: say nothing matched and ask them to rephrase or name the setting.
- A reset is a card whose value is `null`; save that null. `review.proposed` null otherwise means no amount was given ("bigger"): ask for one. `review.unavailable` explains a setting that can't be changed on that layer.

## Chat appearance

- These settings carry `params.layer`; save with the exact `params` the card or choice carried. `review.source` says whether this agent overrides the value (`agent`), it is the app's own (`app`) or it is inherited from Common, and `review.inherited` is what a reset would restore.
- Appearance changes repaint open chats within a few seconds (a hidden tab or one with a draft waits until it is shown again), and a save can return contrast warnings that are the user's to weigh.
- A whole look ("make my chat look like frosted glass") is the single `web.look` setting: its card describes the look, and `default` clears every override.
- Changing a reusable style recipe stays with `manage_agent_chat_config`; find_setting only names an existing style.
