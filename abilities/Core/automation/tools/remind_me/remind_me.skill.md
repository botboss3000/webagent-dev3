# remind_me

Delivers to the originating conversation.

Give the time one of two ways, never both:

- `at_local`: the person's own clock time as `YYYY-MM-DDTHH:MM` (for "tomorrow at 9", take today's date from the per-step
  "Now:" line). `timezone` is optional: without it the person's saved zone is used. If none is saved the call is refused
  with `timezone_required_none_saved`: ask the person for their zone. A time skipped by a clock change moves to the
  first minute after it; a past time is refused (`at_local_in_the_past`).
- `delay_ms`: milliseconds from now, for "in an hour".
