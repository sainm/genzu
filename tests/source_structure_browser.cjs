// Real Chromium flow: fixed Run -> structure -> source locator -> original Evidence.
const assert = require('node:assert/strict');
const {once} = require('node:events');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const {spawn} = require('node:child_process');
const {createInterface} = require('node:readline');
const {chromium} = require('playwright');

const root = path.resolve(__dirname, '..');
const binary = path.join(root, 'server', 'target', 'debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');
const api = '/api/v1/projects/workspace';

async function main() {
  const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'genzu-source-structure-'));
  let server, browser;
  try {
    server = spawn(binary, {cwd: root, env: {...process.env, GENZU_PORT:'0', GENZU_DATA_DIR:tmp}, stdio:['ignore','pipe','inherit']});
    const [line] = await once(createInterface({input:server.stdout}), 'line');
    const url = line.replace('Genzu: ', '');
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    const headers = {'X-Genzu-Local':'1','Content-Type':'application/json'};
    async function write(path, data) {
      const response = await fetch(url+api+path,{method:'POST',headers,body:JSON.stringify(data)});
      assert.ok(response.ok, await response.clone().text());
      return response.json();
    }
    const snapshot = await write('/snapshots',{files:[
      {sourceSetId:'legacy',relativePath:'views/order.jsp',text:'<html:form\n  action="/order">\n</html:form>'},
      {sourceSetId:'legacy',relativePath:'WEB-INF/struts-config.xml',text:'<action path="/order" type="example.Order"/>'},
      {sourceSetId:'legacy',relativePath:'java/example/Order.java',text:'package example;\nclass Order {\n}'},
      {sourceSetId:'modern',relativePath:'frontend/Product.tsx',text:"const value = fetch('/product');"},
      {sourceSetId:'modern',relativePath:'backend/api.ts',text:"router.get('/product', handler);"},
      {sourceSetId:'modern',relativePath:'Order.java',text:'@GetMapping(\n path = "/orders/{id}")'},
      {sourceSetId:'modern',relativePath:'order.py',text:"@router.post(target + '/dynamic')"},
    ],excluded:[]});
    const run = await write('/runs',{snapshotId:snapshot.snapshotId,target:'注文',idempotencyKey:'structure-browser-1'});
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(url+'/?run='+run.runId+'#structure');
    await page.getByRole('button',{name:'構造を抽出'}).click();
    const section = page.locator('#structure');
    await section.getByText('静的関係候補（実行時の接続は未確認） 3 件',{exact:true}).click();
    await section.getByText('Action 設定 → Java クラス',{exact:true}).waitFor();
    await section.getByText('fetch GET → ハンドラー候補',{exact:true}).waitFor();

    await section.getByText('未解決：単一の文字列定数として確認できない',{exact:true}).waitFor();
    await section.getByLabel('宣言値／ファイルで絞る').fill('/orders/{id}');
    const quote = page.waitForResponse(response=>response.url().endsWith('/read') && response.status() === 200);
    await section.getByRole('button',{name:'modern / Order.java:1–2'}).click();
    const evidence = await (await quote).json();
    assert.equal(evidence.snapshotId,snapshot.snapshotId);
    assert.equal(evidence.startLine,1);
    assert.equal(evidence.endLine,2);
    assert.match(evidence.excerpt,/path = "\/orders\/\{id\}"/);
    assert.match(evidence.evidenceId,/^[a-f0-9]{64}$/);
    // An API without any templates: even a filter on the entry point alone
    // should retain the downstream SQL operation and its original lines.
    const source = await write('/snapshots',{files:[
      {sourceSetId:'api',relativePath:'SalesController.java',text:`package shop;
import org.springframework.web.bind.annotation.*;
@RestController class SalesController {
 private SalesService sales;
 @PostMapping("/close") void submit(){sales.close();}
}`},
      {sourceSetId:'api',relativePath:'SalesService.java',text:`package shop;
import org.springframework.jdbc.core.JdbcTemplate;
class SalesService {
 private JdbcTemplate jdbc;
 void close() {
   jdbc.update("INSERT INTO archive SELECT * FROM sales");
 }
}`},
      {sourceSetId:'api',relativePath:'schema.ddl',text:'CREATE TABLE sales(id int);\nCREATE TABLE archive(id int);'}
    ],excluded:[]});
    const apiRun=await write('/runs',{snapshotId:source.snapshotId,target:'売上締め',idempotencyKey:'structure-browser-api'});
    await page.goto(url+'/?run='+apiRun.runId+'#source-structure');
    await section.getByRole('button',{name:'構造を抽出'}).click();
    await section.getByLabel('宣言値／ファイルで絞る').fill('POST /close');
    await section.getByText(/宣言 2 件/).waitFor();
    const trace=section.locator('.db-trace');
    await trace.getByRole('button',{name:/参照候補.*sales/}).waitFor();
    const sqlProof=page.waitForResponse(r=>r.url().endsWith('/read')&&r.status()===200);
    await trace.getByRole('button',{name:/更新候補.*archive/}).click();
    const sql=await (await sqlProof).json();
    assert.equal(sql.snapshotId,source.snapshotId);
    assert.equal(sql.startLine,6);
    assert.match(sql.excerpt,/INSERT INTO archive SELECT .* FROM sales/);
    assert.deepEqual(errors,[]);
    console.log('Passed: real browser structural index, candidate/unknown separation, filters, and fixed-version Evidence click.');
  } finally {
    await browser?.close();
    if (server && server.exitCode === null && server.signalCode === null) {
      const done=once(server,'exit'); server.kill(); await done;
    }
    await fs.rm(tmp,{recursive:true,force:true});
  }
}
const timeout = setTimeout(()=>{console.error('Structure browser test timed out');process.exit(1);},45000);
main().catch(error=>{console.error(error);process.exitCode=1;}).finally(()=>clearTimeout(timeout));
