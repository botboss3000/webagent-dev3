import test from 'node:test';
import assert from 'node:assert/strict';
import { allowedFile, describesUploads, inferMedia } from './composer-media.js';
test('uploads are described unless the selected model reads images itself',()=>{
 const models=[{entry_id:null,vision:false},{entry_id:'claude',vision:true},{entry_id:'text'}];
 assert.equal(describesUploads({model:{entry_id:'claude'},models}),false);
 assert.equal(describesUploads({model:{entry_id:'text'},models}),true);
 assert.equal(describesUploads({model:{entry_id:null},models}),true);
 assert.equal(describesUploads({model:{},models:[{entry_id:null,vision:true}]}),false);
 assert.equal(describesUploads({model:{entry_id:'gone'},models}),true);
 assert.equal(describesUploads(null),true);
});
test('office documents are recognised by name and allowed',()=>{
 for(const[name,type]of[['a.pdf','application/pdf'],['a.DOCX','application/vnd.openxmlformats-officedocument.wordprocessingml.document'],['a.odt','application/vnd.oasis.opendocument.text'],['a.xlsx','application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'],['a.xls','application/vnd.ms-excel'],['a.ods','application/vnd.oasis.opendocument.spreadsheet']]){
  assert.equal(inferMedia({name,type:''}),type,name);
  assert.equal(allowedFile({name,type:''}),true,name);
 }
 assert.equal(allowedFile({name:'a.exe',type:''}),false);
});
