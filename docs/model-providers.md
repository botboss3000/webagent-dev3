---
status: living
covers: crates/modules/models/src/provider.rs, crates/modules/models/src/providers.rs, crates/modules/models/src/facts.rs, crates/modules/models/src/transport/wire.rs, crates/modules/models/src/transport/deepseek.rs, config/models/providers/*.json
summary: Adding a model provider with one settings file, its fields, and which address a saved key belongs to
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
  "validated": true,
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
| `validated` | `false`: listed, but not offered for new models. |
| `models` | One row per model that needs a value of its own. Its name and effort levels win over the live ones. Its limits (`context`, `max_output`, `max_input`) only fill gaps, unless the row has `"corrects_limits": true`: then they replace wrong live ones. See "Model facts" in [model-assignment.md](model-assignment.md). |
| `efforts`, `default_effort` | The effort levels for models no source gives any, and the level used when none is chosen. Without a known default none is sent, and the provider decides. |

Every call in the Claude format asks for adaptive thinking and marks what the provider may cache, so a
provider or model that refuses either can't be used with `"api_style": "anthropic"` yet. While billing
charges, the Model Catalog can sell only models whose provider reports the input of a stopped reply
(`counts_stopped_input` in `provider.rs`); of the providers described by a file that is only the
Claude API.

The listing may be `{"data": […]}` or a bare list. A file for a provider with its own code may not set
the format fields. Making pictures works only with the providers in
`crates/modules/models/src/transport/images.rs`, at fixed addresses.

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
