---
status: wip
summary: The separate web address for page previews — what it answers, how a preview is opened, its sample data and its settings (built, switched off).
covers: crates/modules/webapp/src/preview_address.rs, crates/modules/webapp/host/preview_address.rs, web/shell/preview-samples.json
---

# Page previews at their own address

A page preview is a trial version of the app's screens that an agent wrote in its workspace
(`previews/<variant>/web/`). Shown at the app's own address, its scripts have the rights of the
person looking at it. The preview address shows it without those rights.

**State:** the address is built and switched off, because no address is set. The preview card
still starts previews the old way, at the app's address (`docs/security-spec.md`, BROWSER-7 and
BROWSER-10).

- Planned: set the address, then move the preview card to it and remove the old way.
- Planned: let an agent's browser open previews of its own conversation.

## What the address answers

`gate` (`crates/modules/webapp/host/preview_address.rs`) stands in front of every route. A request
whose host is the preview address never goes further, whatever sign-in it carries. The answer is
made by `webagent_webapp::preview_address`, which has no access to accounts, chats or tools:

| Request | Answer |
| --- | --- |
| `GET /open?pass=…` | exchanges a pass for the preview's cookie, then goes to `/app` |
| `GET /app`, `GET /web/…` | the preview's own file, else the release's |
| `GET /config/web/…`, `GET /config/ui/…` | the app's public screen settings; no agent's own look |
| `GET /api/…` | the sample answer for that path, else 404 |
| `GET /` | goes to `/app` |
| any method but `GET` and `HEAD` | 403: nothing is saved or sent |
| anything else, `/web/index.html` included | 404 |

Files under `web/admin/` are refused, a preview's own included. Preview files are opened step by
step without following links, at most 8 MB each. Apart from `/open`, every request needs an opened
preview; without one it gets the "This preview has ended" page.

## Opening a preview

1. `POST /api/v3/sessions/{sid}/page-preview` with `{"variant": …}` (and `source_session` for a
   sub-agent's variant) returns `{"url", "expires_in"}`. It needs an administrator's own sign-in
   and request token, their own chat and an existing variant.
2. The link's pass works once, within 2 minutes. Passes are kept in memory; a restart drops them.
3. Opening it sets a sealed `__Host-` cookie naming the owner, the session, the variant and the
   end, 12 hours later. An opened preview survives a restart. Each request checks that the owner
   is still an active administrator with the same sign-in generation.

Opening clears the files and saved settings the browser kept from an earlier preview. One browser
shows one preview at a time. All previews share the address, so a tab of an earlier preview that is
still open can read the newer preview's files and change its saved settings; it reaches no app data.

## Sample data

`web/shell/preview-samples.json` maps an API path to its whole answer; `*` stands for one part of
a path and the query is ignored. It covers the app's frame, the sessions list and three chats. Add
a page's paths there when a preview needs them: it is a screen file, so no compile. Invented data
only. There is no live stream, so a chat in a preview never changes by itself.

## Settings

`page_previews` in `config/webapp/app-settings.json`, read on every request:

- `address`: `https://` and a host name on another domain than the app's: a page under the app's
  domain could plant cookies the app receives. Empty: no preview address, and the
  link request answers 404.
- `enabled`: with an address and `false`, the address refuses everything.

While a DNS name points here, keep it in `address`: a host this setting does not name is served by
the app.
The release's copy of the file needs it too, because a restart reads that copy when the live file
is broken. If neither copy is valid, every public host outside the app's own domain is refused. A
missing file counts as no address.
