// Exercise Web + loopback HTTP + stdio MCP, using a scripted writer, never a live model.
const assert = require('node:assert/strict');
const {spawn, execFileSync} = require('node:child_process');
const {createInterface} = require('node:readline');
const {once} = require('node:events');
const {mkdtemp, readFile, writeFile, rm} = require('node:fs/promises');
const {tmpdir} = require('node:os');
const path = require('node:path');
const root = path.resolve(__dirname,'..');
const bin = path.join(root,'server','target','debug',process.platform==='win32'?'genzu.exe':'genzu');

async function main() {
  const tmp = await mkdtemp(path.join(tmpdir(),'genzu-recovery-'));
  const opts = {cwd:root,env:{...process.env,GENZU_PORT:'0',GENZU_REQUIRE_STUDIO:'1',GENZU_DATA_DIR:tmp}};
  let server, agent, browser;
  try {
    server=spawn(bin,[],{...opts,stdio:['ignore','pipe','inherit']});
    const [line]=await once(createInterface({input:server.stdout}),'line');
    const origin=line.replace('Genzu: ','');
    async function http(route,body,status=200) {
      const res=await fetch(origin+'/api/v1/projects/workspace'+route,{headers:{'X-Genzu-Local':'1',...(body===undefined?{}:{'Content-Type':'application/json'})},
        ...(body===undefined?{}:{method:'POST',body:JSON.stringify(body)})});
      assert.equal(res.status,status,route+': '+(res.ok?'':await res.text()));
      if (!res.ok) return;
      if (res.headers.get('content-type')?.includes('application/zip')) return {bytes:Buffer.from(await res.arrayBuffer()),deliveryId:res.headers.get('x-genzu-delivery-id')};
      return res.json();
    }
    const file=(relativePath,text,sourceSetId='app')=>({relativePath,text,sourceSetId});
    const snap=await http('/snapshots',{files:[
      file('src/Release.java','class Release {\n@PostMapping("/publish") void publish(int open) { if(open>0) throw new IllegalStateException(); saveRelease(); }\n@PostMapping("/preview") void preview() { }\n}'),
      file('config/policy.ini','open_limit=0'),
      file('tools/editor.ini','font_size=12'),
      file('other.ini','legacy=true','other')
    ],excluded:[]});
    const {snapshotId}=snap;
    const {runId}=await http('/runs',{snapshotId,target:'公開判定',idempotencyKey:'recover',studio:{sourceSetIds:['app']}});
    const run='/runs/'+runId;
    const api=(p,b,s)=>http(run+p,b,s);
    const plan=await api('/generation',{});
    assert.equal(plan.scope.unclassifiedCount,2);
    const db=path.join(tmp,'workspace','generation',runId+'.sqlite3');
    agent=spawn(bin,['mcp'],{...opts,env:{...opts.env,GENZU_RUN_ID:runId},stdio:['pipe','pipe','inherit']});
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
    await rpc('initialize',{protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'recovery',version:'1'}});
    await rpc('notifications/initialized',{},true);
    async function tool(name,args={},error) {
      const reply=await rpc('tools/call',{name,arguments:{runId,...args}});
      if(error) {assert(reply.isError);assert.equal(reply.structuredContent.code,error);return;}
      assert(!reply.isError,JSON.stringify(reply));
      return reply.structuredContent;
    }
    const resume=async()=> (await tool('genzu_resume',{snapshotId})).nextAction;
    const sourceId=name=>snap.files.find(f=>f.relativePath===name).sourceId;
    const cite=async name=>{
      const args={sourceId:sourceId(name),startLine:1,endLine:name.endsWith(".java")?3:1};
      return {...args,evidenceId:(await tool('genzu_read_source',args)).evidence.evidenceId,side:'implementation'};
    };
    const java=await cite('src/Release.java'), config=await cite('config/policy.ini');
    const guide=await tool('genzu_get_generation_guide');
    const closing=['book_overview','technical_overview','use_case'];
    const contents={
      book_overview:{purpose:'設計書の公開管理',actors:'公開担当',workflow:'承認後に公開',rules:'指摘を解消する',exceptions:'指摘があれば中止'},
      technical_overview:{architecture:'公開処理と永続化',components:'Release',sharedServices:'指摘数の取得',boundaries:'公開処理の実行範囲'},
      use_case:{useCaseId:'UC-PUB-01',title:'設計書の公開',businessBasis:'implementation',actors:'公開担当',workflow:'公開操作',rules:'指摘があれば止める',exceptions:'修正後に再試験',entry:'publish',processing:'指摘確認後に公開判定',data:'公開データ',writeSet:'未解決の指摘がなければ公開記録を保存する。',writeOutcome:'verified',
        reconcileBy:'設計書番号と改訂番号',reconcileAt:'公開記録の該当改訂の有無を照合する。',retryPolicy:'prohibited',
        retryWhen:'重複を避けるため再送せず、公開担当が対象版の記録を確認する。',transaction:'公開可能な場合のみ公開記録を 1 件追加する。',failure:'公開処理は実行されない',regression:'指摘があれば公開不可'}
    };
    const reviewer='復元担当';
    const triage=plan.units.find(u=>u.sourceIds.includes(config.sourceId));
    const other=plan.units.find(u=>u.sourceIds.includes(java.sourceId));
    let oldLease;
    async function assemble(epoch) {
      const claimed=[];
      let retried=false;
      for(let i=0;i<10;i++) {
        if(await resume()==='assemble') break;
        const {unit:u,leaseId}=await tool('genzu_claim_generation_unit');
        assert(u);
        claimed.push(u.unitId);
        const r={id:'row',profileId:u.profileId,sectionId:u.sectionId,status:'observed',
          sourceRefs:[u.unitId===triage.unitId?config:java],text:u.unitId===triage.unitId?'公開の許容件数はゼロ。':'未解消の指摘があると公開しない。',fields:contents[u.profileId]};
        if(guide.claimEvidence && u.profileId==='use_case') {
          if(epoch) r.fields={...r.fields,rules:'未解消の指摘があれば公開しない。'};
          const keys=[...guide.claimEvidence.required,...guide.claimEvidence.whenWritten.filter(k=>r.fields[k])];
          r.claimEvidence=Object.fromEntries(keys.map(k=>[k,[java.evidenceId]]));
        }
        const result={unitId:u.unitId,leaseId,...(u.unitId===triage.unitId && epoch<2?
          {blockedReason:'補足資料の調査が中断されました。'}:{statements:[r]})};
        if(u.profileId==='use_case' && !oldLease) oldLease=result;
        await tool('genzu_complete_generation_unit',{result});
        if(epoch===1 && !retried && u.profileId==='book_overview') {
          // A stale pre-recovery client cannot invalidate fresh work. A current
          // detail retry also resets a synthesis that was already in progress.
          retried=true;
          const target='/generation/units/'+triage.unitId+'/retry';
          await api(target,{},409);
          await tool('genzu_retry_generation_unit',{unitId:triage.unitId},'conflict');
          const active=await api('/generation');
          const retriedBook=await api(target+'?expectedRevision='+active.startRevision,{});
          const retries=book=>book.units.find(x=>x.unitId===triage.unitId).retryCount;
          assert.equal(retries(retriedBook),retries(active)+1);
          assert.equal(retries(await api('/generation')),retries(retriedBook));
          assert.equal(retriedBook.units.find(x=>x.unitId===u.unitId).status,'pending');
          await tool('genzu_complete_generation_unit',{result},'conflict');
          assert.deepEqual(claimed.splice(0),[triage.unitId,u.unitId]);
        }
      }
      if(epoch)assert.deepEqual(claimed,[triage.unitId,...plan.units.filter(u=>closing.includes(u.profileId)).map(u=>u.unitId)]);
      const ready=await readFile(db);
      const {workflow}=await tool('genzu_assemble_generation');
      if(epoch===1) {
        // Simulate death between the immutable workflow append and SQLite commit.
        await writeFile(db,ready);
        assert.equal((await api('/generation')).workflowRevision,workflow.revision);
        assert.equal((await api('/generation/assemble',{})).revision,workflow.revision);
      }
      assert.equal(workflow.state,'review_ready');
      if(epoch) {
        assert.equal(workflow.draft.statements.find(s=>s.id.startsWith(other.unitId+'-')).text,'担当者が確認・追記した公開判定。');
        assert.deepEqual(workflow.review?.decisions.map(d=>d.statementId),[other.unitId+'-01']);
      }
      assert.equal(workflow.draft.statements.some(s=>s.profileId==='book_coverage'),epoch<2);
      return workflow;
    }
    const approve=async w=>api('/review',{expectedRevision:w.revision,idempotencyKey:'check-'+w.revision,reviewer,
        decisions:w.draft.statements.map(s=>({statementId:s.id,...(s.status==='observed'?{decision:'confirmed'}:
          {decision:'deferred',reason:'根拠不足',nextOwner:reviewer,nextAction:'資料を再確認'})}))});
    const first=await assemble(0);
    const grade=(revision,useCaseId='UC-PUB-01')=>api('/evaluations',{revision,useCaseId,mode:'fixture',client:'script',model:'script',
      rubric:{name:'版の照合',checks:[{id:'branch',label:'中止条件',fields:['rules'],allOf:[['未解消']],proofs:[{path:'Release.java',contains:'saveRelease()'}]}]}});
    const initial=await grade(first.revision);
    assert.equal(initial.passed,0);
    assert.deepEqual(initial.additionalInputs,[]);
    assert.equal(initial.initialRevision,first.revision);
    assert.equal(initial.latestDraft,null);
    const opened=await api('/reopen',{expectedRevision:first.revision,idempotencyKey:'edit'});
    const edited=await api('/draft',{expectedRevision:opened.revision,idempotencyKey:'save',
      statements:first.draft.statements.map(s=>s.id.startsWith(other.unitId+'-')?{...s,text:'担当者が確認・追記した公開判定。'}:s)});
    const original=await approve(edited);
    const limited=await api('/deliveries/limited',{revision:original.revision,useCaseIds:['UC-PUB-01']});
    assert(limited.deliveryId);
    const recovery={expectedRevision:original.revision,assemblyRevision:first.revision,snapshotId,idempotencyKey:'resume-first',
      reviewer,reason:'確認対象を再取得したため',unitIds:[triage.unitId]};
    const recover=(body,status)=>api('/generation/recover',body,status);
    await recover({...recovery,expectedRevision:first.revision},409);
    await recover({...recovery,assemblyRevision:edited.revision},409);
    await recover({...recovery,snapshotId:'0'.repeat(64)},409);
    await recover({...recovery,unitIds:[other.unitId]},422);
    await recover({...recovery,unitIds:[triage.unitId,triage.unitId]},422);
    const before=await readFile(db);
    const recovered=await recover(recovery);
    assert.equal(recovered.workflowRevision,null);
    assert.equal(recovered.units.filter(u=>u.status==='pending').length,4);
    assert.equal(recovered.units.find(u=>u.unitId===other.unitId).status,'completed');
    // A lost SQLite write reprojects the same epoch. No old gate, lease or approval survives.
    await writeFile(db,before);
    assert.equal(await resume(),'claim_next');
    assert(!(await api('/coverage')).limitedAllowed);
    assert.equal((await api('/workflow')).draft,null);
    const continued=await grade((await api('/workflow')).revision);
    assert.equal(continued.draftSha256,initial.draftSha256,'in-flight recovery preserves initial evaluation');
    assert(continued.additionalInputs.includes('recovery'));
    assert.equal(continued.latestDraft,null);
    assert.deepEqual(await recover(recovery),recovered);
    await recover({...recovery,reason:'別の内容'},409);
    await tool('genzu_complete_generation_unit',{result:oldLease},'conflict');
    await api('/generation/assemble',{},409);
    await api('/deliveries/limited',{revision:original.revision,useCaseIds:['UC-PUB-01']},409);
    const second=await assemble(1);
    await recover(recovery,409);
    const op2={...recovery,expectedRevision:second.revision,idempotencyKey:'resume-second'};
    await recover(op2,409); // Current workflow revision does not authorize an old assembly.
    let page;
    if(process.env.CHROMIUM_BIN) {
      const {chromium}=require('playwright');
      browser=await chromium.launch({executablePath:process.env.CHROMIUM_BIN});
      page=await browser.newPage({viewport:{width:1280,height:900}});
      page.setDefaultTimeout(9000);
      await page.goto(origin+'/?run='+runId+'#book');
      await page.getByLabel('範囲の確認者').fill(reviewer);
      await page.locator('.pb-choices input').check();
      await page.getByLabel('再調査の理由').fill(recovery.reason);
      const changed=page.waitForResponse(r=>r.url().endsWith('/generation/recover'));
      await page.getByRole('button',{name:'選択した明細を再調査に戻す'}).click();
      assert.equal((await changed).status(),200);
    } else await recover({...op2,assemblyRevision:second.revision});
    const third=await assemble(2);
    const regraded=await grade(third.revision);
    assert.equal(regraded.draftSha256,initial.draftSha256);
    assert.equal(regraded.initialRevision,first.revision);
    assert.equal(regraded.passed,0,'recovery cannot rewrite the original score');
    assert(regraded.additionalInputs.includes('recovery'));
    assert(regraded.additionalInputs.includes('unit_retry'));
    assert.equal(regraded.latestDraft.passed,1);
    assert.equal(regraded.latestDraft.draftId,third.draft.draftId);
    assert.notEqual(regraded.latestDraft.draftSha256,initial.draftSha256);
    assert.equal(third.runId,runId);
    assert.equal(third.snapshotId,snapshotId);
    const checked=await approve(third);
    const decision={snapshotId,expectedRevision:checked.revision,assemblyRevision:third.revision,
      reviewer,idempotencyKey:'resolve',decisions:[{sourceId:config.sourceId,treatment:'included',reason:'公開制御の設定値'},{sourceId:sourceId('tools/editor.ini'),treatment:'out_of_scope',reason:'エディタの表示設定で業務対象外'}]};
    const resolve=(changes,status)=>api('/generation/source-decisions',{...decision,...changes},status);
    const [policy,editor]=decision.decisions;
    await resolve({expectedRevision:third.revision},409);
    await resolve({assemblyRevision:first.revision},409);
    await resolve({decisions:[{...editor,reason:' '}]},422);
    await resolve({decisions:[{...editor,sourceId:java.sourceId}]},422);
    await resolve({decisions:[{...editor,sourceId:sourceId('other.ini')}]},422);
    await resolve({decisions:[policy,policy]},422);
    await resolve({decisions:[{...editor,treatment:'included'}]},422);
    await resolve({decisions:[{...policy,treatment:'out_of_scope'}]},422);
    assert.equal((await api('/generation')).scope.unclassifiedCount,2);
    assert(!(await api('/coverage')).discovery.eligible);
    const one=await resolve({decisions:[policy]});
    assert.equal(one.scope.unclassifiedCount,1);
    assert(!(await api('/coverage')).discovery.eligible);
    if(page) {
      await page.reload();
      await page.getByLabel('範囲の確認者').fill(reviewer);
      await page.getByLabel('app/tools/editor.ini の対象外理由').fill(editor.reason);
      const changed=page.waitForResponse(r=>r.url().endsWith('/generation/source-decisions'));
      await page.getByRole('button',{name:'資料判定を保存（1 件）'}).click();
      assert.equal((await changed).status(),200);
      await page.getByText('未判定 0 / 2 件',{exact:false}).waitFor();
    } else await resolve({expectedRevision:one.reviewControl.revision,idempotencyKey:'editor',decisions:[editor]});
    assert.equal((await api('/generation')).scope.unclassifiedCount,0);
    const report=await api('/coverage');
    assert(report.discovery.eligible,JSON.stringify(report.reasons));
    assert.equal(report.formalAllowed,false);
    // A single broad quotation covers both handlers, but is not a decision for either.
    const [publish,preview]=report.discovery.entries;
    assert.deepEqual(report.discovery.entries.map(e=>e.label),['/publish','/preview']);
    for(const e of [publish,preview]) {
      assert.deepEqual(e.candidates,['UC-PUB-01']);
      assert.deepEqual(e.linked,[]);
    }
    const ledger={revision:report.revision,inventoryHash:report.discovery.inventoryHash,reviewer,basis:'テスト用の独立業務一覧',
      expected:['UC-PUB-01'],exclusions:{},bindings:{[publish.id]:['UC-PUB-01']}};
    await api('/coverage',ledger,422);
    await api('/coverage',{...ledger,bindings:{...ledger.bindings,[preview.id]:['UC-MISSING']}},422);
    await api('/coverage',{...ledger,exclusions:{[publish.id]:'同時に除外できない'}},422);
    await api('/coverage',{...ledger,exclusions:{[preview.id]:' '}},422);
    assert(!(await api('/coverage')).discoveryComplete);
    const reason='プレビューは今回の公開処理の対象外';
    if(page){
      await page.goto(origin+'/?run='+runId+'#review');
      const panel=page.locator('#review .audit');
      await panel.locator('summary').first().click();
      const recheck=panel.getByRole('button',{name:'最新の交付条件を再取得'});
      if(await recheck.isVisible()) {
        const refetched=page.waitForResponse(r=>r.url().endsWith('/coverage')&&r.request().method()==='GET');
        await recheck.click();
        assert.equal((await refetched).status(),200);
        await panel.locator('summary').first().click();
      }
      await panel.getByLabel('業務一覧の出典・版').fill(ledger.basis);
      await panel.getByLabel('網羅性の確認者').fill(reviewer);
      await panel.getByRole('button',{name:'確認済み ID を照合候補として入力'}).click();
      const submit=panel.getByRole('button',{name:'この改訂の照合を確定'});
      await panel.getByLabel(/publish → UC-PUB-01/).check();
      assert(await submit.isDisabled());
      await panel.getByLabel(/対象外の理由/).fill(reason);
      assert(await submit.isDisabled());
      await panel.getByLabel(/別途用意した業務一覧と照合/).check();
      assert(await submit.isEnabled());
      const changed=page.waitForResponse(r=>r.url().endsWith('/coverage')&&r.request().method()==='POST');
      await submit.click();
      assert.equal((await changed).status(),200);
      await panel.getByText(/業務一覧と実装入口の照合.*記録済み/).waitFor();
    } else await api('/coverage',{...ledger,exclusions:{[preview.id]:reason}});
    const attested=await api('/coverage');
    assert(attested.formalAllowed);
    assert.deepEqual(attested.discovery.entries.map(e=>e.linked),[['UC-PUB-01'],[]]);
    const issued=await api('/export?kind=handoff&revision='+report.revision);
    const manifest=JSON.parse(execFileSync(process.platform==='win32'?'python':'python3',['-c','import io,sys,zipfile;sys.stdout.buffer.write(zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read())).read("delivery-manifest.json"))'],{input:issued.bytes}));
    assert.deepEqual(manifest.deliveryScope.discoveryCheck.bindings,ledger.bindings);
    assert.equal(manifest.deliveryScope.discoveryCheck.exclusions[preview.id],reason);
    assert.equal(manifest.generationCoverage.fileDispositions.length,2);
    assert.equal(manifest.generationCoverage.unclassifiedCount,0);
    assert.equal((await api('/workflow?revision='+original.revision)).draft.draftId,original.draft.draftId);
    assert.deepEqual((await api('/deliveries/'+limited.deliveryId+'/download')).bytes,limited.bytes);
    assert.equal((await api('/deliveries')).length,2);
    const reedit=await api('/reopen',{expectedRevision:report.revision,idempotencyKey:'edit-final'});
    await api('/draft',{expectedRevision:reedit.revision,idempotencyKey:'save-final',statements:third.draft.statements});
    assert.equal((await api('/generation')).scope.unclassifiedCount,2,'new draft requires new human disposition');
    assert.equal((await api('/coverage')).discoveryComplete,false);
    assert.deepEqual((await api('/deliveries/'+issued.deliveryId+'/download')).bytes,issued.bytes);
    const fresh=await api('/workflow');
    const add={expectedRevision:fresh.revision,idempotencyKey:'missing',reviewer,reason:'公開判定を独立した業務として調査する。',useCaseId:'UC-CHECK-02'};
    const request=(body,status)=>api('/missing-use-case',body,status);
    await request({...add,useCaseId:'UC-PUB-01'},422);
    await request({...add,useCaseId:'bad'},422);
    let added;
    if(page) {
      // Reload after the scripted draft edit so the browser reviews this revision.
      await page.reload();
      const panel=page.locator('#review .audit');
      await panel.locator('summary').first().click();
      await panel.getByLabel('網羅性の確認者').fill(reviewer);
      await panel.getByText('見つかった未復元の用例を同じ調査に追加').click();
      await panel.getByLabel('追加する用例 ID').fill(add.useCaseId);
      const submit=panel.getByRole('button',{name:'同じ Run に追加調査を登録'});
      assert(await submit.isDisabled(),'missing case needs a reason');
      await panel.getByLabel('追加する業務と確認箇所').fill(add.reason);
      assert(await submit.isEnabled());
      // Starting another revision must never strand judgments in the old browser draft.
      const startReview=page.getByRole('button',{name:'照合を開始',exact:true});
      await startReview.click();
      await page.getByLabel('処置',{exact:true}).first().selectOption('rejected');
      const pendingReason=page.locator('.rr-disposition textarea').first();
      const comment='公開の除外条件が未確認です。';
      await pendingReason.fill(comment);
      const nav=page.getByRole('navigation',{name:'ワークフロー'});
      await nav.getByRole('link',{name:'引継ぎパッケージ'}).click();
      await nav.getByRole('link',{name:'証拠・文書レビュー'}).click();
      assert.equal(await pendingReason.inputValue(),comment);
      assert(await submit.isDisabled(),'a new case would invalidate the active human review');
      await page.getByText('改訂操作',{exact:true}).click();
      assert(await page.locator('.rr-admin input[type=checkbox]').isDisabled());
      await page.reload();
      await panel.locator('summary').first().click();
      await panel.getByLabel('網羅性の確認者').fill(reviewer);
      await panel.getByText('見つかった未復元の用例を同じ調査に追加').click();
      await panel.getByLabel('追加する用例 ID').fill(add.useCaseId);
      await panel.getByLabel('追加する業務と確認箇所').fill(add.reason);
      assert(await submit.isDisabled(),'restore or discard the same-tab review before replacing it');
      await startReview.click();
      assert.equal(await pendingReason.inputValue(),comment);
      const close=page.getByRole('button',{name:'照合入力を閉じる'});
      page.once('dialog',d=>d.dismiss());
      await close.click();
      assert(await submit.isDisabled());
      assert.equal(await pendingReason.inputValue(),comment);
      assert.equal((await api('/workflow')).revision,add.expectedRevision);
      page.once('dialog',d=>d.accept());
      await close.click();
      assert(await submit.isEnabled());
      const [response]=await Promise.all([
        page.waitForResponse(r=>r.url().endsWith('/missing-use-case')),submit.click()
      ]);
      assert.equal(response.status(),200);
      const body=response.request().postDataJSON();
      add.idempotencyKey=body.idempotencyKey;
      assert.deepEqual(body,add);
      added=await response.json();
      await page.getByRole('region',{name:'差戻し・留保の再調査'}).waitFor();
    } else added=await request(add);
    assert.deepEqual(await request(add),added,'duplicate action returns the original task');
    await request({...add,idempotencyKey:'stale'},409);
    assert.equal(added.state,'scope_frozen');
    const pending=added.draft.statements.find(s=>s.fields?.useCaseId===add.useCaseId);
    assert.equal(pending.status,'unresolved');
    assert.equal(await resume(),'repair_only');
    const target=(await tool('genzu_get_generation_guide')).revisionRepair;
    assert.deepEqual(target.statementIds,[pending.id]);
    const lease=await tool('genzu_claim_run',{change:{expectedRevision:added.revision,idempotencyKey:'missing-claim'}});
    const pub=added.draft.statements.find(s=>s.fields?.useCaseId==='UC-PUB-01');
    const submit=(row,key,error)=>tool('genzu_submit_draft',{attemptId:lease.attemptId,
      draft:{expectedRevision:lease.workflow.revision,idempotencyKey:key,statements:[row]}},error);
    await submit(pub,'unrelated','invalid_request');
    await submit({...pub,id:pending.id},'changed-identity','invalid_request');
    const repaired={...pub,id:pending.id,fields:{...pub.fields,useCaseId:add.useCaseId,title:'公開条件の再確認'}};
    const {workflow:expanded}=await submit(repaired,'complete-missing');
    assert.equal(expanded.state,'review_ready');
    assert.equal(expanded.draft.statements.filter(s=>s.profileId==='use_case').length,2);
    assert.equal(expanded.draft.statements.find(s=>s.id===pending.id).status,'observed');
    assert(!expanded.review?.decisions.some(d=>d.statementId===pending.id));
    assert(expanded.review?.decisions.some(d=>d.statementId===pub.id&&d.decision==='confirmed'));
    assert(!(await api('/coverage')).formalAllowed);
    const missed=await grade(expanded.revision,add.useCaseId);
    assert.equal(missed.passed,0);
    assert.equal(missed.statementId,null);
    assert.equal(missed.latestDraft.passed,1);
    assert.deepEqual((await api('/deliveries/'+issued.deliveryId+'/download')).bytes,issued.bytes);
    const reopened=await api('/reopen',{expectedRevision:expanded.revision,idempotencyKey:'unknown-recovery-open'});
    const unknown=await api('/draft',{expectedRevision:reopened.revision,idempotencyKey:'unknown-recovery',
      statements:expanded.draft.statements.map(s=>s.id===pending.id?{...s,fields:{...s.fields,writeOutcome:'unknown'}}:s)});
    await api('/review-decisions',{expectedRevision:unknown.revision,idempotencyKey:'unknown-confirm',reviewer,
      decisions:[{statementId:pending.id,decision:'confirmed'}]},422);
    assert.equal((await api('/workflow')).revision,unknown.revision);
    console.log('same Run: 2 recoveries, stale epoch/lease rejected, workflow replay, manual edit retained, per-source review, limited ZIP unchanged, formal receipt OK'+(page?' (Chromium)':' (HTTP only)'));
  } finally {
    if(browser) await browser.close();
    agent?.kill();server?.kill();
    await rm(tmp,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
