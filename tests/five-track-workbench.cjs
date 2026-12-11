// Integration: legacy Excel → fixed indexed evidence → real form authoring.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const { createInterface } = require('node:readline');
const { mkdtemp, readFile, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');

async function main() {
  const root = path.resolve(__dirname, '..');
  const dir = await mkdtemp(path.join(tmpdir(), 'genzu-five-'));
  const exe = path.join(root, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');
  const server = spawn(exe, [], {cwd:root,env:{...process.env,GENZU_PORT:'0',GENZU_DATA_DIR:dir},stdio:['ignore','pipe','inherit']});
  const log = createInterface({input:server.stdout});
  let browser;
  try {
    const [line] = await once(log, 'line');
    const url = line.replace('Genzu: ','');
    browser = await chromium.launch({executablePath:process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', e=>errors.push(e.message));
    await page.goto(url);
    await page.getByText('既存の設計資料も使う（任意）',{exact:true}).click();
    const xls = Buffer.from(await readFile(path.join(root,'tests/fixtures/docs_legacy_xls.b64'),'utf8'),'base64');
    const importRequest = page.waitForResponse(r=>r.url().includes('/document/') && r.ok());
    await page.getByLabel('設計資料を直接取り込む').setInputFiles({name:'旧設計書.xls',mimeType:'application/vnd.ms-excel',buffer:xls});
    const snapshot = await (await importRequest).json();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'原文と根拠',exact:true}).click();
    await page.getByLabel('検索語',{exact:true}).fill('支払確認済み');
    await page.getByLabel('拡張子',{exact:true}).fill('xls');
    await page.getByRole('button',{name:'検索',exact:true}).click();
    await page.getByRole('button',{name:/旧設計書\.xls.*支払確認済み/}).click();
    const proofRequest = page.waitForResponse(r=>r.url().endsWith('/read') && r.ok());
    await page.getByRole('button',{name:'原文を開く',exact:true}).click();
    const proof = await (await proofRequest).json();
    assert.deepEqual(proof.documentLines[0].locator,{kind:'cell',sheet:'出荷画面',cell:'D5'});
    assert.equal(proof.snapshotId,snapshot.snapshotId);
    await page.getByText('出荷画面!D5',{exact:true}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByText('調査範囲の指定・Run の手動操作',{exact:true}).click();
    await page.getByLabel('調査対象').fill('出荷画面設計');
    await page.getByRole('button',{name:'Run を作成'}).click();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'証拠・文書レビュー',exact:true}).click();
    await page.getByRole('button',{name:"手入力で草案を作成"}).click();
    await page.getByLabel('文書種別').selectOption('screen_spec');
    await page.getByLabel('セクション').selectOption('events');
    await page.getByLabel('画面 ID ※',{exact:true}).fill('SHIP01');
    await page.getByLabel('イベント ID ※',{exact:true}).fill('SAVE');
    await page.getByLabel('契機 ※',{exact:true}).fill('登録ボタン');
    await page.getByLabel('記述の状態').selectOption('observed');
    await page.getByLabel('引用の区分').selectOption('business');
    await page.getByRole('button',{name:'表示中の原文を根拠に追加'}).click();
    await page.getByLabel('記述本文').fill('支払確認の完了を記録する');
    const draftRequest=page.waitForResponse(r=>r.url().endsWith('/draft') && r.ok());
    await page.getByRole('button',{name:'草案を保存'}).click();
    const saved=await (await draftRequest).json();
    assert.equal(saved.draft.statements[0].fields.screenId,'SHIP01');
    assert.equal(saved.draft.statements[0].sourceRefs[0].evidenceId,proof.evidenceId);
    await page.getByText('登録ボタン',{exact:true}).waitFor();
    assert.deepEqual(errors, []);
    console.log('Passed: Chromium direct BIFF XLS, filtered indexed search, original D5 evidence, and Japanese screen template fields.');
  } finally {
    await browser?.close();
    if (server.exitCode===null && server.signalCode===null) {
      const done=once(server,'exit');server.kill();await done;
    }
    await rm(dir,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
