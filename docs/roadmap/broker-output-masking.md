---
status: done
summary: Broker output masking (done 2026-12-22, broker task broker-output-masking) - passwords inside URLs and private-key blocks are masked in build output and board notes
---

# Broker output masking (done 2026-12-22)

Parked 2026-12-20; shipped 2026-12-22 by broker task `broker-output-masking`. Build output was
cleaned by `scrub` and `CommandOutput.clean` in `build-service/host.py`, which masked known secret
values, text after `authorization`, `bearer` and `cookie`, and `password`, `secret`, `token` and
`api_key` followed by `=` or `:`, but not a password inside a URL or a private-key block.

Now `mask_credentials` in `build-service/board_host.py` masks both shapes: the password of
`scheme://user:password@host`, and a private-key block from header to footer, also one cut at
either end by an excerpt. `host.scrub` calls it (so every job log, excerpt and notice that goes
through the scrub), `CommandOutput` withholds a streamed key block line by line, and the board
service applies it to every note it stores. Details: `build-service/README.md`, build output
redaction.

Also masked: a token used alone as an http(s) URL's user (`https://TOKEN@host`).

A password with an unencoded `/` is masked when the part before its first `/` is not all
digits (so it is no port).

Not covered: a URL password that starts with digits followed directly by `/`
(`user:123/x@host`): it cannot be told from a port, `host:8081/path@x`; and a key body alone with neither header nor footer (for example an excerpt cut inside
the block on both sides) cannot be told apart from other base64 text.
