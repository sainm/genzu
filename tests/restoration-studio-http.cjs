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
  const opts = {cwd:root,env:{...process.env,GENZU_PORT:'0',GENZU_REQUIRE_STUDIO:'1',GENZU_DATA_DIR:path.join(tmp,'data')}};
  let server, agent, browser;
  try {
    server=spawn(bin,[],{...opts,stdio:['ignore','pipe','inherit']});
    const [line]=await once(createInterface({input:server.stdout}),'line');
    const base=line.replace('Genzu: ','')+'/api/v1/projects/workspace';
    async function http(route,body,status=200) {
      const res=await fetch(base+route,{headers:{'X-Genzu-Local':'1',...(body===undefined?{}:{'Content-Type':'application/json'})},
        ...(body===undefined?{}:{method:'POST',body:JSON.stringify(body)})});
      assert.equal(res.status,status,route+': '+(res.ok?'':await res.text()));
      if (!res.ok) return null;
      if (res.headers.get('content-type')?.includes('application/zip')) return {bytes:Buffer.from(await res.arrayBuffer()),deliveryId:res.headers.get('x-genzu-delivery-id'),disposition:res.headers.get('content-disposition')};
      return res.json();
    }
    const make=(relativePath,text)=>({relativePath,text,sourceSetId:'app'});
    const originalFiles=[
      make('pom.xml','<project><modelVersion>4.0.0</modelVersion><artifactId>demo</artifactId></project>\n'),
      make('src/main/resources/templates/publication.html','<form th:action="@{/publish}" method="post"></form>\n'),
      make('src/main/java/ReleaseController.java','@Controller\nclass ReleaseController {\n@PostMapping("/publish")\nString publish(){ if (hasOpenFinding()) return "blocked"; return "publication"; }\n}\n'),
      make('db/schema.sql','CREATE TABLE change_release (id INTEGER);\n'),
      make('src/main/java/NightlyCycle.java','class NightlyCycle { void execute() { releases.archiveClosed(); } }\n'),
      {relativePath:'archive/OtherTask.java',text:'class OtherTask { void execute() {} }\n',sourceSetId:'outside'}
    ];
    const snap=await http('/snapshots',{files:originalFiles,excluded:[]});
    const legacy=await http('/runs',{snapshotId:snap.snapshotId,target:'旧 Run',idempotencyKey:'legacy-studio-policy'});
    assert.deepEqual(await http('/runs/'+legacy.runId+'/sources'),snap);
    assert.equal((await http('/runs/'+legacy.runId+'/coverage')).studioRequired,true);
    await http('/runs/'+legacy.runId+'/export?kind=handoff&revision=0',undefined,422);
    const profile=await http('/snapshots/'+snap.snapshotId+'/project-profile');
    assert.equal(profile.snapshotId,snap.snapshotId);
    assert.equal(profile.coverage.indexedCount,6);
    assert(profile.plan.entries.some(x=>x.catalogId==='data'&&x.status==='adopted'));
    const input={snapshotId:snap.snapshotId,target:'変更の公開',idempotencyKey:'studio-run',studio:{sourceSetIds:['app']}};
    const started=await http('/runs',input);
    assert(started.caseId && started.bookPlanRevision);
    assert.equal((await http('/runs',input)).runId,started.runId);
    const run='/runs/'+started.runId;
    assert.equal((await http('/cases/'+started.caseId)).runIds[0],started.runId);
    const plan=await http(run+'/book-plan');
    assert.deepEqual(plan.sourceSetIds,['app']);
    // Run scope is fixed even before the generation plan starts.
    const scoped=await http(run+'/sources');
    assert.equal(scoped.snapshotId,snap.snapshotId);
    assert.deepEqual(scoped.files,snap.files.filter(f=>f.sourceSetId==='app'));
    const gen=await http(run+'/generation',{sourceSetIds:[]});
    assert.ok(gen.plannedProfiles.includes('database'));
    assert.ok(!gen.plannedProfiles.includes('api_spec'));
    assert.equal((await http(run+'/coverage')).formalAllowed,false);
    agent=spawn(bin,['mcp'],{...opts,env:{...opts.env,GENZU_RUN_ID:started.runId},stdio:['pipe','pipe','inherit']});
    let reader=createInterface({input:agent.stdout})[Symbol.asyncIterator]();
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
    const resume=async()=>tool('genzu_resume',{snapshotId:snap.snapshotId});
    async function expectAction(expected) {
      assert.equal((await resume()).nextAction,expected);
      assert.equal((await http(run+'/generation')).nextAction,expected);
      assert.equal((await tool('genzu_get_generation')).nextAction,expected);
    }
    assert.equal(gen.nextAction,'claim_next');
    await expectAction('claim_next');
    assert.equal((await tool('genzu_get_run')).indexedCount,5);
    const scopedSources=await tool('genzu_list_sources');
    assert.equal(scopedSources.indexedCount,5);
    assert.equal(scopedSources.items.length,5);
    assert(scopedSources.items.every(i=>i.file.sourceSetId==='app'));
    for (const name of ['genzu_search_source','genzu_indexed_search']) {
      const {search}=await tool(name,{query:'OtherTask'});
      assert.equal(search.indexedCount,5);
      assert.deepEqual(search.hits,[]);
      const route=name==='genzu_indexed_search'?'/indexed-search':'/search';
      assert.deepEqual(await http(run+route,{query:'OtherTask'}),search);
    }
    assert((await rpc('tools/call',{name:'genzu_get_run',arguments:{runId:'0'.repeat(64)}})).isError);
    assert((await rpc('tools/call',{name:'genzu_list_snapshots',arguments:{}})).isError);
    assert.deepEqual((await tool('genzu_get_generation_guide')).restorationPlan,plan);
    const indexPage=await tool('genzu_read_structure',{pageSize:1,page:0});
    assert.equal(indexPage.pageSize,1);
    assert.equal(indexPage.indexedCount,5);
    assert(indexPage.anchors.length<=1);
    assert(Array.isArray(indexPage.contextAnchors));
    const controller=snap.files.find(f=>f.relativePath.endsWith('ReleaseController.java'));
    const args={sourceId:controller.sourceId,startLine:4,endLine:4};
    const firstQuote=await tool('genzu_read_source',args);
    assert.equal(firstQuote.sourceRole,'implementation');
    assert.deepEqual(await http(run+'/read',args),firstQuote.evidence);
    const quote={...args,evidenceId:firstQuote.evidence.evidenceId,side:'implementation'};
    const row=(id,profileId,fields)=>({id,profileId,sectionId:'main',text:'未解消の指摘があると公開を中止する。',status:'observed',sourceRefs:[quote],fields});
    const book=row('business','book_overview',{purpose:'設計書を公開する。',actors:'公開担当',workflow:'承認後に公開',rules:'指摘なし',exceptions:'指摘があれば中止'});
    const tech=row('technical','technical_overview',{architecture:'Web と DB',components:'画面と Controller',sharedServices:'指摘確認',boundaries:'トランザクションの範囲は未確認'});
    const published=row('release','use_case',{useCaseId:'UC-PUB-01',title:'設計書の公開',businessBasis:'implementation',writeOutcome:'read_only',actors:'公開担当',workflow:'公開操作',rules:'指摘があれば止める',exceptions:'修正後に再試験',entry:'POST /publish',processing:'指摘確認後に公開判定',data:'公開データ',transaction:'原文からは確認できない',failure:'ブロック応答',regression:'指摘がある場合の回帰'});
    const claimKeys=['workflow','entry','processing','writeOutcome','rules','exceptions','data','transaction','failure'];
    published.claimEvidence=Object.fromEntries(claimKeys.map(k=>[k,[quote.evidenceId]]));
    const pending={id:'retake',profileId:'use_case',sectionId:'main',text:'再試験条件は不足。',status:'unresolved',reason:'再試験の定義が未取得',sourceRefs:[],fields:{useCaseId:'UC-RETEST',title:'再試験'}};
    const cycle=snap.files.find(f=>f.relativePath.endsWith('NightlyCycle.java'));
    const outside=snap.files.find(f=>f.relativePath.endsWith('OtherTask.java'));
    async function sourceRef(file) {
      const a={sourceId:file.sourceId,startLine:1,endLine:1};
      return {...a,side:'implementation',evidenceId:(await tool('genzu_read_source',a)).evidence.evidenceId};
    }
    const cycleProof=await sourceRef(cycle);
    // Quotes can be computed against the whole Snapshot to exercise the explicit
    // amendment scope check, even if the Run-scoped MCP read filters this source.
    const outsideRead=await http('/snapshots/'+snap.snapshotId+'/read',{sourceId:outside.sourceId,startLine:1,endLine:1});
    const outsideProof={sourceId:outside.sourceId,startLine:1,endLine:1,evidenceId:outsideRead.evidenceId,side:'implementation'};
    const batch={...row('archive','batch',{jobId:'NIGHT-CYCLE',jobName:'公開記録の保管処理'}),text:'公開記録の保管処理を実行する。スケジュールは外部設定の確認が必要。',sourceRefs:[cycleProof]};
    const reject=async (name,args,code) => {
      const res=await rpc('tools/call',{name,arguments:{runId:started.runId,...args}});
      assert.equal(res.isError,true,JSON.stringify(res));
      assert.equal(res.structuredContent.code,code,JSON.stringify(res));
    };
    await http(run+'/read',{sourceId:outside.sourceId,startLine:1,endLine:1},404);
    await http(run+'/indexed-search',{query:'OtherTask',sourceSetId:'outside'},422);
    await reject('genzu_read_source',{sourceId:outside.sourceId,startLine:1,endLine:1},'not_found');
    await reject('genzu_indexed_search',{query:'OtherTask',sourceSetId:'outside'},'invalid_request');
    let amendment;
    let added;
    let earlier;
    const implementation={...row('map','implementation_map',undefined),sectionId:'構成'};
    let testedBlockedSummary=false;
    for (let i=0; i<gen.units.length+4; ++i) {
      const claim=await tool('genzu_claim_generation_unit');
      if(claim.unit)await expectAction('wait_for_lease');
      const u=claim.unit;
      const core={unitId:u.unitId,leaseId:claim.leaseId};
      assert(u);
      if (!earlier && u.profileId==='implementation_map' && u.sectionId==='構成') earlier=u.unitId;
      if (!testedBlockedSummary && u.profileId==='book_overview') {
        // Later pending chapters are not eligible when the required first
        // summary is blocked. Both clients must point back to the same Run.
        const paused=await tool('genzu_complete_generation_unit',{result:{...core,blockedReason:'業務概要の根拠を再確認します。'}});
        assert(paused.units.some(x=>x.profileId==='technical_overview'&&x.status==='pending'));
        await expectAction('resolve_blocked_in_web');
        assert.equal((await tool('genzu_claim_generation_unit')).unit,null);
        await tool('genzu_retry_generation_unit',{unitId:u.unitId,expectedRevision:paused.startRevision});
        await expectAction('claim_next');
        testedBlockedSummary=true;
        continue;
      }
      if (!amendment && u.profileId==='technical_overview') {
        const add='genzu_add_generation_chapter';
        amendment={...core,expectedRevision:1,idempotencyKey:'discover-archive',profileId:'batch',
          reason:'定期保管の業務処理が初期計画にありません。',sourceRefs:[cycleProof]};
        await reject(add,{chapter:{...amendment,leaseId:'wrong-lease'}},'conflict');
        await reject(add,{chapter:{...amendment,sourceRefs:[{...cycleProof,evidenceId:'not-a-quote'}]}},'invalid_request');
        await reject(add,{chapter:{...amendment,sourceRefs:[outsideProof]}},'invalid_request');
        const revised=await tool(add,{chapter:amendment});
        assert.equal(revised.runId,started.runId);
        assert.equal(revised.snapshotId,snap.snapshotId);
        assert.equal(revised.planRevision,2);
        assert.equal(revised.units.length,gen.units.length+1);
        assert.equal(revised.units.find(x=>x.unitId===earlier).status,'completed');
        assert.equal(revised.units.find(x=>x.profileId==='book_overview').status,'pending');
        added=revised.planAdditions[0];
        assert.equal(added.discoveredInUnitId,u.unitId);
        assert.equal(added.profileId,'batch');
        assert.deepEqual(added.sourceRefs,[cycleProof]);
        assert.deepEqual((await http(run+'/generation')).planAdditions,[added]);
        assert.deepEqual((await tool('genzu_get_generation_guide')).planAdditions,[added]);
        assert.deepEqual(await http(run+'/book-plan'),plan);
        if (process.env.CHROMIUM_BIN) {
          const {chromium}=require('playwright');
          browser=await chromium.launch({executablePath:process.env.CHROMIUM_BIN,args:['--no-sandbox']});
          const page=await browser.newPage();
          await page.goto(line.replace('Genzu: ','')+'/?run='+started.runId+'#book');
          await page.getByText('調査中に追加された章（1 件／計画 Rev. 2）',{exact:true}).click();
          await page.getByText(amendment.reason,{exact:true}).waitFor();
          await page.getByRole('button',{name:/NightlyCycle.java.*1–1 行を表示/}).click();
          await page.getByRole('dialog').getByText(/releases.archiveClosed/).waitFor();
          await browser.close();
          browser=undefined;
        }
        assert.equal((await tool(add,{chapter:amendment})).units.length,gen.units.length+1);
        await reject(add,{chapter:{...amendment,reason:'変更した同じキー'}},'conflict');
        await reject('genzu_complete_generation_unit',{result:{...core,statements:[tech]}},'conflict');
        await reject('genzu_assemble_generation',{},'conflict');
        const agentExit=once(agent,'exit');
        agent.kill();
        await agentExit;
        agent=spawn(bin,['mcp'],{...opts,env:{...opts.env,GENZU_RUN_ID:started.runId},stdio:['pipe','pipe','inherit']});
        reader=createInterface({input:agent.stdout})[Symbol.asyncIterator]();
        await rpc('initialize',{protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'studio-http-resume',version:'1'}});
        await rpc('notifications/initialized',{},true);
        assert.equal((await tool('genzu_get_generation')).planRevision,2);
        continue;
      }
      if (u.profileId==='batch') {
        assert.equal(u.unitId,added.unitId);
        await reject('genzu_add_generation_chapter',{chapter:{...amendment,...core,idempotencyKey:'stale-revision'}},'conflict');
        await reject('genzu_add_generation_chapter',{chapter:{...amendment,...core,expectedRevision:2,idempotencyKey:'duplicate-chapter'}},'invalid_request');
      }
      if(u.profileId==='use_case'){
        const secondArgs={...args,startLine:3,endLine:3};
        const spoof={...secondArgs,evidenceId:(await tool('genzu_read_source',secondArgs)).evidence.evidenceId,side:'business'};
        const claims=published.claimEvidence;
        for (const attempt of [
          {...published,claimEvidence:{}},
          ...['entry','workflow','processing','writeOutcome'].map(k=>({...published,claimEvidence:{...claims,[k]:undefined}})),
          {...published,claimEvidence:{...claims,transaction:[]}},
          {...published,claimEvidence:{...claims,transaction:[spoof.evidenceId]}},
          {...published,claimEvidence:{...claims,transaction:[quote.evidenceId,quote.evidenceId]}},
          {...published,claimEvidence:{...claims,fiction:[quote.evidenceId]}},
          {...published,fields:{...published.fields,readSet:'現行版の審査結果を取得'}},
          {...published,fields:{...published.fields,businessBasis:'documented'},sourceRefs:[quote,spoof],
            claimEvidence:{...claims,rules:[quote.evidenceId,spoof.evidenceId]}}
        ]) await reject('genzu_complete_generation_unit',{result:{...core,statements:[attempt]}},'invalid_request');
        for(const bad of [{rules:'TBD。'},{normalCondition:'承認済みの状態で公開を実行する。'}]){
          const invalidRow={...published,fields:{...published.fields,...bad}};
          await reject('genzu_complete_generation_unit',{result:{...core,statements:[invalidRow]}},'invalid_request');
        }
      }
      const statements={book_overview:[book],technical_overview:[tech],use_case:[published,pending],batch:[batch],
        implementation_map:u.unitId===earlier?[implementation]:undefined}[u.profileId];
      if (statements) await tool('genzu_complete_generation_unit',{result:{...core,statements}});
      else await tool('genzu_complete_generation_unit',{result:{...core,blockedReason:'テスト上の未確認を残します。'}});
    }
    assert(testedBlockedSummary);
    await expectAction('assemble');
    const {workflow}=await tool('genzu_assemble_generation');
    await expectAction('return_to_web');
    await reject('genzu_get_run',{offset:1,expectedRevision:workflow.revision+1},'conflict');
    const rowCoverage=(await http(run+'/coverage')).rows.find(r=>r.useCaseId==='UC-PUB-01');
    assert.equal(rowCoverage.sourceRoles[quote.evidenceId],'implementation');
    assert.equal(rowCoverage.claimIssue,undefined);
    assert(rowCoverage.qualityFindings.some(f=>f.field==='transaction'&&!f.blocking));
    assert(rowCoverage.qualityFindings.some(f=>f.field==='regression'));
    const diag=await tool('genzu_investigate',{view:'tasks',expectedRevision:workflow.revision,statementId:rowCoverage.statementId});
    assert(diag.items.find(t=>t.field==='regression').candidates.some(c=>c.fact.condition==='hasOpenFinding()' && c.fact.action.includes('blocked')));
    await reject('genzu_investigate',{view:'tasks',expectedRevision:workflow.revision+1},'conflict');
    await reject('genzu_investigate',{view:'changes',baseRunId:legacy.runId},'invalid_request');
    const logic=await tool('genzu_investigate',{view:'logic'});
    assert.equal(logic.files,5);
    assert(!JSON.stringify(logic).includes('OtherTask'));
    // Exercise the human gate on isolated mock data. No model calls or real acceptance.
    const evalUrl=run+'/evaluations';
    const inputEval={mode:'live',client:'synthetic-test',model:'mock-only',traceSha256:'1'.repeat(64),
      revision:workflow.revision,useCaseId:'UC-PUB-01',rubric:{name:'テスト専用',checks:[{id:'branch',label:'公開時の判定',fields:['rules'],
      allOf:[['指摘']],proofs:[{path:'ReleaseController.java',contains:'hasOpenFinding()'}]}]}};
    // The Web form already prohibits a zero-byte execution log. The HTTP path
    // must not turn its digest into a "live" human-reviewable record either.
    const emptyTrace=require('node:crypto').createHash('sha256').digest('hex');
    await http(evalUrl,{...inputEval,traceSha256:emptyTrace},422);
    assert.deepEqual((await http(evalUrl)).history,[]);
    const grading=await http(evalUrl,inputEval);
    assert.equal(grading.semanticAcceptance,'pending_review');
    assert.equal(grading.checks[0].proofs[0].matchLine,4);
    const review={evaluationId:grading.evaluationId,reviewer:'テスト専用',traceVerified:true,decisions:{branch:{accepted:false,reason:'モデル受入には使用しない'}}};
    // Reconstruct a pre-upgrade pending record in this isolated fixture.
    // Keep it readable, but do not issue a new judgment against the empty log.
    const old={...grading,traceSha256:emptyTrace};
    const hash=data=>require('node:crypto').createHash('sha256').update(JSON.stringify(data)).digest('hex');
    old.evaluationId=hash(['genzu.evaluation.1',old.runId,old.snapshotId,old.initialRevision,old.revision,old.useCaseId,
      old.draftSha256,old.rubricSha256,old.client,old.model,old.mode,emptyTrace]);
    delete old.recordId;
    old.recordId=hash(old);
    await writeFile(path.join(tmp,'data','workspace','evaluations',old.runId,old.recordId),JSON.stringify(old),{flag:'wx'});
    await http(evalUrl,{recordId:old.recordId,revision:old.revision,review:{...review,evaluationId:old.evaluationId}},422);
    assert.deepEqual((await http(evalUrl)).history.find(r=>r.recordId===old.recordId),old);
    await http(evalUrl,{...inputEval,review:{...review,traceVerified:false}},422);
    await http(evalUrl,{...inputEval,model:'other',review},409);
    assert.equal((await http(evalUrl,{...inputEval,review})).semanticAcceptance,'rejected');
    assert.equal((await http(run+'/workflow')).revision,workflow.revision);
    const statusUrl=base+run+'/workflow';
    const headers={'X-Genzu-Local':'1'};
    const first=await fetch(statusUrl,{headers});
    assert(first.headers.get('etag'));
    await first.arrayBuffer();
    const unchanged=await fetch(statusUrl,{headers:{...headers,'If-None-Match':first.headers.get('etag')}});
    assert.equal(unchanged.status,304);
    assert.equal((await unchanged.text()).length,0);
    const inventory=(await http(run+'/coverage')).discovery;
    assert(inventory.entries.some(x=>x.kind==='screen'));
    assert(inventory.entries.some(x=>x.kind==='spring_post'));
    assert(!inventory.entries.some(x=>x.path.startsWith('outside/')));
    assert(workflow.draft.statements.some(s=>s.profileId==='batch'&&s.fields.jobId==='NIGHT-CYCLE'));
    assert.equal((await tool('genzu_get_generation')).planRevision,2);
    const draftZip=path.join(tmp,'draft.zip');
    await writeFile(draftZip,(await http(run+'/export?kind=draft&revision='+workflow.revision)).bytes);
    const zipRead=(file,name)=>execFileSync('python3',['-c',
      'import sys,zipfile; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read(sys.argv[2]))',file,name],{encoding:'utf8'});
    assert.match(zipRead(draftZip,'technical-design.md'),/公開記録の保管処理/);
    assert(!zipRead(draftZip,'business-spec.md').includes('公開記録の保管処理'));
    assert.equal(JSON.parse(zipRead(draftZip,'delivery-manifest.json')).generationCoverage.planRevision,2);
    await reject('genzu_add_generation_chapter',{chapter:{...amendment,expectedRevision:2,idempotencyKey:'after-assemble'}},'conflict');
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
    assert.equal(limited.disposition,'attachment; filename=genzu-limited-'+started.runId.slice(0,12)+'-r'+revis+'-'+limited.deliveryId.slice(0,12)+'.zip');
    assert.deepEqual((await http(run+'/deliveries'))[0].useCaseIds,['UC-PUB-01']);
    const zip=path.join(tmp,'limited.zip');
    await writeFile(zip,limited.bytes);
    const manifest=JSON.parse(execFileSync('python3',['-c','import sys,zipfile; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read("delivery-manifest.json"))',zip],{encoding:'utf8'}));
    assert.equal(manifest.outputKind,'limited');
    assert(!zipRead(zip,'technical-design.md').includes('公開記録の保管処理'));
    assert(!zipRead(zip,'source-register.csv').includes('NightlyCycle.java'));
    assert.match(zipRead(zip,'evidence.csv'),/data,entry,exceptions,failure,processing,rules,transaction,workflow,writeOutcome/);
    assert.match(zipRead(zip,'technical-design.md'),/対象項目：.*トランザクション・ロック/);
    assert.match(zipRead(zip,'business-spec.md'),/対象項目：.*業務判断/);
    assert.equal((await http(run+'/deliveries'))[0].sha256.length,64);
    const remains=workflow.draft.statements.find(s=>s.fields?.useCaseId==='UC-RETEST');
    let opened;
    if(process.env.CHROMIUM_BIN){
      // Drive the production review, decision and reopen endpoints, then resume via stdio.
      const {chromium}=require('playwright');
      browser=await chromium.launch({executablePath:process.env.CHROMIUM_BIN});
      const page=await browser.newPage({viewport:{width:1280,height:900}});
      page.setDefaultTimeout(9000);
      await page.goto(line.replace('Genzu: ','')+'/?run='+started.runId+'#review');
      const priority=page.getByRole('region',{name:'優先して確認する記述'});
      await priority.getByRole('heading',{name:/UC-RETEST/}).waitFor();
      await priority.getByText('再試験の定義が未取得',{exact:true}).waitFor();
      assert.equal(await priority.getByRole('button',{name:/原文を開く/}).count(),0);
      if(process.env.GENZU_PREVIEWS)await page.screenshot({path:path.join(process.env.GENZU_PREVIEWS,'retest-review.png')});
      await priority.getByRole('button',{name:/固定版を検索/}).click();
      assert.equal(new URL(page.url()).hash,'#evidence');
      await page.goBack();
      await priority.getByRole('button',{name:'対象の記述を照合する'}).click();
      assert.equal(new URL(page.url()).searchParams.get('focus'),remains.id);
      await page.getByLabel('処置',{exact:true}).selectOption('deferred');
      await page.getByLabel('処置の理由').fill('再試験の定義未取得');
      await page.getByLabel('次担当',{exact:true}).fill('担当者');
      await page.getByLabel('次の確認',{exact:true}).fill('再試験条件を調査');
      await page.getByRole('checkbox',{name:'原文と留保の内容を照合しました。'}).check();
      await page.getByRole('button',{name:'入力した判断を保存'}).click();
      await priority.getByText(/担当者：再試験条件を調査/).waitFor();
      const repair=page.getByRole('button',{name:'差戻し・留保を同じ Run で再調査'});
      await page.waitForFunction(()=>document.activeElement?.textContent==='差戻し・留保を同じ Run で再調査');
      page.once('dialog',d=>d.dismiss());
      await repair.click();
      assert.equal((await http(run+'/workflow')).state,'review_ready');
      page.once('dialog',d=>d.accept());
      await repair.click();
      const handoff=page.getByRole('region',{name:'差戻し・留保の再調査'});
      const prompt=new URL(await handoff.getByRole('link',{name:'Copilot で再調査する'}).getAttribute('href')).searchParams.get('prompt');
      assert(prompt.includes(started.runId)&&prompt.includes(snap.snapshotId)&&prompt.includes('repair_only'));
      assert.equal(new URL(page.url()).searchParams.get('run'),started.runId);
      opened=await http(run+'/workflow');
      assert.equal(opened.snapshotId,snap.snapshotId);
      await browser.close();
      browser=undefined;
    } else {
      const recorded=await http(run+'/review-decisions',{expectedRevision:revis,idempotencyKey:'retake-gap',reviewer:'担当者',decisions:[
        {statementId:remains.id,decision:'deferred',reason:'再試験の定義未取得',nextOwner:'担当者',nextAction:'再試験条件を調査'}
      ]});
      opened=await http(run+'/reopen',{expectedRevision:recorded.revision,idempotencyKey:'reopen-active'});
    }
    await expectAction('repair_only');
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
    const mapStatement=fixed.workflow.draft.statements.find(s=>s.profileId==='implementation_map'&&s.status==='observed');
    const checked=await http(run+'/review-decisions',{expectedRevision:fixed.workflow.revision,idempotencyKey:'check-map',reviewer:'担当者',
       decisions:[{statementId:mapStatement.id,decision:'confirmed'}]});
    const nextSnap=await http('/snapshots',{files:originalFiles.map(f=>f.relativePath.endsWith('schema.sql')?{...f,text:f.text+'CREATE TABLE backup_log (id INT);\n'}:f),excluded:[]});
    const nextRun=async (snapshotId,key)=>{
      await http('/cases/'+started.caseId+'/snapshots',{snapshotId});
      const r=await http('/runs',{snapshotId,target:'次版',idempotencyKey:key,studio:{caseId:started.caseId,sourceSetIds:['app']}});
      await http('/runs/'+r.runId+'/generation',{});
      return '/runs/'+r.runId;
    };
    const path2=await nextRun(nextSnap.snapshotId,'next-studio');
    const changes=await http(path2+'/investigation?view=changes&baseRunId='+started.runId);
    assert.equal(changes.changes.modified,1);
    assert.equal(changes.reusedJava,2);
    await http(path2+'/investigation?view=changes&baseRunId='+legacy.runId,undefined,409);
    const reuse={baseRunId:started.runId,baseRevision:checked.revision};
    await http(path2+'/generation/increment',{...reuse,baseRevision:0},409);
    const increment=await http(path2+'/generation/increment',reuse);
    assert.equal(increment.increment.reusedUnits,1,JSON.stringify(increment.increment));
    assert.equal(increment.units.find(u=>u.profileId==='use_case').status,'pending');
    assert(increment.units.some(u=>u.incrementKind==='affected'));
    assert.deepEqual((await http(path2+'/generation/increment',reuse)).increment,increment.increment);
    assert.equal((await http(path2+'/workflow')).review,null);
    const javaChain=[make('web/pom.xml','<project/>'),make('service/pom.xml','<project/>'),make('web/src/main/java/CartController.java','class CartController { CartService service; }'),
       make('service/src/main/java/CartService.java','class CartService { CartDao dao; }'),
       make('service/src/main/java/CartDao.java','class CartDao { int price(){ return 5; } }')];
    const v1=await nextRun((await http('/snapshots',{files:javaChain,excluded:[]})).snapshotId,'chain-1');
    const v2=await nextRun((await http('/snapshots',{files:javaChain.slice(0,-1),excluded:[]})).snapshotId,'chain-2');
    const impacts=await http(v2+'/investigation?view=changes&baseRunId='+v1.split('/').pop());
    assert.equal(impacts.changes.deleted,1);
    assert.equal(impacts.modules,2);
    assert(impacts.items.some(i=>i.path.endsWith('CartController.java')&&i.kind==='dependent'&&i.via.endsWith('CartService.java')));
    // An exclusion receipt is positive evidence of a path, not a deletion.
    const dao=javaChain.at(-1);
    const withoutDao=javaChain.slice(0,-1);
    const partial=await nextRun((await http('/snapshots',{files:withoutDao,
      excluded:[{sourceSetId:'app',relativePath:dao.relativePath,reason:'too_large'}]})).snapshotId,'chain-partial');
    const compare=(now,old)=>http(now+'/investigation?view=changes&baseRunId='+old.split('/').pop());
    const missing=await compare(partial,v1);
    assert.equal(missing.changes.deleted,undefined,'excluded path is still present');
    assert.equal(missing.changes.not_indexed,1);
    assert.equal(missing.partial,true);
    assert(missing.items.some(i=>i.path.endsWith('CartController.java')&&i.kind==='dependent'));
    const restored=await compare(v1,partial);
    assert.equal(restored.changes.added,undefined,'indexing a previously excluded file is not creation');
    assert.equal(restored.changes.newly_indexed,1);
    assert.equal((await compare(v1,v2)).changes.added,1,'an actual addition remains distinct');
    const oldFormat=await nextRun((await http('/snapshots',{files:withoutDao})).snapshotId,'chain-no-receipt');
    assert.equal((await compare(v1,oldFormat)).changes.coverage_unknown,1);
    assert.equal((await compare(oldFormat,v1)).changes.coverage_unknown,1);
    if(process.env.CHROMIUM_BIN){
      const {chromium}=require('playwright');
      browser=await chromium.launch({executablePath:process.env.CHROMIUM_BIN});
      const page=await browser.newPage();
      page.setDefaultTimeout(9000);
      const origin=line.replace('Genzu: ','');
      await page.goto(origin+'/?run='+started.runId+'#book');
      await page.getByText('業務ロジックと変更の影響',{exact:true}).click();
      await page.getByRole('button',{name:'条件と処理',exact:true}).click();
      await page.locator('.iv-proof code').getByText('hasOpenFinding()',{exact:true}).waitFor();
      if(process.env.GENZU_PREVIEWS)await page.locator('#book .iv-panel').screenshot({path:path.join(process.env.GENZU_PREVIEWS,'logic.png')});
      await page.goto(origin+'/?run='+started.runId+'#review');
      await page.getByText('品質診断と補足調査',{exact:true}).click();
      await page.locator('.iv-panel article').filter({hasText:'回帰試験'}).getByText(/関連する原文候補/).first().click();
      if(process.env.GENZU_PREVIEWS)await page.locator('#review details.iv-panel[open]').screenshot({path:path.join(process.env.GENZU_PREVIEWS,'diagnosis.png')});
      await page.locator('.iv-proof button:visible').first().click();
      await page.getByRole('dialog').getByText(/hasOpenFinding/).waitFor();
      await browser.close();browser=undefined;
    }
    const historic=await http(run+'/deliveries/'+limited.deliveryId+'/download');
    assert.deepEqual(historic.bytes,limited.bytes);
    assert.equal(historic.disposition,limited.disposition);
    console.log('Passed: managed plan amendments, same-Run synthesis, draft chapter, partial review, scoped ZIP, durable re-download.');
  } finally {
    await browser?.close();
    for (const proc of [agent,server]) if (proc&&proc.exitCode===null&&proc.signalCode===null){
      const exited=once(proc,'exit');proc.kill();await exited;
    }
    await rm(tmp,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
