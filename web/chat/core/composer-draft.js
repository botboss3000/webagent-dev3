// Composer drafts are browser-local, one per session, keyed by session ID.
// shortcut: drafts never expire and survive logout; add expiry or logout clearing if storage or shared devices matter.
const key=id=>'v3.chat.draft.'+id;
/** Reads a session's saved draft; missing or blocked storage reads as empty. */
export function readDraft(id,storage=globalThis.localStorage){try{return storage.getItem(key(id))||'';}catch{return '';}}
/** Saves a session's draft, removing it when blank; blocked storage is ignored. */
export function saveDraft(id,text,storage=globalThis.localStorage){try{if(text.trim())storage.setItem(key(id),text);else storage.removeItem(key(id));}catch{}}
