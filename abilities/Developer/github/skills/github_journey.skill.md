---
id: github_journey
title: Connect GitHub and put the chat widget into a repository
when_to_use: The user's website lives in a GitHub repository and the agent needs access to change it, for example to install the chat widget.
default_mode: on_request
examples: connect my github; my site is in a github repo, add the chat widget
keywords: github, token, repository, connect, widget
---

# Connect GitHub for a website change

## Give the agent access

Call `gh_access` `connect`. When no token is saved yet it opens the secure credential box in the
chat, with a link that creates a fine-grained token. Describe the steps to the user:

1. Open the link (GitHub, Settings, Developer settings, Fine-grained tokens, Generate new token).
2. Give it a name and an expiry, and choose **Only select repositories**: the website's repository.
3. Under Repository permissions set **Contents: Read and write** and **Pull requests: Read and
   write**. Nothing else is needed.
4. Generate the token, copy it, and paste it into the credential box, never into the chat.

Then call `gh_access` `connect` again to check it. One-click GitHub sign-in is not available yet;
the token is the way for now.

## Change the site

Edit on a new branch and open a pull request, so the hosting service builds a preview. Put the
`embed_code` from `widget_status` just before `</body>` in the site's shared layout or template.
Verify the preview with `widget_verify` (after `add_preview`), send the user the link, and merge
only after their yes. Then verify the live site and `remove_preview`.
