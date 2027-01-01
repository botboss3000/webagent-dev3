---
status: planned
summary: One-click GitHub sign-in through a GitHub App, so a user connects GitHub without making a fine-grained token by hand; parked by the user on 2026-12-30
---

# One-click GitHub sign-in (parked, 2026-12-30)

**Parked by the user.** Today the GitHub ability needs a fine-grained token: `gh_access` `connect`
opens the credential box with a link that creates one (repository contents and pull requests), and
the `github_journey` skill walks the user through it. The app has no GitHub OAuth or GitHub App.

## What it would add

- A GitHub App for the app, installed by the user on the repositories they choose, with contents
  and pull request permissions only.
- A "Connect GitHub" button in the credential box and on the GitHub ability page that opens the
  App's install and sign-in, and stores the installation's token in the user's own vault.
- `gh_access` `connect` offering this first when it is available, the token box as the fallback;
  `github_journey` describing both ways.

## Open

Its own build: App registration, the callback route, token refresh and revocation, and how an
installation maps to a vault entry per user.
