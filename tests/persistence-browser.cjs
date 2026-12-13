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
    const steps=page.getByRole('list',{name:'設計書の作成手順'});
    assert.equal(await steps.getByRole('listitem').count(),3);
    assert.equal(await steps.getByRole('link').count(),0);
    await capture('intake');
    await page.getByRole('tab',{name:'フォルダー・ファイル'}).press('ArrowRight');
    await page.getByRole('tab',{name:'リポジトリ URL',selected:true}).waitFor();
    await page.getByRole('tab',{name:'リポジトリ URL'}).press('Home');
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
    const recommendation=page.getByRole('region',{name:'推奨の設計書と作成範囲'});
    assert.match(await recommendation.innerText(),/業務仕様書/);
    assert.match(await recommendation.innerText(),/システム詳細設計書/);
    assert.match(await recommendation.innerText(),/データ設計・テーブル定義/);
    assert(!((await recommendation.innerText()).includes('バッチ処理設計')));
    const start=await recommendation.getByRole('button',{name:'設計書一式の作成を始める'}).boundingBox();
    assert(start && start.y+start.height < desktop.height,'start action should be above long module lists');
    await capture('book-recommendation');
    await recommendation.getByRole('button',{name:/採用理由・判定待ち/}).press('Enter');
    assert.equal(await page.evaluate(()=>document.activeElement.id),'rs-reasons');
    await page.getByLabel('案件名（任意）',{exact:true}).fill('受注管理');
    await page.getByLabel('今回確認する業務（任意）',{exact:true}).fill('発注');
    // Lose the response, not the request: the real server already has a named
    // case and a frozen Run. The next tab reload must reuse the same request.
    const launchRequests=[];
    let lostRun;
    await page.route('**'+api+'/runs',async route=>{
      if(route.request().method()!=='POST')return route.continue();
      launchRequests.push(route.request().postDataJSON());
      if(launchRequests.length!==1)return route.continue();
      const response=await route.fetch();
      assert(response.ok(),await response.text());
      lostRun=await response.json();
      return route.abort('failed');
    });
    await recommendation.getByRole('button',{name:'設計書一式の作成を始める'}).click();
    await recommendation.getByText(/前回の作成依頼の結果/).waitFor();
    await page.reload();
    await recommendation.getByText(/前回の作成依頼の結果/).waitFor();
    assert.equal(await page.getByLabel('案件名（任意）',{exact:true}).inputValue(),'受注管理');
    assert.equal(await page.getByLabel('今回確認する業務（任意）',{exact:true}).inputValue(),'発注');
    assert(await page.getByLabel('今回確認する業務（任意）',{exact:true}).isDisabled());
    await page.getByRole('button',{name:'設計書一式の作成を始める'}).click();
    await page.waitForURL(/run=.*#book/);
    const records=await (await fetch(url+api+'/cases',{headers})).json();
    assert.equal(records.length,1);
    assert.equal(records[0].title,'受注管理');
    assert.equal(launchRequests.length,2);
    assert.deepEqual(launchRequests[0],launchRequests[1]);
    assert.equal(new URL(page.url()).searchParams.get('run'),lostRun.runId);
    const read=async path=>(await fetch(url+api+path,{headers})).json();
    const caseUrl='/cases/'+records[0].caseId;
    assert.deepEqual((await read(caseUrl)).runIds,[lostRun.runId]);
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
    // A fresh source version may reuse the same paths: never merge it into the
    // previous Snapshot or register a second unrelated case.
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.getByRole('checkbox',{name:/この案件の新版として取り込む/}).check();
    await page.getByRole('tab',{name:'フォルダー・ファイル'}).click();
    await add.setInputFiles(file('OrderMapper.java','public interface OrderMapper { void update(); }'));
    await page.getByRole('button',{name:'固定版として保存'}).click();
    const register=recommendation.getByRole('button',{name:'この案件に固定版を登録して一式作成を始める'});
    await register.waitFor();
    const secondSnapshot=new URL(page.url()).searchParams.get('snapshot');
    assert.notEqual(secondSnapshot,lostRun.input.snapshotId);
    assert.equal((await read(caseUrl)).snapshotIds.length,1,'preview must not register a snapshot');
    await page.reload();
    await register.click();
    await page.waitForURL(/run=.*#book/);
    const secondRun=new URL(page.url()).searchParams.get('run');
    const updated=await read(caseUrl);
    assert.notEqual(secondRun,lostRun.runId);
    assert.deepEqual(updated.runIds.sort(),[lostRun.runId,secondRun].sort());
    assert.deepEqual(updated.snapshotIds.sort(),[lostRun.input.snapshotId,secondSnapshot].sort());
    assert.equal((await read('/snapshots/'+secondSnapshot)).files.length,1);
    assert.equal((await read('/snapshots/'+lostRun.input.snapshotId)).files.length,5);
    assert.equal((await read('/cases')).length,1);

    const post=async (pathname,body)=>{
      const res=await fetch(url+api+pathname,{method:'POST',headers,body:JSON.stringify(body)});
      assert(res.ok,await res.clone().text());
      return res.json();
    };
    // Interrupt only generation. Snapshot, Run, frozen selection and recovery use the real API.
    const sources=await post('/snapshots',{files:[
      {sourceSetId:'orders',relativePath:'Order.java',text:'class Order {}'},
      {sourceSetId:'orders',relativePath:'rules.md',text:'注文条件'},
      {sourceSetId:'other',relativePath:'Audit.java',text:'class Audit {}'}
    ],excluded:[]});
    // Unsubmitted intake belongs to its case. If an old file with the same
    // path survives, duplicate handling keeps A's content in B's new version.
    const otherCase=await post('/cases',{title:'在庫管理',snapshotId:sources.snapshotId,idempotencyKey:'inventory'});
    const intake=()=>page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
    await page.goto(url+'/?case='+records[0].caseId+'#intake');
    await page.getByRole('checkbox',{name:/この案件の新版として取り込む：受注管理/}).check();
    await add.setInputFiles([file('Entry.java','class OrderEntry {}'),file('order.bin','unsupported')]);
    await page.getByText('1 件を準備中',{exact:true}).waitFor();
    const tab=name=>page.getByRole('tab',{name,exact:true}).click();
    await tab('リポジトリ URL');
    const repo=page.getByRole('textbox',{name:'リポジトリ URL',exact:true});
    await repo.fill('https://example.invalid/orders.git');
    await tab('ZIP');
    await page.getByLabel('ZIP ファイル',{exact:true}).setInputFiles(file('orders.zip','not submitted'));
    await tab('フォルダー・ファイル');
    await page.getByText('1 件を準備中',{exact:true}).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'復元と引継ぎ'}).click();
    await page.getByText(/保存済みの復元案件（/).click();
    const switchCase=page.getByRole('button',{name:/在庫管理/});
    const overview=()=>page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'復元と引継ぎ'}).click();
    await Promise.all([
      page.waitForEvent('dialog').then(async dialog=>{
        const warning=dialog.message();
        await dialog.dismiss();
        assert.match(warning,/未保存/);
      }),
      switchCase.click()
    ]);
    assert.equal(new URL(page.url()).searchParams.get('case'),records[0].caseId);
    await intake();
    await page.getByText('1 件を準備中',{exact:true}).waitFor();
    await tab('リポジトリ URL');
    assert.equal(await repo.inputValue(),'https://example.invalid/orders.git');
    await tab('ZIP');
    assert(await page.getByRole('button',{name:'ZIP を取り込む',exact:true}).isEnabled());
    await tab('フォルダー・ファイル');
    await overview();
    page.once('dialog',dialog=>dialog.accept());
    await switchCase.click();
    await page.getByRole('heading',{name:'在庫管理',exact:true}).waitFor();
    await intake();
    await page.getByRole('checkbox',{name:/この案件の新版として取り込む：在庫管理/}).check();
    await tab('リポジトリ URL');
    assert.equal(await repo.inputValue(),'');
    await tab('ZIP');
    assert(await page.getByRole('button',{name:'ZIP を取り込む',exact:true}).isDisabled());
    await tab('フォルダー・ファイル');
    await add.setInputFiles(file('Entry.java','class StockEntry {}'));
    await page.getByRole('button',{name:'固定版として保存'}).click();
    await register.waitFor();
    assert.equal(new URL(page.url()).searchParams.get('case'),otherCase.caseId);
    const fixed=await read('/snapshots/'+new URL(page.url()).searchParams.get('snapshot'));
    const quote=await post('/snapshots/'+fixed.snapshotId+'/read',{sourceId:fixed.files[0].sourceId,startLine:1,endLine:1});
    assert.equal(quote.excerpt,'class StockEntry {}','new case must never keep the previous case’s same-path source');
    assert.deepEqual(fixed.excluded,[]);
    await page.goto(url+'/?snapshot='+sources.snapshotId+'#profile');
    await page.getByText('資料群を絞る（指定なしは全体）').click();
    await page.getByRole('checkbox',{name:'orders',exact:true}).check();
    await page.getByText(/業務資料の指定（任意）/).click();
    await page.getByRole('checkbox',{name:/rules.md/}).check();
    let intercepted=0, runPosts=0;
    page.on('request',req=>{
      if(req.method()==='POST' && new URL(req.url()).pathname===api+'/runs')runPosts++;
    });
    await page.route('**/runs/*/generation',route=>{
      if(route.request().method()==='POST' && ++intercepted===1)
        return route.fulfill({status:503,json:{message:'一時停止'}});
      return route.continue();
    });
    await recommendation.getByRole('button',{name:'設計書一式の作成を始める'}).click();
    await page.getByRole('alert').filter({hasText:'一時停止'}).waitFor();
    const frozenId=new URL(page.url()).searchParams.get('run');
    assert(frozenId,'reload must retain an already created Run');
    await page.reload();
    const retry=recommendation.getByRole('button',{name:'同じ Run で一式作成を再試行'});
    await retry.waitFor();
    assert.match(await recommendation.locator('.start-scope').innerText(),/選択した資料群：orders[\s\S]*対象 2 件 · 業務資料の指定 1 件/);
    await retry.press('Enter');
    await page.waitForURL(/run=.*#book/);
    assert.equal(new URL(page.url()).searchParams.get('run'),frozenId);
    await page.locator('#book').getByText('対象の資料群：orders',{exact:true}).waitFor();
    assert.equal(intercepted,2);
    assert.equal(runPosts,1,'a retry must never create another Run');
    await page.goto(url+'/?run='+frozenId+'#profile');
    await page.reload();
    await recommendation.getByText(/この Run は一部の資料群に限定/).waitFor();
    assert.equal(await retry.count(),0);
    // Do not let a whole-Snapshot search or an old quote leak across scopes.
    await page.goto(url+'/?run='+frozenId+'#evidence');
    await page.getByText(/この Run の対象資料 2 件/).waitFor();
    await page.getByText('ファイルを指定して開く').click();
    const entries=page.getByLabel('原文ファイル').locator('option');
    assert.equal(await entries.count(),3); // placeholder, Order.java, rules.md
    assert.equal(await entries.filter({hasText:'Audit.java'}).count(),0);
    await page.getByLabel('検索語',{exact:true}).fill('class');
    const scopedResponse=page.waitForResponse(url+api+'/runs/'+frozenId+'/indexed-search');
    await page.getByRole('button',{name:'検索',exact:true}).click();
    const scopedSearch=await (await scopedResponse).json();
    assert.equal(scopedSearch.indexedCount,2);
    assert.deepEqual(scopedSearch.hits.map(hit=>hit.file.relativePath),['Order.java']);
    await page.getByRole('button',{name:/Order.java:1/}).click();
    const runQuote=page.waitForResponse(url+api+'/runs/'+frozenId+'/read');
    await page.getByRole('button',{name:'原文を開く'}).click();
    assert.equal((await (await runQuote).json()).file.sourceSetId,'orders');
    await page.locator('#evidence .quote').getByText('class Order {}',{exact:true}).waitFor();
    // A declaration on the second page must be reachable from page one by search.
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
    console.log('Passed: import preview, duplicate, lost /runs response and reload, named case versioning, cross-case import isolation, filtered Run reload/retry, MyBatis and JPA evidence, 11 workspaces and 3 widths.');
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
