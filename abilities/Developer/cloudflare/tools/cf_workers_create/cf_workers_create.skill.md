# cf_workers_create

Creates a new script from a sandbox folder holding `worker.json`, or from a template
(`hello`, `json-api`, `static-redirect`, `kv-cache`), which writes starter files into
`folder` first (default `workers/<name>`). It refuses a name that already exists: deploy to
that script instead.

`worker.json` shape:

```json
{"main": "index.js", "compatibility_date": "2025-01-01",
 "compatibility_flags": ["nodejs_compat"],
 "bindings": [{"type": "kv_namespace", "name": "CACHE", "namespace_id": "…"},
              {"type": "secret_text", "name": "API_KEY"}]}
```

Bindings must name their resource (`namespace_id`, `bucket_name`, `id` for D1, `text` for a
plain value, `service`, `queue_name`, `class_name`). Secret bindings carry only `name`: set
the value with `cf_secret_set`, never in the file.
