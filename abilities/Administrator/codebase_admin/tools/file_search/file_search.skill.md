# file_search

## Usage

| Need | Send |
| --- | --- |
| Find where something is done, identifiers unknown | `find: true` and a plain-language `query` ("move the dropdown menu to the body when it opens"), plus `path` where you can |
| An exact string (error message, class name) | `query`, optionally `path` and `file_glob` |
| A pattern | `query` and `regex: true` (ripgrep syntax) |
| Every caller of a changed tool, argument or function | `query` and `regex: true` (e.g. `\b(old_name|new_name)\b`) with no `path`, then `file_glob` per area; list the files in your plan |
| Your own broker draft | `broker_id` and `query`, optionally `path`, `regex`, `file_glob` and `full_lines` |

`query` and `file_glob` are text of at most 200 characters (120 in a broker draft). For many alternatives, run several searches with a few each instead of one long `a|b|c|…`. On published source a refusal names the option and the limit; a broker draft refuses a longer query as "bounded task search required".

- `find` returns the best-matching named blocks as `path:start-end  name`, each with one line from the comment above it. Read the best one or two with `file_read` offset and limit before searching again: the answer is often already in the list. `find` can miss a string inside a long block, so use a literal query for exact text.
- A match line names its enclosing block and line range (`⟨#chat-pill-stats-strip 165-174⟩`): read that range instead of a wide page.
- `find` scores each named block (function, type, CSS rule, heading) on its name, the comment above it and its first lines, then a model reranks the best; describe the behaviour in the comment's words. A literal or regex search matches raw text, comments included.
- With many matches, add `focus` (a sentence naming what you need): the result keeps only the matching part and lists `scout.kept_lines`; call again without `focus` for every match.
- Matches come grouped by file (`path (N matches)`, then `  line:text`), each line cut at about 120 characters; send `full_lines: true` for whole lines. Past the output cap, narrow with `path` or `file_glob`, or use `find: true`.
- `file_glob` `{a,b}` braces are expanded (one pattern per alternative); on published source the result's `warning` says so.
- A bounded result does not prove absence.
- Searches show published source; your own edits are only in the draft.
- A draft search covers source file types (.rs .py .js .mjs .cjs .jsx .ts .tsx .css .scss .html .md .json .toml .yml .yaml .sh .sql) up to 4 MiB. Of those, binary or larger files are listed in `skipped` and `warning`; other types are neither searched nor listed. It cuts a line at 200 characters, or 1,000 with `full_lines`.
- A folder search reads up to 48 MiB in 5 s and shows up to 200 matches. A "Search incomplete" line means it stopped early, so a match may still exist: it says which budget ran out, lists the top-level entries not searched (or only partly), and ends with the `Next:` call that continues. Source files up to 4 MiB are searched whole. Binaries and larger files are skipped and counted under "Not searched", which names the first five: search such a file by its own `path` before you report its code as missing.
- `find` budgets and ranking weight are live settings in `find-ranking.json` beside this skill; reading the listed blocks also tells its tuning log which result helped.
