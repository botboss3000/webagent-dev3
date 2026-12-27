---
status: current
summary: Attached PDF, Word, Excel and OpenDocument files are read once at upload by an isolated child process; the text becomes the attachment's text, a failure gives one plain line and never blocks the upload.
covers: crates/modules/extract/src/lib.rs, crates/modules/extract/src/child.rs, crates/modules/extract/src/isolated.rs, crates/modules/files/src/uploads.rs, crates/modules/files/src/attachments.rs, crates/modules/files/host/api/uploads.rs, abilities/Core/base/tools/read_attachment/read_attachment.rs, web/chat/controls/composer-media.js, src/main.rs
---

# Reading attached documents

## What is read

| Upload | Text |
| --- | --- |
| PDF | `[page N]` before each page's text |
| Word (.docx), OpenDocument text (.odt) | paragraphs; headings start with `# ` |
| Excel (.xlsx, .xls), OpenDocument sheet (.ods) | `[sheet Name]`, then one tab-separated line per row |

The text is stored once as the attachment record's `text` (with `extracted_by: "document_reader"`), so the
message excerpt (first 16,384 characters), `read_attachment` paging and the untrusted-material framing work
as for text files. In a chat whose incoming messages are reviewed, paging can end at the excerpt
([manager.md](manager.md#pictures-and-long-files)). The original file is kept and stays downloadable. Scans need a later step (no text
recognition here).

When no text comes out, the record keeps `extraction`: `no_text` (a scan or only pictures), `encrypted`,
`too_large` (a limit was hit), `busy` (see Load) or `damaged` (anything else, crashes included). The agent sees one fixed line
for that code (`uploads::extraction_line`, used by the message excerpt and by `read_attachment`, which reads
the record through `uploads::sent_view` with `extracted_by` and `extraction`); the upload itself always succeeds.

## Isolation

The upload handler checks the session, a retry of the same upload and storage, then reads the file with
no app gate held, so a slow document never holds up other requests. It then takes the gate and repeats
every check (session, retry, storage, both quotas) before it saves. It starts `webagent-v3 --extract KIND` (`extract::isolated`) with:

- an empty environment, working folder `/`, and only descriptors 0, 1 and 2 (`close_range(3, ...)` before exec);
- limits set before the program runs: 20 s CPU, 512 MiB address space, no file writing, no core file, 8 descriptors;
- a 30 s wall clock, then kill;
- at most 2 MiB + 1 byte of output read back (more: killed, `too_large`); stderr drained to 4 KiB and never shown.

`main` handles `--extract` before anything else (no settings, keys or database). The child (`extract::child`)
then sets no-new-privileges and a seccomp allowlist (memory, read, write, close, signals, futex, time,
getrandom, exit) before reading its first byte: open, socket, clone, fork and execve kill it. The result is
taken from the exit code alone (10 damaged, 11 encrypted, 12 no text, 13 too large); the child's own words
are never used.

## Limits inside the reader

- Office and OpenDocument files: at most 2,000 zip entries and 100 MiB unpacked, counted while inflating
  (headers are not trusted). The package must say what it is (`[Content_Types].xml` for Word and Excel, the
  `mimetype` entry for OpenDocument), otherwise `damaged`. A .docx or .xlsx that is an OLE container
  (how Office stores a password-protected file) is `encrypted`; an .xls is OLE by design and is read.
- XML: DTDs and custom entities are never expanded; only the five predefined entities and character references.
- PDF: every FlateDecode stream (the filter as one name or in an array), except pictures, is inflated once with a 32 MiB per-stream and 100 MiB total cap before text is
  read; at most 1,000 pages. Text drawn with the `'` and `"` operators is read like `Tj` text, one line each. The memory limit is the backstop for anything else.
- Spreadsheets: at most 200,000 cells.
- Output: 2 MiB, cut with `[truncated]`.

Libraries: lopdf, zip, quick-xml, calamine (pure Rust), only in `crates/modules/extract`. That crate is linked
into the `webagent-v3` binary itself (no separate program, so no image change); the parsers only ever run in the
`--extract` child, never in the API, loop or worker processes.

## Load

At most 2 readers run at once per process (`isolated::AT_ONCE`, a constant; each may use 512 MiB), and one
per uploader account: a person's next document waits for their previous one (holding no place while it
waits), so several files attached together are read one after another. Two accounts together can still
fill both places. Signed-out widget visitors each get their own guest account
(`guest` in `src/api/embed.rs`), so they count separately. A further upload waits up to 20 s for a free reader and its own turn, then is stored with `extraction: busy`, and the agent's line asks the
person to attach it again.

## Tests

`crates/modules/extract/tests/child.rs` runs its own test binary as the reader under the real filter and
limits: one .docx, .odt, .xlsx and .pdf are read correctly, and a file open inside the confined child kills it.

## Where the code is

- `crates/modules/extract/src/lib.rs`: `extract`, `Kind`, `Failure` and the limits inside the reader
- `crates/modules/extract/src/isolated.rs`: `run`, `run_program`, `place`, `AT_ONCE`, `QUEUE_WAIT`
- `crates/modules/extract/src/child.rs`: `run`, `confine`
- `src/main.rs`: the `--extract` start
- `crates/modules/files/host/api/uploads.rs`: `upload`, `upload_with`, `upload_checks`
- `crates/modules/files/src/uploads.rs`: `extract_kind`, `extraction_line`, `sent_view`
- `crates/modules/files/src/attachments.rs`: `claim_upload` and `EXCERPT_CHARS`, the message excerpt
- `abilities/Core/base/tools/read_attachment/read_attachment.rs`: paging the text
- `web/chat/controls/composer-media.js`: `inferMedia`, `allowedFile`
