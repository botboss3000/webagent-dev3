# file_search

## Usage

| Need | Send |
| --- | --- |
| Find where something is done, identifiers unknown | `find: true` and a plain-language `query` ("move the dropdown menu to the body when it opens"), plus `path` where you can |
| An exact string (error message, class name) | `query`, optionally `path` and `file_glob` |
| A pattern | `query` and `regex: true` (ripgrep syntax) |
| Your own broker draft | `broker_id`, a literal `query` and optionally `path` |

- `find` returns the best-matching named blocks as `path:start-end  name`, each with one line from the comment above it. Read the best one or two with `file_read` offset and limit before searching again: the answer is often already in the list. `find` can miss a string inside a long block, so use a literal query for exact text.
- A match line names its enclosing block and line range (`⟨#chat-pill-stats-strip 165-174⟩`): read that range instead of a wide page.
- A bounded result does not prove absence.
- Searches show published source; your own edits are only in the draft.
- A folder search reads up to 48 MiB in 5 s. A result starting "Search incomplete" stopped early: a match may still exist, so narrow the path or add `file_glob`. Binaries and files over 1 MiB are skipped and listed under "Not searched"; read those directly if needed.
- `find` budgets and ranking weight are live settings in `find-ranking.json` beside this skill; reading the listed blocks also tells its tuning log which result helped.
