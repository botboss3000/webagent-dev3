// Composer drafts are browser-local, one per session, keyed by session ID.
// shortcut: drafts never expire and survive logout in the app; a website that signs somebody out removes them (forgetDrafts),
// and so does the app when somebody else signs in on an open page (shell/sign-in-again.js).
const PREFIX='v3.chat.draft.';
const key=id=>PREFIX+id;
/** Reads a session's saved draft; missing or blocked storage reads as empty. */
export function readDraft(id,storage=globalThis.localStorage){try{return storage.getItem(key(id))||'';}catch{return '';}}
/** Saves a session's draft, removing it when blank; blocked storage is ignored. */
export function saveDraft(id,text,storage=globalThis.localStorage){try{if(text.trim())storage.setItem(key(id),text);else storage.removeItem(key(id));}catch{}}
/** Removes every saved draft of this browser. */
export function forgetDrafts(storage=globalThis.localStorage){try{for(const name of Object.keys(storage))if(name.startsWith(PREFIX))storage.removeItem(name);}catch{}}
