// Real React behavior via the Rust static server, with a controlled Agent-side
// plan/workflow progression. Server/MCP tests cover actual model-less assembly.
const assert = require('node:assert/strict');
const {chromium} = require('playwright');
const {spawn} = require('node:child_process');
const {once} = require('node:events');
const {createInterface} = require('node:readline');
const {mkdtemp,rm} = require('node:fs/promises');
const {tmpdir} = require('node:os');
const path = require('node:path');
const ROOT = path.resolve(__dirname,'..');
const API = '/api/v1/projects/workspace';

async function main() {
  const data = await mkdtemp(path.join(tmpdir(),'genzu-project-book-'));
  const srv = spawn(path.join(ROOT,'server/target/debug',process.platform==='win32'?'genzu.exe':'genzu'), [], {
    cwd:ROOT, env:{...process.env, GENZU_PORT:'0', GENZU_DATA_DIR:data}, stdio:['ignore','pipe','inherit'],
  });
  let browser;
  try {
    const [line] = await once(createInterface({input:srv.stdout}),'line');
    const base = line.replace('Genzu: ','');
    assert.match(base,/^http:\/\/127\.0\.0\.1:\d+$/);
    browser = await chromium.launch({executablePath:process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    page.setDefaultTimeout(10000);
    const errors = [];
    page.on('pageerror',err=>errors.push(err.message));
    let plan = null;
    let starts = 0;
    let runs = 0;
    let snapshot,scopedRevision;

    await page.route(`**${API}/runs`,async route=>{
      if (route.request().method()==='POST') {
        runs++;
        // This legacy recovery test isolates the generation retry. The separate
        // restoration-studio test exercises the managed request and plan revision.
        const {studio,...legacy}=route.request().postDataJSON();
        assert.deepEqual(studio.sourceSetIds,['source-01']);
        assert.equal(studio.planRevision,scopedRevision);
        return route.continue({postData:JSON.stringify(legacy)});
      }
      return route.continue();
    });
    await page.route(`**${API}/runs/*/generation`,async route=>{
      const req=route.request();
      const id = new URL(req.url()).pathname.split('/').at(-2);
      if (req.method()==='POST') {
        starts++;
        assert.deepEqual(req.postDataJSON(),{sourceSetIds:['source-01']});
        if (starts===1) return route.fulfill({status:503,json:{message:'再試行できる計画エラー'}});
        plan={
          runId:id,snapshotId:snapshot.snapshotId,phase:'planned',
          scope:{sourceSetIds:['source-01'],indexedCount:1,excludedCount:0},
          plannedProfiles:['book_overview','screen_spec'],units:[
            {unitId:'overview',title:'業務の全体像',profileId:'book_overview',sectionId:'main',status:'pending',sourceIds:[snapshot.files[0].sourceId]},
            {unitId:'screen',title:'画面イベント',profileId:'screen_spec',sectionId:'events',status:'pending',sourceIds:[snapshot.files[0].sourceId]},
          ],
        };
      }
      return plan ? route.fulfill({json:plan}) : route.fulfill({status:404,json:{message:'計画はまだありません'}});
    });
    await page.route(`**${API}/runs/*/workflow`,async route=>{
      if (plan?.phase!=='assembled') return route.continue();
      return route.fulfill({json:{runId:plan.runId,snapshotId:plan.snapshotId,revision:1,state:'review_ready',
        draft:{origin:'generated',statements:[
          {id:'overview',profileId:'book_overview',sectionId:'main',status:'observed',
            text:'担当者が差戻しを確認してから再申請します。',fields:{actors:'申請担当者と承認者',workflow:'起案 → 照合 → 公開'},
            sourceRefs:[{evidenceId:'a'.repeat(64),sourceId:snapshot.files[0].sourceId,startLine:1,endLine:1,side:'implementation'}]},
          {id:'screen',profileId:'screen_spec',sectionId:'events',status:'unresolved',
            text:'閉じた画面の挙動は未確認です。',reason:'資料なし',sourceRefs:[]},
        ]}
      }});
    });
    await page.goto(base);
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'Agent 連携',exact:true}).click();
    const setup = page.getByRole('region',{name:'ローカル Agent で実行',exact:true});
    await setup.getByText('GitHub Copilot',{exact:true}).waitFor();
    await setup.getByText('Codex',{exact:true}).waitFor();
    assert.equal(await page.getByRole('link',{name:'Copilot でこの Run を開く',exact:true}).count(),0);
    await setup.getByText('初回だけ：この PC の Genzu MCP を登録',{exact:true}).click();
    await setup.getByRole('button',{name:'この Genzu の接続設定を表示',exact:true}).click();
    await setup.getByRole('button',{name:'Copilot の構成をコピー',exact:true}).waitFor();
    const installed=JSON.parse(await setup.locator('pre').first().textContent());
    assert.equal(installed.mcpServers.genzu.env.GENZU_DATA_DIR,data);
    assert.deepEqual(installed.mcpServers.genzu.args,['mcp']);
    assert((await setup.locator('pre').nth(1).textContent()).includes('[mcp_servers.genzu]'));
    const claude=await setup.locator('pre').filter({hasText:'claude mcp add'}).textContent();
    assert(claude.includes('--scope local') && claude.includes(data));
    const setupEndpoint=base+'/api/v1/local-agent/setup';
    assert.equal((await page.request.get(setupEndpoint)).status(),403);
    assert.equal((await page.request.get(setupEndpoint,{headers:{'X-Genzu-Local':'1','Origin':'https://outside.invalid'}})).status(),403);
    await setup.getByText('初回だけ：この PC の Genzu MCP を登録',{exact:true}).click();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByRole('tab',{name:'フォルダー・ファイル',exact:true}).click();
    await page.getByText('取得済みファイルの版を手入力する（任意）',{exact:true}).click();
    await page.getByLabel('ファイルを追加',{exact:true}).setInputFiles({name:'業務ルール.md',mimeType:'text/plain',buffer:Buffer.from('業務を記録する。\n')});
    await page.getByText('1 件を準備中',{exact:true}).waitFor();
    await page.getByLabel('ソース群 ID',{exact:true}).fill('source-02');
    await page.getByLabel('ファイルを追加',{exact:true}).setInputFiles({name:'実装.java',mimeType:'text/plain',buffer:Buffer.from('class Test {}')});
    await page.getByText('2 件を準備中',{exact:true}).waitFor();
    await page.getByRole('button',{name:'固定版として保存',exact:true}).click();
    const ctx = page.request;
    const headers={'X-Genzu-Local':'1'};
    await page.locator('#profile').getByRole('heading',{name:'システム鳥瞰と生成計画',exact:true}).waitFor();
    const [snapshotId]=await (await ctx.get(base+API+'/snapshots',{headers})).json();
    snapshot=await (await ctx.get(base+API+'/snapshots/'+snapshotId,{headers})).json();
    await page.getByText('資料群を絞る（指定なしは全体）',{exact:true}).click();
    const profileResponse=page.waitForResponse(r=>r.url().endsWith('/project-profile') && r.request().method()==='POST');
    await page.getByRole('checkbox',{name:'source-01',exact:true}).check();
    const selectedProfile=await (await profileResponse).json();
    assert.deepEqual(selectedProfile.sourceSetIds,['source-01']);
    assert.equal(selectedProfile.coverage.indexedCount,1);
    assert(!selectedProfile.claims.some(c=>c.label==='Java'));
    scopedRevision=selectedProfile.bookPlanRevision;
    assert.match(scopedRevision,/^[a-f0-9]{64}$/);
    await page.locator('#profile .rs-facts dd').first().getByText('1 件',{exact:true}).waitFor();
    const proposal=page.getByRole('region',{name:'推奨の設計書と作成範囲'});
    await proposal.getByText(/選択した資料群で章を再判定/).waitFor();
    assert.match(await proposal.locator('.start-scope').innerText(),/選択した資料群：source-01/);
    assert.match(await proposal.locator('.start-scope').innerText(),/対象 1 件/);
    await page.getByRole('button',{name:'設計書一式の作成を始める',exact:true}).click();
    await page.getByRole('alert').filter({hasText:'再試行できる計画エラー'}).waitFor();
    await page.getByRole('button',{name:'同じ Run で一式作成を再試行',exact:true}).click();
    const book=page.locator('#book');
    await book.getByText('固定版の 1 件',{exact:true}).waitFor();
    await book.getByText('対象の資料群：source-01',{exact:true}).waitFor();
    assert.equal(runs,1,'plan recovery must keep the already frozen Run');
    assert.equal(starts,2);
    assert.equal(new URL(page.url()).searchParams.get('run'),plan.runId);
    const copilot= new URL(await book.getByRole('link',{name:'Copilot でこの Run を開く',exact:true}).getAttribute('href'));
    const codex= new URL(await book.getByRole('link',{name:'Codex でこの Run を開く',exact:true}).getAttribute('href'));
    assert.equal(copilot.protocol,'vscode:');
    assert.equal(copilot.hostname,'agents'); assert.equal(copilot.pathname,'/new');
    assert.equal(codex.protocol,'codex:');
    assert.equal(codex.hostname,'threads'); assert.equal(codex.pathname,'/new');
    const payload=copilot.searchParams.get('prompt');
    assert.equal(payload,codex.searchParams.get('prompt'));
    assert(payload.includes('genzu_resume'));
    for(const client of ['Claude Code','Copilot CLI','Codex CLI']){
      await book.getByRole('button',{name:client+' の起動コマンドをコピー',exact:true}).waitFor();
    }
    assert(payload.includes(plan.runId)&&payload.includes(snapshotId)&&payload.includes('genzu_get_generation_guide'));
    assert(!payload.includes(data) && !payload.includes('業務を記録する'));
    await book.getByText('Agent の受付待ち',{exact:true}).waitFor();
    if (process.env.GENZU_AGENT_SCREENSHOT) {
      await book.getByRole('region',{name:'この Run をローカル Agent に渡す',exact:true}).screenshot({path:process.env.GENZU_AGENT_SCREENSHOT});
    }
    await page.setViewportSize({width:390,height:850});
    assert(await book.getByRole('link',{name:'Copilot でこの Run を開く',exact:true}).isVisible());
    assert(await book.getByRole('link',{name:'Codex でこの Run を開く',exact:true}).isVisible());
    const pane=await book.getByRole('region',{name:'この Run をローカル Agent に渡す',exact:true}).boundingBox();
    assert(pane.x >= 0 && pane.x+pane.width <= 390);
    await page.setViewportSize({width:1280,height:900});
    await book.getByText('開けない場合・Agent への指示を表示',{exact:true}).click();
    await book.locator('pre').filter({hasText:plan.runId}).waitFor();
    await book.getByText(/章ごとの進捗と調査対象/).click();
    await book.getByText('固定された対象資料',{exact:true}).first().click();
    await book.getByText('source-01 / 業務ルール.md',{exact:true}).first().waitFor();

    plan.phase='in_progress';
    plan.units[0].status='leased';
    await book.getByRole('button',{name:'最新の状態を取得',exact:true}).click();
    await book.getByText('Agent が作業を取得済み',{exact:true}).waitFor();
    assert.equal(await book.getByRole('link',{name:'Copilot でこの Run を開く',exact:true}).count(),0);
    plan.units[0].status='pending';
    await book.getByText('続きの作業を受付待ち',{exact:true}).waitFor();
    await book.getByRole('link',{name:'Copilot でこの Run を開く',exact:true}).waitFor();
    plan.nextAction='resolve_blocked_in_web';
    plan.units[0].status='blocked';
    plan.units[0].reason='概要の根拠がありません。';
    await book.getByRole('button',{name:'最新の状態を取得'}).click();
    await book.getByText('Web で留保の解消が必要です',{exact:true}).waitFor();
    assert.equal(await book.locator('.la-launch, .la-handoff pre').count(),0);
    await book.getByRole('button',{name:'留保の理由を確認'}).click();
    await book.getByText(/概要の根拠がありません/).waitFor();
    await book.getByRole('button',{name:'この担当分を再試行に戻す'}).waitFor();
    plan.nextAction='stop_cancelled';
    await book.getByRole('button',{name:'最新の状態を取得'}).click();
    await book.getByText('この作業は取り消されました',{exact:true}).waitFor();
    assert.equal(await book.locator('.la-launch, .la-handoff pre').count(),0);
    assert.equal(await book.getByRole('button',{name:'この担当分を再試行に戻す'}).count(),0);
    delete plan.nextAction;
    plan.phase='ready_to_assemble';
    plan.units[0].status='completed';
    plan.units[1].status='blocked';
    plan.units[1].reason='画面を特定できる資料がありません。';
    await book.getByRole('button',{name:'最新の状態を取得'}).click();
    await book.getByText('章を受領済み・統合待ち',{exact:true}).waitFor();
    await book.getByText(/画面を特定できる資料がありません/).waitFor();

    plan.phase='assembled';
    await book.getByText('草案が Web に戻りました',{exact:true}).waitFor();
    await book.getByRole('link',{name:'一式の草案を開く',exact:true}).click();
    assert.equal(new URL(page.url()).hash,'#review');
    const review=page.locator('#review');
    await review.getByRole('heading',{name:'設計書一式の草案',exact:true}).waitFor();
    await review.getByText('申請担当者と承認者',{exact:true}).waitFor();
    await review.getByRole('navigation',{name:'設計書一式の目次'}).getByRole('link',{name:'画面詳細設計'}).waitFor();
    const evidence=review.getByText('根拠と原文位置（1 件）',{exact:true});
    await evidence.waitFor();
    assert.equal(await review.getByRole('button',{name:/1–1 行/}).isVisible(),false);
    await evidence.click();
    await review.getByRole('button',{name:/1–1 行/}).waitFor();
    assert.deepEqual(errors,[]);
    console.log('Passed: kickoff recovery uses the same Run, chapter progression/holds, human-readable merged review and optional evidence.');
  } finally {
    await browser?.close();
    if (srv.exitCode===null && srv.signalCode===null) {
      const done=once(srv,'exit');srv.kill();await done;
    }
    await rm(data,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
