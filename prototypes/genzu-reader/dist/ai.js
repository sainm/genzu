let recheckTarget=null;
const AI_CLIENTS={
 copilot:['VS Code Copilot','VS Code','https://code.visualstudio.com/docs/agent-customization/mcp-servers','コマンドパレットの「MCP: Add Server」で接続先を登録します。Copilot のエージェントで Genzu のツールを有効にし、依頼文をチャットに貼り付けてください。'],
 claude:['Claude Code','ターミナル','https://code.claude.com/docs/en/mcp','Genzu を MCP サーバーとして登録します。/mcp で接続を確認してから、依頼文を Claude Code に貼り付けてください。'],
 codex:['Codex','CLI / IDE','https://developers.openai.com/codex/mcp','Genzu を MCP サーバーとして登録し、依頼文を Codex に貼り付けてください。ChatGPT Sites からは、このサイトの非公開プラグインを使う方法もあります。']
};
const aiStore='genzu-ai-job-v2';
let ai={client:'copilot',mode:'book',chapter:null,phase:'none',real:null,previous:{},notes:'',busy:false,error:''};
try{const x=JSON.parse(sessionStorage.getItem(aiStore)||'null');if(x&&AI_CLIENTS[x.client])ai={...ai,client:x.client,mode:x.mode,chapter:x.chapter,phase:x.phase,real:x.real,previous:x.previous||{}}}catch{}
const aiStage={none:'未依頼',waiting:'AI の着手待ち',reading:'AI が依頼を取得済み',returned:'草稿を受信済み',demo:'サンプル草稿あり'};
function aiSave(){try{sessionStorage.setItem(aiStore,JSON.stringify({client:ai.client,mode:ai.mode,chapter:ai.chapter,phase:ai.phase,real:ai.real,previous:ai.previous}))}catch{}}
// 接続確認の依頼は章ごとに保持し、別の章の結果には使わない。
function aiArchive(job){
 if(job&&BOOK.some(b=>b.id===job.chapter))ai.previous[job.chapter]=job;
}
function aiSyncScope(){
 let changed=false;
 for(const [id,j] of Object.entries(ai.previous)){
  if(!j||Date.parse(j.expires_at)<=Date.now()){delete ai.previous[id];changed=true;}
 }
 if(ai.real&&(!state.scope.includes(ai.real.chapter)||Date.parse(ai.real.expires_at)<=Date.now())){
  if(!(Date.parse(ai.real.expires_at)<=Date.now()))aiArchive(ai.real);
  ai.real=null;ai.phase='none';ai.chapter=null;ai.mode='book';ai.error='';changed=true;
 }
 if(ai.chapter&&!state.scope.includes(ai.chapter)){ai.chapter=null;ai.mode='book';changed=true;}
 if(changed)aiSave();
}
function previousAiJobs(){
 const rows=BOOK.flatMap(b=>{
  const j=ai.previous[b.id];if(!j)return [];
  const included=state.scope.includes(b.id);
  return ['<div class="row-actions"><span>'+b.id+' · '+esc(AI_CLIENTS[j.client]?.[0])+' · '+esc(aiStage[j.phase])+'</span>'+(included?act('前の依頼を表示','ai-resume-'+b.id,'plain'):badge('今回の範囲外','mute'))+'</div>'];
 });
 if(!rows.length)return '';
 return '<div class="modal-note"><b>前の依頼</b>'+rows.join('')+'<p class="hint">対象外の章は「生成計画」で対象に戻すと、有効期限が切れる前なら以前の依頼を開けます。</p></div>';
}
function aiView(){
 aiSyncScope();
 const chapter=ai.real?.chapter||ai.chapter||chapterPrimary();
 const selected=BOOK.find(b=>b.id===chapter);
 const st=ai.real?(aiStage[ai.phase]||aiStage.none):aiStage.none;
 const samples='<section class="panel card" aria-labelledby="ai-sample-title">'+
  '<div class="panel-head"><h3 id="ai-sample-title">サンプルで照合と出力を試す</h3>'+badge(flowBooks().length+'業務／2冊','mute')+'</div>'+
  '<p>対象の全章について、あらかじめ用意した草稿を開きます。原文との照合から引き渡しまで試せます。</p>'+
  '<div class="books-list"><div class="mini-book"><i class="bookmark"></i><div><b>業務仕様書</b><small>業務の流れ、判断基準、例外</small></div></div><div class="mini-book"><i class="bookmark"></i><div><b>詳細設計書</b><small>画面・入力項目、処理、データ、異常時の動作</small></div></div></div>'+
  '<div class="row-actions">'+act('サンプルの草稿を開く','ai-demo','primary','book')+act('ひな形を見る','template','plain')+'</div>'+
  '<p class="hint">サンプル表示では AI を実行しません。</p>'+
 '</section>';
 const clients='<div class="ai-client-list" role="group" aria-label="AI クライアント">'+Object.entries(AI_CLIENTS).map(([id,[name]])=>
  '<button type="button" data-act="ai-client-'+id+'" aria-pressed="'+(ai.client===id)+'">'+name+'</button>').join('')+'</div>';
 const task=ai.real?act('依頼文を表示','ai-ticket'):act(ai.busy?'依頼を作成中…':'接続確認の依頼を作成','ai-create');
 const follow=ai.real?(ai.phase==='returned'?act('受信した草稿を読む','ai-draft'):act('進捗を更新','ai-refresh','plain')):act('接続先を確認','ai-setup','plain');
 const mcp='<section class="panel card ai-select" aria-labelledby="ai-mcp-title">'+
  '<div class="panel-head"><h3 id="ai-mcp-title">MCP の接続を試す（1章）</h3>'+badge(st,ai.phase==='returned'?'':'mute')+'</div>'+
  '<p>依頼文をお使いの AI に貼り付け、Genzu の MCP サーバーから根拠を読み取り、草稿を返せるか確認します。受信した草稿は確認専用で、ダウンロードには含まれません。</p>'+
  clients+'<div class="ai-label">依頼する章 <span><code>'+esc(chapter)+'</code> · '+esc(selected?.short)+'</span></div>'+
  (ai.mode==='evidence'?'<p class="hint">依頼内容：根拠の追加調査</p>':'')+
  '<div class="row-actions">'+task+follow+'</div>'+
  (ai.error?'<div class="error" role="alert">'+esc(ai.error)+'</div>':'')+previousAiJobs()+
 '</section>';
 return phaseHead('設計書の草稿','サンプルで全章の確認を進めるか、お使いの AI と1章だけやり取りして接続を確認します。')+'<div class="workgrid">'+samples+mcp+'</div>';
}
const aiPrompt=j=>['Genzu の MCP ツールだけを使い、Shirube サンプルの '+j.chapter+' を調査してください。既存のソースコードは変更しないでください。','適用するテンプレート：ja-business-system-v1。業務仕様書には担当者、目的、業務の流れ、判断基準、例外を記載してください。詳細設計書には画面・入力項目、イベント処理、データの参照・更新、異常時の動作、回帰確認の観点を記載してください。','1. genzu_get_job で依頼の対象と参照するソースの版を確認してください。','2. genzu_read_evidence で根拠と原文の該当箇所を確認してください。','3. genzu_submit_draft に業務仕様書と詳細設計書の本文、evidence_ids、snapshot を渡してください。確認できなかった事項は unconfirmed に分け、承認や正式版の出力は行わないでください。','作業 ID: '+j.job_id,'チケット: '+j.ticket,'チケットはこの依頼にのみ使用し、草稿やログには記載しないでください。'].join('\n');
function aiSetup(ticket=false){dialogView='ai';const [n,ty,doc,how]=AI_CLIENTS[ai.client];openModal(ticket?'接続確認の依頼（'+esc(ai.real.chapter)+'）':'MCP の接続先','GENZU / MCP','<p><b>'+n+'</b> · '+ty+'</p><div class="path">'+esc(location.origin)+'/mcp</div><p>'+how+'</p><p class="hint">このサイトは非公開です。お使いの AI から直接接続できるかどうかは、認証方法や組織の設定によって異なります。</p><p><a href="'+doc+'" target="_blank" rel="noopener noreferrer">公式の設定手順を見る</a></p>'+(ticket&&ai.real?'<label class="field">AI に貼り付ける依頼文（チケットはほかの人と共有しないでください）<textarea id="ai-prompt" readonly rows="7">'+esc(aiPrompt(ai.real))+'</textarea></label>':''),(ticket?act('依頼文をコピー','ai-copy','primary'):'')+act('閉じる','close','secondary'));}
async function aiRequest(route,payload){const response=await fetch('/api/genzu/'+route,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload)});let j;try{j=await response.json()}catch{throw Error('サーバーから正しい応答がありませんでした。')};if(!response.ok)throw Error(response.status===404?'依頼が見つかりません。有効期限が切れた場合は、新しく依頼を作成してください。':j.error||'サーバーに接続できませんでした。');return j;}
function aiRefreshUI(){if(state.view==='ai'&&!$('#dialog').open)render();}
async function refreshAi(manual=false){if(!ai.real||ai.busy)return;const j=ai.real;try{ai.busy=true;const status=await aiRequest('status',{job_id:j.job_id,ticket:j.ticket});if(ai.real?.job_id!==j.job_id)return;const change=ai.phase!==status.phase;ai.real={...status,ticket:j.ticket};ai.phase=status.phase;ai.error='';aiSave();if(change||manual)aiRefreshUI();if(manual)toast('進捗を更新しました。');}catch(e){if(manual){ai.error=e.message;aiRefreshUI();}}finally{ai.busy=false}}
function viewDraft(){const d=ai.real?.draft;if(!d)return;dialogView='ai-draft';openModal('AI から受け取った草稿','内容は未確認／'+esc(ai.real.chapter),'<p class="notice">MCP の接続確認用です。照合用のサンプルには反映されず、ダウンロードにも含まれません。</p><h3>業務仕様書の草稿</h3><p class="ai-draft-text">'+esc(d.business)+'</p><h3>詳細設計書の草稿</h3><p class="ai-draft-text">'+esc(d.technical)+'</p>'+(d.unconfirmed?'<h3>確認できなかった事項</h3><p class="ai-draft-text">'+esc(d.unconfirmed)+'</p>':'')+'<h3>参照した原文</h3><ul>'+d.evidence.map(x=>'<li><a href="'+esc(x.original)+'" target="_blank" rel="noopener noreferrer">'+esc(x.title)+' · '+esc(x.lines)+'</a></li>').join('')+'</ul>',act('閉じる','close','secondary'),true);}
async function aiHandle(a){
 aiSyncScope();
 if(a.startsWith('ai-resume-')){
  const id=a.slice(10),j=ai.previous[id];
  if(!j||!state.scope.includes(id)||j.chapter!==id||!AI_CLIENTS[j.client]||ai.busy)return aiRefreshUI();
  delete ai.previous[id];aiArchive(ai.real);
  ai.real=j;ai.chapter=id;ai.phase=j.phase;ai.mode=j.mode;ai.client=j.client;ai.error='';
  aiSave();aiRefreshUI();return refreshAi(false);
 }
 if(a.startsWith('ai-client-')){const v=a.slice(10);if(!AI_CLIENTS[v]||v===ai.client)return;if(ai.real){dialogView='ai';return openModal('使用する AI を切り替えますか？','MCP 接続確認','<p>現在の依頼は、有効期限まで「前の依頼」から開けます。</p>',act('キャンセル','close','ghost')+act('切り替える','ai-switch-'+v,'primary'));}ai.client=v;aiSave();return aiRefreshUI()}
 if(a.startsWith('ai-switch-')){aiArchive(ai.real);ai.client=a.slice(10);ai.real=null;ai.phase='none';ai.error='';aiSave();closeModal(false);return aiRefreshUI()}
 if(a==='ai-setup')return aiSetup();
 if(a==='ai-ticket')return ai.real?aiSetup(true):aiRefreshUI();
 if(a==='ai-refresh')return refreshAi(true);
 if(a==='ai-draft')return viewDraft();
 if(a==='ai-copy'){const t=$('#ai-prompt');try{await navigator.clipboard.writeText(t.value);closeModal();toast('依頼文をコピーしました。選んだ AI のチャットに貼り付けてください。');}catch{t.focus();t.select();}return}
 if(a==='ai-recheck-chapter'){recheckTarget=BOOK[state.uc].id;a='ai-supplement-open';}
 if(a==='ai-supplement'){recheckTarget=state.scope.includes('UC-05')?'UC-05':chapterPrimary();a='ai-supplement-open';}
 if(a==='ai-supplement-open'){if(ai.real){dialogView='ai';return openModal('この章を追加で調べますか？','MCP 接続確認','<p>選んだ章の根拠を調べるため、別の依頼を用意します。現在の依頼は「前の依頼」から開けます。</p>',act('戻る','close','ghost')+act('追加調査に進む','ai-supplement-confirm','primary'));}a='ai-supplement-confirm';}
 if(a==='ai-supplement-confirm'){aiArchive(ai.real);ai.chapter=state.scope.includes(recheckTarget)?recheckTarget:chapterPrimary();recheckTarget=null;ai.mode='evidence';ai.real=null;ai.phase='none';ai.error='';aiSave();closeModal(false);return navigate('ai')}
 if(a==='ai-demo'){
  state.generated=true;state.uc=BOOK.findIndex(b=>b.id===(ai.real?.chapter||ai.chapter||chapterPrimary()));
  navigate('reader');return toast('サンプルの草稿を開きました。');
 }
 if(a==='ai-create'&&!ai.busy&&!ai.real){
  try{
   ai.busy=true;ai.error='';aiRefreshUI();
   const client=ai.client,mode=ai.mode,chapter=ai.chapter||chapterPrimary();
   const j=await aiRequest('job',{client,mode,chapter});
   ai.busy=false;
   if(!state.scope.includes(j.chapter)||ai.client!==client||ai.mode!==mode||j.chapter!==(ai.chapter||chapterPrimary())){
    aiArchive(j);aiSave();return aiRefreshUI();
   }
   ai.real=j;ai.phase=j.phase;aiSave();aiRefreshUI();
   if(state.view==='ai'&&!$('#dialog').open)return aiSetup(true);
  }catch(e){ai.error=e.message;ai.busy=false;aiRefreshUI();}
 }

}
setInterval(()=>{if(!document.hidden&&ai.real&&['waiting','reading'].includes(ai.phase)&&typeof state!=='undefined'&&state.view==='ai'&&state.scope.includes(ai.real.chapter))refreshAi(false)},5000);
