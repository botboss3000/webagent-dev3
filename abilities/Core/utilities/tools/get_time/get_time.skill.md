# Get time

Read the current time from the Rust runtime clock. Use an IANA time zone name such as `{"timezone":"Europe/Berlin"}` (clock changes are followed), `{"timezone":"UTC"}` or a fixed offset such as `{"timezone":"UTC+05:30"}`. UTC is the default. Offsets are limited to -14:00 through +14:00. The per-step guidance message already states the person's local time and zone; use that zone when they ask about their own time.

The result contains text in 24-hour HH:MM:SS form, the requested timezone, and Unix seconds. This is a read-only native operation; live account, agent, tier and session policy still authorize every call.

Execution: foreground only, up to four at once.
