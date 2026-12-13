// No model account needed. Run with Playwright installed and Chromium available.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { mkdtemp, mkdir, writeFile, unlink, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { createInterface } = require('node:readline');
const { once } = require('node:events');

const root = path.resolve(__dirname, '..');
const binary = path.join(root, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');
const api = '/api/v1/projects/workspace';

async function main() {
  const tmp = await mkdtemp(path.join(tmpdir(), 'genzu-workbench-'));
  const data = path.join(tmp, 'data');
  const env = { ...process.env, GENZU_DATA_DIR: data, GENZU_PORT: '0' };
  const groupA = path.join(tmp, 'legacy'), groupB = path.join(tmp, 'now');
  await mkdir(groupA); await mkdir(groupB);
  await writeFile(path.join(groupA, 'Order.java'), 'class Order {\r\n  // 出荷条件\r\n}\r\n');
  // A unique marker in an otherwise unsupported text encoding; no customer material.
  await writeFile(path.join(groupA, 'old.java'), Buffer.concat([Buffer.from([0x82, 0xa0]), Buffer.from('RULE_ONLY_IN_EXCLUDED')]));
  await writeFile(path.join(groupB, 'order.yml'), 'order: shipping\n');
  let server, agent, browser;
  try {
    server = spawn(binary, [], {cwd: root, env, stdio: ['ignore', 'pipe', 'inherit']});
    const log = createInterface({input: server.stdout});
    const [line] = await once(log, 'line');
    const url = line.replace('Genzu: ', '');
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    const pageErrors = [];
    page.on('pageerror', err => pageErrors.push(err.message));
    await page.goto(url);
    await page.getByRole('tab',{name:'フォルダー・ファイル',exact:true}).click();
    await page.getByText('取得済みファイルの版を手入力する（任意）',{exact:true}).click();
    await page.locator('input[webkitdirectory]').setInputFiles(groupA);
    await page.getByText('1 件を準備中').waitFor();
    await page.getByLabel('ソース群 ID', {exact:true}).fill('source-02');
    await page.locator('input[webkitdirectory]').setInputFiles(groupB);
    await page.getByText('2 件を準備中').waitFor();
    const saved = page.waitForResponse(r => r.url().endsWith(api + '/snapshots') && r.request().method() === 'POST' && r.ok());
    await page.getByRole('button', {name: '固定版として保存'}).click();
    const snap = await (await saved).json();
    assert.equal(snap.files.length, 2);
    assert.deepEqual(snap.excluded, [{sourceSetId: 'source-01', relativePath: 'legacy/old.java', reason: 'non_utf8_or_unreadable'}]);
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByText('取込記録・固定版 ID',{exact:true}).click();
    await page.getByText('索引対象外の資料 1 件').click();
    await page.getByText('source-01 / legacy/old.java', {exact: false}).waitFor();
    await page.getByText('調査範囲の指定・Run の手動操作',{exact:true}).click();
    await page.getByLabel('調査対象').fill('出荷条件');
    const created = page.waitForResponse(r => r.url().endsWith(api + '/runs') && r.request().method() === 'POST' && r.ok());
    await page.getByRole('button', {name: 'Run を作成'}).click();
    const run = await (await created).json();
    assert.equal(run.input.snapshotId, snap.snapshotId);
    const runLink = await page.getByRole('link', {name: 'この Run のリンク'}).getAttribute('href');
    await page.goto(url + runLink);
    await page.getByRole('link', {name: 'この Run のリンク'}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'原文と根拠',exact:true}).click();
    await page.getByLabel('検索語').fill('RULE_ONLY_IN_EXCLUDED');
    await page.getByRole('button', {name: '検索', exact: true}).click();
    await page.getByText('索引済みの資料内で該当 0 件 · 除外 1 件は未検索').waitFor();
    await page.getByText('ファイルを指定して開く',{exact:true}).click();
    await page.getByLabel('原文ファイル').selectOption(snap.files[0].sourceId);
    await page.getByLabel('開始行').fill('2');
    await page.getByLabel('終了行').fill('2');
    const read = page.waitForResponse(r => r.url().endsWith('/read') && r.ok());
    await page.getByRole('button', {name: '原文を開く'}).click();
    const quoted = await (await read).json();
    await page.getByText('// 出荷条件', {exact: true}).waitFor();

    agent = spawn(binary, ['mcp'], {cwd: tmp, env, stdio: ['pipe', 'pipe', 'inherit']});
    const wire = createInterface({input: agent.stdout})[Symbol.asyncIterator]();
    let sequence = 0;
    async function rpc(method, params = {}, notification = false) {
      const id = ++sequence;
      const request = {jsonrpc: '2.0', method, params, ...(!notification && {id})};
      agent.stdin.write(JSON.stringify(request) + '\n');
      if (notification) return;
      const item = await wire.next();
      assert.equal(item.done, false);
      const reply = JSON.parse(item.value);
      assert.equal(reply.id, id);
      return reply;
    }
    const init = await rpc('initialize', {protocolVersion: '2025-11-25', capabilities: {}, clientInfo: {name: 'genzu-workbench-smoke', version: '1.0'}});
    assert.ok(init.result.capabilities.tools);
    await rpc('notifications/initialized', {}, true);
    const list = (await rpc('tools/list')).result.tools;
    assert.deepEqual(list.map(x => x.name).sort(), ['genzu_add_generation_chapter', 'genzu_assemble_generation', 'genzu_claim_generation_unit', 'genzu_claim_run', 'genzu_complete_generation_unit', 'genzu_create_run', 'genzu_get_generation', 'genzu_get_generation_guide', 'genzu_get_run', 'genzu_indexed_search', 'genzu_investigate', 'genzu_list_snapshots', 'genzu_list_sources', 'genzu_query_graph', 'genzu_read_generation_unit', 'genzu_read_source', 'genzu_read_structure', 'genzu_resume', 'genzu_retry_generation_unit', 'genzu_search_source', 'genzu_start_generation', 'genzu_submit_draft']);
    const ctx = page.request;
    const http = async (suffix, payload, expected = 200) => {
      const res = await ctx.fetch(url + api + '/runs/' + run.runId + suffix, {
        method: payload === undefined ? 'GET' : 'POST', headers: {'X-Genzu-Local': '1'},
        ...(payload === undefined ? {} : {data: payload}),
      });
      assert.equal(res.status(), expected, `${suffix}: ${await res.text()}`);
      return res;
    };
    async function tool(name, args, err = false) {
      const response = await rpc('tools/call', {name, arguments: {runId: run.runId, ...args}});
      assert.ok(response.result, JSON.stringify(response));
      assert.equal(Boolean(response.result.isError), err);
      return response.result.structuredContent;
    }
    await tool('genzu_resume',{snapshotId:'0'.repeat(64)},true);
    const resume=await tool('genzu_resume',{snapshotId:snap.snapshotId});
    assert.equal(resume.nextAction,'check_plan_in_web');
    const info = await tool('genzu_get_run', {});
    assert.deepEqual(info.run, run);
    assert.equal(info.runPath, runLink);
    assert.equal(info.excludedCount, 1);
    const inventory = await tool('genzu_list_sources', {offset: 2});
    assert.deepEqual(inventory.items, [{status: 'excluded', file: snap.excluded[0]}]);
    assert.equal(inventory.nextOffset, null);
    const zero = (await tool('genzu_search_source', {query: 'RULE_ONLY_IN_EXCLUDED'})).search;
    assert.equal(zero.status, 'no_match');
    assert.equal(zero.excludedCount, 1);
    const locator = (await tool('genzu_search_source', {query: '出荷条件'})).search.hits[0];
    const args = {sourceId: locator.file.sourceId, startLine: locator.line, endLine: locator.line};
    assert.deepEqual((await tool('genzu_read_source', args)).evidence, quoted);
    assert.equal((await tool('genzu_get_run', {runId: '1'.repeat(64)}, true)).code, 'not_found');

    // Re-import different content: the existing Run must still resolve only the original source and hash.
    const next = await page.request.post(url + api + '/snapshots', {
      headers: {'X-Genzu-Local': '1'},
      data: {files: [{sourceSetId: 'new', relativePath: 'new.java', text: '出荷条件'}], excluded: []},
    });
    assert.ok(next.ok());
    const different = await next.json();
    assert.notEqual(different.snapshotId, snap.snapshotId);
    assert.equal((await tool('genzu_read_source', {...args, sourceId: different.files[0].sourceId}, true)).code, 'not_found');
    assert.deepEqual((await tool('genzu_read_source', args)).evidence, quoted);
    // Local Agent route and human-only approval/exports.
    const snapshotList = (await rpc('tools/call', {name:'genzu_list_snapshots', arguments:{}})).result.structuredContent;
    assert.ok(snapshotList.items.includes(snap.snapshotId));
    const agentRun = (await rpc('tools/call', {name:'genzu_create_run', arguments:{
      snapshotId:snap.snapshotId, target:'Agent 起点の別件', idempotencyKey:'agent-creates-run',
    }})).result.structuredContent;
    assert.notEqual(agentRun.run.runId, run.runId);
    assert.equal(agentRun.workflow.state, 'scope_frozen');
    await page.goto(url + agentRun.runPath);
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByRole('link', {name: 'この Run のリンク'}).waitFor();
    assert.equal(await page.getByRole('link', {name: 'この Run のリンク'}).getAttribute('href'), `/?run=${agentRun.run.runId}#run`);
    await page.goto(url + runLink);
    const claim = await tool('genzu_claim_run', {change:{expectedRevision:0,idempotencyKey:'claim-1'}});
    assert.equal(claim.workflow.state, 'investigating');
    const publicClaim = await (await http('/workflow')).json();
    assert.equal(publicClaim.revision, 1);
    assert.equal(JSON.stringify(publicClaim).includes(claim.attemptId), false);
    assert.equal((await tool('genzu_claim_run', {change:{expectedRevision:0,idempotencyKey:'claim-2'}}, true)).code, 'conflict');
    const statements = [
      {id:'s1',profileId:'business_rule',sectionId:'条件',text:'出荷条件を確認する',status:'observed',
       sourceRefs:[{...args,evidenceId:quoted.evidenceId,side:'implementation'}]},
      {id:'s2',profileId:'implementation_map',sectionId:'例外',text:'旧エンコード資料の規則は未確認',
       status:'unresolved',reason:'別途原本確認が必要',sourceRefs:[]},
    ];
    const proposed = {attemptId:claim.attemptId,draft:{expectedRevision:1,idempotencyKey:'draft-1',statements}};
    assert.equal((await tool('genzu_submit_draft', {...proposed,attemptId:'wrong'}, true)).code,'conflict');
    const badProof = structuredClone(proposed);
    badProof.draft.statements[0].sourceRefs[0].evidenceId = '1'.repeat(64);
    assert.equal((await tool('genzu_submit_draft', badProof, true)).code,'invalid_request');
    const submitted = await tool('genzu_submit_draft', proposed);
    assert.deepEqual(await tool('genzu_submit_draft', proposed), submitted);
    assert.equal(submitted.workflow.state, 'review_ready');
    assert.equal(submitted.workflow.draft.origin, 'agent');
    await http('/export?kind=handoff&revision=2', undefined, 409);
    assert.equal((await http('/export?kind=draft&revision=2')).headers()['content-type'], 'application/zip');
    await page.goto(url + submitted.reviewPath);
    await page.getByText('出荷条件を確認する', {exact:true}).waitFor();
    const review = {expectedRevision:2,idempotencyKey:'approve-1',reviewer:'検証担当',
      decisions:[{statementId:'s1',decision:'confirmed'},
        {statementId:'s2',decision:'deferred',reason:'元資料を保管先で確認',nextOwner:'運用担当',nextAction:'規則を原本で照合'}]};
    await http('/review', {...review,decisions:[review.decisions[0],{statementId:'s2',decision:'confirmed'}]}, 422);
    const approved = await (await http('/review', review)).json();
    assert.equal(approved.state, 'reviewed');
    const final = await http('/export?kind=handoff&revision=3');
    assert.equal(final.headers()['content-type'],'application/zip');
    const bytes = await final.body();
    assert.equal(bytes.subarray(0,4).toString('hex'),'504b0304');
    if (process.env.GENZU_TEST_EXPORT) await writeFile(process.env.GENZU_TEST_EXPORT, bytes);
    const reopened = await (await http('/reopen',{expectedRevision:3,idempotencyKey:'correction-1'})).json();
    assert.equal(reopened.state,'scope_frozen');
    const retryClaim = await tool('genzu_claim_run', {change:{expectedRevision:4,idempotencyKey:'claim-again'}});
    await http('/cancel',{expectedRevision:5,idempotencyKey:'cancel-1'});
    const late = {...proposed,attemptId:retryClaim.attemptId,draft:{...proposed.draft,expectedRevision:5,idempotencyKey:'late-1'}};
    assert.equal((await tool('genzu_submit_draft', late, true)).code,'conflict');
    assert.equal((await (await http('/workflow')).json()).state, 'cancelled');
    const bulk = await page.request.post(url + api + '/snapshots', {
      headers:{'X-Genzu-Local':'1'},
      data:{files:Array.from({length:530},(_,i)=>({sourceSetId:'app',relativePath:'module-'+i%2+'/'+(i<2?'pom.xml':'Order'+i+'.java'),text:i<2?'<project/>':'class Order'+i+' {}'})),excluded:[]}
    });
    assert.ok(bulk.ok());
    const snapshotId=(await bulk.json()).snapshotId;
    const started=(await rpc('tools/call',{name:'genzu_create_run',arguments:{snapshotId,target:'受注管理',idempotencyKey:'agent-bulk'}})).result.structuredContent;
    const bulkId=started.run.runId;
    let plan=await tool('genzu_start_generation',{runId:bulkId,selection:{sourceSetIds:[]}});
    const expected=plan.unitCount;
    assert.equal(plan.units.length,12);
    const ids=new Set(),files=new Set();
    for(;;){
      for(const unit of plan.units){
        assert(!ids.has(unit.unitId));
        ids.add(unit.unitId);
        assert(new Set(unit.sourcePaths.map(s=>s.split('/')[1])).size<=1);
        unit.sourceIds.forEach(id=>files.add(id));
      }
      if(plan.nextOffset===null)break;
      assert.equal(plan.nextOffset,ids.size);
      plan=await tool('genzu_get_generation',{runId:bulkId,offset:plan.nextOffset});
    }
    assert.equal(ids.size,expected);
    assert.equal(files.size,530);
    await unlink(path.join(data, 'workspace', 'blobs', locator.file.contentHash));
    assert.equal((await tool('genzu_search_source', {query: 'unique text'}, true)).code, 'source_unavailable');
    assert.deepEqual(pageErrors, []);
    console.log('Passed: real Chromium import of two folders, receipt persistence, MCP Run handoff, quote guards, human review, ZIP gate and cancellation.');
  } finally {
    await browser?.close();
    for (const process of [agent, server]) {
      if (!process || process.exitCode !== null || process.signalCode !== null) continue;
      const exit = once(process, 'exit');
      process.kill();
      await exit;
    }
    await rm(tmp, {recursive: true, force: true});
  }
}
const timeout = setTimeout(() => { console.error('MCP/workbench test timed out'); process.exitCode = 1; process.exit(); }, 120_000);
main().catch(err => { console.error(err); process.exitCode = 1; }).finally(() => clearTimeout(timeout));
