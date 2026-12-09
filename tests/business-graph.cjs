/* Run against the compiled Genzu binary and built React assets. */
const {chromium} = require('playwright');
const assert = require('node:assert/strict');
const {spawn} = require('node:child_process');
const {mkdtemp, rm} = require('node:fs/promises');
const {tmpdir} = require('node:os');
const path = require('node:path');
const {createInterface} = require('node:readline');
const {once} = require('node:events');

async function main() {
  const root = path.resolve(__dirname, '..');
  const temp = await mkdtemp(path.join(tmpdir(), 'genzu-graph-'));
  const proc = spawn(path.join(root, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu'), [],
    {cwd:root,env:{...process.env,GENZU_DATA_DIR:temp,GENZU_PORT:'0'},stdio:['ignore','pipe','inherit']});
  let browser, page;
  const errors = [];
  try {
    const [line] = await Promise.race([
      once(createInterface({input:proc.stdout}), 'line'),
      once(proc,'exit').then(([code]) => { throw Error('Server exited: ' + code); }),
    ]);
    const base = line.replace('Genzu: ', '');
    const api = base + '/api/v1/projects/workspace';
    browser = await chromium.launch({executablePath:process.env.CHROMIUM_BIN || undefined});
    page = await browser.newPage();
    page.setDefaultTimeout(10000);
    page.on('pageerror', e => errors.push(e.message));
    const headers = {'X-Genzu-Local':'1'};
    const post = async (u, data) => {
      const res = await page.request.post(api+u,{data,headers});
      assert.ok(res.ok(), await res.text()); return res.json();
    };
    const snap = await post('/snapshots',{files:[{sourceSetId:'business',relativePath:'rules.md',text:'決済済みの場合のみ出荷可能'}],excluded:[]});
    const proof = await post('/snapshots/'+snap.snapshotId+'/read',{sourceId:snap.files[0].sourceId,startLine:1,endLine:1});
    const run = await post('/runs',{snapshotId:snap.snapshotId,target:'出荷条件',idempotencyKey:'graph'});
    await page.goto(base+'/?run='+run.runId+'#graph');
    const graph = page.locator('#graph');
    await graph.getByText('まだノードはありません。', {exact:false}).waitFor().catch(async e => { console.error(await page.locator('body').innerText(), errors); throw e; });
    async function add(label, kind) {
      await graph.getByRole('button',{name:'ノードを追加',exact:true}).click();
      await graph.getByLabel('業務名称').fill(label);
      await graph.getByLabel('分類').selectOption(kind);
      await graph.getByRole('button',{name:'ノードを保存',exact:true}).click();
      await graph.getByRole('button',{name:label+'：'+(kind==='rule'?'業務ルール':'業務概念'),exact:true}).waitFor();
    }
    await add('出荷条件','rule');
    await add('受注','concept');
    await graph.getByRole('button',{name:'関係を追加',exact:true}).click();
    await graph.getByLabel('関係',{exact:true}).selectOption('governs');
    await graph.getByLabel('確認区分').selectOption('observed');
    await graph.getByLabel('Evidence ID',{exact:true}).fill(proof.evidenceId);
    await graph.getByLabel('Source ID',{exact:true}).fill(proof.file.sourceId);
    await graph.getByRole('button',{name:'指定した根拠を追加',exact:true}).click();
    await graph.getByRole('button',{name:'関係を保存',exact:true}).click();
    const edgeName = '出荷条件から受注：規定する（根拠あり）';
    await graph.getByRole('button',{name:edgeName,exact:true}).waitFor();
    await page.reload();
    await graph.getByRole('button',{name:edgeName,exact:true}).click();
    await graph.getByRole('button',{name:'原文を表示',exact:true}).click();
    await page.getByText('決済済みの場合のみ出荷可能',{exact:true}).waitFor();
    await graph.getByRole('button',{name:'受注：業務概念',exact:true}).click();
    await graph.getByRole('button',{name:'このノードの周辺を展開',exact:true}).click();
    await graph.getByRole('button',{name:'全体表示',exact:true}).waitFor();
    await graph.getByLabel('名称・説明・ID').fill('not-in-graph');
    await graph.getByRole('button',{name:'グラフを検索',exact:true}).click();
    await graph.getByText('該当するノードがありません。',{exact:true}).waitFor();
    assert.deepEqual(errors,[]);
    console.log('Passed: browser graph creation, persisted evidence link, traversal, and query.');
  } catch (e) {
    if (page) console.error(await page.locator('body').innerText().catch(() => ''), errors);
    throw e;
  } finally {
    await browser?.close();
    if (proc.exitCode === null && proc.signalCode === null) {
      const exited = once(proc,'exit'); proc.kill(); await exited;
    }
    await rm(temp,{recursive:true,force:true});
  }
}
main().catch(e => {console.error(e);process.exitCode=1;});
