---
status: current
summary: The separate web address for page previews (built, switched off - no address connected) — what it answers, how a preview is opened, its sample data and its settings.
covers: crates/modules/webapp/src/preview_address.rs, crates/modules/webapp/host/preview_address.rs, web/shell/preview-samples.json
---

# Page previews at their own address

A page preview is a trial version of the app's screens that an agent wrote in its workspace
(`previews/<variant>/web/`). Shown at the app's own address, its scripts have the rights of the
person looking at it. The preview address shows it without those rights.

**Switched off (decided 2026-12-25):** no address is connected, so no preview opens. The rest of this
file describes how it works once one is; how to turn it on is in
[roadmap/page-previews.md](roadmap/page-previews.md).

The preview card opens a preview in a new tab at this address, after the user presses Open below
the card (`web/chat/controls/artifact-element.js`). The app's own address never shows a preview.
While the address is not set or switched off, the card says that previews
aren't set up yet and opens nothing.

An agent can look at a preview too, in its own server browser (below).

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

## When an agent looks

`browser_read` `preview` names a variant, and a sub-agent's session if that holds it. The app opens
it in the chat's server browser (`browse` in `crates/modules/browser/host/browser.rs`); the agent
never gets the link or its pass.

- The rules are the ones above, for the person the run acts for: an administrator, in their own
  chat. Someone else writing in a shared chat gets nothing. The conversation comes from the run.
- Agents run in another process than the one that answers this address, so an agent's pass carries
  its preview, sealed, and is not kept in the person's list of unused passes. It works once within
  2 minutes; used passes are remembered in memory, so a restart in that time forgets them.
- Every look starts a fresh, signed-out browser with no saved key or sign-in. Its network guard
  lets it reach the preview address and nothing else, and it is checked before and after each
  action: a page that moved elsewhere closes the browser, and what was read is withheld. A
  recording ends when its page is replaced.
- Opening a site or closing the browser leaves the preview. So does switching the address off, or
  the person no longer being an administrator, at the next call. After a few idle minutes the
  browser is closed, and the agent opens the preview again.
- Not seen working at a real address yet, because none is connected.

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
