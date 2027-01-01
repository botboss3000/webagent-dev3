---
status: living
summary: Pictures the agent takes of its tab in the browser inside the app - when none is taken, what is covered, size and limits.
covers: web/pages/agent/browser/screenshot.js, crates/modules/browser/src/picture.rs
---

# Pictures of the browser inside the app

The browser itself: [browser-page.md](browser-page.md).

With `browser_read` `screenshot` the agent takes a picture of what its tab shows, also when the tab is not on screen. The agent sees it, and the person
gets it in the chat as a file of the reply (`attach_taken_picture` in `crates/modules/browser/host/browser.rs`), kept and counted like the agent's other files.

- None is taken while a password, code or card field on the page, or in a frame that would show, is filled in, also a hidden one, or after the person typed there because of Your turn. The agent may read the page instead.
- Frames from websites the agent may not use are grey, with the whole frame around them. When one moves or cannot be found for certain, or the page cannot be checked, there is no picture.
- The website, who has control and both rules above are checked right before and right after the picture is made.
- It is at most 1280 pixels wide and made smaller until it fits a result. The server keeps it only when the bytes are the PNG or JPEG they are said to be, with sides of at most 4096 pixels (`picture.rs`).

Three limits to know:

- In a chat with several people, everybody in it sees the picture.
- After a page turns a password field into readable text ("show password"), there are no more pictures until another page opens, even when the field was empty. This isn't noticed when the page copies the password to another place, or changes the field's type in a rare way (such as `setAttributeNS`) after replacing the whole document or inside a part that came with the page's own HTML (`shadowrootmode`).
- A secret field is known by its type, name and label, as for a read. One that says what it is only in another way or language can be in a picture.
