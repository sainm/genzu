const CLIENTS=new Set(['copilot','claude','codex']);
const REV='d38a623de7ee6dfa9e052cd9c8de5a34613c77fd';
const asJSON=(obj,status=200)=>Response.json(obj,{status,headers:{'Cache-Control':'no-store','X-Content-Type-Options':'nosniff'}});
const code=(id,result)=>({jsonrpc:'2.0',id,result});
const rpcError=(id,num,message)=>({jsonrpc:'2.0',id,error:{code:num,message}});
const content=(data,isError=false)=>({content:[{type:'text',text:JSON.stringify(data,null,2)}],isError});
const publicStatus=j=>({job_id:j.id,chapter:j.chapter,client:j.client,mode:j.mode,phase:j.phase,snapshot:REV,expires_at:new Date(j.expiry_ms).toISOString(),draft:j.draft?JSON.parse(j.draft):null});
function ch(id){return SAMPLE.BOOK.find(b=>b.id===id)}
function refs(book){return [...new Set([...book.refs,...book.nodes.map(([,r])=>r)])]}
function evidence(key){const [title,path,lines,summary]=SAMPLE.EVIDENCE[key];return {evidence_id:key,title,path,lines,summary,original:SAMPLE.ROOT+path+'#'+lines,snapshot:REV}}
const prop=(description,more={})=>({type:'string',description,...more});
const object=(properties,required)=>({type:'object',properties,required,additionalProperties:false});
const keys={job_id:prop('Job ID shown in Genzu.'),ticket:prop('Private job ticket copied from Genzu. Do not include in drafts or quote it back.')};
const tools=[
 {name:'genzu_get_job',description:'Get and start the selected Shirube sample job. Returns scope, pinned revision and evidence IDs. Requires the job ID and its one-day ticket.',inputSchema:object(keys,['job_id','ticket']),annotations:{title:'Read Genzu job',readOnlyHint:false,destructiveHint:false,idempotentHint:true,openWorldHint:false}},
 {name:'genzu_read_evidence',description:'Read evidence summaries and exact original-source links within this job; the linked source, not the summary, is the original.',inputSchema:object({...keys,evidence_id:prop('Evidence ID listed by genzu_get_job.')},['job_id','ticket','evidence_id']),annotations:{title:'Read pinned evidence',readOnlyHint:true,openWorldHint:false}},
 {name:'genzu_submit_draft',description:'Return Japanese 業務仕様書 and 詳細設計書 drafts to this Genzu job as unreviewed. This does not approve, publish or edit source.',inputSchema:object({...keys,snapshot:prop('Exact pinned git revision from genzu_get_job.'),business:prop('Japanese business draft, plain text.',{minLength:1,maxLength:7000}),technical:prop('Japanese detailed design draft (詳細設計書), plain text.',{minLength:1,maxLength:7000}),evidence_ids:{type:'array',items:{type:'string'},minItems:1,maxItems:12,uniqueItems:true},unconfirmed:prop('What the source cannot establish. Empty if none.',{maxLength:2000})},['job_id','ticket','snapshot','business','technical','evidence_ids']),annotations:{title:'Return Genzu draft for review',readOnlyHint:false,destructiveHint:false,idempotentHint:false,openWorldHint:false}}
];
function randomTicket(){return [...crypto.getRandomValues(new Uint8Array(24))].map(x=>x.toString(16).padStart(2,'0')).join('')}
async function hash(s){return [...new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(s)))].map(x=>x.toString(16).padStart(2,'0')).join('')}
async function json(request){
 if(!(request.headers.get('content-type')||'').startsWith('application/json'))throw Error('JSON content type required');
 const reader=request.body?.getReader(), decoder=new TextDecoder('utf-8',{fatal:true});let count=0,out='';
 if(!reader)throw Error('JSON body required');
 for(;;){const {done,value}=await reader.read();if(done)break;count+=value.length;if(count>65536){await reader.cancel();throw Error('Request too large')};out+=decoder.decode(value,{stream:true});}
 const data=JSON.parse(out+decoder.decode());if(!data||typeof data!=='object'||Array.isArray(data))throw Error('JSON object required');return data;
}
async function findJob(db,a){
 if(!/^[0-9a-f-]{36}$/.test(a?.job_id||'')||!/^[0-9a-f]{48}$/.test(a?.ticket||''))return null;
 return db.prepare('SELECT * FROM genzu_sample_jobs WHERE id=? AND ticket_hash=? AND expiry_ms>?').bind(a.job_id,await hash(a.ticket),Date.now()).first();
}
async function web(request,db,url){
 if(request.method!=='POST')return asJSON({error:'POST required'},405);
 const origin=request.headers.get('origin');
 if(origin!==url.origin)return asJSON({error:'Same-origin requests only'},403);
 if(!db)return asJSON({error:'DB binding unavailable'},503);
 let d;try{d=await json(request)}catch(e){return asJSON({error:e.message},400)}
 if(url.pathname==='/api/genzu/status'){const job=await findJob(db,d);return job?asJSON(publicStatus(job)):asJSON({error:'Job not found or expired'},404)}
 if(url.pathname==='/api/genzu/job'){
  if(!CLIENTS.has(d.client)||!ch(d.chapter)||!['book','evidence'].includes(d.mode))return asJSON({error:'Invalid chapter or client'},400);
  const id=crypto.randomUUID(),ticket=randomTicket(),now=Date.now(),expiry=now+86400000;
  await db.batch([db.prepare('DELETE FROM genzu_sample_jobs WHERE id IN (SELECT id FROM genzu_sample_jobs WHERE expiry_ms <= ? LIMIT 100)').bind(now),db.prepare('INSERT INTO genzu_sample_jobs(id,ticket_hash,client,mode,chapter,phase,created_ms,expiry_ms) VALUES(?,?,?,?,?,?,?,?)').bind(id,await hash(ticket),d.client,d.mode,d.chapter,'waiting',now,expiry)]);
  return asJSON({job_id:id,ticket,client:d.client,mode:d.mode,chapter:d.chapter,phase:'waiting',snapshot:REV,expires_at:new Date(expiry).toISOString()},201);
 }
 return asJSON({error:'Not found'},404);
}
async function mcp(request,db,url){
 if(request.method!=='POST')return new Response(null,{status:405,headers:{Allow:'POST'}});
 const origin=request.headers.get('origin');
 if(origin&&origin!==url.origin)return asJSON({error:'Invalid origin'},403);
 let d;try{d=await json(request)}catch(e){return asJSON(rpcError(null,-32700,e.message),400)}
 const {id,method,params}=d;
 if(d.jsonrpc!=='2.0'||typeof method!=='string')return asJSON(rpcError(id??null,-32600,'Invalid request'),400);
 if(id===undefined)return new Response(null,{status:202});
 const server={name:'genzu-shirube-prototype',version:'0.2.0'};
 if(method==='server/discover')return asJSON(code(id,{supportedVersions:['2026-07-28','2025-11-25','2025-06-18','2025-03-26'],capabilities:{tools:{}},serverInfo:server}));
 if(method==='initialize')return asJSON(code(id,{protocolVersion:['2026-07-28','2025-11-25','2025-06-18','2025-03-26'].includes(params?.protocolVersion)?params.protocolVersion:'2025-11-25',capabilities:{tools:{}},serverInfo:server,instructions:'Shirube public sample only. Copy the selected job instructions privately from Genzu. Returned drafts remain unreviewed.'}));
 if(method==='ping')return asJSON(code(id,{}));
 if(method==='tools/list')return asJSON(code(id,{tools}));
 if(method!=='tools/call')return asJSON(rpcError(id,-32601,'Method not found'));
 if(!tools.some(t=>t.name===params?.name))return asJSON(rpcError(id,-32602,'Unknown tool'));
 if(!db)return asJSON(code(id,content({code:'STORAGE_UNAVAILABLE'},true)));
 const a=params?.arguments||{},job=await findJob(db,a);
 if(!job)return asJSON(code(id,content({code:'JOB_NOT_FOUND_OR_EXPIRED'},true)));
 const book=ch(job.chapter),allowed=refs(book);
 if(params.name==='genzu_get_job'){
  await db.prepare("UPDATE genzu_sample_jobs SET phase='reading' WHERE id=? AND phase='waiting' AND expiry_ms>?").bind(job.id,Date.now()).run();
  return asJSON(code(id,content({job_id:job.id,client:job.client,mode:job.mode,chapter:job.chapter,title:book.title,goal:book.goal,snapshot:REV,evidence:allowed.map(key=>({evidence_id:key,title:evidence(key).title})),instructions:'Read the fixed evidence. Draft Japanese business rules/exceptions and detailed design (entry, processing, data and exceptions) separately. Do not infer operations without facts. Submit only to this job; approval stays with the reviewer.',phase:job.phase==='returned'?'returned':'reading'})));
 }
 if(params.name==='genzu_read_evidence'){
  if(!allowed.includes(a.evidence_id))return asJSON(code(id,content({code:'EVIDENCE_OUTSIDE_SCOPE'},true)));
  return asJSON(code(id,content(evidence(a.evidence_id))));
 }
 const {snapshot,business,technical,evidence_ids,unconfirmed=''}=a;
 const valid=(v,max,min=1)=>typeof v==='string'&&v.trim().length>=min&&v.length<=max;
 if(snapshot!==REV||!valid(business,7000)||!valid(technical,7000)||!valid(unconfirmed,2000,0)||!Array.isArray(evidence_ids)||!evidence_ids.length||evidence_ids.length>12||new Set(evidence_ids).size!==evidence_ids.length||!evidence_ids.every(x=>allowed.includes(x)))return asJSON(code(id,content({code:'INVALID_DRAFT_OR_SCOPE'},true)));
 const draft=JSON.stringify({business:business.trim(),technical:technical.trim(),unconfirmed:unconfirmed.trim(),evidence:evidence_ids.map(evidence)});
 const result=await db.prepare("UPDATE genzu_sample_jobs SET phase='returned',draft=? WHERE id=? AND phase='reading' AND expiry_ms>?").bind(draft,job.id,Date.now()).run();
 if(result.meta.changes!==1)return asJSON(code(id,content({code:'JOB_NOT_CLAIMED_OR_ALREADY_RETURNED'},true)));
 return asJSON(code(id,content({job_id:job.id,chapter:job.chapter,phase:'returned',status:'unreviewed',snapshot:REV})));
}
export default {async fetch(request,env={}){
 const url=new URL(request.url);
 try{
 if(url.pathname==='/mcp')return await mcp(request,env.DB,url);
 if(url.pathname.startsWith('/api/genzu/'))return await web(request,env.DB,url);
 const filename=url.pathname==='/index.html'?'/':url.pathname;
 const asset=Object.hasOwn(ASSETS,filename)?ASSETS[filename]:null;
 if(!asset||!['GET','HEAD'].includes(request.method))return new Response('Not found',{status:404});
 return new Response(request.method==='HEAD'?null:asset[1],{headers:{'Content-Type':asset[0],'Cache-Control':'no-store','X-Content-Type-Options':'nosniff','Referrer-Policy':'no-referrer','Content-Security-Policy':"default-src 'self'; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'self' https://chatgpt.com"}});
 }catch{return asJSON({error:'Storage or request error'},503)}
}};
