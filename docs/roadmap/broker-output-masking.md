---
status: roadmap
summary: Broker output masking gap (parked 2026-12-20) - passwords inside URLs and private-key blocks are not masked in build output
---

# Broker output masking gap (parked 2026-12-20)

Build output is cleaned by `scrub` and `CommandOutput.clean` in `build-service/host.py`. Read
there, they mask: the values of known secrets and secret-named container variables; text after
`authorization`, `bearer` and `cookie`; `password`, `secret`, `token` and `api_key` followed by
`=` or `:`; and a line that ends in one of those words together with the next line. They do not
mask a password inside a URL (`scheme://user:password@host`) or the body of a private key block
(`-----BEGIN ... PRIVATE KEY-----`), so either would reach a job log if a command printed it.

- **Add a URL-credential pattern and a private-key block rule (header to footer, as a
  continuation like the existing one).**
  - Benefit: two common credential shapes can no longer reach a job log, receipt or board
    notice.
  - Risk that stopped it: it is broker code (`module:broker`, one writer at a time, and a
    broker install); the patterns must not mask ordinary URLs and log text, and the test
    fixtures need credential-safe forms (see the project's fixture rules).
