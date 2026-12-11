// Exercise direct XLS upload -> persistent search -> fixed Cell locator through React.
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const { mkdtemp, readFile, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { createInterface } = require('node:readline');
const { chromium } = require('playwright');

const root = path.resolve(__dirname, '..');
async function main() {
  const dir = await mkdtemp(path.join(tmpdir(), 'genzu-document-browser-'));
  let server, browser;
  try {
    const binary = path.join(root, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');
    server = spawn(binary, [], {cwd:root, env:{...process.env, GENZU_PORT:'0', GENZU_DATA_DIR:path.join(dir,'data')}, stdio:['ignore','pipe','inherit']});
    const [line] = await once(createInterface({input:server.stdout}), 'line');
    const url = line.replace('Genzu: ', '');
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    browser = await chromium.launch({executablePath:process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    await page.goto(url);
    await page.getByText('既存の設計資料も使う（任意）',{exact:true}).click();
    const base64 = await readFile(path.join(__dirname,'fixtures/docs_legacy_xls.b64'),'utf8');
    await page.getByLabel('設計資料を直接取り込む', {exact:true}).setInputFiles({name:'旧設計.xls',mimeType:'application/vnd.ms-excel',buffer:Buffer.from(base64,'base64')});
    await page.getByText('設計資料を固定版に保存しました。抽出位置から根拠を確認できます。', {exact:true}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'原文と根拠',exact:true}).click();
    await page.getByLabel('検索語').fill('支払確認済み');
    await page.getByRole('button',{name:'検索',exact:true}).click();
    await page.getByRole('button',{name:/旧設計.xls:1/}).click();
    await page.getByRole('button',{name:'原文を開く',exact:true}).click();
    await page.getByText('出荷画面!D5',{exact:true}).waitFor();
    await page.locator('.quote').getByText('支払確認済みの注文のみ出荷できる',{exact:true}).waitFor();
    assert.deepEqual(errors, []);
    console.log('Passed: Chromium direct legacy XLS upload, indexed search, and reviewed sheet/cell locator.');
  } finally {
    await browser?.close();
    if (server && server.exitCode === null && server.signalCode === null) {
      const exit = once(server, 'exit'); server.kill(); await exit;
    }
    await rm(dir,{recursive:true,force:true});
  }
}
const timeout = setTimeout(()=>{console.error('Document browser timeout'); process.exit(1);}, 70_000);
main().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>clearTimeout(timeout));
