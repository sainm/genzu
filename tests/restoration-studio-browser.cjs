// Chromium checks the v0.4 UI even against older binaries: the new APIs are
// intercepted as a test fixture. Import, immutable source quote, and static Web
// serving use the actual server. Shirube exercises the integrated real APIs.
const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const { createInterface } = require('node:readline');
const { mkdtemp, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');
const ROOT=path.join(__dirname,'..');
const API='/api/v1/projects/workspace';
const pin='2'.repeat(64), runId='4'.repeat(64), caseId='8'.repeat(64);
const clickNav=(page,name)=>page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name,exact:true}).click();
async function main(){
  const data=await mkdtemp(path.join(tmpdir(),'genzu-studio-v04-'));
  const server=spawn(path.join(ROOT,'server','target','debug',process.platform==='win32'?'genzu.exe':'genzu'),[],
    {cwd:ROOT,env:{...process.env,GENZU_PORT:'0',GENZU_DATA_DIR:data},stdio:['ignore','pipe','inherit']});
  let browser;
  try{
    const [line]=await once(createInterface({input:server.stdout}),'line');
    const origin=line.replace('Genzu: ','');
    browser=await chromium.launch({executablePath:process.env.CHROMIUM_BIN || undefined,args:['--no-sandbox']});
    const page=await browser.newPage({viewport:{width:1240,height:820}});
    page.setDefaultTimeout(7000);
    const pageErrors=[];
    page.on('pageerror',e=>pageErrors.push(e.message));
    let snapshot, profileRequests=0, started=0, reviewed=0, limited=0;
    let run, generation, workflow;
    await page.route(`**${API}/snapshots`, async route=>{
      if(route.request().method()!=='POST')return route.continue();
      const res=await route.fetch();
      snapshot=await res.json();
      return route.fulfill({response:res});
    });
    await page.route(`**${API}/snapshots/*/project-profile`, route=>{
      profileRequests++;
      const f=snapshot.files[0];
      const evidence=[{sourceId:f.sourceId,relativePath:f.relativePath,startLine:1,endLine:1}];
      return route.fulfill({json:{
        snapshotId:snapshot.snapshotId,scannerVersion:'ui-test',status:'ready',
        coverage:{indexedCount:1,excludedCount:0,unclassifiedCount:0,unavailableCount:0},
        fileKinds:[{kind:'build',count:1}],modules:[{moduleId:'app',label:'application',path:'.',roles:['build'],sourceCount:1}],
        claims:[{claimId:'test',kind:'build',label:'Gradle の設定',status:'declared',evidence}],
        plan:{catalogVersion:'v0.4',entries:[
          {catalogId:'system',book:'technical',title:'システム構成',status:'adopted',reason:'ビルド定義から判定',evidence},
          {catalogId:'batch',book:'technical',title:'バッチ処理設計書',status:'pending',reason:'ジョブ設定未確認',evidence:[]}
        ]},bookPlanRevision:pin
      }});
    });
    await page.route(`**${API}/runs`, route=>{
      if(route.request().method()!=='POST')return route.continue();
      started++;
      const req=route.request().postDataJSON();
      assert.deepEqual(req.studio,{sourceSetIds:[],planRevision:pin});
      run={runId,caseId,bookPlanRevision:pin,input:{snapshotId:snapshot.snapshotId,target:req.target},state:'scope_frozen'};
      return route.fulfill({json:run});
    });
    await page.route(`**${API}/runs/${runId}`, route=>route.fulfill({json:run}));
    await page.route(`**${API}/runs/${runId}/sources`, route=>route.fulfill({json:snapshot}));
    // The Run is mocked; its one-file source quote still comes from the real server.
    await page.route(`**${API}/runs/${runId}/read`, route=>{
      assert.equal(route.request().postDataJSON().sourceId,snapshot.files[0].sourceId);
      return route.continue({url:origin+API+'/snapshots/'+snapshot.snapshotId+'/read'});
    });
    await page.route(`**${API}/runs/${runId}/generation`, route=>{
      if(route.request().method()==='POST'){
        const src=snapshot.files[0].sourceId;
        generation={runId,snapshotId:snapshot.snapshotId,phase:'assembled',units:[],scope:{sourceSetIds:['source-01'],indexedCount:1,excludedCount:0}};
        workflow={runId,snapshotId:snapshot.snapshotId,revision:6,state:'review_ready',
          draft:{draftId:'current',origin:'generated',statements:[
            {id:'ship-1',profileId:'use_case',sectionId:'main',text:'受注を引継ぐ',status:'observed',fields:{useCaseId:'UC-SHIP-01',title:'受注を引継ぐ',rules:'出荷可能な場合に引継ぐ',entry:'POST /ship'},sourceRefs:[{sourceId:src,startLine:1,endLine:1,evidenceId:'a'.repeat(64),side:'implementation'}]},
            {id:'other-2',profileId:'use_case',sectionId:'main',text:'別用例',status:'unresolved',fields:{useCaseId:'UC-OTHER-02',title:'別用例',entry:'POST /other'},sourceRefs:[]},
          ]}};
      }
      return generation?route.fulfill({json:generation}):route.fulfill({status:404,json:{}});
    });
    await page.route(`**${API}/runs/${runId}/workflow`,route=>workflow?route.fulfill({json:workflow}):route.fulfill({status:404,json:{}}));
    // A repair reuses the statement ID, but the graph still points to the
    // prior draft. Only an explicit link to the current draft should count.
    let currentLinked=false;
    await page.route(`**${API}/runs/${runId}/graph`,route=>route.fulfill({json:{
      runId,snapshotId:snapshot.snapshotId,revision:currentLinked?2:1,
      nodes:[{id:'from',label:'承認',kind:'process'},{id:'to',label:'引継ぎ',kind:'process'}],
      edges:[{id:'edge',from:'from',to:'to',relation:'references',status:'observed',evidence:[],
        statementRefs:[{draftId:'older',statementId:'ship-1',workflowRevision:2},
          ...(currentLinked?[{draftId:'current',statementId:'ship-1',workflowRevision:5}]:[])]}]
    }}));
    await page.route(`**${API}/runs/${runId}/workflow?revision=2`,route=>route.fulfill({json:{
      ...workflow,revision:2,draft:{draftId:'older',statements:[{id:'ship-1',text:'旧版の受注引継ぎ'}]}
    }}));
    await page.route(`**${API}/runs/${runId}/coverage`,route=>route.fulfill({json:{
      runId,snapshotId:snapshot.snapshotId,revision:workflow.revision,formalAllowed:false,limitedAllowed:reviewed>0,reasons:['別用例は根拠不足'],
      gaps:Array.from({length:13},(_,i)=>({gapId:'gap-'+i,reason:'未解決項目 '+(i+1),useCaseIds:[],statementIds:['other-2'],blocking:true})),
      rows:[{useCaseId:'UC-SHIP-01',title:'受注を引継ぐ',status:reviewed?'confirmed':'review_pending',evidenceCount:1,profileId:'use_case',statementId:'ship-1'},
        {useCaseId:'UC-OTHER-02',title:'別用例',status:'unresolved',evidenceCount:0,profileId:'use_case',statementId:'other-2'}],
    }}));
    await page.route(`**${API}/runs/${runId}/review-decisions`,route=>{
      const req=route.request().postDataJSON();
      assert(req.idempotencyKey);
      assert.equal(req.expectedRevision,6);
      assert.deepEqual(req.decisions,[{statementId:'ship-1',decision:'confirmed'}]);
      reviewed++;
      workflow={...workflow,revision:7,review:{reviewer:req.reviewer,decisions:req.decisions}};
      return route.fulfill({json:workflow});
    });
    const receiptId='7'.repeat(64), olderId='9'.repeat(64);
    const receipt={deliveryId:receiptId,mode:'limited',revision:7,useCaseIds:['UC-SHIP-01'],sha256:pin,issuedAt:1797116400,bytes:23};
    await page.route(`**${API}/runs/${runId}/deliveries`,route=>route.fulfill({json:limited?[
      receipt,{...receipt,deliveryId:olderId,useCaseIds:['UC-OTHER-01']},
      {...receipt,deliveryId:'6'.repeat(64),useCaseIds:undefined}]:[]}));
    await page.route(`**${API}/runs/${runId}/deliveries/${olderId}/download`,route=>route.fulfill({
      status:200,headers:{'x-genzu-delivery-id':olderId},contentType:'application/zip',body:Buffer.from('earlier zip response')}));
    await page.route(`**${API}/runs/${runId}/deliveries/limited`,route=>{
      assert.deepEqual(route.request().postDataJSON(),{revision:7,useCaseIds:['UC-SHIP-01']});
      limited++;
      return route.fulfill({status:200,headers:{'x-genzu-delivery-id':receiptId},contentType:'application/zip',body:Buffer.from('local test zip response')});
    });
    await page.goto(origin);
    assert.equal(await page.getByRole('heading',{name:'ソースを取り込む'}).count(),1);
    for(const width of [390,820,1240]){
      await page.setViewportSize({width,height:820});
      assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth), 'intake overflow at '+width);
    }
    await page.getByRole('tab',{name:'フォルダー・ファイル',exact:true}).click();
    await page.getByLabel('ファイルを追加').setInputFiles({name:'build.gradle.kts',mimeType:'text/plain',buffer:Buffer.from('plugins { java }\n')});
    await page.getByRole('button',{name:'固定版として保存',exact:true}).click();
    await page.getByRole('heading',{name:'システム鳥瞰と生成計画',exact:true}).waitFor();
    await page.getByText('Gradle の設定',{exact:true}).click();
    assert(profileRequests>=1);
    assert.equal(new URL(page.url()).hash,'#profile');
    assert.equal(await page.getByRole('heading',{name:'ソースを取り込む'}).count(),0);
    await page.getByRole('button',{name:/build.gradle.kts.*1–1 行を表示/}).click();
    const quote=page.getByRole('dialog');
    await quote.getByText('plugins { java }',{exact:true}).waitFor();
    await quote.getByRole('button',{name:'閉じる',exact:true}).click();
    await page.getByText('バッチ処理設計書',{exact:true}).click();
    await page.getByText('ジョブ設定未確認',{exact:true}).waitFor();
    await page.getByRole('button',{name:'設計書一式の作成を始める',exact:true}).click();
    await page.getByRole('link',{name:'一式の草案を開く',exact:true}).click();
    assert.equal(started,1);
    await page.getByText('根拠不足と次の確認（13 件）',{exact:true}).click();
    await page.getByRole('button',{name:'次の課題'}).click();
    await page.getByText('未解決項目 13',{exact:true}).waitFor();
    await page.getByRole('button',{name:'前の課題'}).click();
    await page.getByLabel('記述を検索').fill('POST /other');
    await page.locator('.review-tools output').getByText('1 / 2 件').waitFor();
    await page.getByRole('button',{name:'絞り込みを解除',exact:true}).click();
    await page.locator('.review-tools output').getByText('2 / 2 件').waitFor();
    await page.getByRole('button',{name:'UC-SHIP-01 · 受注を引継ぐ',exact:true}).click();
    await page.getByRole('button',{name:'システム詳細設計書を表示',exact:true}).click();
    await page.getByText('POST /ship',{exact:true}).waitFor();
    assert.equal(await page.getByText('POST /other',{exact:true}).count(),0);
    await page.getByRole('button',{name:'この用例の関係グラフ',exact:true}).click();
    await page.getByText('この用例と固定版の根拠で結ばれた関係は、まだ登録されていません。',{exact:true}).waitFor();
    const graph=page.locator('#graph');
    const edge=graph.getByRole('button',{name:'承認から引継ぎ：参照する（根拠あり）',exact:true});
    assert.equal(await edge.count(),0);
    await graph.getByText(/旧稿の関連（1 件/).click();
    await graph.getByRole('button',{name:'旧稿の記述を確認'}).click();
    await graph.getByText('旧版の受注引継ぎ',{exact:true}).waitFor();
    currentLinked=true;
    await graph.getByRole('button',{name:'再読込',exact:true}).click();
    await edge.click();
    const detail=graph.locator('.bz-detail');
    await detail.getByText(/設計記述: ship-1（改訂 5）/).waitFor();
    assert.equal(await detail.getByText(/設計記述: ship-1（改訂 2）/).count(),0);
    await page.getByRole('link',{name:'同じ用例の照合に戻る',exact:true}).click();
    await page.getByText('POST /ship',{exact:true}).waitFor();
    await page.getByRole('button',{name:'照合を開始',exact:true}).click();
    await page.getByLabel('処置',{exact:true}).selectOption('confirmed');
    await page.getByLabel('確認者名').fill('テスト担当');
    await page.reload();
    await page.getByRole('button',{name:'照合を開始',exact:true}).click();
    await page.getByText(/入力を復元しました/).waitFor();
    assert.equal(await page.getByLabel('確認者名').inputValue(),'テスト担当');
    assert.equal(await page.getByLabel('処置',{exact:true}).inputValue(),'confirmed');
    assert.equal(await page.getByRole('checkbox',{name:'原文と留保の内容を照合しました。',exact:true}).isChecked(),false);
    await page.getByRole('checkbox',{name:'原文と留保の内容を照合しました。',exact:true}).check();
    await page.getByRole('button',{name:'入力した判断を保存',exact:true}).click();
    await page.getByText('保存済みの確認者：テスト担当',{exact:true}).waitFor();
    assert.equal(reviewed,1);
    await clickNav(page,'引継ぎパッケージ');
    await page.getByText('限定交付可能',{exact:true}).waitFor();
    assert.match(await page.locator('.studio-progress [aria-current=step]').innerText(),/人のレビュー/);
    assert.equal(await page.getByRole('button',{name:'正式交付 ZIP',exact:true}).isDisabled(),true);
    await page.getByRole('checkbox',{name:'UC-SHIP-01 · 受注を引継ぐ',exact:true}).check();
    const download=page.waitForEvent('download');
    await page.getByRole('button',{name:'限定交付 ZIP',exact:true}).click();
    assert.equal((await download).suggestedFilename(),'genzu-limited-444444444444-r7-777777777777.zip');
    assert.equal(limited,1);
    await page.getByText('発行済みパッケージ（3 件）',{exact:true}).click();
    const earlier=page.locator('article.rs-claim').filter({hasText:'UC-OTHER-01'});
    await earlier.getByText('999999999999',{exact:true}).waitFor();
    await page.getByText(/旧記録：発行時の範囲/).waitFor();
    const redownload=page.waitForEvent('download');
    await earlier.getByRole('button',{name:/保存済み ZIP/}).click();
    assert.equal((await redownload).suggestedFilename(),'genzu-limited-444444444444-r7-999999999999.zip');
    await page.setViewportSize({width:390,height:850});
    const panel=await page.locator('#deliver').boundingBox();
    assert(panel.x>=0 && panel.x+panel.width<=390);
    // A confirmed UC with a pending shared rule points to the rule, never to the UC's citation.
    const original=workflow;
    const rule={id:'rule-01',profileId:'business_rule',sectionId:'主処理',text:'出荷可否を判定する',
      status:'observed',fields:{ruleId:'BR-SHIP',title:'出荷の許可',condition:'在庫あり',outcome:'出荷を許可'},
      sourceRefs:original.draft.statements[0].sourceRefs};
    workflow={...original,revision:8,draft:{draftId:'current',origin:'generated',statements:[{...original.draft.statements[0],sourceRefs:[]},rule]}};
    const coverageRoute=`**${API}/runs/${runId}/coverage`;
    const ruleCoverage=route=>route.fulfill({json:{runId,snapshotId:snapshot.snapshotId,revision:workflow.revision,
      formalAllowed:false,limitedAllowed:false,reasons:['未確認の共通ルール'],rows:[
        {useCaseId:'UC-SHIP-01',statementId:'ship-1',status:'confirmed',title:'受注を引継ぐ',pendingRuleIds:['BR-SHIP']},
        {statementId:rule.id,profileId:'business_rule',title:rule.fields.title,status:'review_pending',evidenceCount:1}]}});
    await page.route(coverageRoute,ruleCoverage);
    await page.goto(origin+'/?run='+runId+'#review');
    const priority=page.getByRole('region',{name:'優先して確認する記述'});
    await priority.getByRole('heading',{name:/BR-SHIP.*出荷の許可/}).waitFor();
    assert.match(await priority.innerText(),/UC-SHIP-01/);
    assert.match(await priority.innerText(),/照合が済んでいません/);
    assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'review mobile overflow');
    if(process.env.GENZU_PREVIEWS)await page.screenshot({path:path.join(process.env.GENZU_PREVIEWS,'priority-mobile.png')});
    await page.setViewportSize({width:1360,height:900});
    if(process.env.GENZU_PREVIEWS)await page.screenshot({path:path.join(process.env.GENZU_PREVIEWS,'priority-review.png')});
    const proof=priority.getByRole('button',{name:/原文を開く.*build.gradle.kts.*1–1/});
    await proof.press('Enter');
    await page.getByRole('dialog').getByText('plugins { java }',{exact:true}).waitFor();
    await page.keyboard.press('Escape');
    await page.waitForFunction(()=>document.activeElement?.textContent?.includes('原文を開く'));
    await priority.getByRole('button',{name:'対象の記述を照合する'}).press('Enter');
    await page.waitForSelector('.compare-mode .rr-card:focus');
    assert.equal(new URL(page.url()).searchParams.get('focus'),rule.id);
    assert.equal(await page.getByLabel('処置',{exact:true}).inputValue(),'','never pre-authorize a decision');
    assert.equal(reviewed,1);
    await page.getByRole('button',{name:'照合入力を閉じる'}).click();
    await page.unroute(coverageRoute,ruleCoverage);
    // A valid implementation quote on another field cannot be used to fill the missing transaction reference.
    const item={...original.draft.statements[0],
      fields:{...original.draft.statements[0].fields,writeOutcome:'verified',retryPolicy:'verified',retryWhen:'応答途絶なら直ちに再送する。'},
      claimEvidence:Object.fromEntries(
      ['workflow','entry','processing','rules','exceptions','data','failure','writeOutcome','retryPolicy','retryWhen'].map(k=>[k,['a'.repeat(64)]]))};
    workflow={...original,revision:9,state:'review_ready',review:null,draft:{draftId:'current',origin:'generated',statements:[item]}};
    let outOfDate=true;
    const missingClaim=route=>route.fulfill({json:{runId,snapshotId:snapshot.snapshotId,revision:outOfDate?8:9,
      formalAllowed:false,limitedAllowed:false,reasons:['用例に根拠不足'],rows:[
        {statementId:item.id,useCaseId:item.fields.useCaseId,title:item.fields.title,profileId:'use_case',
         status:'review_pending',claimIssue:'項目別の引用を確認してください。'}]}});
    await page.route(coverageRoute,missingClaim);
    await page.goto(origin+'/?run='+runId+'#review');
    const retry=page.getByRole('button',{name:'照合状況を再取得'});
    await retry.waitFor();
    assert.equal(await priority.count(),0,'old revision cannot suggest the wrong source');
    outOfDate=false;
    await retry.click();
    await priority.getByText('トランザクション・ロック',{exact:true}).waitFor();
    assert.equal(await priority.getByRole('button',{name:/原文を開く/}).count(),0);
    await priority.getByRole('button',{name:'対象の記述を照合する'}).click();
    await page.getByRole('button',{name:'システム詳細設計書を表示',pressed:true}).waitFor();
    assert(await page.getByLabel('処置',{exact:true}).locator('option[value="confirmed"]').evaluate(option=>option.disabled));
    await page.getByRole('button',{name:'照合入力を閉じる'}).click();
    const preview=page.locator('#review .rr-card').filter({hasText:'UC-SHIP-01'}).first();
    await preview.getByText(/再送保留（安全上の注意）/).waitFor();
    assert.doesNotMatch(await preview.innerText(),/直ちに再送する|条件付きで再実行可|更新結果の判定方法を確認済み/);
    await page.unroute(coverageRoute,missingClaim);
    workflow=original;
    // An otherwise eligible Run still requires an independent human inventory.
    let check=null;
    await page.route(`**${API}/runs/${runId}/coverage`,async route=>{
      if(route.request().method()==='POST'){
        check=route.request().postDataJSON();
        assert.equal(check.revision,workflow.revision);
        assert.deepEqual(check.expected,['UC-SHIP-01']);
        assert.deepEqual(check.exclusions,{'unused':'テスト専用'});
      }
      return route.fulfill({json:{runId,snapshotId:snapshot.snapshotId,revision:workflow.revision,
        formalAllowed:!!check,limitedAllowed:true,discoveryComplete:!!check,reasons:[],rows:[],
        discovery:{eligible:true,inventoryHash:pin,confirmed:['UC-SHIP-01'],incomplete:false,
          duplicates:[],check,entries:[{id:'unused',label:'sample',kind:'screen',path:'test.jsp',line:1,linked:[]}]}}});
    });
    await page.goto(origin+'/?run='+runId+'#review');
    await page.getByRole('button',{name:'業務一覧の照合へ'}).click();
    await page.getByLabel('業務一覧の出典・版').fill('業務一覧 1');
    await page.getByLabel('網羅性の確認者').fill('担当者');
    const expected=page.getByLabel(/業務一覧の用例 ID/);
    await expected.fill('UC-MISSING');
    const attest=page.getByRole('button',{name:'この改訂の照合を確定'});
    assert(await attest.isDisabled());
    await expected.fill('UC-SHIP-01');
    assert(await attest.isDisabled());
    await page.getByLabel(/対象外の理由/).fill('テスト専用');
    await attest.click();
    await page.getByText(/業務一覧と実装入口の照合.*記録済み/).waitFor();
    await clickNav(page,'引継ぎパッケージ');
    await page.getByText('正式交付可能',{exact:true}).waitFor();
    // Large draft, using the same UI contract fixture; no model required.
    workflow.revision++;
    workflow.draft.statements=Array.from({length:500},(_,i)=>({
      ...workflow.draft.statements[0],id:'line-'+i,fields:{useCaseId:'UC-'+i,title:'個別用例 '+i}
    }));
    await page.setViewportSize({width:1280,height:820});
    await page.goto(origin+'/?run='+runId+'#review');
    await page.locator('.review-tools output').getByText('500 / 500 件',{exact:true}).waitFor({timeout:20000});
    const start=Date.now();
    await page.getByLabel('記述を検索').fill('UC-499');
    await page.locator('.review-tools output').getByText('1 / 500 件',{exact:true}).waitFor();
    console.log('500 row filter including automation, ms:',Date.now()-start);
    assert.deepEqual(pageErrors,[]);
    console.log('Passed: auto overview, catalog plan, exact evidence, one run, use-case workspace focus, incremental review and gated limited delivery.');
  }finally{
    await browser?.close();
    if(server.exitCode===null&&server.signalCode===null){const exit=once(server,'exit');server.kill();await exit;}
    await rm(data,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1});
