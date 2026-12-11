/* Run against the compiled Genzu binary and built React assets. */
const {chromium} = require('playwright');
const assert = require('node:assert/strict');
const {spawn} = require('node:child_process');
const {mkdtemp, rm} = require('node:fs/promises');
const {tmpdir} = require('node:os');
const path = require('node:path');
const {createInterface} = require('node:readline');
const {once} = require('node:events');

async function main() {
  const root = path.resolve(__dirname, '..');
  const temp = await mkdtemp(path.join(tmpdir(), 'genzu-graph-'));
  const proc = spawn(path.join(root, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu'), [],
    {cwd:root,env:{...process.env,GENZU_DATA_DIR:temp,GENZU_PORT:'0'},stdio:['ignore','pipe','inherit']});
  let browser, page;
  const errors = [];
  try {
    const [line] = await Promise.race([
      once(createInterface({input:proc.stdout}), 'line'),
      once(proc,'exit').then(([code]) => { throw Error('Server exited: ' + code); }),
    ]);
    const base = line.replace('Genzu: ', '');
    const api = base + '/api/v1/projects/workspace';
    browser = await chromium.launch({executablePath:process.env.CHROMIUM_BIN || undefined});
    page = await browser.newPage();
    page.setDefaultTimeout(10000);
    page.on('pageerror', e => errors.push(e.message));
    const headers = {'X-Genzu-Local':'1'};
    const post = async (u, data) => {
      const res = await page.request.post(api+u,{data,headers});
      assert.ok(res.ok(), await res.text()); return res.json();
    };
    const snap = await post('/snapshots',{files:[
      {sourceSetId:'business',relativePath:'rules.md',text:'決済済みの場合のみ出荷可能'},
      {sourceSetId:'legacy',relativePath:'form.jsp',text:'<html:form action="/ship">'},
      {sourceSetId:'legacy',relativePath:'struts-config.xml',text:'<action path="/ship" type="demo.Ship" />'}
    ],excluded:[]});
    const proof = await post('/snapshots/'+snap.snapshotId+'/read',{sourceId:snap.files[0].sourceId,startLine:1,endLine:1});
    const run = await post('/runs',{snapshotId:snap.snapshotId,target:'出荷条件',idempotencyKey:'graph'});
    await page.goto(base+'/?run='+run.runId+'#graph');
    const graph = page.locator('#graph');
    await graph.getByText('まだノードはありません。', {exact:false}).waitFor().catch(async e => { console.error(await page.locator('body').innerText(), errors); throw e; });
    async function add(label, kind) {
      await graph.getByRole('button',{name:'ノードを追加',exact:true}).click();
      await graph.getByLabel('業務名称').fill(label);
      await graph.getByLabel('分類').selectOption(kind);
      await graph.getByRole('button',{name:'ノードを保存',exact:true}).click();
      await graph.getByRole('button',{name:label+'：'+(kind==='rule'?'業務ルール':'業務概念'),exact:true}).waitFor();
    }
    await add('出荷条件','rule');
    await add('受注','concept');
    await graph.getByRole('button',{name:'関係を追加',exact:true}).click();
    await graph.getByLabel('関係',{exact:true}).selectOption('governs');
    await graph.getByLabel('確認区分').selectOption('observed');
    await graph.getByLabel('Evidence ID',{exact:true}).fill(proof.evidenceId);
    await graph.getByLabel('Source ID',{exact:true}).fill(proof.file.sourceId);
    await graph.getByRole('button',{name:'指定した根拠を追加',exact:true}).click();
    await graph.getByRole('button',{name:'関係を保存',exact:true}).click();
    const edgeName = '出荷条件から受注：規定する（根拠あり）';
    await graph.getByRole('button',{name:edgeName,exact:true}).waitFor();
    await page.reload();
    await graph.getByRole('button',{name:edgeName,exact:true}).click();
    await graph.getByRole('button',{name:'原文を表示',exact:true}).click();
    await page.getByText('決済済みの場合のみ出荷可能',{exact:true}).waitFor();
    await page.getByRole('dialog').getByRole('button',{name:'閉じる',exact:true}).click();
    await graph.getByRole('button',{name:'受注：業務概念',exact:true}).click();
    await graph.getByRole('button',{name:'このノードの周辺を展開',exact:true}).click();
    await graph.getByRole('button',{name:'全体表示',exact:true}).waitFor();
    await graph.getByLabel('名称・説明・ID').fill('not-in-graph');
    await graph.getByRole('button',{name:'グラフを検索',exact:true}).click();
    await graph.getByText('該当するノードがありません。',{exact:true}).waitFor();
    const runPath = '/runs/' + run.runId;
    const get = async (url) => {
      const res = await page.request.get(api+url,{headers});
      assert.ok(res.ok(), await res.text()); return res.json();
    };
    const beforeImport = await get(runPath + '/graph');
    const forged = await page.request.post(api+runPath+'/graph/import', {
      headers,data:{expectedRevision:beforeImport.revision,candidateId:'f'.repeat(64)}
    });
    assert.equal(forged.status(),404);
    await graph.getByText('構造索引から候補を取り込む',{exact:true}).click();
    await graph.getByRole('button',{name:'構造候補を読み出す',exact:true}).click();
    await graph.getByLabel('取込候補').waitFor();
    const inventory = await get(runPath + '/structure');
    const candidate = inventory.links.find(c => c.kind === 'same_literal_path');
    assert.ok(candidate);
    await graph.getByLabel('取込候補').selectOption(candidate.candidateId);
    await graph.getByRole('button',{name:'候補として取り込む',exact:true}).click();
    await graph.getByText('構造索引由来', {exact:false}).waitFor();
    const importedGraph = await get(runPath + '/graph');
    const imported = importedGraph.edges.find(e => e.structureCandidateId === candidate.candidateId);
    assert.equal(imported.status,'candidate');
    assert.equal(imported.evidence.length,2);
    const revisionBeforePromotion = importedGraph.revision;
    assert.deepEqual(await post(runPath+'/graph/import',{expectedRevision:revisionBeforePromotion,candidateId:candidate.candidateId}),importedGraph);
    const saved = await post(runPath+'/draft', {
      expectedRevision:0,idempotencyKey:'draft-graph-1',
      statements:[{id:'S1',profileId:'screen_detail',sectionId:'event',text:'出荷フォームの実装根拠',status:'observed',
        sourceRefs:[imported.evidence[0]]}]
    });
    const malicious = {...imported,statementRefs:[{draftId:saved.draft.draftId,statementId:'S1',workflowRevision:saved.revision}]};
    let invalid = await page.request.post(api+runPath+'/graph',{headers,data:{
      expectedRevision:revisionBeforePromotion,nodes:importedGraph.nodes,edges:importedGraph.edges.map(e => e.id===imported.id?malicious:e)
    }});
    assert.equal(invalid.status(),422,'a candidate cannot be linked to a design statement as if confirmed');
    const spoofed = {...malicious,structureCandidateId:'a'.repeat(64),status:'observed'};
    invalid = await page.request.post(api+runPath+'/graph',{headers,data:{
      expectedRevision:revisionBeforePromotion,nodes:importedGraph.nodes,edges:importedGraph.edges.map(e => e.id===imported.id?spoofed:e)
    }});
    assert.equal(invalid.status(),422,'a candidate ID cannot be forged by the save endpoint');
    await graph.getByRole('button',{name:'関係を編集',exact:true}).click();
    await graph.getByLabel('確認区分').selectOption('observed');
    await graph.getByLabel('理由・確認事項').fill('画面の action と Struts の path を原文から照合。');
    await graph.getByRole('button',{name:'現在の草案を確認',exact:true}).click();
    await graph.getByLabel('関連する設計記述').selectOption('S1');
    await graph.getByRole('button',{name:'設計記述を関連付ける',exact:true}).click();
    await graph.getByRole('button',{name:'関係を保存',exact:true}).click();
    await graph.getByRole('button',{name:'固定改訂の記述を表示',exact:true}).click();
    await graph.getByText('出荷フォームの実装根拠',{exact:true}).waitFor();
    const historic = await get(runPath + '/graph?revision=' + revisionBeforePromotion);
    assert.equal(historic.edges.find(e => e.id===imported.id).status,'candidate');
    const after = await get(runPath + '/graph');
    const linked = after.edges.find(e => e.id===imported.id);
    assert.deepEqual(linked.statementRefs,malicious.statementRefs);
    assert.deepEqual(errors,[]);
    console.log('Passed: browser graph creation, persisted evidence, traversal, verified candidate import, and immutable draft links.');
  } catch (e) {
    if (page) console.error(await page.locator('body').innerText().catch(() => ''), errors);
    throw e;
  } finally {
    await browser?.close();
    if (proc.exitCode === null && proc.signalCode === null) {
      const exited = once(proc,'exit'); proc.kill(); await exited;
    }
    await rm(temp,{recursive:true,force:true});
  }
}
main().catch(e => {console.error(e);process.exitCode=1;});
