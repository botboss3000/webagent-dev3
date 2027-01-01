---
id: cloudflare_journey
title: Put the chat widget on a site published with Cloudflare
when_to_use: Installing this agent's chat widget on a website that Cloudflare Pages or Workers publishes.
default_mode: on_request
examples: add the chat widget to my cloudflare pages site; my site is on cloudflare, install the chat
keywords: cloudflare, pages, worker, widget, install, deploy
---

# Chat widget on a Cloudflare site

Use with the `widget_control_journey` skill. Take the code only from `widget_status`
(`embed_code`); never ask the user for it.

## 1. Find how the site is published

Call `cf_account` `connect`, then look at the account's Pages projects and Workers for the
website's domain. Tell the user which one serves it and how it is built:

- **Pages connected to a Git repository** (GitHub or GitLab): the change goes into the repository;
  use the `github_journey` skill for the edit, and Cloudflare builds a preview for the branch.
- **Pages by direct upload** (no repository): there is no source to edit here. Offer the user all
  three ways and let them choose:
  1. rebuild the site from the live site's pages, add the code and upload it as a new deployment;
  2. an edge Worker on the site's route that adds the code to every HTML page as it is served;
  3. the user uploads their site folder in this chat, and you add the code and deploy it.
- **A Worker that serves the site**: add the code to the HTML it returns.

## 2. Preview first

Make the change as a **preview deployment** (a branch or preview of the Pages project), never on
the live site first. Then:

1. `widget_settings_write` `add_preview` with the preview host;
2. `widget_verify` the preview address;
3. send the user the preview link and the result, and ask whether to publish.

## 3. Publish only after yes

On the user's yes, publish (promote the deployment or merge the branch), `widget_verify` the live
address, then `remove_preview`. Keep the previous deployment: if anything is wrong, roll back to
it and tell the user.

## Content-Security-Policy

When `widget_verify` says the policy blocks the widget, show the user each `csp_changes` line and
where the header is set (a `_headers` file, a Worker, or a page `<meta>` tag): `replace` means that
directive is swapped for the line, `add` means the line is new. `nonce` means the code that makes the
site's per-page nonce (usually a Worker) must also put it on the loader tag; never write a fixed
nonce. Change it only after the user says
yes, then verify again.
