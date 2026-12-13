/* Actual Shirube archive, real Chromium/Web + stdio MCP + human-review gate.
 * GENZU_SHIRUBE_DIR: sibling genzu-samples checkout; pin is intentional.
 * The scripted Agent here supplies fixture prose, not real model generation.
 */
const assert=require('node:assert/strict');
const {spawn,execFileSync}=require('node:child_process');
const {createInterface}=require('node:readline');
const {once}=require('node:events');
const {mkdtemp,readFile,writeFile,rm}=require('node:fs/promises');
const {tmpdir}=require('node:os');
const path=require('node:path');
const {chromium}=require('playwright');
const root=path.resolve(__dirname,'..');
const source=process.env.GENZU_SHIRUBE_DIR||path.resolve(root,'../genzu-samples');
const pin='d38a623de7ee6dfa9e052cd9c8de5a34613c77fd';
const sourceOnly=process.env.GENZU_SHIRUBE_SOURCE_ONLY==="1";
const project='/api/v1/projects/workspace';
const exe=path.join(root,'server/target/debug',process.platform==='win32'?'genzu.exe':'genzu');
const sourceCache=new Map();
const getText=(file)=>{
 if(!sourceCache.has(file.relativePath))sourceCache.set(file.relativePath,
  execFileSync('git',['show',pin+':'+file.relativePath],{cwd:source,encoding:'utf8'}).split(/\r?\n/));
 return sourceCache.get(file.relativePath);
};
const waitExit=async(proc)=>{
 if(proc?.exitCode===null && proc.signalCode===null){const exited=once(proc,'exit');proc.kill();await exited;}
};
async function main(){
 const tmp=await mkdtemp(path.join(tmpdir(),'genzu-shirube-book-'));
 const data=path.join(tmp,'data');
 const env={...process.env,GENZU_DATA_DIR:data,GENZU_PORT:'0'};
 const archive=path.join(tmp,'shirube.zip');
 if(sourceOnly)execFileSync('python3',[path.join(root,'tests/shirube-live.py'),'prepare',source,archive]);
 else execFileSync('git',['archive','--format=zip','-o',archive,pin,'samples/shirube'],{cwd:source});
 let server,agent,browser;
 try{
  server=spawn(exe,[],{cwd:root,env,stdio:['ignore','pipe','inherit']});
  const [line]=await once(createInterface({input:server.stdout}),'line');
  const base=line.replace('Genzu: ','');
  const headers={'X-Genzu-Local':'1'};
  async function call(p,body,expected=200){
   const res=await fetch(base+project+p,{headers:{...headers,...(body===undefined?{}:{'Content-Type':'application/json'})},
    ...(body===undefined?{}:{method:'POST',body:JSON.stringify(body)})});
   assert.equal(res.status,expected,p+' '+(res.ok?'':await res.text()));
   return res.ok && res.headers.get('content-type').includes('application/zip')?Buffer.from(await res.arrayBuffer()):res.ok?await res.json():null;
  }
  browser=await chromium.launch({executablePath:process.env.CHROMIUM_BIN||undefined,args:['--no-sandbox']});
  const page=await browser.newPage();
  await page.goto(base);
  await page.getByRole('tab',{name:'ZIP',exact:true}).click();
  await page.getByText('文字コード・版・資料群の設定（任意）',{exact:true}).click();
  const zipForm=page.locator('form').filter({has:page.getByLabel('ZIP ファイル',{exact:true})});
  await zipForm.getByText('取得済み ZIP の版を手入力する（任意）',{exact:true}).click();
  await zipForm.getByLabel('バージョン管理').selectOption('git');
  await zipForm.getByLabel('Git コミット ID').fill(pin);
  await page.getByLabel('ZIP ファイル',{exact:true}).setInputFiles(archive);
  await page.getByRole('button',{name:'ZIP を取り込む'}).click();
  await page.getByRole('status').getByText('ZIP の資料を固定版に保存しました。',{exact:true}).waitFor();
  await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
  const [snapshotId]=await call('/snapshots');
  const snapshot=await call('/snapshots/'+snapshotId);
  assert.equal(snapshot.files.length,sourceOnly?109:115);
  if(sourceOnly)assert(!snapshot.files.some(f=>/\/(?:docs|test)\/|readme/i.test(f.relativePath)));
  const expectedOrigins=[{sourceSetId:'archive-01',system:'git',revision:pin}];
  assert.deepEqual(snapshot.vcsOrigins,expectedOrigins);
  await page.getByText('バージョン詳細',{exact:true}).click();
  await page.getByText(pin,{exact:true}).waitFor();
  await page.getByText('調査範囲の指定・Run の手動操作',{exact:true}).click();
  await page.getByLabel('調査対象').fill('Shirube 設計変更の品質審査');
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'システム鳥瞰・生成計画',exact:true}).click();
  if(!sourceOnly) {
    await page.getByText(/業務資料の指定（任意）/).click();
    await page.getByRole('checkbox',{name:/docs\/design-change-ja\.md/}).check();
  }
  const planned=page.waitForResponse(r=>r.url().endsWith('/generation')&&r.request().method()==='POST'&&r.ok());
  await page.getByRole('button',{name:'設計書一式の作成を始める'}).click();
  const planUrl=new URL((await planned).url()).pathname;
  const runId=planUrl.split('/').slice(-2)[0];
  const runPath='/runs/'+runId;
  const plan=await call(runPath+'/generation');
  if(sourceOnly)require('./shirube-blind.cjs').preflight(base,runId,snapshotId);
    const frozenPlan=await call(runPath+'/book-plan');
  assert.equal(frozenPlan.snapshotId,snapshotId);
  assert.deepEqual(frozenPlan.businessDocumentIds??[],sourceOnly?[]:[snapshot.files.find(f=>f.relativePath.endsWith('/docs/design-change-ja.md')).sourceId]);
  assert.match(frozenPlan.planRevision,/^[a-f0-9]{64}$/);
  assert.equal(plan.snapshotId,snapshotId);
  assert.equal(plan.scope.indexedCount,snapshot.files.length);
  assert(plan.plannedProfiles.includes('screen_spec')&&plan.plannedProfiles.includes('database'));
  await call(runPath+'/generation/assemble',{},409);

  agent=spawn(exe,['mcp'],{cwd:tmp,env,stdio:['pipe','pipe','inherit']});
  const wire=createInterface({input:agent.stdout})[Symbol.asyncIterator]();
  let seq=0;
  async function rpc(method,params={},notification=false){
   const id=++seq;
   agent.stdin.write(JSON.stringify({jsonrpc:'2.0',method,params,...(notification?{}:{id})})+'\n');
   if(notification)return;
   const msg=JSON.parse((await wire.next()).value);
   assert.equal(msg.id,id);return msg;
  }
  await rpc('initialize',{protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'shirube-scripted-agent',version:'1'}});
  await rpc('notifications/initialized',{},true);
  async function tool(name,args={}){
   const r=await rpc('tools/call',{name,arguments:{runId,...args}});
   assert(r.result&&!r.result.isError,JSON.stringify(r));
   return r.result.structuredContent;
  }
  assert.deepEqual((await tool('genzu_get_run')).declaredVcsOrigins,expectedOrigins);
  const links=[];
  for(let cursor=0;cursor!==null;){
   const structure=await tool('genzu_read_structure',{page:cursor});
   assert.equal(structure.page,cursor);
   assert.equal(structure.analysisTruncated,false);
   const indexed=Object.fromEntries([...structure.anchors,...structure.contextAnchors].map(x=>[x.anchorId,x]));
   for(const link of structure.links){
    const from=indexed[link.fromAnchorId],to=indexed[link.toAnchorId];
    assert(from&&to&&link.status==='candidate');
    links.push({...link,from,to});
   }
   assert(structure.nextPage===null||structure.nextPage===cursor+1);
   cursor=structure.nextPage;
  }
  assert(links.some(x=>x.kind==='thymeleaf_form_route'&&x.from.relativePath.endsWith('publication.html')&&x.to.relativePath.endsWith('ChangeReleaseController.java')));
  assert(links.some(x=>x.kind==='java_typed_call'&&x.from.relativePath.endsWith('ChangeReleaseService.java')&&x.to.relativePath.endsWith('ReleasePolicy.java')));
  assert(links.some(x=>x.kind==='literal_sql_table'&&x.to.value==='change_release'));
  let graphRevision=0;
  for(const edge of [
   links.find(x=>x.kind==='thymeleaf_form_route'&&x.from.relativePath.endsWith('publication.html')&&x.to.relativePath.endsWith('ChangeReleaseController.java')),
   links.find(x=>x.kind==='java_typed_call'&&x.from.relativePath.endsWith('ChangeReleaseService.java')&&x.to.relativePath.endsWith('ReleasePolicy.java')),
   links.find(x=>x.kind==='literal_sql_table'&&x.to.value==='change_release'),
  ]){
   const graph=await call(runPath+'/graph/import',{expectedRevision:graphRevision,candidateId:edge.candidateId});
   graphRevision=graph.revision;
   assert(graph.edges.some(x=>x.structureCandidateId===edge.candidateId&&x.status==='candidate'));
  }
  const promptURL=new URL(await page.getByRole('link',{name:'Copilot でこの Run を開く',exact:true}).getAttribute('href'));
  assert(promptURL.searchParams.get('prompt').includes(runId));
  await page.getByText('Agent の受付待ち',{exact:true}).waitFor();
  const bundled=await tool('genzu_get_generation_guide');
  assert.equal(bundled.runId,runId);
  assert.equal(bundled.snapshotId,snapshotId);
  assert(bundled.skill.includes('genzu_assemble_generation'));
  assert(bundled.templates.profiles.some(p=>p.profileId==='use_case'));
  const find=(suffix)=>{const f=snapshot.files.find(x=>x.relativePath.endsWith(suffix));assert(f,suffix);return f;};
  async function evidence(f,start,end=start,side='implementation'){
   const args={sourceId:f.sourceId,startLine:start,endLine:end};
   const e=(await tool('genzu_read_source',args)).evidence;
   assert.equal(e.snapshotId,snapshotId);
   assert.equal(e.excerpt,getText(f).slice(start-1,end).join('\n'));
   return {...args,evidenceId:e.evidenceId,side};
  }
  const lineAt=(f,term)=>{const n=getText(f).findIndex(line=>line.includes(term))+1;assert(n,term);return n;};
  const matching=async(f,term,side)=>evidence(f,lineAt(f,term),lineAt(f,term),side);
  const files=Object.fromEntries(snapshot.files.map(x=>[x.sourceId,x]));
  const release=find('/publication.html'), controller=find('/ChangeReleaseController.java'),
    service=find('/ChangeReleaseService.java'), rules=find('/ReleasePolicy.java'), ddl=find('/db/h2/ddl.sql'),
    design=sourceOnly?null:find('/docs/design-change-ja.md'), fix=find('/ChangeRemediationService.java');
  const rp=await evidence(release,lineAt(release,'公開判定・追跡'),lineAt(release,'この版を公開')),
    ct=await evidence(controller,lineAt(controller,'@RequestMapping("/changes/{id}/publication")'),lineAt(controller,'service.publish(')),
    sv=await matching(service,'changes.publish('), rule=await matching(rules,'OPEN_FINDING'),
    spec=design?[await matching(design,'公開には、確定済み','business')]:[], fs=await matching(fix,'FindingStatus.CLOSED');
  let partialObserved=false,unitCount=0;
  for(;;){
   const claimed=await tool('genzu_claim_generation_unit');
   const u=claimed.unit;
   if(!u)break;
   unitCount++;
   if(unitCount===1)await page.getByText('Agent が作業を取得済み',{exact:true}).waitFor();
   const rows=[];
   const make=(text,fields,refs,section=u.sectionId)=>rows.push({id:'row-'+(rows.length+1),profileId:u.profileId,sectionId:section,text,
     ...(fields?{fields}:{}),status:'observed',sourceRefs:refs});
   const belongs=f=>u.sourceIds.includes(f.sourceId);
   const take=u.sourceIds.map(x=>files[x]);
   if(u.profileId==='book_overview'){
    assert(claimed.generation.units.every(x=>['book_overview','technical_overview','use_case'].includes(x.profileId)||['completed','blocked'].includes(x.status)));
    make('設計変更を起案し、根拠のある修訂版だけを公開する。',{
     purpose:'設計書の修訂と品質判断を、同じ変更番号で追跡できるようにする。',
     actors:'起案者は章と理由を登録する。確認担当はチェックを実施し、修正担当は指摘を修正する。別の担当が版を承認し、公開担当が交付する。',
     workflow:'修訂を登録して版を確定する。必須チェックを実施し、不合格は担当者を割り当てて対応・再試験する。版別レビュー後、公開判定を実行する。',
     rules:'版が確定しており、必須チェックと同じ版の承認が揃い、未完了の指摘がないときだけ公開する。',
     exceptions:'必須チェックが不合格、未処理の指摘が残る、基準版が古い場合は公開を止める。外部配付の運用はこの資料から確定できない。',
    },[...spec,rule,fs,sv]);
   }else if(u.profileId==='technical_overview'){
    make('Web の画面と変更領域のサービスが設計書の公開を処理する。',{
     architecture:'Thymeleaf と Spring MVC の Web モジュールから、変更管理ドメインを呼び出す。',
     components:'Controller は受付、ChangeReleaseService は判定とトランザクション、ReleasePolicy は条件判定を担当する。',
     sharedServices:'公開は設計書単位のロックと版管理を利用する。',
     boundaries:'H2 DDL を照合した。外部配付は範囲外。運用環境の設定は未確認。'
    },[ct,sv,rule]);
   }else if(u.profileId==='use_case'){
    const policyRange=await evidence(rules,lineAt(rules,'for (Check check : checks)'),lineAt(rules,'return List.copyOf'));
    const serviceRange=await evidence(service,lineAt(service,'@Transactional'),lineAt(service,'changes.publish(')+1);
    const repository=find('/ChangeRepository.java');
    const insertRange=await evidence(repository,lineAt(repository,'void publish('),lineAt(repository,'INSERT INTO change_release')+2);
    const dbRange=await evidence(ddl,lineAt(ddl,'CREATE TABLE change_release'),lineAt(ddl,'CREATE TABLE change_release')+11);
    const sampleData={useCaseId:'UC-PUB-01',title:'承認済みの修訂版を公開する',
     businessBasis:sourceOnly?'implementation':'documented',actors:'確認担当者は品質チェックを実施する。修正担当者は指摘事項に対応し、公開担当者は公開条件の充足を確認して公開を実行する。',
     preconditions:'公開対象の版を特定し、当該版の品質チェック結果、指摘事項および承認状況を確認できること。',
     postconditions:'すべての公開条件を満たした場合に限り、対象版の公開記録が 1 件追加される。',
     readSet:'現行版の必須チェック項目と実行結果、指摘の対応状況、承認情報を参照する。',
     writeSet:'公開条件を満たす場合、change_release に対象版の公開記録を 1 件登録する。',
     writeOutcome:'verified',reconcileBy:'変更申請番号と対象版',reconcileAt:'「公開判定・追跡」で公開版と担当者を確認する。必要なら変更申請ごとの公開記録（申請番号と版の組合せは一意）を照合する。',
     retryPolicy:'prohibited',retryWhen:'応答途絶時の安全措置として再送を止める。公開記録があれば完了と扱い、なければ処理中の可能性もあるため公開担当者に照会する。',
     normalCondition:'必須チェックに合格し、現行版が承認済みである。再試験に合格し、最後の指摘を CLOSED に変更した後、公開を実行する。',
     normalExpected:'対象版の公開記録が change_release に 1 件追加される。',
     errorCondition:'必須チェックが合格、現行版が承認済みの状態で、任意チェックに起因する指摘を OPEN、READY の順に設定し、それぞれ公開を実行する。',
     errorExpected:'いずれも OPEN_FINDING を理由に公開が拒否され、対象版の公開記録は増加しない。',
     workflow:'対象版を確定し、必須チェックの合格と現行版の承認を確認する。すべての指摘事項を解消した後、公開記録を登録する。',
     rules:'必須チェックに合格し、現行版が承認済みであっても、任意チェックの不合格に起因する指摘が未完了の場合は公開を許可しない。',
     exceptions:'修正後に再試験を行い、合格を確認する。該当する指摘を完了状態に更新し、公開処理を再実行する。',
     entry:'POST /changes/{id}/publication を呼び出す。コントローラーは対象版（rev）と公開担当者（publisher）を受け付ける。',
     processing:'対象版の公開条件を再評価する。必須チェックの不合格（CHECK_FAILED）と未完了の指摘（OPEN_FINDING）を個別に判定する。必須チェックに合格しても、任意チェックに起因する指摘が未完了であれば OPEN_FINDING と判定する。',
     data:'現行版のチェック項目、実行結果、指摘および承認情報を取得する。公開条件をすべて満たす場合に限り、change_release に 1 件登録する。',
     transaction:'サービス層の @Transactional 適用範囲内で変更と設計書をロックし、公開条件を再検証する。',
     failure:'公開条件を満たさない場合は RELEASE_BLOCKED とし、最初に検出した理由を返す。公開記録の INSERT は実行しない。',
     regression:'必須チェック合格・現行版承認済みを前提とする。任意チェックに係る指摘が OPEN または READY の場合は公開記録が追加されず、再試験合格後に CLOSED となった場合は 1 件追加されることを確認する。'
    };
    make('公開の判定・対応を両冊で照合する。',sampleData,[...spec,ct,rp,policyRange,serviceRange,insertRange,dbRange,fs]);
    const cite=(...refs)=>refs.map(ref=>ref.evidenceId);
    rows.at(-1).claimEvidence={
      workflow: cite(policyRange,serviceRange), entry: cite(ct), processing: cite(policyRange,serviceRange),
      rules: cite(...spec,policyRange), exceptions: cite(policyRange,fs),
      preconditions: cite(policyRange), postconditions: cite(serviceRange,insertRange,dbRange),
      data: cite(serviceRange,insertRange,dbRange), readSet: cite(serviceRange,policyRange),
      writeSet: cite(serviceRange,insertRange,dbRange), transaction: cite(serviceRange), failure: cite(policyRange,serviceRange),
      writeOutcome: cite(serviceRange,insertRange,dbRange), reconcileBy: cite(serviceRange,insertRange,dbRange), reconcileAt: cite(rp,insertRange,dbRange),
      retryPolicy: cite(serviceRange,insertRange,dbRange), retryWhen: cite(serviceRange,insertRange,dbRange),
      normalCondition: cite(policyRange,fs), normalExpected: cite(serviceRange,insertRange,dbRange),
      errorCondition: cite(policyRange), errorExpected: cite(policyRange,serviceRange)
    };
    make('外部配付の設定を確認できない。',{useCaseId:'UC-EXT-01',title:'公開後の外部配付'},[],u.sectionId);
    rows.at(-1).status='unresolved';
    rows.at(-1).reason=sourceOnly?'この固定版から外部配付の実装を確認できない。':'この固定版には外部配付の実装資料が含まれない。設計記載上は対象外。';
   }else if(u.profileId==='screen_spec'){
    for(const f of take){
     const ls=getText(f);const h=ls.findIndex(x=>/<h1[ >]/.test(x));if(h<0)continue;
     const name=ls[h].match(/<h1[^>]*>([^<]+)<\/h1>/)?.[1]?.trim()||f.relativePath.split('/').slice(-2).join('/');
     make('入口と表題を原文の画面定義に照合：'+name,{screenId:f.relativePath.split('/').slice(-3).join('/'),screenName:name},[await evidence(f,h+1)],'image');
    }
    if(belongs(release)) make('公開ボタンの送信でサーバーが公開条件を再検査する。未完了の指摘が残る場合は公開不可。',
     {screenId:'changes/publication',eventId:'publish',trigger:'この版を公開',condition:'同じ版に承認があり、未完了の指摘がない',errorHandling:'公開できない理由を表示'},[rp,ct,sv,rule],'events');
   }else if(u.profileId==='screen_transition'){
    for(const f of take){
     const i=getText(f).findIndex(x=>x.includes('th:href="@{')); if(i<0)continue;
     const anchor=getText(f)[i].match(/@\{([^}]+)/)?.[1]; if(!anchor)continue;
     make('画面のリンク定義を照合した。URL パラメータはテンプレートの式を参照。',
      {fromScreen:f.relativePath.split('/').slice(-3).join('/'),toScreen:anchor,trigger:'画面リンク'},[await evidence(f,i+1)]);
    }
   }else if(u.profileId==='api_spec'){
    for(const f of take){
     const lines=getText(f);const klass=lines.findIndex(x=>x.includes('@RequestMapping("'));
     if(klass<0)continue;
     const prefix=lines[klass].match(/@RequestMapping\("([^"]+)"/)?.[1];
     if(!prefix)continue;
     let n=0;
     for(let i=klass+1;i<lines.length&&n<6;i++){
      const m=lines[i].match(/@(Get|Post|Put|Delete|Patch)Mapping(?:\("([^"]*)"\))?/);
      if(!m)continue;n++;
      const route=prefix+(m[2]||'');
      make(m[1].toUpperCase()+' '+route+' を Controller に照合した。',{method:m[1].toUpperCase(),route},[await evidence(f,klass+1),await evidence(f,i+1)]);
     }
    }
   }else if(u.profileId==='database'){
    for(const f of take){
     let table;
     const lines=getText(f);
     for(let i=0;i<lines.length;i++){
      const open=lines[i].match(/^CREATE TABLE (\w+) /);
      if(open){table=open[1];continue;}
      if(/^\);/.test(lines[i]))table=null;
      const c=table&&lines[i].match(/^    ([a-z_]+) ([A-Z]+(?:\(\d+\))?)\b/);
      if(!c)continue;
      make(table+' の '+c[1]+' を定義する。',{tableName:table,columnName:c[1],dataType:c[2],nullability:lines[i].includes('NOT NULL')?'NOT NULL':'DDL 参照'},[await evidence(f,i+1)]);
     }
    }
   }else if(u.profileId==='er'&&belongs(ddl)){
    make('公開記録は変更の修訂版を参照する。',{fromEntity:'change_release',toEntity:'change_revision',cardinality:'複数対 1',joinKey:'change_id, rev'},
     [await evidence(ddl,lineAt(ddl,'CREATE TABLE change_release'),lineAt(ddl,'CREATE TABLE change_release')+11)]);
   }else if(u.profileId==='business_rule'&&design&&belongs(design)){
    make('承認済みでも未完了の指摘があれば公開できない。',null,[...spec,rule]);
    make('不合格の指摘は実際の再試験に合格するまで完了にしない。',null,[...spec,fs]);
   }else if(u.profileId==='implementation_map'&&u.sectionId!=='対象範囲'){
    for(const f of take){
     const lines=getText(f);
     const i=lines.findIndex(x=>/\b(?:class|record|enum|interface)\s+[A-Z]/.test(x));
     if(i>=0)make('実装単位：'+lines[i].trim().replace(/\s*\{.*$/,''),null,[await evidence(f,i+1)]);
    }
   }
   if(!rows.length){
    await tool('genzu_complete_generation_unit',{result:{unitId:u.unitId,leaseId:claimed.leaseId,
      blockedReason:'この検証では該当する原文の適用・動的挙動を確認できていない。設計書に未確認として残す。'}});
   }else{
    const batches=[];
    for(let i=0;i<rows.length;i+=36)batches.push(rows.slice(i,i+36));
    for(let i=0;i<batches.length;i++){
     const partial=i<batches.length-1;
     partialObserved ||= partial;
     await tool('genzu_complete_generation_unit',{result:{unitId:u.unitId,leaseId:claimed.leaseId,statements:batches[i],partial}});
    }
   }
  }
  assert.equal(unitCount,plan.units.length);
  assert(partialObserved,'real DDL should span a partial submission');
  const merged=await tool('genzu_assemble_generation');
  await page.getByText('草案が Web に戻りました',{exact:true}).waitFor();
  assert.equal(merged.workflow.draft.origin,'generated');
  const evaluationPath=runPath+'/evaluations';
  const criteria=(await call(evaluationPath)).example;
  const evaluation={revision:merged.workflow.revision,useCaseId:'UC-PUB-01',mode:'fixture',model:'scripted',client:'test',rubric:criteria};
  const report=await call(evaluationPath,evaluation);
  assert(report.mechanicalPass,JSON.stringify(report.checks.filter(c=>!c.passed)));
  assert.equal(report.passed,6);
  assert.equal(report.semanticAcceptance,'fixture_only');
  assert.equal((await call(evaluationPath,evaluation)).recordId,report.recordId);
  assert.equal((await call(evaluationPath)).history.length,1);
  await call(evaluationPath,{...evaluation,mode:'live'},422);
  await call(evaluationPath,{...evaluation,review:{evaluationId:report.evaluationId,reviewer:'test',traceVerified:true,decisions:{}}},409);
  const wrong=structuredClone(evaluation);
  wrong.rubric.checks[0].proofs[0].contains='not_in_code';
  wrong.rubric.checks[1].forbidden=['任意チェック'];
  const denied=await call(evaluationPath,wrong);
  assert.equal(denied.passed,4);
  assert.equal(denied.mechanicalPass,false);
  if(process.env.GENZU_EVALUATION_OUTPUT)await writeFile(process.env.GENZU_EVALUATION_OUTPUT,JSON.stringify(report,null,2));
  const draft=merged.workflow.draft;
  assert.equal(draft.statements.length,12);
  let offset=merged.workflow.nextOffset;
  while(offset!==null){
    assert.equal(offset,draft.statements.length);
    const part=await tool('genzu_get_run',{offset,expectedRevision:merged.workflow.revision});
    assert.equal(part.workflow.draft.draftId,draft.draftId);
    draft.statements.push(...part.workflow.draft.statements);
    offset=part.workflow.nextOffset;
  }
  assert.equal(new Set(draft.statements.map(s=>s.id)).size,merged.workflow.statementCount);
  assert(draft.statements.length>=75);
  assert.equal(draft.statements[0].profileId,'book_overview');
  assert(draft.statements.some(x=>x.profileId==='book_coverage'&&x.status==='unresolved'));
  await call(runPath+'/export?kind=handoff&revision='+merged.workflow.revision,undefined,422);
  await page.goto(base+merged.reviewPath);
  await page.getByRole('heading',{name:'業務の全体像'}).waitFor();
  const evalPanel=page.locator('details.iv-panel').filter({hasText:'AI 生成結果の受入評価'});
  await evalPanel.locator('summary').first().click();
  await evalPanel.getByRole('combobox',{name:'評価対象',exact:true}).selectOption('UC-PUB-01');
  await evalPanel.getByRole('button',{name:'Shirube 公開判定の基準を使う'}).click();
  await evalPanel.getByRole('button',{name:'初回草案を評価'}).click();
  await evalPanel.getByText(/機械照合 6 \/ 6 項目一致/).waitFor({timeout:5000});
  await require('./shirube-blind.cjs').exercise({page,evalPanel,call,runPath,revision:merged.workflow.revision,sourceOnly,base,snapshotId});
  if(process.env.GENZU_PREVIEWS)await evalPanel.screenshot({path:path.join(process.env.GENZU_PREVIEWS,'evaluation.png')});
  await evalPanel.locator('summary').first().click();
  await page.getByRole('heading',{name:'業務仕様書',exact:true}).first().waitFor();
  await page.getByRole('heading',{name:'システム詳細設計書',exact:true}).first().waitFor();
  await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'業務本体',exact:true}).click();
  await page.locator('#model').getByRole('heading',{name:'業務本体',exact:true}).waitFor();
  await page.locator('#model').getByRole('button',{name:'UC-PUB-01 · 承認済みの修訂版を公開する',exact:true}).click();
  await page.locator('.rr-statement').getByText('UC-PUB-01 · 承認済みの修訂版を公開する',{exact:true}).waitFor();
  await page.getByRole('button',{name:'システム詳細設計書を表示',exact:true}).click();
  await page.locator('#review').getByRole('heading',{name:'システム詳細設計書',exact:true}).waitFor();
  await page.locator('#review').getByRole('button',{name:/トランザクション・ロックの根拠/}).click();
  await page.getByRole('dialog').getByText(/@Transactional/).first().waitFor();
  await page.keyboard.press('Escape');
  await page.getByText('設計変更を起案し、根拠のある修訂版だけを公開する。',{exact:true}).waitFor();
  const decisions=draft.statements.map(row=>row.status==='observed'?
   {statementId:row.id,decision:'confirmed'}:{statementId:row.id,decision:'deferred',reason:'未確認の資料または記述',nextOwner:'設計担当',nextAction:'根拠を再確認'});
  const reviewed=await call(runPath+'/review',{expectedRevision:merged.workflow.revision,idempotencyKey:'shirube-project-review',reviewer:'検証レビュー担当',decisions});
  assert.equal(reviewed.state,'reviewed');
  const gate=await call(runPath+'/coverage');
  assert.equal(gate.formalAllowed,false);
  assert.equal(gate.limitedAllowed,true);
  await call(runPath+'/export?kind=handoff&revision='+reviewed.revision+'&graphRevision='+graphRevision,undefined,422);
  await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'引継ぎパッケージ',exact:true}).click();
  await page.locator('#deliver').getByText('限定交付可能',{exact:true}).waitFor();
  assert(await page.getByRole('button',{name:'正式交付 ZIP',exact:true}).isDisabled());
  await page.getByRole('checkbox',{name:'UC-PUB-01 · 承認済みの修訂版を公開する',exact:true}).check();
  const pendingDownload=page.waitForEvent('download');
  await page.getByRole('button',{name:'限定交付 ZIP',exact:true}).click();
  const downloaded=await pendingDownload;
  const output=await readFile(await downloaded.path());
  assert.equal(output.subarray(0,4).toString('hex'),'504b0304');
  const outputPath=path.join(tmp,'delivery.zip');
  await writeFile(outputPath,output);
  execFileSync('python3',['-c',`
import sys, io, zipfile, openpyxl
with zipfile.ZipFile(sys.argv[1]) as archive:
    for title, sheets in [('business-spec',['業務判断一覧']),('technical-design',['データ入出力一覧','回帰試験観点'])]:
        md = archive.read(title+'.md').decode().split('## 残課題・確認事項')[0]
        book = openpyxl.load_workbook(io.BytesIO(archive.read(title+'.xlsx')))
        records = list(book['根拠'].values)
        records = [dict(zip(records[0], r)) for r in records[1:]]
        def attributed(key, path):
            return any(k['相対パス'].endswith(path) and key in (k['対象項目キー'] or '').split(',') for k in records)
        assert attributed('rules','ReleasePolicy.java')
        assert attributed('transaction','ChangeReleaseService.java')
        assert attributed('writeSet','ddl.sql') and attributed('writeSet','ChangeRepository.java')
        assert attributed('entry','ChangeReleaseController.java') and attributed('reconcileAt','publication.html')
        if any(k['相対パス'].endswith('design-change-ja.md') for k in records):
            assert any(k['固定資料の区分']=='業務資料（作成開始時に指定）' and 'rules' in (k['対象項目キー'] or '') for k in records)
        else:
            assert not any(k['固定資料の区分'].startswith('業務資料') for k in records)
        assert attributed('reconcileBy','ddl.sql') and attributed('retryWhen','ChangeReleaseService.java')
        assert '応答がないだけで未登録と判断しない' in md
        assert '変更申請番号と対象版' in md and '再実行禁止' in md
        assert book['更新結果の照合']['C2'].value == '変更申請番号と対象版'
        assert '公開担当者に照会' in book['更新結果の照合']['F2'].value
        for name in [*sheets, '更新結果の照合']:
            assert '## '+name in md
            sheet = book[name]
            assert sheet.auto_filter.ref and sheet.freeze_panes == 'A2'
            for row in list(sheet.rows)[1:]:
                assert row[0].value == 'UC-PUB-01'
                assert row[-1].hyperlink.location.startswith("'根拠'!A")
                assert book['根拠'][row[-1].hyperlink.location.split('!')[1]].value == row[-1].value
        if title=='business-spec':
            assert 'change_release' not in md and '回帰試験観点' not in book.sheetnames
        else:
            tests=book['回帰試験観点']
            assert tests.max_row==3 and tests['B2'].value=='正常系' and tests['B3'].value=='異常系'
            assert 'CLOSED' in tests['C2'].value and '1 件' in tests['D2'].value
            assert 'READY' in tests['C3'].value and 'OPEN_FINDING' in tests['D3'].value
`,outputPath]);
  const manifest=JSON.parse(execFileSync('python3',['-c',
    'import sys, zipfile; sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read("delivery-manifest.json"))',outputPath],{encoding:'utf8'}));
  assert.deepEqual(manifest.scope.declaredVcsOrigins,expectedOrigins);
  assert.equal(manifest.outputKind,'limited');
  assert.deepEqual(manifest.deliveryScope.useCaseIds,['UC-PUB-01']);
  if(sourceOnly){
   const verified=JSON.parse(execFileSync('python3',[path.join(root,'tests/shirube-live.py'),'verify',
    archive,outputPath,'--run-id',runId,'--snapshot-id',snapshotId],{encoding:'utf8'}));
   assert.equal(verified.semanticAcceptance,'not_assessed');
   assert(verified.verifiedEvidenceRows>0);
   console.log(JSON.stringify(verified));
  }
  if(process.env.GENZU_BOOK_OUTPUT)await writeFile(process.env.GENZU_BOOK_OUTPUT,output);
  console.log(JSON.stringify({sources:snapshot.files.length,units:unitCount,statements:draft.statements.length,
    confirmed:decisions.filter(x=>x.decision==='confirmed').length,retained:decisions.filter(x=>x.decision==='deferred').length,
    structureLinks:links.length,partialObserved,input:sourceOnly?'source-only':'documents-and-source',role:'scripted Agent + test reviewer; no AI configured'}));
 }finally{
  await browser?.close();await waitExit(agent);await waitExit(server);await rm(tmp,{recursive:true,force:true});
 }
}
main().catch(error=>{console.error(error);process.exitCode=1;});
