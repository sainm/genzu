// Real Chromium -> built React -> Rust archive route; no model needed.
const assert = require('node:assert/strict');
const { spawn, execFileSync } = require('node:child_process');
const { once } = require('node:events');
const { mkdtemp, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { createInterface } = require('node:readline');
const { chromium } = require('playwright');

const ROOT = path.resolve(__dirname, '..');
const binary = path.join(ROOT, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');

async function main() {
  const tmp = await mkdtemp(path.join(tmpdir(), 'genzu-zip-browser-'));
  const zip = path.join(tmp, 'source.zip');
  let browser, server;
  try {
    execFileSync('python3', ['-c', [
      'import sys, zipfile',
      'with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as z:',
      '    z.writestr("app/start.ts", b"export const active = true;\\n")',
      '    z.writestr("設計/発送.txt", "出荷条件：保留".encode("cp932"))',
    ].join('\n'), zip]);
    server = spawn(binary, [], {
      cwd: ROOT,
      env: { ...process.env, GENZU_PORT: '0', GENZU_DATA_DIR: path.join(tmp, 'data') },
      stdio: ['ignore', 'pipe', 'inherit'],
    });
    const [line] = await once(createInterface({ input: server.stdout }), 'line');
    const url = line.replace('Genzu: ', '');
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined });
    const page = await browser.newPage();
    page.setDefaultTimeout(10000);
    const pageErrors = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await page.goto(url);
    await page.getByRole('tab',{name:'ZIP',exact:true}).click();
    await page.getByText('文字コード・版・資料群の設定（任意）',{exact:true}).click();
    const file = page.getByLabel('ZIP ファイル', { exact: true });
    const encoding = page.locator('form').filter({has: file}).getByLabel('Windows-31J（CP932）を許可');
    const button = page.getByRole('button', { name: 'ZIP を取り込む' });
    await file.setInputFiles(zip);
    await button.click();
    await page.getByRole('status').getByText('ZIP の資料を固定版に保存しました。',{exact:true}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByText('取込記録・固定版 ID',{exact:true}).click();
    await page.getByText('索引対象外の資料 1 件', { exact: true }).click();
    await page.getByText('archive-01 / 設計/発送.txt', { exact: false }).waitFor();
    const excludedVersion=new URL(page.url()).searchParams.get('snapshot');

    await encoding.check();
    await file.setInputFiles(zip);
    await button.click();
    await page.getByRole('status').getByText('ZIP の資料を固定版に保存しました。',{exact:true}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'原文と根拠',exact:true}).click();
    await page.getByLabel('検索語').fill('出荷条件');
    await page.getByRole('button', { name: '検索', exact: true }).click();
    await page.getByText('出荷条件：保留', { exact: true }).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    // Bind the base to a real managed Run, then extend it through the UI.
    const api=url+'/api/v1/projects/workspace';
    const headers={'X-Genzu-Local':'1'};
    const base=new URL(page.url()).searchParams.get('snapshot');
    const created=await page.request.post(api+'/runs',{headers,data:{
      snapshotId:base,target:'出荷',idempotencyKey:'archive-test',studio:{sourceSetIds:[]}
    }});
    assert(created.ok(),await created.text());
    const managed=await created.json();
    // The first import saw the exact same file but could not index its bytes.
    // Neither switching CP932 on nor switching it off changes the file set.
    const attach=api+'/cases/'+managed.caseId+'/snapshots';
    const attached=await page.request.post(attach,{headers,data:{snapshotId:excludedVersion}});
    assert(attached.ok(),await attached.text());
    await page.goto(url+'/?snapshot='+excludedVersion+'&case='+managed.caseId+'#profile');
    await page.getByText(/同じ案件の固定版と比較/).click();
    await page.getByLabel('比較元の Run').selectOption(managed.runId);
    const changed=page.locator('.change-list li').filter({hasText:'設計/発送.txt'});
    await changed.waitFor();
    assert.equal(await changed.locator('strong').innerText(),'今回未索引');
    await page.goto(url+'/?run='+managed.runId+'#intake');
    await page.getByText('資料を固定済み',{exact:true}).first().waitFor();
    await page.getByRole('tab',{name:'ZIP',exact:true}).click();
    await page.getByText('文字コード・版・資料群の設定（任意）',{exact:true}).click();
    await encoding.check();
    const merge = page.getByLabel('選択中の固定版に資料群を加える（新しい固定版）');
    assert.equal(await merge.isChecked(), false, 'merging must be opt-in');
    await page.getByLabel('ZIP のソース群 ID').fill('archive-02');
    await merge.check();
    await file.setInputFiles(zip);
    await button.click();
    await page.getByRole('status').getByText('ZIP の資料を固定版に保存しました。',{exact:true}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    assert.equal(await merge.isChecked(), false);
    const extended=new URL(page.url()).searchParams.get('snapshot');
    assert.notEqual(base,extended);
    const savedExtended=await page.request.get(api+'/snapshots/'+extended,{headers});
    assert((await savedExtended.json()).files.some(f=>f.sourceSetId==='archive-02'&&f.relativePath==='app/start.ts'));
    assert.equal(new URL(page.url()).searchParams.get('case'),managed.caseId);
    await page.goBack();
    await page.goBack();
    await page.getByRole('link',{name:'AI 調査',exact:true}).waitFor();
    assert.equal(new URL(page.url()).searchParams.get('run'),managed.runId);
    await page.goForward();
    const register=page.getByRole('button',{name:'この案件に固定版を登録して一式作成を始める'});
    await register.waitFor();
    await page.getByText(/同じ案件の固定版と比較/).click();
    await page.getByLabel('比較元の Run').selectOption(managed.runId);
    await page.getByText(/比較元と今回の対象資料群が異なるため/).waitFor();
    assert.equal(await page.locator('.change-list li').count(),0);
    await page.route(attach,r=>r.fulfill({status:503,json:{message:'登録を再試行'}}),{times:1});
    await register.click();
    await page.getByText('登録を再試行',{exact:true}).waitFor();
    const newRun=page.waitForResponse(r=>r.url()===api+'/runs' && r.request().method()==='POST');
    await register.click();
    const linked=await (await newRun).json();
    assert.equal(linked.caseId,managed.caseId);
    assert.equal(linked.input.snapshotId,extended);
    await page.waitForURL('**/?run='+linked.runId+'#book');
    await page.getByRole('navigation').getByRole('link',{name:'資料・生成範囲',exact:true}).click();

    await page.getByRole('tab',{name:'フォルダー・ファイル',exact:true}).click();
    const folderScope=page.getByRole('region',{name:'ソースを取り込む'});
    await folderScope.getByText('取得済みファイルの版を手入力する（任意）',{exact:true}).click();
    await folderScope.getByLabel('バージョン管理',{exact:true}).first().selectOption('svn');
    await folderScope.getByLabel('SVN リビジョン',{exact:true}).fill('000123');
    const exportDir=path.join(tmp,'svn-export');
    const {mkdir,writeFile}=require('node:fs/promises');
    await mkdir(exportDir);
    await writeFile(path.join(exportDir,'main.java'),'class Main {}\n');
    await folderScope.getByLabel('フォルダーを追加',{exact:true}).setInputFiles(exportDir);
    await folderScope.getByText('1 件を準備中',{exact:true}).waitFor();
    await folderScope.getByRole('button',{name:'固定版として保存'}).click();
    await page.getByRole('status').getByText('固定版を保存しました。',{exact:true}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.locator('.vcs-origins li').filter({hasText:'source-01 / SVN'}).waitFor();
    await page.getByText('バージョン詳細',{exact:true}).click();
    await page.getByText('123',{exact:true}).waitFor();
    await page.reload();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByText('保存済みの固定版を開く',{exact:true}).click();
    const saved=page.getByLabel('保存済みスナップショット');
    await saved.locator('option').nth(4).waitFor({state:'attached'});
    const ids=await saved.locator('option').evaluateAll(opts=>opts.slice(1).map(o=>o.value));
    let svnId;
    for (const id of ids) {
      const snap=await page.request.get(url+'/api/v1/projects/workspace/snapshots/'+id,{headers:{'X-Genzu-Local':'1'}});
      if ((await snap.json()).vcsOrigins?.[0]?.system==='svn') svnId=id;
    }
    assert.ok(svnId);
    await saved.selectOption(svnId);
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByText('バージョン詳細',{exact:true}).click();
    await page.getByText('123',{exact:true}).waitFor();
    assert.deepEqual(pageErrors, []);
    console.log('Passed: Chromium ZIP upload, visible exclusions, explicit CP932 and search of the normalized source.');
  } finally {
    await browser?.close();
    if (server && server.exitCode === null && server.signalCode === null) {
      const exit = once(server, 'exit');
      server.kill();
      await exit;
    }
    await rm(tmp, { recursive: true, force: true });
  }
}
const timeout = setTimeout(() => { console.error('ZIP browser test timed out'); process.exit(1); }, 80_000);
main().catch(error => { console.error(error); process.exitCode = 1; }).finally(() => clearTimeout(timeout));
