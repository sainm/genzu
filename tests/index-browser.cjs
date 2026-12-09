// Chromium checks search filters, Unicode, pagination and fixed original quote.
const assert = require('node:assert/strict');
const { once } = require('node:events');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { createInterface } = require('node:readline');
const { chromium } = require('playwright');

const root = path.resolve(__dirname, '..');
const bin = path.join(root, 'server', 'target', 'debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');
const api = '/api/v1/projects/workspace';
const headers = { 'X-Genzu-Local': '1', 'Content-Type': 'application/json' };

async function main() {
  const directory = await fs.mkdtemp(path.join(os.tmpdir(), 'genzu-fts-browser-'));
  let server, browser;
  async function start() {
    server = spawn(bin, [], {cwd:root, env:{...process.env, GENZU_PORT:'0', GENZU_DATA_DIR: directory}, stdio:['ignore','pipe','inherit']});
    const [line] = await once(createInterface({input:server.stdout}), 'line');
    const base = line.replace('Genzu: ', '');
    assert.match(base, /^http:\/\/127\.0\.0\.1:\d+$/);
    return base;
  }
  async function stop() {
    if (server && server.exitCode === null && server.signalCode === null) {
      const end = once(server, 'exit');
      server.kill();
      await end;
    }
  }
  try {
    let base = await start();
    async function write(route, body) {
      const result = await fetch(base + api + route, {method:'POST',headers,body:JSON.stringify(body)});
      assert.ok(result.ok, await result.clone().text());
      return result.json();
    }
    const snapshot = await write('/snapshots', {files:[
      {sourceSetId:'modern', relativePath:'src/main.java', text:Array.from({length:26},(_,i)=>`注文 ${i+1}`).join('\n')},
      {sourceSetId:'other', relativePath:'src/main.java', text:'注文 別モジュール'},
      {sourceSetId:'modern', relativePath:'src/config.yaml', text:'注文 設定'},
    ],excluded:[{sourceSetId:'legacy',relativePath:'spec/skip.xls',reason:'unsupported'}]});
    const {runId} = await write('/runs',{snapshotId:snapshot.snapshotId,target:'注文',idempotencyKey:'fts-browser'});
    browser = await chromium.launch({executablePath:process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    await page.goto(`${base}/?run=${runId}#evidence`);
    await page.getByLabel('検索語').fill('注文');
    await page.getByLabel('検索のソース群').fill('modern');
    await page.getByLabel('相対パスの先頭').fill('src/');
    await page.getByLabel('拡張子').fill('java');
    await page.getByRole('button',{name:'検索',exact:true}).click();
    await page.getByText('一致行 1–20',{exact:true}).waitFor();
    assert.equal(await page.locator('.hits button').count(),20);
    await page.getByRole('button',{name:'次の結果'}).click();
    await page.getByText('一致行 21–26',{exact:true}).waitFor();
    assert.equal(await page.locator('.hits button').count(),6);
    await page.getByRole('button',{name:/modern \/ src\/main\.java:21/}).click();
    await page.getByRole('button',{name:'原文を開く',exact:true}).click();
    await page.locator('.quote pre').getByText('注文 21',{exact:true}).waitFor();
    const idxPath = path.join(directory,'workspace','search-index-v1',snapshot.snapshotId+'.sqlite');
    const before = await fs.stat(idxPath);
    await stop();
    base = await start();
    const persisted = await write(`/snapshots/${snapshot.snapshotId}/indexed-search`,{query:'注文',limit:1});
    assert.equal(persisted.hits[0].line,1);
    assert.equal(persisted.coverage,'partial');
    assert.equal(persisted.excludedCount,1);
    assert.equal((await fs.stat(idxPath)).mtimeMs,before.mtimeMs);
    console.log('Passed: Chromium literal Japanese, shard/filter, pagination, quote, restart-persistent index and partial scope.');
  } finally {
    await browser?.close();
    await stop();
    await fs.rm(directory,{recursive:true,force:true});
  }
}
const timeout = setTimeout(()=>{console.error('Index browser test timed out');process.exit(1);},45000);
main().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>clearTimeout(timeout));
