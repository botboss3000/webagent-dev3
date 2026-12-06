import test from 'node:test';
import assert from 'node:assert/strict';
import { readDraft, saveDraft } from './composer-draft.js';
const memory=()=>{const map=new Map();return {getItem:k=>map.has(k)?map.get(k):null,setItem:(k,v)=>map.set(k,v),removeItem:k=>map.delete(k),map};};
test('drafts are kept per session under their own key',()=>{
 const s=memory();saveDraft('a','hello',s);saveDraft('b','other',s);
 assert.equal(readDraft('a',s),'hello');assert.equal(readDraft('b',s),'other');assert.equal(readDraft('c',s),'');
 assert.equal(s.map.get('v3.chat.draft.a'),'hello');
});
test('a later edit replaces the saved draft and keeps its exact text',()=>{
 const s=memory();saveDraft('a','first',s);saveDraft('a','  line one\nline two ',s);
 assert.equal(readDraft('a',s),'  line one\nline two ');
});
test('a blank draft removes the saved one, as after a send',()=>{
 const s=memory();saveDraft('a','hello',s);saveDraft('a','  \n',s);
 assert.equal(s.map.has('v3.chat.draft.a'),false);assert.equal(readDraft('a',s),'');
 saveDraft('a','',s);assert.equal(s.map.size,0);
});
test('drafts persist across reads, as across a reload',()=>{
 const s=memory();saveDraft('a','kept',s);
 assert.equal(readDraft('a',s),'kept');assert.equal(readDraft('a',s),'kept');
});
test('blocked storage reads empty and ignores writes',()=>{
 const s={getItem(){throw Error('blocked');},setItem(){throw Error('blocked');},removeItem(){throw Error('blocked');}};
 assert.equal(readDraft('a',s),'');saveDraft('a','x',s);saveDraft('a','',s);
});
