import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
const source=await fs.readFile(new URL('./catalog.js',import.meta.url),'utf8');
const {loadAgentPages,agentPageAllowed,landingPage}=await import('data:text/javascript;base64,'+Buffer.from(source.replaceAll('import.meta.url',JSON.stringify(new URL('./catalog.js',import.meta.url).href))).toString('base64'));
const catalog=JSON.parse(await fs.readFile(new URL('./catalog.json',import.meta.url),'utf8'));
async function load(value){globalThis.fetch=async()=>({ok:true,json:async()=>value});return loadAgentPages();}
test('typed catalog separates configuration from common pages',async()=>{
 const pages=await load(catalog);
 assert.deepEqual(pages.filter(p=>p.type==='agent_configuration').map(p=>p.id),['dashboard','chat-designer','agent-models','abilities','connections','embedding','members','artifacts','browser','permissions-actions']);
 // Everyone with the agent sees its Dashboard (what it shows depends on who looks); these are the managers'.
 assert.equal(pages.find(p=>p.id==='dashboard').operator,undefined);
 for(const id of ['chat-designer','agent-models','abilities','connections','embedding','members'])assert.equal(pages.find(p=>p.id===id).operator,true,id);
 assert.equal(pages.some(p=>p.type==='directory'),false,'the Config directory page is gone');
 assert.equal(pages.find(p=>p.type==='sessions').id,'sessions');
 assert.equal(pages.find(p=>p.type==='create').panelId,'create-agent-page');
});
test('operator pages show only to managers; the Dashboard is the landing page',async()=>{
 const pages=await load(catalog);
 const members=pages.find(p=>p.id==='members'),artifacts=pages.find(p=>p.id==='artifacts');
 assert.equal(agentPageAllowed(members,{canManage:true}),true);
 assert.equal(agentPageAllowed(members,{canManage:false}),false);
 assert.equal(agentPageAllowed(members,undefined),false);
 assert.equal(agentPageAllowed(artifacts,{canManage:false}),true);
 const browser=pages.find(p=>p.id==='browser');
 assert.equal(agentPageAllowed(browser,{canManage:true}),false,'Browser Control off');
 assert.equal(agentPageAllowed(browser,{canManage:false,browserControl:true}),true);
 assert.equal(landingPage(pages).id,'dashboard');
 assert.equal(landingPage(pages.filter(p=>p.id!=='dashboard')).id,'chat-designer');
});
test('a restarting app is asked again, a refusal is not',async()=>{
 const answers=[null,{ok:false,status:502},{ok:true,json:async()=>catalog}];let waits=0;
 globalThis.fetch=async()=>{const next=answers.shift();if(!next)throw Error('offline');return next;};
 assert.ok((await loadAgentPages({onWait:()=>waits++})).length);assert.equal(waits,2);
 let asked=0;globalThis.fetch=async()=>{asked++;return {ok:false,status:404};};
 await assert.rejects(loadAgentPages(),/unavailable/);assert.equal(asked,1);
});
test('invalid catalog types, versions, duplicates and scope fail closed',async()=>{
 for(const change of [
 c=>c.version=1,
 c=>c.pages[1].type='unknown',
 c=>c.pages[1].type='directory',
 c=>c.pages.push({...c.pages[1]}),
 c=>c.pages=c.pages.filter(p=>p.id!=='sessions'),
 c=>c.pages=c.pages.filter(p=>p.id!=='create'),
 c=>c.pages[1].panelId=''
 ]){const c=structuredClone(catalog);change(c);await assert.rejects(load(c), /catalog|scope/);}
});
