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
    let snapshot;

    await page.route(`**${API}/runs`,async route=>{
      if (route.request().method()==='POST') runs++;
      await route.continue();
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
    await page.getByLabel('ファイルを追加',{exact:true}).setInputFiles({name:'業務ルール.md',mimeType:'text/plain',buffer:Buffer.from('業務を記録する。\n')});
    await page.getByText('1 件を準備中',{exact:true}).waitFor();
    await page.getByLabel('ソース群 ID',{exact:true}).fill('source-02');
    await page.getByLabel('ファイルを追加',{exact:true}).setInputFiles({name:'実装.java',mimeType:'text/plain',buffer:Buffer.from('class Test {}')});
    await page.getByText('2 件を準備中',{exact:true}).waitFor();
    await page.getByRole('button',{name:'固定版として保存',exact:true}).click();
    const ctx = page.request;
    const headers={'X-Genzu-Local':'1'};
    await page.getByText(/2 件を索引済み/).waitFor();
    const [snapshotId]=await (await ctx.get(base+API+'/snapshots',{headers})).json();
    snapshot=await (await ctx.get(base+API+'/snapshots/'+snapshotId,{headers})).json();
    await page.getByText('資料群を絞る（指定なしは全体）',{exact:true}).click();
    await page.getByRole('checkbox',{name:'source-01',exact:true}).check();
    await page.getByRole('button',{name:'設計書一式の作成を始める',exact:true}).click();
    await page.getByRole('alert').filter({hasText:'再試行できる計画エラー'}).waitFor();
    await page.getByRole('button',{name:'同じ Run で一式作成を再試行',exact:true}).click();
    const book=page.locator('#book');
    await book.getByText('計画済み · Agent の接続待ち',{exact:true}).waitFor();
    await book.getByText('固定版の 1 件',{exact:true}).waitFor();
    await book.getByText('対象の資料群：source-01',{exact:true}).waitFor();
    assert.equal(runs,1,'plan recovery must keep the already frozen Run');
    assert.equal(starts,2);
    assert.equal(new URL(page.url()).searchParams.get('run'),plan.runId);
    await book.getByText('Agent への指示を表示',{exact:true}).click();
    await book.locator('pre').filter({hasText:plan.runId}).waitFor();
    await book.getByText(/章ごとの進捗と調査対象/).click();
    await book.getByText('固定された対象資料',{exact:true}).first().click();
    await book.getByText('source-01 / 業務ルール.md',{exact:true}).first().waitFor();

    plan.phase='in_progress';
    plan.units[0].status='leased';
    await book.getByRole('button',{name:'最新の状態を取得',exact:true}).click();
    await book.getByText('調査・執筆中',{exact:true}).waitFor();
    plan.phase='ready_to_assemble';
    plan.units[0].status='completed';
    plan.units[1].status='blocked';
    plan.units[1].reason='画面を特定できる資料がありません。';
    await book.getByText('全担当分を受領 · 統合待ち',{exact:true}).waitFor();
    await book.getByText(/画面を特定できる資料がありません/).waitFor();

    plan.phase='assembled';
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
