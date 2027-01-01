---
id: widget_control_journey
title: Install this agent's chat widget on a website
when_to_use: The user wants the agent's chat on their website, or the widget does not show there.
default_mode: on_request
examples: put the chat on my website; install the widget on my site; the chat bubble does not appear on my site
keywords: widget, install, website, embed, chat bubble
---

# Install the chat widget on a website

Follow these steps in order. Say in one short line what you do at each step.

1. **Read the widget.** Call `widget_status`. Keep its `embed_code`; never ask the user for it.
   If `plan` says widgets are not included or paused, tell the user and stop. If `plan.state` is
   `not_started`, tell the user that turning the widget on starts the owner's one-time trial of
   `plan.days` days for all their agents.
2. **Ask for the website** if the user has not named it, as an https address.
3. **Allow the site.** `widget_settings_write` `add_site` with that site (apex and www together).
   Use the revision each result returns for the next write.
4. **Find how the site is published.** Ask the user, or check what is connected:
   - Cloudflare Pages or Workers: load the `cloudflare_journey` skill.
   - A GitHub repository: load the `github_journey` skill.
   - Anything else (a site builder, a hosting panel): give the user the `embed_code` and tell them
     to paste it just before `</body>` on every page, or in the builder's "custom code" setting.
5. **Check it.** When the code is on the page (a preview address first, when there is one),
   `enable` the widget if `enabled` is false (after the user's yes when that starts the trial),
   then call `widget_verify` with that address. For a preview, `add_preview` it first.
   - `loader_tag` or `agent_id` false: the code is missing or names another agent; give the
     `embed_code` again. If the detail says only 512 KiB were read, check the page source first.
   - `plan` false: the owner's plan does not serve the widget now; tell the user.
   - `allowed_site` false: add the site (step 3).
   - `content_security_policy` false: show the user each `csp_changes` line, whether it replaces
     a directive or is added (or, for `nonce`, that the loader tag needs the site's own per-page
     nonce), and where the policy is set; apply them only after the user says
     yes, then verify again.
6. **Finish.** Once the live site passes, `remove_preview` any preview address you added, and tell
   the user the widget is live, with the page address.
