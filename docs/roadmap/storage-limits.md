---
status: done
summary: Storage limits (built; spec docs/storage-limits.md) - review-and-trim process with user-approved deletions near a limit
---

# Storage limits (2026-11-09)

**Review 2026-12-20 (session "Roadmapper").** Built on 2026-11-19 and 12-18 (commits `7f426c46`, `4a7e3290`): notices at 80 %, 90 % and full, a cleanup panel with a preview and owner-approved deletion, optional auto-cleanup. Gaps found by the review, each with a ready package (`work/roadmap-prs/storage-count-live-pages/` in the control project, `storage-cleanup-preview-bound/`, `storage-usage-breakdown/`): deleting chats did not lower the counted size (fixed by broker task `storage-count-live-pages`: usage now counts live database pages, see `docs/storage-limits.md`); a delete could touch sessions the preview did not list (fixed by broker task `storage-cleanup-preview-bound`: the run must match the preview's plan token); some counted data is shown nowhere.

Near a storage limit: a review-and-trim process across everything the user owns,
with user-approved deletions. Its own session.
