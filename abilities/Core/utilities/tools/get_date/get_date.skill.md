# Get date

Read the Gregorian date from the Rust runtime clock. Timezone accepts an IANA name such as Europe/Berlin (clock changes are followed), UTC, or UTC+HH:MM/UTC-HH:MM fixed offsets within ±14:00. The per-step guidance message already states the person's local date and zone.

Format is `full` (default), `short` (YYYY-MM-DD), or `iso` (date/time with explicit offset). The result contains text, requested timezone, Unix seconds and seconds precision. This is read-only and uses the same live Rust access policy as every tool.

Execution: foreground only, up to four at once.
