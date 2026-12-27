# Cancel a background call

Cancel a caller-owned background call in this session with `{"call_id":"<call ID>"}`, using the `call_id` from the call's running result: a background read, or a call that kept running in the background after the user sent a message. Use it when the user asks to stop that work. Rust binds the session; calls from other sessions are unavailable.

Cancellation stops the runtime waiting for the call; it does not undo effects, and a cut-off write may already have taken effect. An already finished call keeps its status. The response holds only `call_id` and `status`; a call_id this session does not have returns `not_found`. A broker build is cancelled with `build_release` `action: "cancel"`, not with this tool.

Not available to a person who joined the chat and sees only the part from joining.
