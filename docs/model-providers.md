---
status: living
covers: crates/modules/models/src/provider.rs, crates/modules/models/src/providers.rs, crates/modules/models/src/custom.rs, crates/modules/models/**/provider_test*.rs, crates/modules/models/src/facts.rs, crates/modules/models/src/transport/wire.rs, crates/modules/models/src/transport/deepseek.rs, config/models/providers/*.json, web/components/models/provider-*.js
summary: Adding a model provider with one settings file, its fields, a person's own Custom provider, testing, the "Not tested" mark, and which address a saved key belongs to
---

# Model providers

A provider that takes an API key and speaks the OpenAI chat or the Claude Messages format is described
by one live file, `config/models/providers/<id>.json`. Adding one needs no code, build or restart: the
file is read again for each call and page. Which model serves which call is in
[model-assignment.md](model-assignment.md).

Providers with code of their own keep it, and their files hold only names, models and limits: the
ChatGPT subscription, the linked-computer bridges, `typesafe` and `local` (decision models) and
`loadtest` (capacity tests). `ProviderId` in `crates/modules/models/src/provider.rs` lists them; every
other id is `ProviderId::Configured`.

## The file

```json
{
  "provider": "example",
  "name": "Example",
  "base_url": "https://api.example.com/v1",
  "api_style": "openai",
  "models_dev": "example",
  "effort_style": "reasoning_effort",
  "models": []
}
```

| Field | Meaning |
| --- | --- |
| `provider` | The id, equal to the file name: a lowercase letter, then letters, digits and `_`, at most 32. Saved models name it, so it never changes. Names ending in `_bridge`, and `custom`, `my_models` and `webagent_catalog`, are taken. |
| `base_url` | Public HTTPS address without a trailing slash. Calls go to `/chat/completions` or `/messages` under it, the model listing to `/models`. |
| `private_network` | `true` also allows an address on the private network, and plain HTTP. Only a file can allow that. |
| `api_style` | `openai` or `anthropic` (required). |
| `models_dev` | The provider's name in models.dev, for limits and effort levels its listing does not give. |
| `effort_style` | How an effort level is sent. Without it none is offered. `reasoning_effort`: that field. `reasoning`: `{"effort": …}` in `reasoning` (OpenRouter). `thinking_off`: as `reasoning_effort`, but "none" switches `thinking` off (DeepSeek). `output_config`: the Claude format's field, and the only one for it. |
| `max_completion_tokens` | `true` sends the reply limit under that name instead of `max_tokens` (OpenAI). |
| `reasoning_replay` | `true` sends the model's own `reasoning_content` back with the history (DeepSeek). |
| `listing_prefix` | Text the listing puts before each model id and calls leave out (Gemini's `models/`). |
| `adaptive_thinking` | `false`, in the Claude format only: calls don't ask for adaptive thinking (MiniMax). |
| `listed` | `false`: not offered for new models. Models already saved keep working. |
| `models` | One row per model that needs a value of its own. Its name and effort levels win over the live ones. Its limits (`context`, `max_output`, `max_input`) only fill gaps, unless the row has `"corrects_limits": true`: then they replace wrong live ones. See "Model facts" in [model-assignment.md](model-assignment.md). |
| `efforts`, `default_effort` | The effort levels for models no source gives any, and the level used when none is chosen. Without a known default none is sent, and the provider decides. |

Every call in the Claude format marks what the provider may cache, so a provider that refuses that can't
be used with `"api_style": "anthropic"` yet. While billing
charges, the Model Catalog can sell only models whose provider reports the input of a stopped reply
(`counts_stopped_input` in `provider.rs`); of the providers described by a file that is only the
Claude API.

The listing may be `{"data": […]}` or a bare list. A provider that answers 404 has no listing: its file's
own `models` are offered, and any other name can be typed. A file for a provider with its own code may not set
the format fields. Making pictures works only with the providers in
`crates/modules/models/src/transport/images.rs`, at fixed addresses.

## A provider of one's own (Custom)

Everyone whose plan allows own keys can choose **Custom** as the provider on Account > My models and on their
agents' Models page, and enter a base URL, an API style (OpenAI or Claude) and a key. Nothing is added for
anyone else: it has no settings file and appears in no list of providers. The Model Catalog doesn't offer it.

- **Where it is kept.** The connection is saved with the provider `custom`. Its address and format are sealed
  in the same document as the key (`crates/modules/models/src/custom.rs`), in the person's own model database.
  Each call and model listing reads them from there, so a key can't go to another address. A new key alone keeps the address;
  another address needs a key entered for it. Only the person sees the address, on both pages (`custom` in
  `GET /models/me/models` and `GET /models/catalog`). Like every own model, the people who chat with an
  agent that uses it get its answers, and the owner pays.
- **Which addresses.** Public HTTPS with a host name; an address written as numbers is refused. The name is
  looked up for every new connection, and only public IPv4 addresses are connected to, without proxy or
  redirect (`public_only` in `crates/web-egress`). A name that leads elsewhere fails as "This provider's address
  does not lead to a public server". Only a settings file can name an address on the private network.
- **What is sent.** No effort level and no adaptive thinking; the reply limit is the app's own, sent as
  `max_tokens`. The model's limits are unknown, so the context limit is assumed (200,000 tokens) until the
  model's row sets a ceiling. The model's name can always be typed. It makes no pictures and
  can't be the decision model.
- **Testing.** The same Test button. Its mark is the person's own (`custom_providers_passed` in their
  model database), for that address and format. Administrators never hear of a failed test or call.

## Testing a provider

**Test** in the add-model form of every Models page makes real calls with the key typed there
(`POST /api/v3/models/providers/test`, `provider_test.rs`): it lists the models, asks the chosen model for a
short streamed reply, then for one tool call. It is optional and never blocks saving. It is open to
administrators and to everyone whose plan allows own keys, one running test per person. The key is not kept.
A missing list, or a key that may not read it, doesn't fail the test, because the model's name can be typed. A key
the provider refuses outright ends it.

A provider with a settings file is marked **Not tested** until someone's test passes; it can be used all the same. Nobody sets
the mark: the server records the first pass (address, format, model and time, not who) in
`state/provider-tests/<provider>.json`, and it is gone for everyone. A failed test never brings it back. A
changed `base_url` or `api_style` does, because the record is of another address or format. The six
providers used before tests were recorded count as tested at their address of then (`TESTED_EARLIER`).

**What administrators hear.** A failure the provider or its file causes opens one issue per provider and
cause, with the failed step, the error, the model, the address, how many people met it and the likely fix
([system failures](issue-reporting/system-failures.md)). The `provider_test_failed` alert goes out when that
issue opens or comes back, at most once a day per provider and cause. The same person meeting the same cause
again adds nothing until the file is edited or a test passes. How many people it takes
(`Cause::worth_reporting`):

| Cause | Never passed | Passed before |
| --- | --- | --- |
| Wrong address, unexpected answer format, request refused | 1 | 2 |
| Key refused, no connection, tool call refused: usually the tester's | 2 | never |

Never reported: a used-up balance, a rate limit, an outage (an error of the provider's own, or no answer after
its list loaded), a reply past the test's token limit, a model the provider doesn't have or that takes no chat
calls, and a model that answers without using the tool. A later passed test resolves the provider's issues. To
take a provider that can't be repaired out of the choices, set `"listed": false`; deleting its file also stops
its saved models.

## When a file is wrong or gone

`providers::load_all` returns a row with an `error` for a file it can't use, so the other providers stay
usable. A running app keeps the last good version of an edited file. A provider whose file is gone or
unusable fails its calls as "model unavailable" without sending anything, and the model's backups take over
([recovery-policy.md](recovery-policy.md)); its saved models stay readable. No new model or key can be saved
for a provider without a usable file.

## Keys stay with the address they were entered for

Every saved key records the scheme, host and port of its provider's address at that moment (`host` in the
sealed credential document; `keyed` and `key_host` in `transport/wire.rs`). Each call, picture, model
listing and decision request compares it with today's address (`bound_key`). A Model Catalog key leaves `host` out
where `EARLIER` already means the same address, and shows as not configured when the addresses differ. A
catalog key waiting for Publish is dropped when its entry moves to another provider. When they differ, nothing is
sent and the key has to be entered again: a chat's operators, the model listing and a loaded saved key say so. So changing `base_url` to another host stops every key
of that provider until it is entered again, while a changed path does not. Keys saved before the record
existed belong to the addresses listed in `EARLIER` there. Redirects are never followed.
