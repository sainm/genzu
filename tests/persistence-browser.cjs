// Real Chromium flow with a local Java project and a new, named case.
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
  const tmp = await fs.mkdtemp(path.join(os.tmpdir(), 'genzu-intake-'));
  let server, browser;
  try {
    server = spawn(binary, {cwd: root, env: {...process.env, GENZU_PORT:'0', GENZU_DATA_DIR:tmp}, stdio:['ignore','pipe','inherit']});
    const [line] = await once(createInterface({input:server.stdout}), 'line');
    const url = line.replace('Genzu: ', '');
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    const headers = {'X-Genzu-Local':'1','Content-Type':'application/json'};
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    page.setDefaultTimeout(8000);
    const capture=async name=>{
      if(process.env.GENZU_PREVIEWS)await page.screenshot({path:path.join(process.env.GENZU_PREVIEWS,name+'.png')});
    };
    const desktop={width:1440,height:960};
    await page.setViewportSize(desktop);
    await page.goto(url);
    await page.getByRole('heading',{name:'ソースを取り込む'}).waitFor();
    assert.equal(await page.locator('.logo img').evaluate(img=>img.naturalWidth>0),true);
    assert.equal(await page.locator('link[rel=icon]').count(),1);
    assert.equal(await page.locator('[role=tab] svg').count(),3);
    await capture('intake');
    await page.getByRole('tab',{name:'フォルダー・ファイル'}).click();
    const file=(name,text)=>({name,mimeType:'text/plain',buffer:Buffer.from(text)});
    const source=file('OrderMapper.java','package app;\n@Mapper public interface OrderMapper { Order load(long id); }');
    const add=page.getByLabel('ファイルを追加');
    await add.setInputFiles([source,
      file('Order.xml','<mapper namespace="app.OrderMapper">\n<select id="load">select * from orders</select>\n</mapper>'),
      file('Order.java','package app;\nimport jakarta.persistence.*;\n@Entity @Table(name="orders") public class Order {}'),
      file('Orders.java','package app;\ninterface Orders extends JpaRepository<Order, Long> {}'),
      file('schema.sql','create table orders (id int);'),file('other.txt','irrelevant')]);
    await page.getByRole('button',{name:'other.txt を選択から外す'}).click();
    await add.setInputFiles(source);
    await page.getByText(/同じパスの 1 件/).waitFor();
    await capture('selection');
    await page.getByRole('button',{name:'固定版として保存'}).click();
    await page.getByText('MyBatis',{exact:true}).waitFor();
    await page.getByText('JPA／Spring Data JPA',{exact:true}).waitFor();
    await page.getByLabel('案件名（任意）',{exact:true}).fill('受注管理');
    await page.getByRole('button',{name:'設計書一式の作成を始める'}).click();
    await page.waitForURL(/run=.*#book/);
    const records=await (await fetch(url+api+'/cases',{headers})).json();
    assert.equal(records.length,1);
    assert.equal(records[0].title,'受注管理');
    const nav=page.locator('.rail nav a');
    assert.equal(await nav.count(),11);
    for(let i=0;i<11;i++){
      const item=nav.nth(i);
      assert.equal(await item.locator('svg').count(),1);
      await item.click();
      await page.locator('.studio-guide summary').waitFor();
      assert((await page.title()).includes(await item.innerText()));
      await capture('page-'+i);
      if((await item.getAttribute('href'))==='#source-structure'){
        await page.getByRole('button',{name:'構造を抽出'}).click();
        const db=page.locator('.db-trace');
        await db.getByText(/テーブル指定/).first().waitFor();
        await capture('mapping');
        await db.getByRole('button',{name:/Order.xml:2/}).first().click();
        await page.getByRole('dialog').getByText(/select .+ from orders/).waitFor();
        await page.getByRole('dialog').getByText('閉じる').click();
      }
      for (const width of [390,820,1440]){
        await page.setViewportSize({width,height:960});
        const scroll=await page.evaluate(()=>document.documentElement.scrollWidth);
        assert(scroll<=width,await page.title()+' overflow '+width+' / '+scroll);
      }
    }
    // A declaration on the second page must be reachable from page one by search.
    const post=async (pathname,body)=>{
      const res=await fetch(url+api+pathname,{method:'POST',headers,body:JSON.stringify(body)});
      assert(res.ok,await res.clone().text());
      return res.json();
    };
    const batch=await post('/snapshots',{files:[{sourceSetId:'app',relativePath:'all.sql',
      text:Array.from({length:650},(_,i)=>'CREATE TABLE ledger_'+i+' (id int);').join('\n')}]});
    const large=await post('/runs',{snapshotId:batch.snapshotId,target:'仕訳帳',idempotencyKey:'bulk-browser'});
    await page.goto(url+'/?run='+large.runId+'#source-structure');
    const section=page.locator('#structure');
    await section.getByRole('button',{name:'構造を抽出'}).click();
    await section.getByText(/宣言 650 件/).waitFor();
    assert.equal(await section.getByText(/抽出上限に達しました/).count(),0);
    await section.getByRole('button',{name:'次の取得範囲'}).click();
    await section.getByText('ledger_600',{exact:true}).waitFor();
    await capture('large-project');
    await section.getByRole('button',{name:'前の取得範囲'}).click();
    await section.getByText('ledger_0',{exact:true}).waitFor();
    await section.getByLabel('宣言値／ファイルで絞る').fill('ledger_649');
    await section.getByText('ledger_649',{exact:true}).waitFor();
    assert.equal(await section.locator('tbody tr').count(),1);
    assert.deepEqual(errors,[]);
    console.log('Passed: import preview, duplicate, named case, MyBatis and JPA evidence, 11 workspaces and 3 widths.');
  } finally {
    await browser?.close();
    if (server && server.exitCode === null && server.signalCode === null) {
      const done=once(server,'exit'); server.kill(); await done;
    }
    await fs.rm(tmp,{recursive:true,force:true});
  }
}
const timeout = setTimeout(()=>{console.error('Intake test timed out');process.exit(1);},45000);
main().catch(error=>{console.error(error);process.exitCode=1;}).finally(()=>clearTimeout(timeout));
