// Local API + real stdio regression. Text below is authored fixture content, not model output.
const assert = require('node:assert/strict');
const {spawn, execFileSync} = require('node:child_process');
const {createInterface} = require('node:readline');
const {once} = require('node:events');
const {mkdtemp, writeFile, rm} = require('node:fs/promises');
const {tmpdir} = require('node:os');
const path = require('node:path');
const root = path.resolve(__dirname,'..');
const bin = path.join(root,'server','target','debug',process.platform==='win32'?'genzu.exe':'genzu');

async function main() {
  const tmp = await mkdtemp(path.join(tmpdir(),'genzu-studio-http-'));
  const opts = {cwd:root,env:{...process.env,GENZU_PORT:'0',GENZU_DATA_DIR:path.join(tmp,'data')}};
  let server, agent;
  try {
    server=spawn(bin,[],{...opts,stdio:['ignore','pipe','inherit']});
    const [line]=await once(createInterface({input:server.stdout}),'line');
    const base=line.replace('Genzu: ','')+'/api/v1/projects/workspace';
    async function http(route,body,status=200) {
      const res=await fetch(base+route,{headers:{'X-Genzu-Local':'1',...(body===undefined?{}:{'Content-Type':'application/json'})},
        ...(body===undefined?{}:{method:'POST',body:JSON.stringify(body)})});
      assert.equal(res.status,status,route+': '+(res.ok?'':await res.text()));
      if (!res.ok) return null;
      if (res.headers.get('content-type')?.includes('application/zip')) return {bytes:Buffer.from(await res.arrayBuffer()),deliveryId:res.headers.get('x-genzu-delivery-id')};
      return res.json();
    }
    const make=(relativePath,text)=>({relativePath,text,sourceSetId:'app'});
    const snap=await http('/snapshots',{files:[
      make('pom.xml','<project><modelVersion>4.0.0</modelVersion><artifactId>demo</artifactId></project>\n'),
      make('src/main/resources/templates/publication.html','<form th:action="@{/publish}" method="post"></form>\n'),
      make('src/main/java/ReleaseController.java','@Controller\nclass ReleaseController {\n@PostMapping("/publish")\nString publish(){ if (hasOpenFinding()) return "blocked"; return "publication"; }\n}\n'),
      make('db/schema.sql','CREATE TABLE change_release (id INTEGER);\n')
    ],excluded:[]});
    const profile=await http('/snapshots/'+snap.snapshotId+'/project-profile');
    assert.equal(profile.snapshotId,snap.snapshotId);
    assert.equal(profile.coverage.indexedCount,4);
    assert(profile.plan.entries.some(x=>x.catalogId==='data'&&x.status==='adopted'));
    const input={snapshotId:snap.snapshotId,target:'変更の公開',idempotencyKey:'studio-run',studio:{sourceSetIds:[],planRevision:profile.bookPlanRevision}};
    const started=await http('/runs',input);
    assert(started.caseId && started.bookPlanRevision===profile.bookPlanRevision);
    assert.equal((await http('/runs',input)).runId,started.runId);
    const run='/runs/'+started.runId;
    assert.equal((await http('/cases/'+started.caseId)).runIds[0],started.runId);
    const plan=await http(run+'/book-plan');
    assert.deepEqual(plan.catalog,profile.plan);
    const gen=await http(run+'/generation',{sourceSetIds:[]});
    assert.ok(gen.plannedProfiles.includes('database'));
    assert.ok(!gen.plannedProfiles.includes('api_spec'));
    assert.equal((await http(run+'/coverage')).formalAllowed,false);
    agent=spawn(bin,['mcp'],{...opts,stdio:['pipe','pipe','inherit']});
    const reader=createInterface({input:agent.stdout})[Symbol.asyncIterator]();
    let id=0;
    async function rpc(method,params={},notify=false) {
      agent.stdin.write(JSON.stringify({jsonrpc:'2.0',method,params,...(notify?{}:{id:++id})})+'\n');
      if (notify) return;
      const r=JSON.parse((await reader.next()).value);
      assert.equal(r.id,id);
      assert(!r.error,JSON.stringify(r));
      return r.result;
    }
    async function tool(name,args={}) {
      const r=await rpc('tools/call',{name,arguments:{runId:started.runId,...args}});
      assert(!r.isError,JSON.stringify(r));
      return r.structuredContent;
    }
    await rpc('initialize',{protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'studio-http',version:'1'}});
    await rpc('notifications/initialized',{},true);
    assert.deepEqual((await tool('genzu_get_generation_guide')).restorationPlan,plan);
    const controller=snap.files.find(f=>f.relativePath.endsWith('ReleaseController.java'));
    const args={sourceId:controller.sourceId,startLine:4,endLine:4};
    const quote={...args,evidenceId:(await tool('genzu_read_source',args)).evidence.evidenceId,side:'implementation'};
    const row=(id,profileId,fields)=>({id,profileId,sectionId:'main',text:'未解消の指摘があると公開を中止する。',status:'observed',sourceRefs:[quote],fields});
    const book=row('business','book_overview',{purpose:'設計書を公開する。',actors:'公開担当',workflow:'承認後に公開',rules:'指摘なし',exceptions:'指摘があれば中止'});
    const tech=row('technical','technical_overview',{architecture:'Web と DB',components:'画面と Controller',sharedServices:'指摘確認',boundaries:'トランザクションの範囲は未確認'});
    const published=row('release','use_case',{useCaseId:'UC-PUB-01',title:'設計書の公開',businessBasis:'implementation',actors:'公開担当',workflow:'公開操作',rules:'指摘があれば止める',exceptions:'修正後に再試験',entry:'POST /publish',processing:'指摘確認後に公開判定',data:'公開データ',transaction:'原文からは確認できない',failure:'ブロック応答',regression:'指摘がある場合の回帰'});
    const pending={id:'retake',profileId:'use_case',sectionId:'main',text:'再試験条件は不足。',status:'unresolved',reason:'再試験の定義が未取得',sourceRefs:[],fields:{useCaseId:'UC-RETEST',title:'再試験'}};
    for (const _ of gen.units) {
      const claim=await tool('genzu_claim_generation_unit');
      const u=claim.unit;
      const core={unitId:u.unitId,leaseId:claim.leaseId};
      const statements={book_overview:[book],technical_overview:[tech],use_case:[published,pending]}[u.profileId];
      if (statements) await tool('genzu_complete_generation_unit',{result:{...core,statements}});
      else await tool('genzu_complete_generation_unit',{result:{...core,blockedReason:'テスト上の未確認を残します。'}});
    }
    const {workflow}=await tool('genzu_assemble_generation');
    const decisions=workflow.draft.statements.filter(s=>['book_overview','technical_overview','use_case'].includes(s.profileId)&&s.status==='observed')
      .map(s=>({statementId:s.id,decision:'confirmed'}));
    assert.equal(decisions.length,3);
    let revis=workflow.revision;
    for (const [n,decision] of decisions.entries()) {
      const partial=await http(run+'/review-decisions',{expectedRevision:revis,idempotencyKey:'decision-'+n,reviewer:'担当者',decisions:[decision]});
      assert.equal(partial.state,'review_ready');
      assert.equal(partial.review.decisions.length,n+1);
      revis=partial.revision;
    }
    const coverage=await http(run+'/coverage');
    assert.equal(coverage.formalAllowed,false);
    assert.equal(coverage.limitedAllowed,true);
    assert(coverage.rows.some(r=>r.useCaseId==='UC-RETEST'&&r.status==='unresolved'));
    await http(run+'/export?kind=handoff&revision='+revis,undefined,422);
    await http(run+'/deliveries/limited',{revision:revis,useCaseIds:['UC-RETEST']},422);
    const limited=await http(run+'/deliveries/limited',{revision:revis,useCaseIds:['UC-PUB-01']});
    assert(limited.deliveryId);
    const zip=path.join(tmp,'limited.zip');
    await writeFile(zip,limited.bytes);
    const manifest=JSON.parse(execFileSync('python3',['-c','import sys,zipfile; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read("delivery-manifest.json"))',zip],{encoding:'utf8'}));
    assert.equal(manifest.outputKind,'limited');
    assert.equal((await http(run+'/deliveries'))[0].sha256.length,64);
    const remains=workflow.draft.statements.find(s=>s.fields?.useCaseId==='UC-RETEST');
    const recorded=await http(run+'/review-decisions',{expectedRevision:revis,idempotencyKey:'retake-gap',reviewer:'担当者',decisions:[
      {statementId:remains.id,decision:'deferred',reason:'再試験の定義未取得',nextOwner:'担当者',nextAction:'再試験条件を調査'}
    ]});
    const opened=await http(run+'/reopen',{expectedRevision:recorded.revision,idempotencyKey:'reopen-active'});
    const repairGuide=(await tool('genzu_get_generation_guide')).revisionRepair;
    assert.deepEqual(repairGuide.statementIds,[remains.id]);
    const attempt=await tool('genzu_claim_run',{change:{expectedRevision:opened.revision,idempotencyKey:'repair-claim'}});
    const invalid=await rpc('tools/call',{name:'genzu_submit_draft',arguments:{runId:started.runId,attemptId:attempt.attemptId,
      draft:{expectedRevision:attempt.workflow.revision,idempotencyKey:'invalid-repair',statements:[published]}}});
    assert(invalid.isError,'repair cannot replace an unrelated confirmed use case');
    const fixed=await tool('genzu_submit_draft',{attemptId:attempt.attemptId,draft:{expectedRevision:attempt.workflow.revision,
      idempotencyKey:'same-run-repair',statements:[{...remains,text:'追加確認：再試験条件の定義を確認できていない。'}]}});
    assert.equal(fixed.workflow.draft.origin,'generated');
    assert.equal(fixed.workflow.state,'review_ready');
    assert.equal(fixed.workflow.review.decisions.length,3,'unchanged confirmation retained, changed case needs a new review');
    const historic=await http(run+'/deliveries/'+limited.deliveryId+'/download');
    assert.deepEqual(historic.bytes,limited.bytes);
    console.log('Passed: automatic catalog, managed Run/MCP, partial review, blocked formal handoff, scoped ZIP, durable offline re-download.');
  } finally {
    for (const proc of [agent,server]) if (proc&&proc.exitCode===null&&proc.signalCode===null){
      const exited=once(proc,'exit');proc.kill();await exited;
    }
    await rm(tmp,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
