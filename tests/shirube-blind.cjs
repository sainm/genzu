// Reviewer-side regression only: never send the benchmark or answers to the model.
const assert=require('node:assert/strict');
const {execFileSync}=require('node:child_process');
const path=require('node:path');
const file=path.join(__dirname,'shirube-live.py');

function preflight(base,runId,snapshotId){
  const common=['--run-id',runId,'--port',new URL(base).port];
  const check=JSON.parse(execFileSync('python3',[file,'preflight',...common]));
  assert.equal(check.snapshotId,snapshotId);
  assert.equal(check.modelVerified,false);
  assert.equal(check.status,'preflight_only');
  // A different synthetic trial will test the aborted path via HTTP.
}

async function largeReview(call,route,revision) {
  // 100 explanations plus the original rubric exceed the endpoint limit; the
  // second request must reference the immutable score instead of resending it.
  const checks=Array.from({length:100},(_,i)=>({
    id:'rule-'+i,label:'確認',fields:['rules'],allOf:[['任意']],
    forbidden:Array(4).fill('z'.repeat(508)),
    proofs:[{path:'ReleasePolicy.java',contains:'OPEN_FINDING'}]
  }));
  const input={revision,useCaseId:'UC-PUB-01',client:'synthetic',model:'test',mode:'live',
    traceSha256:'4'.repeat(64),rubric:{name:'試験用',checks}};
  assert(Buffer.byteLength(JSON.stringify(input))<240*1024);
  const result=await call(route,input);
  const review={evaluationId:result.evaluationId,reviewer:'試験',traceVerified:true,
    decisions:Object.fromEntries(checks.map(c=>[c.id,{accepted:false,reason:'判'.repeat(170)}]))};
  assert(Buffer.byteLength(JSON.stringify({...input,review}))>256*1024);
  const reviewed=await call(route,{revision,review,recordId:result.recordId});
  assert.equal(reviewed.rubricSha256,result.rubricSha256);
  assert.equal(reviewed.semanticAcceptance,'rejected');
  assert.equal(Object.keys(reviewed.review.decisions).length,100);
}

async function reviewForm(page,panel){
  // Drive the operator flow with a clearly marked synthetic log. No model is run.
  await panel.getByRole('combobox',{name:'試験区分'}).selectOption('live');
  await panel.getByLabel('クライアントの版').fill('synthetic');
  await panel.getByLabel('実行したモデル・版').fill('synthetic fixture only');
  await panel.getByLabel('生成時間（秒）').fill('60');
  await panel.getByLabel('障害・補足',{exact:false}).fill('合格判定に使わない');
  await panel.locator('input[type=file]').setInputFiles({name:'fixture.txt',mimeType:'text/plain',buffer:Buffer.from('synthetic')});
  await panel.getByRole('button',{name:'初回草案を評価'}).click();
  await panel.getByText(/機械照合 2 \/ 11 項目一致.*確認待ち/).waitFor({timeout:5000});
  for(const item of await panel.locator('.iv-list article').all()){
    await item.getByLabel('意味の判定').selectOption('false');
    await item.getByLabel('根拠と判定理由').fill('自動テスト・実機対象外');
  }
  for(const title of ['業務仕様書','システム詳細設計書']){
    const details=panel.locator('details').filter({hasText:title+'のみ'});
    await details.locator('summary').click();
    await details.getByLabel('読者名',{exact:false}).fill(title+'担当');
    await details.getByLabel('確認時間（分）').fill('2');
    for(const item of await details.locator('article').all()){
      await item.getByLabel('この一冊で回答できたか').selectOption('false');
      await item.getByLabel('回答と該当箇所または不足理由').fill('動作確認のみ');
    }
  }
  await panel.getByLabel('評価者',{exact:true}).fill('試験用');
  await panel.getByLabel('元の実行記録で',{exact:false}).check();
  const submitted=page.waitForResponse(r=>r.url().endsWith('/evaluations')&&r.request().method()==='POST');
  await panel.getByRole('button',{name:'人の評価を記録'}).click();
  const response=await submitted;
  assert.equal(response.status(),200);
  assert(!response.request().postDataJSON().rubric);
  const reviewed=await response.json();
  assert.equal(reviewed.semanticAcceptance,'rejected');
  assert.equal(reviewed.reading.technical.minutes,2);
  assert.equal(reviewed.reading.blindVerified,false);
}

async function exercise({page,evalPanel,call,runPath,revision,sourceOnly,base,snapshotId}){
  const route=runPath+'/evaluations';
  const {blindSuite:suiteId}=await call(route);
  const fixture={suiteId,revision,mode:'fixture',client:'test',model:'scripted'};
  if(!sourceOnly){
    assert.equal(suiteId,null);
    await call(route,{...fixture,suiteId:'f'.repeat(64)},422);
    return;
  }
  assert.match(suiteId,/^[0-9a-f]{64}$/);
  await call(route,{...fixture,suiteId:'f'.repeat(64)},422);
  const full=await call(route,fixture);
  assert.equal(full.semanticAcceptance,'fixture_only');
  assert.equal(full.generatedUseCases,2);
  assert.equal(full.scenariosTotal,5);
  assert.equal(full.scenariosPassed,1);
  assert.equal(full.total,11);
  assert.equal(full.passed,2);
  assert.equal(full.unlocated,8);
  assert.equal(full.checks.find(c=>c.id==='block').useCaseId,'UC-PUB-01');
  assert.equal(full.checks.find(c=>c.id==='retest').passed,false);
  assert(!full.mechanicalPass);
  assert(!full.onePrompt);
  const select=evalPanel.getByRole('button',{name:'Shirube 全5業務を一括評価'});
  await select.click();
  await evalPanel.getByRole('button',{name:'初回草案を評価'}).click();
  await evalPanel.getByText(/機械照合 2 \/ 11 項目一致/).waitFor({timeout:5000});
  await evalPanel.locator('.iv-metrics').getByText('1 / 5',{exact:true}).waitFor({timeout:5000});
  assert.equal(await evalPanel.getByRole('button',{name:'人の評価を記録'}).count(),0);

  // Emulate client metadata on isolated scripted records only. A fully
  // affirmative human form cannot convert omissions into acceptance.
  const execution={clientVersion:'synthetic',launch:'test',promptCount:1,resumeCount:0,elapsedSeconds:3,note:'モデル未使用'};
  const mock={...fixture,mode:'live',traceSha256:'2'.repeat(64),execution};
  await call(route,{...mock,traceSha256:require('node:crypto').createHash('sha256').digest('hex')},422);
  await call(route,{...mock,execution:undefined},422);
  await call(route,{...mock,mode:'aborted'},422);
  const retry=await call(route,{...mock,execution:{...execution,resumeCount:1}});
  assert.equal(retry.onePrompt,false);
  const graded=await call(route,mock);
  assert(graded.onePrompt);
  assert.equal(graded.semanticAcceptance,'pending_review');
  const decisions=items=>Object.fromEntries(items.map(x=>[x.id,{accepted:true,reason:'試験用'}]));
  const review={evaluationId:graded.evaluationId,reviewer:'機能検証',traceVerified:true,decisions:decisions(graded.checks)};
  const reader={reviewer:'業務読者',minutes:1,decisions:decisions(graded.scenarios)};
  const reading={business:reader,technical:{...reader,reviewer:'技術読者'},blindVerified:true,criticalErrors:0};
  const record={revision,recordId:graded.recordId,review,reading};
  await call(route,{...record,recordId:full.recordId},409);
  await call(route,{...record,reading:undefined},422);
  await call(route,{...record,reading:{...reading,technical:reader}},422);
  const result=await call(route,record);
  assert.equal(result.semanticAcceptance,'rejected');
  assert.equal(result.gradedRecordId,graded.recordId);
  assert.equal(result.draftSha256,graded.draftSha256);
  assert.equal((await call(runPath+'/workflow')).revision,revision);

  await reviewForm(page,evalPanel);
  await largeReview(call,route,revision);
  const failed=await call('/runs',{snapshotId,target:'中断検証',idempotencyKey:'blind-aborted',studio:{sourceSetIds:[]}});
  await call('/runs/'+failed.runId+'/generation',{});
  const aborted=JSON.parse(execFileSync('python3',[file,'abort','--run-id',failed.runId,'--port',new URL(base).port,
    '--snapshot-id',snapshotId,'--client','test','--client-version','synthetic','--reason','接続不可',
    '--launch','test','--seconds','1','--prompts','0']));
  assert.equal(aborted.semanticAcceptance,'aborted');
  assert.equal(aborted.scenariosTotal,5);
  assert.equal(aborted.passed,0);
  assert.equal(aborted.total,11);
  console.log(JSON.stringify({suite:'shirube-blind',fixture:true,matchedBranches:full.passed,total:full.total,
    scenarios:full.scenariosPassed,outOf:full.scenariosTotal,aborted:aborted.semanticAcceptance}));
}
module.exports={preflight,exercise};
