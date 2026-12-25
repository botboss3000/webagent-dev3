---
status: planned
summary: Page previews (looking at an agent's trial version of the app's screens before release) are built but switched off, because no preview address is connected; what people see now and how to turn them on and off
---

# Page previews (switched off 2026-12-25)

**Built, but switched off** by the user's decision of 2026-12-25: no preview address is connected, and none is
being arranged. How the feature works in detail: [page-previews.md](../page-previews.md).

## What it is

An agent builds a trial version of the app's own screens in its workspace (`previews/<variant>/web/`). An
administrator opens it from a card in the chat and looks at it with invented sample data, before anything is
released. The agent can look at it too and take screenshots. A preview runs at a web address of its own, where
nothing of the app can be reached or changed, and an opened one lasts at most 12 hours.

## What people see now

- **The preview card** opens nothing. The app refuses with: "Page previews aren't set up yet. An administrator
  needs to connect the preview address first."
- **An agent** that calls `browser_read` `preview` in an administrator's own chat gets the same sentence, with the error kind
  `preview_unavailable`. An agent without Browser Control doesn't have the tool; it is off for the default agent.
- Agents describe design options in words, or with a mockup labelled as one (UI proposals skill).
- **The old way is gone.** A preview used to be shown at the app's own address. There its scripts had the rights of
  the person looking at it: they could have read that person's chats or answered approval requests in their name.
  There is no way back to it.

## What is already live

| Part | Commit | Main files |
| --- | --- | --- |
| The preview address: its gate, one-time links, sample data (#459) | `a933c5149` | `crates/modules/webapp/src/preview_address.rs`, `crates/modules/webapp/host/preview_address.rs`, `web/shell/preview-samples.json` |
| The preview card uses that address; the old way removed (#459) | `d4d5d5da3`, `9b11324ea` | `web/chat/controls/artifact-element.js` |
| Agents look at their own previews (#460) | `0b6a1f611` | `crates/modules/browser/host/browser.rs`, `crates/modules/worker/src/browser/` |

The switch is `page_previews` in `config/webapp/app-settings.json`: `address` (now empty) and `enabled` (now
`false`). The app reads it on every request. None of this has been seen working at a real address yet.

## Turning it on

### 1. Choose the address

- **Recommended: a separate domain used only for previews.** It needs no code change. An inexpensive new one is
  enough, or one already owned.
- **A name under webagent.live** costs nothing but needs work first, for two reasons. A page there could plant cookies
  that the app's address also receives: the app's sign-in cookie (`v3_session` in
  `crates/modules/accounts/src/protection.rs`) would have to change, which probably signs everyone out once. And the
  browser sends the app's cookies with that page's requests to the app; a new cookie doesn't stop that, so those
  requests need a security review of their own. Only then may the check that refuses such a name (`address` in
  `crates/modules/webapp/src/preview_address.rs`) allow it.

A new domain can be bought in the Cloudflare account that holds webagent.live, under **Domain Registration >
Register Domains**. A domain owned elsewhere is added to that account. Go on when the account shows it as **Active**.

### 2. Set the address, but closed

Release `page_previews` with `address` set to the full address (for example `https://preview.example.com`) and
`enabled` `false`. A release puts it both in the live file and in the release's own copy; both need it.

**This comes before Cloudflare.** A name the setting doesn't know would show the normal app. From now on the app
answers everything at that address with "not found" (404).

**Check that before going on**, on the server, with the real name in place of `preview.example.com`:

```bash
curl -s -o /dev/null -w '%{http_code}\n' -H 'Host: preview.example.com' http://100.87.9.65:8081/app
```

Go on only when it prints 404. With 200 the app doesn't know the name and would serve itself there: the address is
misspelt, or not accepted (it must be `https://` and a lower-case name, with no slash at the end).

### 3. Connect it in Cloudflare

Menu names change now and then.

1. Open **Zero Trust > Networks > Tunnels** (or **Connectors**).
2. Open the tunnel that has `dev.webagent.live` in its list of public hostnames. Leave that entry alone.
3. Choose **Add a public hostname** (or **published application**):
   - Subdomain `preview`, Domain: the new domain, Path: empty.
   - Type HTTP, URL: the same as in the `dev.webagent.live` entry (`100.87.9.65:8081`).
   - Leave "HTTP Host Header" empty: the app recognises previews by the name.
4. Save. Cloudflare creates the DNS entry itself.

The tunnel's addresses are managed in the Cloudflare dashboard, not in a file on the server.

### 4. Check from outside, then open

1. While it is closed, `/`, `/app`, `/health/ready` and an `/api/` path at the new address must all answer 404, also
   in a browser that is signed in to the app.
2. Release `enabled` `true`. Without an opened preview, the address must then show only "This preview has ended".
3. Open a real preview from its card on a phone and on a desktop. If no saved element `preview-toggle` exists, save
   one first: the UI proposals skill places it as the card.
4. For agents looking at their own previews (#460), turn on Browser Control for the agent, then try
   `browser_read` `preview` in an administrator's own chat.
5. Take the words "switched off" and "Not seen working at a real address yet" back out of `docs/page-previews.md`,
   and "switched off" out of the skills UI proposals, Browser Control,
   `browser_read` and Sandbox, take "(no address set yet)" out of BROWSER-11 and BROWSER-12 in
   `docs/security-spec.md`, and remove this file.

Never type a password at the preview address: it has no sign-in.

## Turning it off again

- **For a while:** set `enabled` to `false` and keep `address`. Everything there is refused at once, opened previews
  included.
- **For good:** delete the public hostname in Cloudflare first. Only then empty `address` and set `enabled` to `false`,
  both in one release: an empty address with `enabled` `true` is not a valid setting. The other way round, the address
  would show the normal app.
