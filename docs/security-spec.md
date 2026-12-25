---
status: living (cite requirement IDs)
summary: Security requirements with IDs, threat model, accepted risks
---

# WebAgent v3 security specification

Status: living document, started 2026-11-20 from the app security audit.
Scope: the v3 app (`/home/ar/webagent-dev3/code`), its containers, the build broker,
the root host helper and the host `ar-server` (100.87.9.65). Production and v2 are out of scope.

Every change to v3 (code, abilities, config, containers, host) must satisfy the
requirements below. A change that breaks an **in force** requirement is a defect even if its
tests pass. A change in an area with a **target** requirement must not move further away from
it, and should say how it relates to it.

Companion documents:
- Coding rules: app skill `abilities/Administrator/codebase_admin/skills/security_practices.skill.md`
  (identity, per-user stores, ID binding, SQL, UI escaping, file confinement, outbound requests).
  This spec states *what* must hold; that skill states *how* to write code that keeps it.
- Host administration: `docs/host-administrator.md` describes the administrator services (broker,
  host helper, host file service), how they are separated from the app, what in-app agents,
  administrators and operators can do through them, and the undo for each layer, citing the IDs
  below. Keep both files in step.
- Outside agents over MCP and A2A (**planned**): `docs/outside-agents/security.md` lists the known security issues, the stronger
  method for each weak point, and what must be settled before the feature is switched on.
- Audit evidence: operator notes kept on the T480 control project under `work/security-audit/`
  (`sec-host/plan.md`, `sec-browser/findings.md`, `sec-anon/anonymous-routes.md`,
  `sec-sweep/report.md`); not part of this checkout.

## 1. Status labels

| Label | Meaning |
| --- | --- |
| **In force** | Enforced on the server and covered by tests or a live check. Cited with file:line. |
| **Partial** | Enforced in part; the gap is named. |
| **Target** | Agreed requirement, not built yet. Names the work item that will build it. |

Line numbers are as of 2026-11-20 and drift; the function names are the stable reference.

## 2. Assets and threat model

### 2.1 What we protect, in order

1. **Users' data**: chats, files, workspaces, memories, provider and connection tokens
   (`state/user_data/<user>/`, `state/agent_data/<agent>/`, `/workspaces/<uuid>`), and the
   single encryption key `state/encryption.key`.
2. **The app's integrity**: source in `/home/ar/webagent-dev3/code`, release images, the build
   broker and its releases, ability manifests and config.
3. **The host**: root on `ar-server`, the Cloudflare tunnel token, SSH keys.
4. **Operator cost and availability**: model spend, run slots, disk, CPU.

### 2.2 Who we defend against

| Actor | Assumed capability |
| --- | --- |
| Anonymous internet visitor | Any request to `https://dev.webagent.live`; can guess IDs and labels. |
| Registered user, guest, embed visitor | Valid session for their own account; may be malicious. |
| Shared-chat member | Valid session plus membership in someone else's chat. |
| In-app agent | Runs tools on behalf of its owner; **assumed prompt-injectable** by any web page, email, file or message it reads. Treated as untrusted code with the owner's permissions. |
| Compromised app process | Code execution as the app user (uid 1100) or worker (uid 1103) inside `webagent-dev-v3`. |
| Operator workstation / SSH key holder | The T480 and anyone holding `ar`'s key. |

Principle: **an agent is never more trusted than the person it acts for, and a prompt-injected
agent must not be able to widen its own permissions, approve its own actions, or reach other
users.**

### 2.3 Trust boundaries

```text
Internet ─ Cloudflare ─ tunnel (host unit) ─ 127.0.0.1/100.87.9.65:8081
  └─ webagent-dev-v3 (API, uid 1100)  ── tool worker (uid 1103, Landlock + seccomp)
  └─ webagent-dev-v3-loop (uid 1100, /code read-only)
  ── Unix sockets in runtime/ ──> build broker (root), host helper (root), board
Host: ar-server, Tailscale, ufw, sshd, systemd units
```

Each arrow must authenticate the caller (cookie + CSRF, bearer digest, or SO_PEERCRED uid) and
grant only what that caller needs.

## 3. Requirements

Each requirement has an ID for reference in commits and reviews.

### 3.1 Authentication and sessions (AUTH)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| AUTH-1 | Identity comes only from the auth middleware or a server-sealed token, never from request fields or headers. | In force | `src/api/auth.rs` `auth`; skill "Authorization" |
| AUTH-2 | Session cookie is HttpOnly, SameSite=Strict, Secure, Path=/. | In force | `crates/modules/accounts/src/protection.rs:46` |
| AUTH-3 | Every cookie-authenticated mutation checks the CSRF token and Origin. | In force | `auth.rs` `valid_csrf`, `valid_origin` |
| AUTH-4 | Passwords hashed with Argon2, minimum length 8. | In force | `accounts/src/authentication.rs` |
| AUTH-5 | Login is throttled per client and per account, and actually slows guessing. | In force | account checks serialized one per delay across all addresses (`throttling.rs` `login_gate`, `next_check`), commit `5b265e6` Review 11-21: the per-account queue can be kept full by other senders, see AUTH-11. |
| AUTH-6 | Login response time must not reveal whether a username exists (always run Argon2). | In force | unknown and guest names verify against a dummy Argon2 hash (`authentication.rs` `dummy_hash`), commit `5b265e6`; live: unknown-user refusals take ~0.25 s |
| AUTH-7 | Bearer tokens are stored and compared as digests, length-capped, refused when unconfigured, and rate limited. | In force | messaging bearer `auth.rs:21-66` (the browser-login bridge bearer was retired 2026-11-23) |
| AUTH-8 | No bearer issues an administrator session: the diagnostics browser-login bridge (`POST /api/v3/diagnostics/browser-login`, `V3_BROWSER_LOGIN_TOKEN`) was removed; the path answers 404 and the variables are ignored with one warning. | In force | removed 2026-11-23 (task `tl1-bridge-app`); test `retired_browser_login_route_is_gone_and_its_variables_are_ignored` |
| AUTH-9 | An embed (chat widget) token never carries admin power, whatever its owner's role, and only reaches its allowlisted paths for one agent. In that agent's conversations it may change the mode and model, limited to the modes and connected models the agent offers (Auto still needs its confirmation) and, for models, to the person's member level. It may also pin, rename, archive, undo, fork, compact, resolve a recorded action, report a message's run as an issue and read Main Notes and sub-agent chats, each only when the agent gives that control to the person's member level (guests: Visitor) and the ordinary ownership checks pass. No agent setting, other agent's conversation, build, account or billing route. | In force | `src/api/embed.rs`: `administrators_refused` refuses an administrator's widget sign-in when the credential is issued and again on every request, `scope_request` keeps the token to its agent's conversations and allowlisted paths, and `website_action`/`website_allows` check the level's controls before the route runs (2026-12-05 and 2026-12-24 widenings, below). Accepted risk: on an agent that offers Auto, a visitor can run its tools without approval. Earlier gap (review 11-21, sweep M1/M2): an administrator's widget sign-in could run and approve administrator tools. |
| AUTH-9b | A widget sign-in (Connect) is issued only to the widget frame that asked for it. The Connect popup takes the challenge only by a message from the window that opened it, on the app's own origin, and after Connect hands that window a one-time code; redeeming the challenge needs that code as well as the PKCE verifier, and three wrong redemptions (verifier or code) end the attempt. The popup says the connection is finishing, not done, until the widget frame has redeemed; a failed redemption closes it and the chat says so. Opened any other way, the popup only says to start Connect from the website's chat and asks the server for nothing. Known limit: any page served on the app's own origin could act as the opener; only the app's own pages are served there. A signed-in visitor's stored connection (resume token) made before this handshake is refused, so they connect again. | In force | `src/api/embed.rs` `authorize` (keeps the code's digest) and `redeem` (checks it), `keep_resume` (marks each stored connection with `CONNECT_VERSION`) and `resume` (refuses a signed-in one without it); `web/shell/sign-in/sign-in.js` `challengeFromOpener`; `web/embed/auth-handoff.js` `handoffMessage`, `connectListener`. It needs the popup's `window.opener`: `/app` sends no `Cross-Origin-Opener-Policy`. Tests: `pkce_credentials_scope_replay_and_live_revocation`, `wrong_redemptions_end_the_connect_attempt`, `the_connect_popup_page_keeps_its_opener` (fails on any opener policy but `unsafe-none`), `administrators_cannot_hold_widget_credentials`, `web/shell/connect-popup.browser.test.mjs`, `web/chat/widget/widget.test.cjs` (broker tasks `acct-r0b-connect`, `acct-m1-followup-2`). |
| AUTH-9c | An outside agent's connection is its own kind of credential: no administrator power, no settings, and refused wherever the app asks the person (approving a call, entering a credential, Git access and tokens, allowing a site, answering or closing a form), whoever the person is. No route accepts such a connection yet (docs/outside-agents.md). | In force | `crates/modules/access/src/identity.rs` `OutsideAgent`; `person_only` in `crates/app-state/src/lib.rs`; test `an_outside_agent_cannot_act_in_the_persons_place` |
| AUTH-10 | Account creation from every path (register, guest-login, embed guest) counts against the daily new-account cap. | In force | embed guest cap, commit `bd30aa60` (sec-anon F1) |
| AUTH-18 | Push notification devices are for a person's own sign-in only (no guest, test account, widget, agent browser or bearer); turning on, opening, switches and tests also need the audience in `config/notifications/push.json` to include the person. A device is written only while the sign-in it is turned on or opened under exists, and Sign Out and both Revoke actions end its devices in the same transaction that deletes the sign-in. Moving a device to a new push address needs the random proof value handed to its browser at turn-on (the row keeps only its digest), and a device id alone never ends or moves another person's device. A device new to the person, or turned on again after a removal, a revoke or an account change, is announced by mail (queued with the device) and on their Notifications page. The unauthenticated stop route can only silence the device whose push address it is given. Before every send the account generation and the sign-in record are checked again: a changed account or a sign-in gone before its end stops the device, which gets one last message replacing what it showed. | In force (releases 1 and 3) | `crates/modules/notifications/push/src/routes.rs` `person`, `Push::caller`, `crates/modules/notifications/src/push/store.rs` (`EXISTS` on every write, `opened` with its proof check, `end_sign_in`), `accounts/src/sessions.rs` `logout`, `delete_auth_key`, `revoke_session`; tests `webagent-push` `routes::tests` (each refusal on its own: no sign-in, not a person, guest, test account, audience, another person's device, a new address without proof), `push::store::tests`, `push_routes_are_for_people_and_the_stop_route_is_public`; `docs/push-notifications.md` |
| AUTH-11 | The account slowdown cannot be used by other people to keep the owner from signing in: a browser that signed in to the account before skips the shared account queue (its own address limit still applies). | Target | review R1: `throttling.rs` `login_gate` refuses once two checks are queued, so a few addresses guessing `admin` block new sign-ins; small task in `accounts` |
| AUTH-12 | A password reset request must not show whether an account uses the address: every address gets the same answer after the same single write. | In force | the request only adds the address's lookup value to a bounded queue, `password_reset_requests`: one entry per address (repeats collapse), at most 1,000 addresses, and a request beyond that is dropped with the same answer and counted; the mail sender logs the count as an error, which files a detected issue. The sender issues the link and queues the mail in the background, at the start of each pass and after each send, and drops entries left for an hour (`crates/modules/accounts/src/password_reset.rs`, `crates/modules/notifications/host/mail.rs`); tests `the_reset_request_answer_is_the_same_for_every_address`, `a_full_reset_queue_drops_requests_with_the_same_answer`, `repeated_reset_requests_for_one_address_share_one_entry`, `reset_requests_left_for_an_hour_are_dropped_unsent`, `a_failing_reset_request_is_dropped_without_holding_up_the_rest`; broker task `acct-r0-reset`. Accepted: a repeat request for an address still waiting skips the write, so it is slightly faster; that can show that someone asked for that address moments ago (entries usually leave within milliseconds), never whether an account uses it. |
| AUTH-13 | Account mail is counted in separate pools: warnings about a change to how the account signs in (password, passkeys, authenticator, recovery codes, username), warnings to an address that was replaced or removed, and everything else (reset and verification links, "address in use"). The first two have only the per-address caps from `config/notifications/mail.json`, so other accounts' mail cannot hold them back; the rest also has the app-wide caps. A warning reads the address's lookup value from the account row through the change's own transaction. A reset link whose mail a cap holds back is not issued, so the link mailed before keeps working; a verification mail that would be held leaves a working link to the same address as it is. Planned (broker task `push-release-1`): notification-device mails with their own 1 an hour and 3 a day. Open: six reset or link requests a day for one address can still use up that address's hourly and daily mail for resets. | In force | `crates/modules/notifications/src/mail/outbox.rs` (`WARNINGS`, `ADDRESS_WARNINGS`, `admits`), `sign_in_changes.rs` `queue_warning`, `password_reset.rs` `queue_reset_link`, `email.rs` `request_email_verification`; tests `each_pool_counts_only_itself_and_warnings_only_per_address`, `a_held_reset_mail_leaves_the_older_link_working`; broker task `acct-hardening`. |
| AUTH-14 | On the account page, the first email address and a new username need the current password or a proof of this sign-in from the last 10 minutes (`POST /auth/reauth`: a passkey, or the password with a code when the account has an authenticator); changing or removing a confirmed address needs the current password in the same request and, when the account has a passkey or an authenticator, that proof as well. The display name alone needs neither. A verification link works for 24 hours only while the sign-in that asked for it lasts and the account's generation is unchanged (a new passkey or authenticator changes it); a link that can no longer be opened is not shown as waiting, and the page says whether the link was asked for in this sign-in; "Send the link again" from another sign-in needs the same check as a new address. Every person account has a password (sign-up and guest upgrade set one). A username another account holds answers "not available" at most 5 times a day per account (counted under the account gate, so renames sent together are counted too); after that every username change waits for the day to end. On the members page an owner may look up 20 usernames a day; app administrators, who see every username on the Users page, are not counted. On the Users page an administrator cannot change their own username (Manage account asks for the proof). Open: sign-up still answers whether a username is taken (per minute only). | In force | `email.rs` `confirmed`, `confirmed_strictly`, `request_email_verification` (`sign_in` in the link's sealed value), `verify_email_change`, `resend_in`; `self_service.rs` `update_profile` (`NAME_TAKEN_TRIES`); `api.rs` `change_profile`; `src/api/agent_members.rs` `lookup_allowed`; tests `a_new_username_needs_a_proof_and_taken_names_are_limited`, `a_confirmed_address_with_a_second_factor_needs_a_proof_and_the_password`, `resending_needs_the_asking_sign_in_and_an_ended_link_is_not_shown_as_waiting`, `a_verification_link_works_only_while_the_asking_sign_in_lasts`, `a_link_from_before_a_new_passkey_or_authenticator_is_shown_as_ended`, `the_users_page_refuses_an_administrators_own_new_username_and_warns_others`, `owners_get_twenty_username_lookups_a_day_and_administrators_are_not_counted`; broker task `acct-hardening`. The name counts are kept in memory (a restart starts them again). |
| AUTH-15 | The account page shows the same thing for an address another account uses as for a free one: a link waits in both cases (the one for a used address is never mailed and cannot confirm it), and "Send the link again" and the per-account counts behave the same while mail is not set up. Open, to be fixed before mail is switched on: when the address's mails for the hour are used up, a kept link is not counted like a new one, so the page can differ. | In force | `email.rs` `request_email_verification`; test `a_verified_address_belongs_to_one_account`; broker task `acct-hardening`. |
| AUTH-16 | Every change to how an account signs in or is reached (passkey added or removed, authenticator on or off, new recovery codes, the administrator removing passkeys and authenticator, a removal by a password reset, a new username) queues a fixed-text warning mail to the confirmed address in the change's own transaction and writes an entry on the account's Notifications page; adding, changing or removing the address writes an entry too, and a removed address is warned before it is cleared. A failed entry is logged. A password reset link's page shows the username, the passkeys (name, added, last used, under an opaque id) and the authenticator app; looking does not use the link and has its own small allowance per link. With the new password, the link removes the ticked ones that were added in the last 30 days, in one transaction; older ones stay and only the administrator removes them (Users page, "Remove passkeys & authenticator": never on the administrator's own account, which Manage account changes with a fresh proof, and never on the original administrator's, which `--recover-admin` recovers on the host; refused with nothing changed when there is nothing to remove; the stored event names the administrator; the confirmation says that only the password opens the account afterwards). So the mailbox alone does not open an account that an older passkey or authenticator protects; it does open one whose only passkey or authenticator is newer than 30 days. The answer says when sign-in still asks for a passkey or code. Open: the entry does not reach an owner who can no longer sign in; a client that closes the connection right after a change can skip the entry (once mail is on, the mail is queued in the change's transaction); passkey names can be changed without a proof. | In force | `sign_in_changes.rs` (`Change`, `queue_sign_in_changed`, `announce`); `passkeys.rs`, `second_factor.rs`, `repository.rs` `update_user_profile`, `email.rs` `remove_email`; `password_reset.rs` `reset_link_view`, `confirm_password_reset_removing` (`REMOVABLE_SECONDS`); `web/shell/sign-in/email-link.js`, `web/admin/pages/users/users-page.js`; tests `a_reset_removes_only_recent_passkeys_and_authenticators_and_warns`, `the_reset_route_answers_inspect_and_refuses_malformed_lists`, `removing_a_passkey_or_all_factors_sends_one_mail_and_one_entry`, `removing_the_address_warns_it_first_and_writes_an_entry`, `each_sign_in_change_sends_one_mail_and_one_entry`, `adding_a_passkey_sends_one_mail_and_one_entry`, `a_reset_keeps_an_older_authenticator_and_sign_in_still_asks_for_a_code`; broker task `acct-hardening`. |
| AUTH-17 | A wrong current password, authenticator code or recovery code typed while signed in (Confirm it is you, change password, change or remove the email address, a new username) counts as a failed sign-in of the account, so the sign-in page's account slowdown (AUTH-5) also counts these. Not counted: an empty password, code or recovery code (not given), and a right authenticator code that was already used ("This code was already used. Wait for the next one."); spaces inside a code are dropped. The count is kept per sign-in in the database. From the 5th wrong one in a day the answer says how many tries are left. The 10th writes an entry on the Notifications page and then ends that sign-in only, as its Revoke button does ("Signed out after too many wrong tries"), when the account has a passkey, or a confirmed address with mail set up and no authenticator; otherwise the sign-in stays and its password and code checks are refused for 24 hours, looked at before the password and before the per-account allowance, while the rest of the app and other sign-ins keep working. The refusal and the entry say that signing out and in again gives a sign-in that can change the password at once and ends a copied one. Open: five password checks a minute are counted per account, so another sign-in that keeps asking (not paused) can delay the owner's change by a minute at a time. | In force | `second_factor.rs` `wrong_try`, `recheck_open`, `recheck_password`, `Proof::from_body`, `code_already_used` (`RECHECK_TRIES`, `CODE_USED`); `account_tokens.rs` (`WRONG_TRY`, `RECHECK_PAUSED`); tests `wrong_tries_count_per_sign_in_and_the_tenth_pauses_one_with_no_way_back`, `the_tenth_wrong_try_ends_the_sign_in_when_a_mailed_address_leads_back`, `with_an_authenticator_a_mailed_address_is_no_way_back_and_the_tenth_pauses`, `wrong_codes_at_confirm_it_is_you_count_and_missing_ones_do_not`; broker task `acct-hardening`. |

### 3.2 Anonymous access (ANON)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| ANON-1 | Routes outside `auth` are an explicit, reviewed list (`src/api/mod.rs` public router). Each either returns no user data or binds the caller with its own secret (one-time code, digest-keyed secret, sealed token, PKCE). | In force | inventory in the sec-anon operator notes (2026-11-20) |
| ANON-2 | Build and broker status (task cards, job progress) requires an administrator sign-in. No public card page. | In force | `bd30aa60`, `acc1ef0` (page removed; links open the Builds page) |
| ANON-3 | Admin pages and APIs are enforced server-side by `admin_auth`, never only hidden in the UI. | In force | `src/api/mod.rs:281` |
| ANON-4 | The public wiki lists only published articles. | In force | checked by sec-anon (`src/api/wiki.rs`) |
| ANON-5 | One-time setup routes refuse once done. | In force | `setup-admin`, `authentication_api.rs:157-200` |
| ANON-6 | No anonymous client can exhaust a shared limit that blocks real users (embed challenges, harness pairing lockout). Limits are per address or per caller. | Partial | ≤16 live embed challenges per address per agent (`embed.rs` `CHALLENGES_PER_CLIENT`); pairing wrong-code cap per address under a 10× shared ceiling (`request_limits.rs` `pairing_keys`), commit `5b265e6`. The diagnostics browser-login route and its shared token cap were retired (test `retired_browser_login_route_is_gone_and_its_variables_are_ignored`). Gap: the daily new-account cap is shared by design (50 throwaway accounts pause sign-up for a day); website widget guests no longer count against it: they have their own per-address and per-agent daily caps and need an `Origin` header (`request_limits.rs` `widget_guest_admitted`, `embed.rs` `first_party_required`, 2026-12-11). |
| ANON-7 | Per-address limits apply to every request, including ones that reach the origin without Cloudflare's proof header. | In force | direct (untrusted) peers are limited by their own address; proxied requests without proof stay unknown (`request_limits.rs` `proven_client`), commit `5b265e6` |

### 3.3 Data isolation between users (DATA)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| DATA-1 | Every request runs against the caller's own encrypted store (`store.for_user`); handlers never read user data from the unscoped store. | In force | `auth.rs`; skill "Look up through the caller's own store" |
| DATA-2 | Another user's store is opened only through a membership gate (`shared_chat::resolve`, `run_app`). | In force | `chat/host/api/shared_chat.rs:33` |
| DATA-3 | A second ID in a path is bound to the path resource; "not found" and "not yours" return the same 404. | In force | skill rule; shared-chat `no_access()` |
| DATA-4 | Workspaces are addressed only by canonical UUID, symlinked workspace folders are refused, and file tools open paths with per-component O_NOFOLLOW. | In force | `worker/src/files/mod.rs:261-281`, `:6-7` |
| DATA-5 | No process that executes tools or agent code can read `state/` at the file-permission level. The worker is not in a group that owns `state/`. | In force | Stream D1: the worker runs as 1103 in its own group `webagent-work` (1105) plus `webagent-source` (1110), not the app's 1100; `state/` stays `webagent:webagent 770`. The app shares 1105 only for workspaces, the dispatch control files and the worker and browser sockets (`crates/modules/worker/src/launch.rs` `WORKER_IDENTITY`, `WORK_GID`; loop `GroupAdd` in `build-service/host.py`); `tests/test_container_worker.py` checks gid 1105 and no `state/` access. |
| DATA-6 | Provider and connection tokens never enter model context, logs, diagnostics, run records or exports. | In force (reviewed) | sweep "looks solid"; re-check on every new connector |
| DATA-7 | One encryption key per tenant on multi-tenant hosts, held outside the shared state volume. | Target | hosting (section 4) |
| DATA-8 | MCP and other connection-backed tools use the caller's own credentials, or require the owner's approval when a member or caller uses the owner's connection. | Target | sweep M6; Fable item "shared-chat rights" Plan `sharing-and-credentials` step 3. |
| DATA-9 | A vault entry saved for one site is sent only to that site: a plugin's credential must match its provider's `origin`, as the browser already requires. | Target | sweep M4; plan `sharing-and-credentials` step 4 |
| DATA-15 | Push notifications: a push address, its browser keys and the user-agent text are stored only sealed (plain columns hold a digest); the server's signing key is sealed in `app.db`, our copy of its bytes is wiped from memory when dropped (the signing library's key object and the JSON text made to seal it are not), and an administrator can replace it. Requests go only to the fixed Google, Mozilla, Apple and Microsoft push hosts, https on port 443, to public addresses only (DNS pinned, no proxy, no redirect, 10 s, 1 KiB read), and a `reqwest` error is never logged. The title and first line are never stored, only encrypted for one device during one send; the queue (`push_job`) and staged rows hold ids, times and fixed words only, and staged `push.*` rows never reach the event list. Before every send the sender checks again that the person may still see the chat (owner or participant, never an observer), that the event is still true and that the chat is listed. | In force (releases 1 and 3) | `crates/modules/notifications/push/src/{address,keys,send,crypto}.rs`; `docs/push-notifications.md` |
| DATA-10 | App memory (decrypted messages, the storage key, provider tokens) never reaches a crash dump. Every role of the v3 executable sets its core-file limit to 0 (soft and hard, inherited by everything it starts) as the first statement of `main`; the API, the loop supervisor and each loop, health and desktop are also non-dumpable (`PR_SET_DUMPABLE` 0), which stops the kernel dumping them even to the host's piped `core_pattern` (apport), which does not apply the core limit itself, and stops same-user processes attaching to them or reading their memory through `/proc`. The worker, browser and service modes keep the dumpable flag because the commands they start set their own `oom_score_adj` before `exec`; they keep the 0 core limit. A failure to apply either refuses to start. | In force | `src/main.rs` `main`, `crates/platform/src/lib.rs` `process::keep_memory_out_of_dumps` and its test `a_started_process_has_no_core_file_and_is_not_dumpable`; broker task `memory-nodump`. The engine service programs the loop starts (provider, context, capability, assets, background) make themselves non-dumpable as the first step of their isolation, before their own filter; the loop's launch sandbox allows exactly that call: its seccomp filter lets a service use `prctl` only for `PR_SET_NO_NEW_PRIVS` (38), `PR_SET_SECCOMP` (22) and `PR_SET_DUMPABLE` (4) with a second argument of exactly 0 (both 32-bit halves compared); every other option or value is refused with EPERM (`crates/modules/engine/src/sandbox.rs`, probe test `host_boundary_rejects_malicious_native_code`; services: `crates/engine-service/src/lib.rs` `isolate`, `crates/context-service/src/main.rs` `isolate`, tests `service_is_not_dumpable_once_serving`, `real_service_is_not_dumpable_once_serving`; broker task `memory-wipe`). Every app container also starts with core-file limit 0 (`Ulimits` core 0/0, `build-service/README.md`), so `tini` (process 1), `docker exec` processes and anything started outside the app's own `main` cannot write a core dump either (broker task `broker-ability-files`). The boot planner (`crates/boot-service`) is non-dumpable too (`serve`): the boot host starts it through its root-installed launcher (`boot-supervisor/launcher`), which Host Admin `boot_launcher_update` installs from the deployed release (`docs/host-administrator.md`; broker tasks `boot-launcher-2`, `boot-serve`); a launcher older than the `PR_SET_DUMPABLE` 0 allowance refuses the planner, so reverting that action after this release fails its health check and keeps the newer launcher. Undo order with this release live: first release a planner that keeps the dump flag (revert this release's source), then `host_revert` the `boot_launcher_update` request; reversed, the launcher revert fails its health check and leaves the newer launcher in place. If the planner does refuse to start, the boot host marks itself paused (`component_paused` in `adoption.json`) and stops automatic recovery, while the app containers keep running and restart under Docker's `unless-stopped` policy. |
| DATA-11 | Long-lived keys and the secrets handled at sign-in are wiped from memory when dropped, never left in freed memory: the storage installation key, agent and model data keys (`SecretBytes`, `crates/platform/src/secret.rs`: every byte of the allocation overwritten on drop, no Debug, Display or Clone), the AES round keys of every storage cipher (`aes`/`aes-gcm`/`ghash` `zeroize` features; one shared key schedule per cipher instead of a copy per storage view), the sign-in password and stored hash inside `verify_password`/`hash_password`, the address-lookup HMAC key and the shared-chat invitation key and pads. `V3_MESSAGE_API_TOKEN` is taken out of the environment at the top of `main`, before any thread or role exists (`process::take_environment_secret`): its bytes in the environment block (`/proc/PID/environ`) are zeroed in place, the variable is removed so nothing the process starts inherits it, and only its SHA-256 hash (or the refusal for an invalid value, reported where the API and the loop supervisor read it) is kept. A finished device login (connected, failed, expired) keeps only its status, connection and shown code. | In force | `crates/modules/storage/src/codec.rs`, `crates/modules/accounts/src/{authentication,address_lookup}.rs`, `crates/modules/chat/src/shared.rs`; tests `every_byte_is_zero_when_dropped`, `a_password_string_is_wiped_in_place`, `loaded_keys_and_key_schedules_are_wiped_on_drop`, `password_checks_decide_the_same_through_wiping_holders`; broker task `memory-wipe`; tests `a_taken_environment_secret_is_gone_and_wiped`, `the_start_up_token_read_keeps_only_the_hash` (broker task `message-token-env`). Not covered: copies inside `serde_json::Value` (provider tokens, vault values, passphrase and sudo messages, unsealed key envelopes), request bodies and HTTP/TLS buffers, `ring` HMAC keys, argon2 working memory, the GHASH key inside polyval's autodetect wrapper, and the CSRF token in remembered sign-ins. |
| DATA-12 | Freed memory can be wiped before the allocator reuses it, so decrypted messages, model replies and tool results do not stay readable in freed blocks. Two settings in `config/storage/storage-settings.json` `process.allocator`, both read once at process start; `wipe_on_free` is **on for development since 12-22** by user decision (broker task `memory-wipe-on`) and `perturb_byte` stays off. Measured on the tester, one level, not repeated: about 5 % more API and 4 % more loop processor time (level W1 against D, work/unified-plan/lane-measurement/report-D-W.md): `wipe_on_free` makes the v3 executable's global allocator (`webagent_system::wipe::WipeOnFree` around `std::alloc::System`, set in `src/main.rs`) zero every freed Rust heap block, the old block of a growing `realloc` (which then copies instead of growing in place) and the tail of a shrinking one; `perturb_byte` (1-255) asks glibc to fill freed blocks with that byte (`mallopt(M_PERTURB)` in `memory::apply`), which also reaches the C libraries. Off, a free costs one relaxed atomic load. The fill cannot be dropped by the optimizer: it ends in an empty assembly block that takes the pointer and may read memory (checked at `-O3` with rustc 1.99: a plain fill before `free` is removed, the wrapper's stores and `memset` stay). | Partial | `crates/modules/system/src/wipe.rs` and its tests `freed_blocks_are_wiped_when_on_and_untouched_when_off`, `a_moving_realloc_wipes_the_old_block_and_keeps_the_content`, `a_shrink_in_place_wipes_the_tail_and_keeps_the_head`; `crates/modules/system/src/memory.rs` `apply`; settings test `wipe_ships_on_perturb_off_and_settings_are_validated`; broker task `memory-wipe-on-free`. Gaps: `perturb_byte` off; covers every role of the v3 executable (API, loops, worker, browser and service modes), not the separate engine service programs, boot service or ability programs, nor the `sandbox-exec` and local-worker modes, which exit before the setting is read; `wipe_on_free` does not reach C `malloc` calls (SQLite, zstd); `perturb_byte` misses blocks in glibc's per-thread cache (up to 7 per size class up to 1,032 bytes per thread), which only `GLIBC_TUNABLES=glibc.malloc.tcache_count=0` closes (not set); blocks glibc gives back with `munmap` are zeroed by the kernel. |
| DATA-13 | A webhook receiver's bearer token is readable once (#462): opening the setup page (`GET /api/v3/core/webhooks/{id}/setup`, owner only) changes nothing; its button "Show the token now (only once)" (`POST .../token/show`, request token and origin checked) answers it and removes the readable copies in one transaction, so exactly one press gets it and a second answers 409. A receiver keeps the readable token only in its own sealed document `core_webhook_setup:{id}`, never in its record or the register call's receipt, which keep only its digest. Receivers made before this kept it in both: their one last showing removes both copies. "Make a new token" (`POST .../token`, request token and origin checked) answers the new header once and stores only its digest; the old token stops at once. The page and that answer are sent with `Cache-Control: no-store` and `Cross-Origin-Resource-Policy: same-origin` (the page also `X-Frame-Options: DENY`). Model reads that call a provider with a saved credential (`/models/me/connections/{id}/discover`, `/models/connections/{id}/models`) are POSTs; their GETs answer 410. | In force | `crates/modules/abilities/host/webhooks.rs` (`setup`, `show_token`, `new_token`), `crates/modules/abilities/host/storage/src/webhooks.rs` (`take_setup_token`, `replace_token`); tests `setup_shows_the_token_once_and_a_new_token_replaces_it`, `webhook_setup_token_is_shown_once_and_a_new_token_stops_the_old_one`. |
| DATA-14 | Tools that act with the chatting person's own rights reach the person's things by agent owner (PERSONAL-REACH). On the person's own agent or an agent an administrator owns: all of them. On another owner's agent: only what came through agents of that same owner. This covers chats and agents (listing, reading, watching, messaging, starting, delegating; agent creation, `promote_spawn` and the full chat list need all), saved files, saved keys (also as Cloudflare, GitHub, GitLab and web-search plugins use them), website sign-ins and vault entries in the browser, webhooks, automation events, and the settings layers (the person's own and the app's need all; an agent's needs that agent's owner in reach). On another owner's agent a missing item and one out of reach get the same answer (not available to this agent, with how to save one there; a webhook, chat or agent as unavailable), and saving under a name already used out of reach is refused. Files and keys carry the owner of the agent they were saved through, and saving one again moves it to the owner of the agent that saved it last (a token replaced on the abilities page keeps its owner, so its grants keep working). A key form takes its owner when the key is saved. Website sign-ins saved on another owner's agent are kept per owner, apart from the ones the person's own agents and the app's use. Web-search keys on another owner's agent are read under a name with a short owner suffix. Only the person's own agents and the app's open the WebAgent app signed in as the person. Everyone but an agent's owner, people the owner appointed included, agrees once to each site before the agent may use it in their linked browser; on another owner's agent extension status names no devices, the agent tab list and close are not offered, and the other page actions reach only tabs that chat's own open returned, in the same browser and the same run of it (the extension sends a random id per browser run; a restart numbers tabs again), so the extension cannot be steered to a tab another agent opened. The other way round too: such a tab never becomes the extension's current tab, and the extension records each tab it opens for another owner's agent from the moment it exists (also when that open then fails), so the person's own agents never pick it by default or by number and do not list it. Other owners' agents' calls go only to extension 0.7.2 or newer; with only older ones they are refused with how to update. Page trigger rules run on the app's own pages only for agents an administrator owns. Reports from chats another owner's agent started go back only within reach. Code search without a repository covers only this agent's grants of the token. records saved before this rule, or outside any agent, carry none and open only with all. An owner that cannot be read reaches nothing. Plugin routes fail closed: a route that names no agent and is not one the code knows needs the whole reach. On another owner's agent one file listing looks at no more than 200 stored files and then answers with a cursor. Known limits: a refused save tells that agent only that the name is in use; an administrator's agents keep the whole reach while that administrator is disabled (their agents cannot be reconfigured meanwhile, so this opens no new path); people an owner lets configure the owner's agents keep that access; a file listing's cursor shows how many stored files it passed. | In force | `crates/modules/access/src/personal_reach.rs` (`PersonalReach`, the one rule, and its tests); `crates/modules/abilities/native/src/lib.rs` `personal_reach`, `agent_owner_in_reach`; callers in agent management `tools/shared/orchestration.rs`, `crates/modules/chat/host/session_messaging.rs`, `crates/modules/extensions/host/plugins.rs`, `crates/modules/abilities/src/user_files.rs` (test `files_stay_with_the_owner_whose_agent_saved_them`), the credentials and webhooks tools, `crates/modules/browser/host/browser.rs` (test `saved_keys_and_sign_ins_stay_with_their_owners_agents`; `crates/modules/browser/src/lib.rs` tests `status_on_another_owners_agent_shows_no_devices`, `another_owners_agent_reaches_only_tabs_its_chat_opened`, `a_pinned_call_goes_only_to_the_browser_run_that_opened_its_tab`; `web/browser-extension/guard.test.mjs` "own agents and another owner's agents never share a tab"), `crates/modules/cloudflare/host/cloudflare.rs`, `crates/modules/git_hosts/host/git_hosts.rs`, `crates/modules/inference/host/tools.rs`, `crates/modules/extensions/host/modules.rs` with the automation engine (test `events_fire_only_from_agents_the_host_lists_within_reach`); broker task `acct-m1-owner-reach`. |

### 3.4 Agent tool permissions (TOOL)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| TOOL-1 | The tool decision is recomputed at execution time from one function shared with schema and discovery; a tool the model was not offered, or invented, cannot run on that basis. | In force | `engine/src/runtime/run.rs:1218-1229`, `policy.rs:245-276`, `access/src/authority.rs:323` |
| TOOL-2 | Permission layers combine by "most restrictive wins": tier, agent, level, ability, account active, membership, agent enabled, installed. | In force | `access/src/lib.rs:84` `meet`, `:359` |
| TOOL-2b | An agent whose owner account is suspended, disabled or missing serves nobody else (#432): `live_access` refuses every other caller with `blocked: OwnerNotActive` and `agent_authority` gives nobody else `can_manage` or `can_use` (appointed agent administrators included) (no new read; a pending owner does not block; a read error stays an error), being a shared-chat participant does not reopen it, and running or queued runs stop (status `stopped`, not a failure) with "This agent is not available right now". | In force | `access/src/authority.rs` `owner_blocks`, `LiveAccess::refused` |
| TOOL-3 | Administrator abilities run only when both the agent's owner and the caller are administrators, whatever any manifest, agent setting or tier list says. | In force | `abilities/src/ability_access.rs:78,101`, `policy.rs:257-262,279-288` |
| TOOL-4 | The admin-only set is a fixed list in code, checked against the `abilities/Administrator/` folder at startup; moving an ability out of the folder or reusing a tool name cannot make an admin tool non-admin. Powerful tools outside the group (`ssh_control`, `cloudflare`, sandbox) are classified deliberately. | Target | today admin-only = folder placement; Fable item "tool rules" Plan `tool-rules`. |
| TOOL-5 | Registry missing ⇒ every ability is treated as administrator (fail closed). | In force | `access/src/lib.rs:147-151` |
| TOOL-6 | Tools of a discoverable (`on_request`) ability do not run until the ability is activated for the session, or the call is approved. | Target | today they run on first call: `abilities/src/catalog.rs:1818-1838` Plan `tool-rules`. |
| TOOL-7 | An agent cannot change its own or another agent's tools, abilities, prompts, policies or approval settings without its human's approval at the time, and never through a standing "allow" setting. | Partial | Agent Management / Config Controller default `require_approval` and off on new agents (`agents/src/repository.rs:157-172`), but on for the Default Agent and settable to allow `change_agent_setting` and `change_user_setting` are `allow` for operators and members. Plan `tool-rules` step 1. |
| TOOL-8 | An agent cannot enter Auto mode without a human approval. | In force | `run.rs:1282-1290` |
| TOOL-9 | Each tier and member level has a ceiling on execution mode (e.g. no Auto) and per-tool ceilings ("always ask", "off") that the user's own mode or settings cannot loosen. | Target | today Auto waives every "require approval" (`access/src/lib.rs:379`); Fable item "tool rules" Plan `tool-rules`. |
| TOOL-10 | Powerful Core abilities (Agent Management, Config Controller, App Control, Automation, MCP, P2P, Model Switcher) are opt-in per tier, not open to free tier by default. | Target | `abilities/Core/<x>/<x>.json` `owner_tier` Plan `tool-rules`. |
| TOOL-11 | Unattended runs (scheduler, automation, webhooks) keep approval requirements; a pending approval waits, it is never auto-granted. | In force (approval kept) | `for_schedule_approval`, `run.rs:1229`; sweep reviewed scheduler |
| TOOL-12 | Tools that send data out (MCP inspect, web fetch with arbitrary URLs, messaging) require approval for members and visitors. | In force | `mcp_inspect_server` require_approval for member and visitor, commit `642e192`; other send tools to review under TOOL-13 |
| TOOL-13 | Content from the web, browser, scraper, email and files is marked untrusted in the model context; after such content enters a run, write, send and settings tools require approval even where an owner set "allow". | Partial | attachments and incoming messages wrapped (`files/src/attachments.rs:24`, `chat/src/history.rs:39`); web/browser/scraper output not; Fable item "tool rules" Plan `tool-rules` step 3. |
| TOOL-14 | Admin shell commands, terminals and the git tool's Git processes (with every program Git starts) run as uid 1103 under Landlock + seccomp: writes only to the workspace, no Unix sockets, TCP only to 80/443/preview/ephemeral, scrubbed environment. Git's processes cannot leave their process group, which is stopped when each Git run ends. | In force | `sandbox.py:25-112`, `worker/src/.../commands.rs:246-260`, `worker/src/git/mod.rs` `command_os` |
| TOOL-15 | Workspace commands cannot reach internal addresses (loopback, Tailscale 100.64/10, link-local, metadata, Docker networks). | In force | host fence `webagent-app-firewall.service` (`/etc/webagent/development/app-firewall.sh`) drops docker0 traffic to 10/8, 192.168/16, link-local, multicast, 0/8, 100.64/10, 198.18/15 and 240/4 (2026-11-21); new docker0 connections to `tailscale0` are dropped in the mangle table, because Tailscale's `ts-forward` chain accepts tailscale0 traffic before DOCKER-USER; Git remotes 443 only (`git/remote.rs`, commit `76b0fe6`). Checked 11-21 from uid 1100 in the API container: 100.100.100.100:53, 100.87.9.65:8081 and 172.17.0.1:22 refused, outside HTTPS open. |
| TOOL-16 | Every server-side request to a user-influenced URL uses the shared outbound check (https, no credentials, global IPs only, DNS pinned, no redirects). | In force | skill "Tool execution and outbound requests"; sweep: web fetch SSRF guarded |
| TOOL-17 | The built-in `loadtest` model provider (capacity tests) answers on the server from the user message's script and never reaches the network. Only an administrator can create or key its connections; others reach it only through an administrator's agent, subject to their tier's allowed models. | In force | `7124ae5`: `models/src/api/selection.rs` save and `connection_key`; test `only_administrators_create_loadtest_connections` |
| TOOL-18 | A direct tool call of an outside agent never uses a model of the app and is over once stopped; with the Tool guard enforcing, every critical call of a run an outside agent started waits for the person; and no such run goes on unless the live check of its connection says yes (without that check: never). | In force (nothing can start such a run yet) | `crates/modules/engine/src/runtime/outside.rs` and its tests; `run_model_grant`, `outside_grant` in `runtime/mod.rs`; `src/runtime_tests/outside_runs_tests.rs`; `scripts.rs` test `no_critical_tool_can_be_a_step` |

### 3.5 Agent browsers (BROWSER)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| BROWSER-1 | Agent browsers are signed in to the WebAgent app only when `config/browser/browser-pages.json` turns sign-in on (on in development), and only on the person's own agents and the app's (DATA-14); otherwise the app origin is refused, and a sign-in saved earlier in that chat ends. | In force | commit `233a9b6`, `config/browser/browser-pages.json`, `crates/modules/browser/host/browser.rs` `app_may_sign_in` |
| BROWSER-2 | If sign-in is enabled, only pages listed in `config/browser/browser-pages.json` are reachable (default: Session Metrics for its own conversation). Settings, abilities, model, tools, policy, Administrator, Host Admin and Builds pages are never reachable. Checked before navigation, before clicks on links, and after every action (redirects and SPA navigation close the browser). The app moves between pages by the `#` route, so the after-action check also requires that route to be the page the address names, or the chat when `{"tab":"chat"}` is listed (task `browser-sites-chat`; before it, the `#` part was ignored). | Partial | `233a9b6`; live check covered signed-out refusal only Review R4: a page rule checks only the parameters it names, so other route parameters pass unchecked; fix in plan `tool-rules` step 5 (sign-in is on in development). |
| BROWSER-3 | `browser-pages.json` is changed only by a reviewed source edit, never by the config composer or an agent. | In force | `233a9b6` |
| BROWSER-4 | Sites open only from the agent's allowed list, plus `request_site` grants the answering user chose for this chat or all their chats with the agent, each expiring within 24 hours. `save_site` adds to the agent list for every user, under its tool policy (operators with approval by default); both tools are critical and recorded in the action ledger. | In force | task `browser-closeout` |
| BROWSER-4 | The server refuses settings, permission and approval changes made with a browser-issued (agent) session, so in-page controls are inert even when a page is reachable. | Target | sec-browser open item 1; Fable item "tool rules" Plan `tool-rules` step 5. |
| BROWSER-5 | The Browser Extension (user's real Chrome or Firefox) applies the same app-origin and page rules, not only a per-agent site list. | Target | sec-browser open item 2 Plan `tool-rules` step 6. |
| BROWSER-9 | The app's pages refuse every frame. `/panel` (the chat for the Browser Extension's side panel) may be framed only by the exact address of an extension install linked to the signed-in caller, while the sign-in that linked it is live; it uses the person's own sign-in and no new credential. | In force | Tests `only_the_callers_own_live_extension_may_frame_the_chat`, `the_panel_names_only_a_linked_extension_as_its_framer` |
| BROWSER-6 | Agent browsers cannot read input field values. | In force (observed) | sec-browser findings |
| BROWSER-10 | A UI preview opens only through an explicit `POST /api/v3/sessions/{sid}/page-preview` carrying the request token (asked for by the preview card, opened by its Open button), never by a plain `GET`; with no address set it opens nothing; what it opens is limited by BROWSER-11. Chat and transcript Markdown is sanitised with no `<style>` elements or `style` attributes and no SVG `feImage`, and drops `src`, `srcset` entries, `poster`, `background` values, `href`/`xlink:href` values on elements other than `<a>`, and `url()` values in any attribute, that resolve to this origin anywhere except an attachment's content (`/api/v3/sessions/<id>/attachments/<id>/content`) and `/web/` assets (paths compared decoded, in exact case, with any `.`/`..` segment refused). Because CSS escapes can hide an address, any backslash in an attribute other than text attributes (`alt`, `title`, `aria-label`, `aria-description`), `data-*` (TeX in `data-tex`) and a link's `href` drops that attribute. Links stay, to be followed only when the person clicks them. | In force | `crates/modules/webapp/host/preview_address_tests.rs`; `web/chat/messages/api-loads.test.mjs`, `safe-render.browser.test.mjs`. |
| BROWSER-7 | Agent-written UI previews or cards cannot run as first-party script in a user's app session: cards run in a sandboxed frame, previews at the separate preview address (BROWSER-11). | In force | sweep M3; test `the_app_itself_never_shows_a_preview`, `web/chat/controls/artifact-element.browser.test.mjs` |
| BROWSER-11 | The page preview address (`page_previews` in `config/webapp/app-settings.json`) reaches no app route, whatever sign-in a request carries: it answers a holder of an opened preview with preview files, the app's screen files, public screen settings and sample data, and refuses every write. A preview is opened by a pass that only an administrator can request (or the app for their agent, BROWSER-12), for a variant in their own chat or its sub-agents; it works once, within 2 minutes, for that variant (used ones are remembered in memory, so a restart in those 2 minutes forgets them). The opened preview ends after 12 hours, or when its owner stops being an administrator or their sign-in generation changes. | In force (no address set yet) | `crates/modules/webapp/host/preview_address_tests.rs`, `crates/modules/webapp/src/preview_address.rs` tests |
| BROWSER-12 | An agent looks at a page preview only through `browser_read` `preview`, by variant name, in a chat of the administrator its run acts for (or that chat's sub-agents). Its browser is fresh for each look and signed out, carries no app sign-in, request token, saved key or site sign-in, and its network guard reaches only the preview address; a page that leaves it closes the browser. The link and its one-time pass go only to the browser, never into a result, an error or the stored call. | In force (no address set yet) | `crates/modules/webapp/host/preview_address_tests.rs` (`only_the_browser_gets_an_agents_link`, `an_agent_looks_only_in_an_administrators_own_conversation`), `crates/modules/worker/src/browser/tests.rs` (`each_preview_gets_a_fresh_browser_that_reaches_only_the_preview`, `a_preview_page_that_moves_away_closes_the_browser_and_shows_nothing`) |
| BROWSER-8 | The bundled Chromium is kept within one stable release of upstream security fixes. | Target | Debian bookworm-security has newer Chromium, but the API image reuses a 09-30 package layer. Refreshing it changes the prepared runtime base, which needs broker dependency preparation under a `module:broker` claim (tried 2026-11-20, abandoned task `sec-supply-chain` to avoid blocking other broker work). Fable/broker owner Plan `trust-boundary` step 8. |

### 3.6 Shared chats and members (SHARE)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| SHARE-1 | Every shared-chat route resolves access through one check that returns 404 to non-members. | In force | `shared_chat.rs:33` |
| SHARE-2 | Only the owner can widen access (invite, sharing settings); participants may only narrow or leave. | In force | `shared_chat.rs:92-96` |
| SHARE-3 | By default a member can send messages but cannot approve tool calls, change the session mode, or use the owner's connections and data without the owner's approval. | Target | corrected 11-21: `can_control` is only a page flag; a participant approves the tool calls of their own runs (`src/api/user.rs` `approval`), which act on the owner's conversation, workspace and connections, and any writer can set the mode to Auto. User-accepted risk until built; plan `sharing-and-credentials` steps 1-2 |
| SHARE-4 | The owner can grant a named member "full owner rights" explicitly; the grant is visible, revocable and recorded. | Target | as above |

### 3.7 Source, build and deployment integrity (BUILD)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| BUILD-1 | Source changes reach a release only through an isolated broker task, with unchanged-input checks, tests and a commit bound to the release. | In force | `build-service/`, AGENTS.md release rules |
| BUILD-2 | No app container mounts the Docker socket; no container is privileged; all use no-new-privileges, cap-drop ALL and a read-only root filesystem. | In force | container review 2026-11-20 |
| BUILD-3 | The API container mounts the source checkout read-only (as the loop container already does), runs its init without added capabilities (no SETUID/SETGID/CHOWN/FOWNER), and mounts only the sockets it needs, not all of `runtime/`. | In force | Stream D5 (2026-11-24, `3bb0f6b`, `78fd8dd`), with `scheduler.worker_container` on (stream D4, on since 2026-11-24). Read from `docker inspect` of `webagent-dev-v3` on 2026-11-25: user 1100:1100, no added capabilities, `cap_drop ALL`, read-only root, not privileged, `/code` read-only, and only these `runtime/` folders: `build`, `host`, `board`, `files`, `local-models`, `worker-c` read-only, `control` and `ability-live` read-write (each folder is one socket's home: broker `build`, host helper `host`, board, host file service `files`, local models relay, the tool worker's `worker-c`). The loop container mounts the same set without `files` and with its own `gate` mount. The preparation of those folders' owners runs in a one-shot root container started by the broker (`78fd8dd`), never by the API. With the worker container off (the switch-off route) the API again gets all of `runtime/` and its launcher; this row then falls back to Target. |
| BUILD-4 | `checkout_edit` and any other live-checkout write path is either removed or routed through a broker task. Nothing an agent runs writes the files the next release builds from. | In force | Stream D2: File Manager checkout edits and `checkout_edit` are written by the broker (`checkout_write`, `build-service/release.py`), only over the bytes that were read and journaled; the worker only reads and prepares. Stream D3: the worker no longer has the `webagent-source` group, so it cannot write the checkout at all. Stream D5 (`3bb0f6b`, `8f1507a`): the API and loop mount `/code` read-only, and the diagnostics database moved to `/state/diagnostics/` (the live `logs.db` there was written on 2026-11-25 05:20; checked by listing). Not removed: an old 98 MB copy `plugins/diagnostics/logs.db*` (last written 2026-11-24 11:46, no longer opened) still sits in the checkout; delete it by hand when convenient, it is not a write path. |
| BUILD-5 | Build inputs are attributable: the broker records which task and session authored each changed path, and refuses inputs changed outside a task. | Partial | Stream D2: `build-jobs/coordination/authorship.jsonl` records File Manager edits, `checkout_edit`, live-file saves, release promotions and operator adoptions (`buildctl authorship-adopt`); preflight lists unjournaled changed paths (`scheduler.authorship_gate: "report"`). Left: switch to `"enforce"` after a week of reports. |
| BUILD-6 | The broker and host helper authenticate every socket peer by SO_PEERCRED uid and grant per-uid operations. | In force | `board_host.py:343`, `boot_host.py:339-345`, `host_helper.py:587` |
| BUILD-7 | Broker installs are health-tested and automatically reverted on failure. | In force | host helper `broker_reverted` event, observed 2026-11-20 |
| BUILD-8 | Dependency vulnerability scanning runs and passes before releases; a failing scanner blocks releases or alerts the operator. | Partial | scanner repaired (`/usr/local/sbin/v3-supply-chain-scan` reads the release from the `/opt/v3/abilities` mount) and records failures in `supply-chain/latest.json`; first full scan 2026-11-20. Since 2026-11-23 it also scans the copied UI libraries (marked, DOMPurify, lucide) through `web/vendor/package-lock.json` (`build-service/supply_chain_scan.py`) and reports `ui_libraries.mismatch` when a file's version header disagrees with it: update that file with every library copy. Not yet a release gate or alert Plan `trust-boundary` step 8. |
| BUILD-9 | Base images and toolchains are pinned by digest; the lockfile is honoured (`--locked`). | In force | all `FROM` images pinned by digest; Cargo `--locked` with lockfile checksums. Test step is not `--offline` (needs a prior `cargo fetch`): accepted |
| BUILD-10 | The checkout's `.git` folder is writable only by the operator account; no in-container identity can change Git config or hooks that the operator's or broker's Git commands would then run. | In force | Stream D3 (2026-11-24): the File Manager's Git runs in a one-shot container the broker starts as the operator account (`checkout_git`, `webagent-v3 --checkout-git`); the worker has neither the app's group nor `webagent-source`; `buildctl checkout-git-owner` made `.git` operator-only (owner and group `ar`, no group write, setgid or access lists; the worker-owned `.git/config` and `refs/remotes/origin/main` replaced by operator copies). Checked as uid 1103 in the API container: writing `.git/hooks`, `.git/config` or a checkout file is refused. |

### 3.8 Host actions and approvals (HOSTACT)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| HOSTACT-1 | Every host-changing action runs only after a recorded decision or inside a live allow window; reads run at once. | In force | `build-service/host_helper.py:1-8,492-512` |
| HOSTACT-2 | Decisions come only from the admin Builds page (admin cookie + CSRF + Origin) or from root over SSH (`sudo buildctl host approve`), never from an agent's tool call. | In force | `administration/host/api/host_admin.rs:152-200`, admin router; `host_helper.py` `handle` (uid 0), `operator` |
| HOSTACT-3 | Boot and disk changes also need the host approval passphrase, set at the console and checked only by the helper. | In force | `host_helper.py:505-534` |
| HOSTACT-4 | Allow windows never cover boot, disk or no-undo actions and are capped at 24 h. | In force | `host_helper.py` defaults, `host_admin.rs:176-200` |
| HOSTACT-5 | A compromised app process cannot approve its own root actions or open allow windows: decisions and windows need a factor the app process does not hold (host passphrase, operator SSH, or a signed confirmation). Who may open windows is the root-owned profile's `window_openers` (`app` with the passphrase, `host` over SSH; production `host` only), and who may approve root-equivalent, boot/disk and grant requests is its `approvers` (same values), both enforced by the caller's uid. An empty passphrase is refused without counting towards the lock. | In force | `host_helper.py` `ACTIONS` `root`, `decide`, `allow`, `load_profile`; `tests/test_host_helper.py` `test_root_actions_need_the_passphrase_from_the_app`, `test_app_windows_need_the_passphrase_and_then_cover_root_actions`, `test_the_host_operator_route_is_root_only`, `test_window_openers_choose_who_may_open_a_window`, `test_approvers_choose_who_may_approve_root_requests`; broker tasks `helper-window-openers`, `host-window-page`, `helper-approvers`, `host-approvers-page`. Limit: the passphrase is typed into the app's page, so an attacker already in the app process can wait and capture it; the SSH route is the answer for that case. |
| HOSTACT-6 | Allow windows are visible on the Builds page with requester, scope and expiry, and are logged. | In force (logged) | helper log `event: allow`; UI visibility to confirm |

### 3.9 Host and network (HOST)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| HOST-1 | Firewall default-deny inbound on IPv4 and IPv6; allowed: tailscale0, loopback, Docker bridges, established, UDP 41641. | In force | sec-host, 2026-11-20 (`ufw status` active) |
| HOST-2 | SSH: keys only, no root login, reachable only over Tailscale. | In force | `sshd -T`: `permitrootlogin no`; firewall restricts 22 |
| HOST-3 | Service metrics and admin ports listen on loopback or Tailscale only (cloudflared metrics 20241 local only). | In force | sec-host |
| HOST-4 | Unused network services are disabled (old build worker 8092, avahi). | In force | sec-host |
| HOST-5 | The tunnel token is a systemd credential, never on a command line or in a container. | In force | `webagent-development-tunnel.service --token-file %d/tunnel-token` |
| HOST-6 | `state/` is 770 `webagent:webagent`; `encryption.key` is not readable by `ar`. | In force | container review |
| HOST-7 | The operator account has no blanket passwordless root and is not in the `docker` group; routine release operations use a narrow account (`webagent-ops`) or specific sudo rules. | Target | `ar` has `NOPASSWD: ALL` and `docker`; Corrected 2026-12-07: the broker's main process runs as root (unit `webagent-build-development` sets no `User=`; its main PID is root), as do the host helper, host file, board, boot and local-models services; `ar` is the broker's configured `service_account` and source owner (`docs/host-administrator.md` section 0). Plan `trust-boundary` step 7. |
| HOST-8 | Config files under `/etc/webagent/` are readable only by root and the accounts that need them. | Target | `build-service*.json` 644 (no secrets); `webagent-ops` runs `buildctl`, which reads it, so a plain chmod could break releases. With HOST-7 in the Fable plan Plan `trust-boundary` step 7. |
| HOST-9 | Unattended security upgrades stay on. | In force | `unattended-upgrades` active |
| HOST-10 | Containers have CPU and memory limits so one runaway workload cannot starve the host. | In force | Since 2026-11-24 the API/loop run on weight shares (400/100/100, `builds.cpu_weight`), not hard caps; memory stays 2 GiB / 8 GiB (`docker update --memory`). See `docs/capacity.md` for the current values. |
| HOST-11 | App containers cannot open connections to the host's own addresses or to Tailscale peers; they reach host services only through the mounted Unix sockets. | In force | 2026-11-21 (trust-boundary step 2): `ufw allow in on docker0` removed (undo: `ufw allow in on docker0 comment containers`), so new docker0 connections to the host fall to ufw's default deny; Tailscale peers closed as in TOOL-15. A 32-minute log of new docker0-to-host connections (two app deploys included) found none before the switch. Checked after: both origins ready, a chat turn with a browser call, new SSH session. |

### 3.10 Abuse and capacity (ABUSE)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| ABUSE-1 | Per-user and per-tier limits on concurrent runs, turns per run, model spend and storage, so open registration cannot take all run capacity. | Target | sweep H1 Plan `embed-and-capacity` step 3. |
| ABUSE-2 | Request bodies capped (2 MB API, 16 KiB webhooks) and per-address rate limits applied. | In force | auth review |
| ABUSE-3 | Limits on open live-update streams per user. | Partial | ≤32 open live views per user (`request_limits.rs` `stream_slot`, `chat.rs` `events`), commit `5b265e6` Gap (review R2): the notifications stream (`crates/modules/notifications/host/api.rs` `Sse::new`) takes no slot; add `stream_slot` there. |

### 3.11 Web content and UI (UI)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| UI-1 | Strict CSP with `frame-ancestors 'none'`, `nosniff`, `no-store` on API responses. | In force | auth review |
| UI-2 | Markdown always through DOMPurify; plain text through `textContent`. | In force | skill "Rendering untrusted text" |
| UI-3 | User uploads are never served inline as active content (HTML, SVG) from the app origin. | Reviewed | sweep upload review; keep on every new download route |

### 3.12 File Manager outside the checkout (FILES)

| ID | Requirement | Status | Evidence / work item |
| --- | --- | --- | --- |
| FILES-1 | The File Manager reaches folders outside the checkout only through the host file service (`build-service/host_files.py`, socket `runtime/files/files.sock`). The service answers only uid 1100 (SO_PEERCRED), and every file operation needs a live `files_grant` for the signed-in administrator. A grant comes only from an approval with the host approval passphrase (on Host Admin or in the File Manager's own prompt; only the helper checks the passphrase), no allow window covers it, it lasts the time the approver sets (1 h by default, at most 24 h), and Host Admin revokes it without the passphrase. Each operation runs first in a child process as the operator account (its usual groups), so it has that account's file permissions; new files are `ar:ar 600`, new folders 700, edits keep owner and mode. An operation the account is denied runs as root only after the account's sudo password is confirmed (by running `sudo -S -k -v` as that account; the page asks for it in a popup, the password is never stored or logged), then without asking for 15 minutes, or at once while the account has passwordless sudo; 5 wrong passwords lock it for 15 minutes. App data (`state/`), sockets (`runtime/`), `/proc`, `/sys` and `/dev` are refused as well, and the checkout stays with the worker (`/live-checkout`). No link is followed: a path that goes through a link is refused for listing, opening and changing, and the answer names the real place. Every write, create, rename and delete is logged and shown on Host Admin. | In force | `host_files.py` `as_operator`, `host_helper.py` `files_grant`/`files_revoke`, `file_manager.rs` `host_files`; `tests/test_host_files.py`, `tests/test_host_helper.py`; commits `a7e5e5e`, `6ce6444` |
| FILES-2 | In-app agents never use the host file service, and only the File Manager may request its grants (an agent's or SSH request for `files_grant`/`terminal_grant` is refused); agent access outside the checkout would be a separate Administrator ability, off by default. | In force | `host_helper.py` `request`; sandboxed commands cannot open Unix sockets (TOOL-14); commit `1cb07c5` |
| FILES-3 | File Manager terminals need their own `terminal_grant` (same approval, time limit and revoke as FILES-1). Each is a login shell on a pseudo-terminal run as the operator account with its usual groups, like a login on the computer (`sudo` asks for the password in the shell). At most 4 per administrator; they close when the grant ends, after 30 idle minutes or on request. Opening and closing are logged; input and output are not recorded. | In force | `host_files.py` `Terminal`, `terminal_open`; `TerminalTests`; commits `035ce55`, `6ce6444` Review 11-21: the shell keeps the `docker` group, which is root without the sudo password; plan `trust-boundary` step 3. Fixed 11-21 (step 3): `terminal_drop_groups` defaults to `docker` (commit `0f7dab7`, `test_shells_drop_the_docker_group_by_default`); sudo stays and asks for its password, except while the development host gives `ar` passwordless sudo (HOST-7). |

The socket `runtime/files/files.sock` is reachable from the API container (rule 5.6): the File
Manager needs it to reach host folders and terminals, and it answers only uid 1100.

## 4. Multi-tenant and other hosted servers

A hosted deployment for other people must meet all **In force** requirements plus:

1. Ship signed, immutable images built elsewhere. No source mount, no build broker, no
   Codebase Admin, Host Admin or other Administrator abilities exposed to tenants.
2. One container, uid and volume set per tenant, or at minimum per-tenant directories that
   the app user of another tenant cannot open (DATA-5, DATA-7).
3. A per-tenant encryption key held in a KMS or systemd credential, not on the state volume.
4. Default-deny firewall, SSH only through a bastion or Tailscale, no passwordless-sudo or
   docker-group operator accounts (HOST-1, HOST-2, HOST-7).
5. Agent egress cannot reach the host's private addresses, metadata endpoints or other
   tenants' sockets (TOOL-15).
6. Per-tenant capacity and spend limits (ABUSE-1).

## 5. Rules for future work

1. **Cite the IDs.** A change that touches an area in section 3 names the requirement IDs it
   keeps, moves to In force, or affects, in its broker task summary or commit message.
2. **New routes** start inside `auth`. Adding a public route updates the ANON-1 inventory and
   names its own secret.
3. **New tools** declare a `default_policy` that is `require_approval` or `off` for members and
   visitors unless the tool only reads the caller's own data. A tool that changes agents,
   permissions, settings, other users or the host is never `allow` for anyone but an
   administrator owner, and never `allow` when web content is in the run (TOOL-13 target).
4. **New abilities** with host, shell, SSH, source or cross-user reach go in the Administrator
   group (TOOL-3, TOOL-4).
5. **New connections and credentials** are stored encrypted in the owner's store, never logged,
   never placed in model context (DATA-6), and used only by their owner unless TOOL/DATA-8
   says otherwise.
6. **Containers, mounts, sockets and capabilities** only shrink. Adding a mount, capability or
   socket to an app container needs an entry here with the reason.
7. **Tests** for every access rule cover both sides with two real accounts (allowed and
   refused), kept in the owning module.
8. **Accepted risks** are recorded in section 6 with who accepted them and when, rather than
   silently left.
9. **Keep this file current.** When a Target ships, change its status to In force with the
   commit and test. When a requirement changes, record the decision and date in section 7.

## 6. Accepted risks

| Risk | Accepted by | Date | Until |
| --- | --- | --- | --- |
| Shared-chat writers can approve tools that use the owner's data and connections (SHARE-3). | User | 2026-11-20 | SHARE-3/4 ship |
| While an allow-all window the operator opened (with the passphrase or over SSH) is live, the app process can run root-equivalent host actions under it; windows may last 24 h and cover all requesters (`session: "*"`). | User (trust-boundary D1) | 2026-11-21 | — |
| SSH listens on all interfaces; the firewall restricts it to Tailscale. | sec-host recommendation | 2026-11-20 | — |
| A compromised worker process can still write the checkout's `.git` (config, hooks) and so reach `ar` at the next Git command (BUILD-10). | User (option c) | 2026-11-21 | trust-boundary step 5 |
| With a File Manager grant (up to 24 h), the File Manager and its terminals can do anything the operator account can, including the live checkout without a broker task and root through sudo (the sudo password, typed in the page, passes through the app process) (FILES-1, FILES-3). | User | 2026-11-21 | — |

## 7. Work items and decision log

### 7.1 Open work

Designed in the 2026-11-21 planning window. The plans are operator notes on the T480 control
project under `work/security-audit/plans/`; each names its files, tests, broker tasks and the
decisions the user must make.

| Plan | Requirements it builds |
| --- | --- |
| `trust-boundary.md` | HOSTACT-5, DATA-5, BUILD-3/4/5/8/10, HOST-7/8/11, BROWSER-8, FILES-3 gap, sweep L11 |
| `tool-rules.md` | TOOL-4/6/7/9/10/13, BROWSER-4/5, BROWSER-2 gap |
| `sharing-and-credentials.md` | SHARE-3/4, DATA-8/9, sweep L1, L3 (test only), L5, L7 |
| `embed-and-capacity.md` | AUTH-9, BROWSER-7, ABUSE-1; L10 recorded as accepted for this host |

Small fixes from the review of shipped work, not in a plan: AUTH-11 (sign-in queue), ABUSE-3
(notifications stream slot). The ANON-6 browser-login fix became moot when that route was retired.

Build order across plans: trust-boundary steps 1-3 (close the three paths to root), tool-rules
step 1 (the approval floor), embed-and-capacity step 1, sharing step 1, then the rest.

### 7.2 Decisions

- 2026-11-20: Audit baseline written. Host hardened (sec-host). Agent browser page limits
  shipped (`233a9b6`). Anonymous build status closed and the public Broker card page removed
  (`bd30aa60`, `acc1ef0`). User accepted the shared-chat member risk and the operator allow
  window (section 6). Tool code is compiled in; the open question is classification, not the
  tools' code (TOOL-4).
- 2026-11-20 (night): batches B–F. Shipped: `5b265e6` (AUTH-5/6, ANON-6/7, ABUSE-3, media slots
  per user), `76b0fe6` (Git 443 only), `642e192` (TOOL-12). Host: app container network fence
  (TOOL-15), CPU limits (HOST-10), supply-chain scanner repaired (BUILD-8), two inactive `muse-*`
  sudo files deleted. Deferred with reasons: BROWSER-8 (needs `module:broker`), HOST-8 (`webagent-ops`
  reads the config), L10 origin timeouts (origin is loopback/Tailscale only behind cloudflared),
  L3/L5/L7 (latent or mitigated; Fable). Assumptions to review: login queue allows two of the
  longest delays; 16 live embed challenges per address; 32 live views per user; media share is half
  the slots; Tailscale left reachable from containers; CPU limit 4 per app container.
- 2026-11-21: File Manager outside the checkout restored here after the B–F status update dropped
  it (FILES-1..3). File operations now run as the operator account instead of root (new files
  `ar:ar 600`); grant time is set at approval (default 1 h, maximum 24 h); terminals added with a
  separate grant.
- 2026-11-21 (planning window): four plans written (section 7.1). Review of the shipped fixes
  corrected ANON-6, ABUSE-3, BROWSER-2 and FILES-3 to Partial and added AUTH-11, DATA-9, BUILD-10
  and HOST-11. Decisions taken without the user, to confirm: containers lose access to Tailscale
  addresses (TOOL-15), since SSH Control is not built; SSH Control joins the Administrator group
  before it is built; sweep L3 is treated as mitigated by the command sandbox (a test is added);
  L10 is accepted for this host and becomes a hosted-server requirement. Still open for the user:
  the decision lists at the end of each plan.
- 2026-11-21 (evening): the user answered every plan decision (unified plan sections 8 and 9).
  Trust-boundary step 1 shipped (HOSTACT-5): app approvals of root-equivalent actions and
  windows opened from the page need the host passphrase; root over SSH lists, decides and opens
  windows (`sudo buildctl host ...`); the root-owned profile's `window_openers` chooses who may
  open windows (development `app` and `host`, production `host` only). Windows still cover root
  actions (D1), recorded in section 6.
- 2026-11-21 (night): trust-boundary steps 2 and 3. Containers lost access to the host's own
  addresses and to Tailscale peers (HOST-11, TOOL-15); the plan's DOCKER-USER rule alone did not
  close Tailscale, so a mangle-table rule was added. File Manager terminals lost the docker group
  (FILES-3). The read-only `.git` half of step 2 was deferred to step 5 (BUILD-10 gap accepted).
- 2026-11-24 (stream D5): the API runs with no added capabilities and a read-only checkout, and the
  API and loop mount only the socket folders they use (BUILD-3, BUILD-4); both now In force while the
  worker container is on. The diagnostics database moved out of the checkout. D6 (slimmer images)
  and D7 (worker as a release role) are not started.
- 2026-12-05: AUTH-9 widened by owner decision. Widget credentials may `PUT` a conversation's
  mode and model (Chat options panel); `GET /sessions/{id}/mode` stays refused. Administrator
  sign-ins stay refused, `embed::scope_request` still binds the conversation to the widget's
  agent, and the handlers accept only that agent's modes and connected models. Accepted risk: on
  an agent that offers Auto, a visitor can run its tools without approval.
- 2026-12-07 (owner decision): administrator agents may run the broker's dependency preparation
  (`prepare_dependency_cache`, `dependency_cache_status`) and the two failed-release retries, which
  were local-operator only (BUILD-6 per-action grant, TOOL-3 admin-only tool). Preparation changes
  only broker-held images, never the host or a running container; it needs an owned task but no
  `module:broker` claim (unblocks BROWSER-8), one runs at a time, and a forced refresh from the app
  is refused while the bases are under a day old. No approval prompt for administrators: the
  release that consumes new bases still runs the full suite (BUILD-8 is not yet a gate). Checkout
  Git, capacity and sidekick actions stay operator-only (BUILD-10, HOST-7). Host history: `/etc`
  is tracked by etckeeper (installed the same day, see `docs/host-administrator.md` section 5); the
  root LVM volume group has no free space for snapshots, and `packages_upgrade` keeps its saved
  package list as the only undo for package versions.
- 2026-12-15 (docs audit, checked against code): AUTH-9 In force (administrator widget
  sign-ins refused by `embed::administrators_refused`; the Auto risk stays accepted). ANON-6's
  browser-login gap closed with that route's retirement. BUILD-8 scans `web/vendor`. ABUSE-3
  stays Partial: the notifications stream still takes no `stream_slot`.
- 2026-12-21: GitHub PR 7 ported (broker task `security-pr7-app`). An element card's request counts
  as clicked only when focus moved into its frame in the last 5 seconds (one click, one
  request; `artifact-element.js` `clickGate`), and turning a UI preview on or off also needs the
  user's press of Confirm in a strip the app draws below the frame (since #459: opening one needs
  the Open button there, and closing its tab ends it). Uploaded content goes out with
  `served_media` (`files/src/uploads.rs`): HTML, script, style and XML text is sent as plain
  text (UI-3). The CSRF token is compared in constant time (AUTH-3). Passkeys belong to the host
  of the configured public origin (`V3_PUBLIC_ORIGIN`), falling back to the request host only
  when none is set. Revoking a sign-in record that names no owner no longer matches the
  administrator. Both egress tables refuse NAT64 (`64:ff9b::/96`) addresses. Secure deployments
  (`V3_SECURE_COOKIE` not `false`) send `Strict-Transport-Security: max-age=31536000`. One
  account may file at most 20 new agent access requests per hour
  (`request_limits.rs` `access_request`).
- 2026-12-24: AUTH-9 widened by owner decision (2026-12-23). Session and message actions a widget
  credential was refused outright now follow the agent's controls for the person's member level,
  guests included, as in the app (`docs/web-chat-config.md`, "Controls per member level").
  `website_actions: false` in `config/web/chat-controls.json` refuses them all again. The same
  controls bind the app's own routes, and costs, model names and context figures are left out of
  what a person without those controls is sent. Reviewed independently before release.


Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
