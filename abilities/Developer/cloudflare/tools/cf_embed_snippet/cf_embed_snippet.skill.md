# cf_embed_snippet

Edits files **in this conversation's sandbox only**. `placement` is `body_end` (default),
`head_end` or `marker:<id>`; `pages` is a glob (default `**/*.html`). It is idempotent and
returns changed, unchanged and skipped files plus a unified diff. Show the snippet's origin
and domains before deploying it.
