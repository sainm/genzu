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
    const intake=()=>page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByRole('tab',{name:'フォルダー・ファイル'}).click();
    await page.getByLabel('ファイルを追加').setInputFiles({name:'Order.java',mimeType:'text/plain',buffer:Buffer.from('class Order {}')});
    await page.getByText('既存の設計資料も使う（任意）',{exact:true}).click();
    const upload=page.getByLabel('設計資料を直接取り込む',{exact:true});
    await page.getByText(/選択中のソースを先に固定版として保存してください/).waitFor();
    assert(await upload.isDisabled());
    await page.getByRole('button',{name:'固定版として保存'}).click();
    await page.waitForURL(/snapshot=.*#profile/);
    const original=new URL(page.url()).searchParams.get('snapshot');
    await intake();
    const append=page.getByRole('checkbox',{name:'選択中の固定版に設計資料を追加'});
    assert(await append.isChecked());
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
    const first=new URL(page.url()).searchParams.get('snapshot');
    assert.notEqual(first,original);
    await intake();
    assert(await append.isChecked());
    await upload.setInputFiles({name:'仕様.xls',mimeType:'application/vnd.ms-excel',buffer:Buffer.from(base64,'base64')});
    await page.getByText(/設計資料を固定版に保存しました/).waitFor();
    const second=new URL(page.url()).searchParams.get('snapshot');
    const get=async id=>(await fetch(url+'/api/v1/projects/workspace/snapshots/'+id,{headers:{'X-Genzu-Local':'1'}})).json();
    assert.equal((await get(original)).files.length,1);
    assert.deepEqual((await get(first)).files.map(f=>f.sourceSetId).sort(),['docs-01','source-01']);
    assert.deepEqual((await get(second)).files.map(f=>f.sourceSetId).sort(),['docs-01','docs-02','source-01']);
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
