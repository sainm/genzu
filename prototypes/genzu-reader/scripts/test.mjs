import fs from 'node:fs';
import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import worker from '../dist/server/index.js';
const sql=new DatabaseSync(':memory:');sql.exec(fs.readFileSync('drizzle/0000_genzu_sample_jobs.sql','utf8'));
const DB={prepare(source){return {bind(...args){return {first:async()=>sql.prepare(source).get(...args),run:async()=>({meta:sql.prepare(source).run(...args)})}}}},batch:async ops=>Promise.all(ops.map(o=>o.run()))};
const env={DB}, origin='https://genzu.example.test';
async function post(path,payload,from=origin){return worker.fetch(new Request(origin+path,{method:'POST',headers:{'content-type':'application/json',...(from?{origin:from}:{})},body:JSON.stringify(payload)}),env);}
async function rpc(method,params){return (await post('/mcp',{jsonrpc:'2.0',id:1,method,params},null)).json();}
async function call(name,a){const x=(await rpc('tools/call',{name,arguments:a})).result;return {...JSON.parse(x.content[0].text),isError:x.isError}}
assert.equal((await rpc('tools/list')).result.tools.length,3);
assert.equal((await rpc('initialize',{protocolVersion:'2025-06-18'})).result.protocolVersion,'2025-06-18');
assert.equal((await post('/api/genzu/status',{},'https://other.invalid')).status,403);
for(const client of ['copilot','claude','codex']){
 const r=await post('/api/genzu/job',{client,chapter:'UC-04',mode:'book'});assert.equal(r.status,201);
 const j=await r.json(),k={job_id:j.job_id,ticket:j.ticket};assert.equal(j.phase,'waiting');
 assert.equal((await call('genzu_get_job',{...k,ticket:'0'.repeat(48)})).code,'JOB_NOT_FOUND_OR_EXPIRED');
 const task=await call('genzu_get_job',k);assert.equal(task.client,client);assert.equal(task.phase,'reading');
 const ev=await call('genzu_read_evidence',{...k,evidence_id:'policy'});assert.match(ev.original,/ReleasePolicy.java#L37-L41/);
 assert.equal((await call('genzu_read_evidence',{...k,evidence_id:'draft'})).code,'EVIDENCE_OUTSIDE_SCOPE');
 const draft={...k,snapshot:task.snapshot,business:'指摘が未解消なら公開できません。',technical:'ReleasePolicy が判定する。',evidence_ids:['policy']};
 assert.equal((await call('genzu_submit_draft',{...draft,snapshot:'wrong'})).code,'INVALID_DRAFT_OR_SCOPE');
 assert.equal((await call('genzu_submit_draft',draft)).status,'unreviewed');
 assert.equal((await call('genzu_submit_draft',draft)).code,'JOB_NOT_CLAIMED_OR_ALREADY_RETURNED');
 const status=await (await post('/api/genzu/status',k)).json();assert.equal(status.phase,'returned');assert.equal(status.draft.business,draft.business);assert.ok(!Object.hasOwn(status,'ticket'));
}
console.log('MCP + Web loop for all three client labels passed (SQLite-backed worker test).');
