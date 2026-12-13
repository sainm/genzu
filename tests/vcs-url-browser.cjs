// Opt-in live repository imports through the real browser, Rust server and VCS CLIs.
const {chromium}=require('playwright');
const {spawn}=require('node:child_process');
const {once}=require('node:events');
const {createInterface}=require('node:readline');
const {mkdtemp,rm}=require('node:fs/promises');
const {tmpdir}=require('node:os');
const path=require('node:path');
const assert=require('node:assert/strict');
const root=path.resolve(__dirname,'..');
const git=process.env.GENZU_TEST_GIT_URL;
const svn=process.env.GENZU_TEST_SVN_URL;
if(!git&&!svn)throw Error('Set GENZU_TEST_GIT_URL and/or GENZU_TEST_SVN_URL to authorized anonymous test repositories.');
(async()=>{
 const data=await mkdtemp(path.join(tmpdir(),'genzu-vcs-browser-'));
 const proc=spawn(path.join(root,'server/target/debug',process.platform==='win32'?'genzu.exe':'genzu'),[],{
   cwd:root,env:{...process.env,GENZU_PORT:'0',GENZU_DATA_DIR:data},stdio:['ignore','pipe','inherit']});
 let b;
 try {
   const [line]=await once(createInterface({input:proc.stdout}),'line');
   const server=line.replace('Genzu: ','');
   b=await chromium.launch({executablePath:process.env.CHROMIUM_BIN||undefined,args:['--no-sandbox']});
   const page=await b.newPage({viewport:{width:1440,height:1000}});
   const errors=[]; page.on('pageerror',e=>errors.push(e.message));
   await page.goto(server);
   await page.getByRole('tab',{name:'リポジトリ URL',exact:true}).click();
   const form=page.getByRole('form',{name:'リポジトリ URL から取り込む'});
   const urlField=form.getByLabel('リポジトリ URL',{exact:true});
   const submit=form.getByRole('button',{name:'URL から取り込む'});
   const advanced=form.getByText('指定バージョン・文字コード（任意）',{exact:true});
   const endpoint=server+'/api/v1/projects/workspace/vcs-import';
   const headers={'X-Genzu-Local':'1'};
   assert.equal((await page.request.post(endpoint,{data:{}})).status(),403);
   const invalid=await page.request.post(endpoint,{headers,data:{system:'git',url:'file:///repo',sourceSetId:'r'}});
   assert.equal(invalid.status(),422);
   assert.deepEqual(await (await page.request.get(server+'/api/v1/projects/workspace/snapshots',{headers})).json(),[]);
   for(const [label,source,old] of [['Git',git,process.env.GENZU_TEST_GIT_REVISION],['SVN',svn,process.env.GENZU_TEST_SVN_REVISION]]){
     if(!source)continue;
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
     await form.getByRole('radio',{name:label,exact:true}).check();
     await urlField.fill(source);
     const exact=form.getByLabel(label==='Git'?'Git コミット ID（指定する場合）':'SVN リビジョン（指定する場合）');
     assert.equal(await exact.isVisible(),false);
     const load=async(input)=>{
       const wait=page.waitForResponse(r=>r.url()===endpoint&&r.request().method()==='POST',{timeout:100000});
       await submit.click();
       const response=await wait;
       const snap=await response.json();
       assert.equal(response.status(),200,JSON.stringify(snap).slice(0,400));
       assert.equal(response.request().postDataJSON().revision,input);
       await page.getByText('リポジトリを取り込み、取得した版を固定しました。',{exact:true}).waitFor();
       return snap;
     };
     const latest=await load();
     const [origin]=latest.vcsOrigins;
     assert.equal(origin.system,label.toLowerCase());
     assert.equal(origin.resolvedFrom.url,source);
     if(label==='Git')assert.ok(origin.resolvedFrom.branch);
     assert.equal(await page.getByText(origin.revision,{exact:true}).isVisible(),false);
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
     await page.getByText('バージョン詳細',{exact:true}).click();
     assert.equal(await page.getByText(origin.revision,{exact:true}).isVisible(),true);
     if(old){
       await advanced.click(); await exact.fill(old);
       const pinned=await load(old);
       assert.equal(pinned.vcsOrigins[0].revision,old);
       const previous=await (await page.request.get(server+'/api/v1/projects/workspace/snapshots/'+latest.snapshotId,{headers})).json();
       assert.equal(previous.vcsOrigins[0].revision,origin.revision);
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'資料・生成範囲',exact:true}).click();
       await advanced.click();
     }
     console.log(label,origin.revision,latest.files.length+' files');
   }
   assert.deepEqual(errors,[]);
 } finally{
   await b?.close();
   if(proc.exitCode===null&&proc.signalCode===null){const exit=once(proc,'exit');proc.kill();await exit;}
   await rm(data,{recursive:true,force:true});
 }
})().catch(e=>{console.error(e);process.exitCode=1;});
