'use strict';
const $=s=>document.querySelector(s);
const esc=s=>String(s??'').replace(/[&<>"']/g,m=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[m]));
const icons={overview:'<rect x="3" y="3" width="18" height="18" rx="3"/><path d="M3 9h18M10 9v12"/>',book:'<path d="M12 5v16M3 5c4-1 6 0 9 2 3-2 5-3 9-2v14c-4-1-6 0-9 2-3-2-5-3-9-2V5Z"/>',review:'<rect x="5" y="4" width="14" height="17" rx="2"/><path d="M9 4V2h6v2m-6 9 2 2 4-5"/>',export:'<path d="M12 3v12m-4-4 4 4 4-4M4 15v5h16v-5"/>',expand:'<path d="M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5"/>',file:'<path d="M6 3h8l4 4v14H6zM14 3v5h4m-9 5h6m-6 4h6"/>',search:'<circle cx="10.5" cy="10.5" r="5.5"/><path d="m15 15 5 5"/>',graph:'<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="7" r="2.5"/><circle cx="12" cy="18" r="2.5"/><path d="M8.5 6.5h7M7 8.5l4 7m6-6-4 6"/>'};
function ic(k){return '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">'+icons[k]+'</svg>'}
function act(label,a,c='secondary',k=''){return '<button type="button" class="'+c+'" data-act="'+a+'">'+(k?ic(k):'')+label+'</button>'}
function badge(v,c=''){return '<span class="badge '+c+'">'+v+'</span>'}
const baseState=()=>({view:'overview',sourceReady:false,scope:flowAll(),uc:3,book:'business',generated:false,answers:{R01:'open',R02:'open'},notes:{},mode:'limited',agent:'',downloads:0});
let state=baseState(), templateMode='sample', timer, focusFrom=null, dialogView='', evidenceBack='', reviewKey='', pendingBusy=false, returnDraft={};
try{const raw=localStorage.getItem('genzu-studio-five'),legacy=!raw&&localStorage.getItem('genzu-studio-v2');const saved=JSON.parse(raw||legacy||'null');if(saved&&['ai','overview','plan','reader','review','export'].includes(saved.view)&&BOOK[saved.uc]){
 const ids=Array.isArray(saved.scope)?flowAll().filter(id=>saved.scope.includes(id)):flowAll();
 state={...state,...saved,...(legacy?{view:'overview',sourceReady:true}:{}),scope:ids.length?ids:flowAll(),answers:{...state.answers,...saved.answers}};
 if(!inFlow(BOOK[state.uc]))state.uc=BOOK.findIndex(inFlow);
}}catch{}
function save(){try{localStorage.setItem('genzu-studio-five',JSON.stringify(state))}catch{}}
const unresolved=()=>flowQuestions().filter(q=>state.answers[q.id]!=='confirmed'), blockers=()=>unresolved().filter(q=>q.id==='R01'||state.answers[q.id]!=='held'), cleared=()=>state.generated?flowBooks().filter(d=>!unresolved().some(q=>BOOK[q.uc].id===d.id)):[];
function toast(v){clearTimeout(timer);$('#toast').textContent=v;timer=setTimeout(()=>$('#toast').textContent='',3500)}
function navigate(view){state.view=view;render();$('#main').focus({preventScroll:true});window.scrollTo({top:0});}
function openModal(title,kicker,html,actions='',wide=false){const d=$('#dialog');if(!d.open)focusFrom=document.activeElement;
 d.className=(wide?'wide ':'')+(['reader-evidence','evidence','graph'].includes(dialogView)&&state.view==='reader'?'reading-drawer':'');d.innerHTML='<div class="modal-head"><div><div class="eyebrow">'+kicker+'</div><h2 id="dialog-title">'+title+'</h2></div><button type="button" class="close" aria-label="閉じる" data-act="close">×</button></div><div class="modal-body">'+html+'</div>'+(actions?'<div class="modal-foot">'+actions+'</div>':'');
 if(!d.open)d.showModal();(d.querySelector('[data-initial]')||d.querySelector('.close')).focus();}
function closeModal(restore=true){stashReturn();const d=$('#dialog');if(d.open)d.close();dialogView='';if(restore){if(focusFrom?.isConnected)focusFrom.focus();else $('#main').focus({preventScroll:true});}}
$('#dialog').addEventListener('cancel',ev=>{ev.preventDefault();if(!pendingBusy)closeModal()});
function nav(){flowNav();}
function graph(d,big=false){
 const pub=d.id==='UC-04', labels=pub?['画面','受付','処理','判定','データ']:['処理','確認'];
 const wire='<span class="wire" aria-hidden="true"></span>';
 const node=i=>{const [n,r]=d.nodes[i];return '<button class="node '+(r==='policy'?'key':'')+'" data-act="ref-'+r+'"><span>'+labels[i]+'</span>'+n+'</button>'};
 return '<div class="graph '+(big?'diagram-big':'')+'">'+(pub?node(0)+wire+node(1)+wire+node(2)+'<div class="fork"><div>'+node(3)+'</div><div>'+node(4)+'</div></div>':d.nodes.map((_,i)=>(i?wire:'')+node(i)).join(''))+'</div>'+(pub?'<p class="rail-help">公開処理が条件を確認し、可決時だけ履歴に登録します。</p>':'')}
function ref(key){const [label,path,lines]=EVIDENCE[key];return '<button class="ref" data-act="ref-'+key+'">'+ic('file')+label+'<small>'+path.split('/').pop()+' · '+lines.replaceAll('L','')+'</small></button>'}
function catalog(){return '<label class="search">'+ic('search')+'<input type="search" aria-label="業務を検索" placeholder="業務名を検索"></label><div class="catalog-links">'+BOOK.flatMap((b,i)=>inFlow(b)?['<button class="chapter" data-act="chapter-'+i+'" '+(i===state.uc?'aria-current="true"':'')+'><code>'+b.id+'</code><span>'+b.short+'</span></button>']:[]).join('')+'</div><p class="hint" data-no-match hidden>該当する業務がありません。</p>'}
function empty(){return '<section class="panel empty"><div class="eyebrow" style="justify-content:center">NO DRAFT YET</div><h2>設計書はまだありません</h2><p>同じソースから、業務向けと技術向けを一度に作ります。</p>'+act('おすすめの2冊を作成','generate','primary', 'book')+'</section>'}
function reader(){
 if(!state.generated)return empty();
 const d=BOOK[state.uc],tech=state.book==='technical',chap=unresolved().filter(q=>q.uc===state.uc),name=tech?'詳細設計書':'業務仕様書',chapters=flowBooks(),pos=chapters.findIndex(x=>x.id===d.id),parts=formatItems(d,tech,true);
 const list=parts.map(([key,value],i)=>{
   const flow=/^1[.]\s/m.test(value);
   const body=flow?'<ol class="edition-steps">'+value.split('\n').map(x=>'<li>'+esc(x.replace(/^\d+[.]\s*/,''))+'</li>').join('')+'</ol>':'<p>'+esc(value)+'</p>';
   const item=key==='判断ルール'||key==='異常時';
   return '<section class="edition-section '+(item?'edition-judgment':'')+'" id="ed-sec-'+i+'" tabindex="-1"><h2><span>'+String(i+1).padStart(2,'0')+'</span>'+esc(key)+'</h2>'+body+'</section>';
 }).join('');
 const adjacent=(offset,word)=>{const c=chapters[pos+offset];return c?act('<small>'+word+'</small><b>'+c.short+'</b>','chapter-'+BOOK.indexOf(c),'edition-adjacent'):''};
 return '<div class="edition"><aside class="edition-catalog" aria-label="業務目次"><div class="edition-index-heading"><h2>業務目次</h2><span>'+chapters.length+'</span></div>'+catalog()+'</aside><section class="edition-main" aria-label="設計書本文"><div class="edition-tools"><div class="edition-tabs" role="group" aria-label="設計書の種類"><button data-act="book-business" aria-pressed="'+!tech+'">業務仕様書</button><button data-act="book-technical" aria-pressed="'+tech+'">詳細設計書</button></div><div class="edition-controls">'+act('目次','catalog','edition-index-button')+act('根拠を見る','reader-evidence','edition-evidence','file')+'</div></div><div class="edition-head"><div class="edition-ref"><code>'+d.id+'</code><span>'+d.short+'</span></div><h1>'+d.title+'</h1><p class="edition-lead">'+d.goal+'</p><dl class="edition-meta"><div><dt>担当</dt><dd>'+d.actor+'</dd></div><div><dt>対象版</dt><dd><code>d38a623</code></dd></div><div><dt>作成根拠</dt><dd>現行実装</dd></div></dl></div>'+list+(chap.length?'<section class="edition-reminder"><b>確認が必要な記載</b>'+chap.map(q=>act(q.title,'reader-question-'+q.id,'plain')).join('')+'</section>':'')+'<div class="edition-end"><span>'+name+'<span class="sep">/</span>'+d.id+'</span><code>'+String(pos+1).padStart(2,'0')+' / '+String(chapters.length).padStart(2,'0')+'</code></div><div class="edition-turn">'+adjacent(-1,'前の章')+adjacent(1,'次の章')+'</div></section><aside class="edition-toc" aria-label="この章の見出し"><h2>この章</h2><ol>'+parts.map(([key],i)=>'<li><a href="#ed-sec-'+i+'" data-reading-section="'+i+'">'+esc(key)+'</a></li>').join('')+'</ol><div class="edition-foot-note">本文と根拠は<br>同じソース版に基づきます。</div></aside></div>';
}
function readerEvidence(){
 const d=BOOK[state.uc];dialogView='reader-evidence';openModal('この章の根拠','固定ソース / '+d.id,'<p>この章の記載が、原文のどこに基づくか確認できます。</p>'+allRefs(d).map(ref).join(''),act('関係図を見る','graph','secondary','graph')+act('本文へ戻る','close','primary'));
}
const codeViews={
 publication:['公開：画面から DB まで','shirube-web から shirube-domain へのつながり',3],
 check:['章別チェックと是正','業務処理から是正・再試験を追う',1],
 revision:['対象版のレビュー','版の照合と、公開判定での参照を追う',2],
 history:['公開履歴の参照','照会処理から格納された公開履歴へ',4]
};
let codeSelected='publication';
function openCodeGraph(){const [label,desc,i]=codeViews[codeSelected],d=BOOK[i];dialogView='codegraph';
 openModal('コード関係図','CODE GRAPH · d38a623','<p>入口・処理・DB のつながりを切り替えて確認できます。各ノードから固定版の原文へ戻れます。</p><p class="hint">Shirube の確認済みサンプル経路。全コードの依存解析結果ではありません。</p><div class="modal-tabs" role="group" aria-label="コードの追跡対象">'+Object.entries(codeViews).map(([key,[t]])=>'<button data-act="code-path-'+key+'" aria-pressed="'+(codeSelected===key)+'">'+t.split('：')[0]+'</button>').join('')+'</div><h3>'+label+'</h3><p class="hint">'+desc+'</p>'+graph(d,true)+'<h3>関連ファイル</h3>'+[...new Set(d.nodes.map(([,key])=>key))].map(ref).join(''),act('閉じる','close','secondary'),true);}
function overview(){return '<div class="workgrid"><div class="stack"><section class="panel overhero"><div class="eyebrow">PROJECT PROFILE</div><h2>設計書の変更から公開までを管理</h2><p>起案、チェック、是正、レビュー、公開のつながりを、画面・Java・DB の根拠から読み解くサンプルです。</p></section><section class="panel card"><div class="panel-head"><h2>構成の鳥瞰図</h2>'+act('コード関係図を開く','code-graph','secondary','graph')+'</div><div class="tags"><span class="tag">Maven</span><span class="tag">Spring Boot</span><span class="tag">Thymeleaf</span><span class="tag">JDBC / H2</span></div><p>画面とサーバーが一体の構成です。画面はサーバー側で描画します。</p><div class="arch"><button data-act="ref-ui"><b>画面</b><small>shirube-web</small></button><span class="join">·</span><button data-act="ref-svc"><b>業務処理</b><small>shirube-domain</small></button><span class="join">·</span><button data-act="ref-insert"><b>データ</b><small>JDBC / H2</small></button></div><p class="hint">109 点のソース限定サンプル。全アプリではなく「設計変更」5業務に絞った体験です。</p></section></div><div class="stack"><section class="panel card"><h2>おすすめの設計書</h2><p>自動提案から開始します。必要なときだけ生成範囲を調整できます。</p><div class="books-list"><div class="mini-book"><i class="bookmark"></i><div><b>業務仕様書</b><small>現行実装から復元した業務の流れ・条件・例外</small></div></div><div class="mini-book"><i class="bookmark"></i><div><b>詳細設計書</b><small>画面・イベント処理・データ更新・異常時の動作</small></div></div></div><div class="row-actions">'+(state.generated?act('作成済みの設計書を読む','go-reader','primary') :act('生成計画を確認','go-plan','primary'))+act('テンプレート','template','plain')+'</div></section><section class="panel card"><h3>入力の情報</h3><ul class="line-list"><li><span>入力セット</span><b>Shirube（ソースのみ）</b></li><li><span>固定版</span><code>d38a623</code></li></ul>'+act('入力方法を見る','import','plain')+'</section></div></div>'}
let reviewSelected=null;
function proofCode(key){
 const [label,path,lines]=EVIDENCE[key];
 const excerpt=SOURCE_EXCERPTS[key]||[];
 return '<div class="proof-code-meta"><b>'+esc(path.split('/').pop())+'</b><span>'+lines.replaceAll('L','')+'</span><code>d38a623</code></div>'+
 '<pre class="code-window" aria-label="固定版ソース抜粋">'+excerpt.map(([n,t,h])=>'<span class="code-line '+(h?'focus':'')+'"><span class="lineno">'+n+'</span><code>'+esc(t)+'</code></span>').join('')+'</pre>'+
 '<a class="source-link" href="'+ROOT+path+'#'+lines+'" target="_blank" rel="noopener noreferrer">固定した版のソースを GitHub で開く</a>';
}
function review(){
 if(!state.generated)return empty();
 const qs=flowQuestions(),q=qs.find(x=>x.id===reviewSelected)||qs.find(x=>state.answers[x.id]!=='confirmed')||qs[0];
 if(!q)return '<section class="panel empty"><h2>この範囲に要確認事項はありません</h2><p>現行実装から復元した本文と根拠を確認して、引き渡しへ進めます。</p>'+act('設計書と根拠を見る','go-reader','secondary')+'</section>';
 const v=state.answers[q.id],critical=q.id==='R01',d=BOOK[q.uc],resolved=v==='confirmed';
 const status=x=>({confirmed:'反映済み',held:'保留',returned:'差戻し',open:'未確認'}[state.answers[x.id]]||'未確認');
 const draftText=critical?(resolved?d.rule:'必須チェックの合格と対象版の承認が必要です。<mark>任意チェックの指摘の扱いは確認中です。</mark>'):'公開履歴から対象変更の公開記録を確認できます。<mark>通知先・配布先は未確認です。</mark>';
 const replacement=critical?(resolved?'照合済みの根拠を両方の設計書に反映しました。':'反映案：任意チェックでも、未完了の指摘が残っていれば公開できません。'):'公開履歴の参照は確認済みです。通知先・配布先は実運用の規程がなければ判断できません。';
 const next=resolved?'両方の設計書に反映済み。根拠は固定版に紐づいています。':critical?'判断を反映するか、根拠が足りない場合は保留します。保留の間は正式版を出力できません。':'補足のため、範囲外として保留できます。正式版には「未確認」と注記します。';
 const newText=critical?(resolved?'任意チェックであっても、未完了の指摘が残っている場合は公開できない。':'任意チェックであっても、未完了の指摘が残っている場合は公開できない。'):'公開履歴は参照できる。通知先・配布先は資料不足のため未確認とし、今回の対象範囲外に記す。';
 return '<div class="paper-issues" aria-label="確認票"><span>確認票 · 未解消 '+unresolved().length+'</span>'+qs.map(x=>'<button type="button" class="paper-issue" data-act="review-select-'+x.id+'" aria-pressed="'+(x.id===q.id)+'"><code>'+x.id+'</code>'+BOOK[x.uc].short+badge(status(x),state.answers[x.id]==='confirmed'?'':'warm')+'</button>').join('')+'</div><section class="proof-sheet editorial-proof" aria-label="設計書の記述を照合"><div class="proof-mast"><div><div class="eyebrow">'+d.id+' / '+q.id+'</div><h3>'+q.title+'</h3></div>'+badge(critical?'正式版に必要':'補足事項',critical?'warm':'mute')+'</div><div class="proof-body"><article class="proof-doc"><h4>現在の設計書</h4><blockquote>'+draftText+'</blockquote>'+act('章全体を読む','chapter-'+q.uc,'plain')+'</article><article class="proof-doc proof-proposed"><h4>'+(resolved?'反映した記載':'反映案')+'</h4><blockquote>'+newText+'</blockquote><div class="proof-pencil">'+replacement+'</div></article></div><div class="proof-decision"><div><p>'+next+'</p>'+act('根拠・原文を見る','proof-source-'+q.id,'plain','file')+'</div><div class="row-actions">'+(resolved?act('設計書を確認','chapter-'+q.uc,'secondary'):critical?act('保留','hold-'+q.id,'secondary')+act('照合して反映','confirm-'+q.id,'primary'):act('資料不足の詳細','review-'+q.id,'ghost')+act('範囲外として保留','hold-'+q.id,'primary'))+'</div></div></section>';

}
function proofSource(id){
 const q=flowQuestions().find(x=>x.id===id);if(!q)return;
 dialogView='proof-source';const meaning=q.id==='R01'?'未完了の指摘が1件でも対象版にあれば公開を止めます。これは公開条件の一つです。':'固定版は変更 ID と版番号で公開履歴を照会します。通知先・配布先までは確認できません。';
 openModal('記載を支える原文','固定ソース / '+BOOK[q.uc].id+' / '+q.id,'<p>'+meaning+'</p><div class="proof-code proof-modal">'+proofCode(q.ref)+'</div>',act('設計書の照合へ戻る','close','primary'),true);
}

const exportLabels={limited:'限定版',draft:'草稿',formal:'正式版'};
function getIncluded(){return state.mode==='limited'?cleared():flowBooks()}
function canExport(mode){return state.sourceReady&&state.generated&&flowBooks().length>0&&(mode==='draft'||(mode==='limited'&&cleared().length>0)||(mode==='formal'&&!blockers().length));}
function exportView(){
 if(!state.generated)return empty();
 if(!canExport(state.mode))state.mode=canExport('limited')?'limited':'draft';
 const outs=unresolved().filter(q=>q.id==='R02'&&state.answers[q.id]==='held');
 return '<div class="delivery-sheet"><section class="delivery-main"><div class="delivery-id"><span class="eyebrow">GENZU / 納品内容</span><code>Shirube · d38a623</code></div><h3>納品票</h3><p>今回お渡しする設計書：'+getIncluded().length+'業務・2冊</p><table class="delivery-table"><thead><tr><th scope="col">文書名</th><th scope="col">形式</th><th scope="col">収録章</th></tr></thead><tbody><tr><td>業務仕様書</td><td>MD / XLSX</td><td>'+getIncluded().length+'章</td></tr><tr><td>詳細設計書</td><td>MD / XLSX</td><td>'+getIncluded().length+'章</td></tr></tbody></table><div id="scope-preview">'+scopePreview()+'</div></section><aside class="delivery-side"><div class="eyebrow">出力区分</div><h3>引き渡す版</h3><div class="export-choice">'+[['limited','限定版','根拠を確認済みの章だけ'],['draft','草稿','未確認と明記して対象全章を入れる'],['formal','正式版','重要項目の照合後。範囲外は注記する']].map(([v,t,d])=>'<label class="choice"><input type="radio" name="scope" value="'+v+'" '+(state.mode===v?'checked':'')+' '+(!canExport(v)?'disabled':'')+'><span><b>'+t+'</b><small>'+d+'</small></span></label>').join('')+'</div>'+(blockers().length?'<div class="notice">正式版の前に必要な判断：'+blockers().length+' 件。</div>':outs.length?'<div class="modal-note">正式版を出力できます。範囲外の補足項目は納品票に注記します。</div>':'')+'<div class="row-actions">'+act('確認して ZIP を作る','export-confirm','primary','export')+act('照合に戻る','go-review','plain')+'</div></aside></div>';
}
function scopePreview(){
 const included=getIncluded(), gone=BOOK.filter(d=>!included.includes(d)), outs=unresolved().filter(q=>q.id==='R02'&&state.answers[q.id]==='held');
 return '<h3>'+exportLabels[state.mode]+'の収録章</h3><ul class="line-list">'+included.map(d=>'<li><span>'+d.short+'</span><code>'+d.id+'</code></li>').join('')+'</ul>'+(gone.length?'<div class="handoff-note"><b>収録しない章</b><ul>'+gone.map(d=>'<li>'+d.id+' '+d.short+'：'+(inFlow(d)?'未解消の確認項目あり':'選択範囲外')+'</li>').join('')+'</ul></div>':'')+(outs.length?'<div class="handoff-note"><b>注記</b><p>通知・配布先は未確認。実運用の規程を参照してください。</p></div>':'')+'<p class="hint">2冊の Markdown・Excel、根拠一覧、引渡し情報を同じ ZIP にまとめます。</p>';
}
function render(){document.body.dataset.page=!state.sourceReady&&state.view==='overview'?'landing':state.view;if(state.generated&&['reader','review','export'].includes(state.view))document.body.dataset.desk=state.view;else delete document.body.dataset.desk;nav();$('#main').innerHTML=stageView();save();}
function importModal(){dialogView='import';const controls=templateMode==='sample'?'<div class="modal-note"><b>標（Shirube）</b>　固定版 d38a623・設計変更5業務</div>':templateMode==='url'?'<label class="field">Git / SVN の URL<input data-initial id="src-url" type="url" placeholder="https://example.jp/team/project" autocomplete="off"></label><p class="hint">通常は URL のみ。版は実装時に自動固定します。</p>':'<label class="field">'+(templateMode==='zip'?'ZIP ファイル':'ソースフォルダー')+'<input data-initial id="src-file" type="file" '+(templateMode==='zip'?'accept=".zip,application/zip"':'webkitdirectory multiple')+'></label>';
 openModal('ソースを取り込む','PROJECT SOURCE','<p>入力方法を選んでください。この原型では、任意のソースの送信・解析は行いません。</p><div class="modal-tabs" role="group" aria-label="入力方法">'+[['sample','サンプル'],['folder','フォルダー'],['zip','ZIP'],['url','Git・SVN']].map(([k,t])=>'<button data-act="source-'+k+'" aria-pressed="'+(templateMode===k)+'">'+t+'</button>').join('')+'</div>'+controls+(templateMode!=='sample'?'<p class="hint">選択できるのは入力 UI の確認までです。解析・アップロード・取得は実行せず、元のサンプルを保ちます。</p>':'<p class="hint">サンプルの固定版を開きます。同じ版で確認済みの結果は保持します。</p>')+'<div class="error" role="alert"></div>',act('キャンセル','close','ghost')+act(templateMode==='sample'?'サンプルで始める':'入力を確認','import-confirm','primary'));}
function generator(){dialogView='generate';openModal('設計書をまとめて作成','草稿の作成','<p><b>' + flowBooks().length + '業務、2冊。</b> 選択済みの業務を同じ章番号で復元します。</p><div class="books-list"><div class="mini-book"><i class="bookmark"></i><div><b>業務仕様書</b><small>担当者が業務の判断を説明できるように</small></div></div><div class="mini-book"><i class="bookmark"></i><div><b>詳細設計書</b><small>保守担当が処理と根拠を追えるように</small></div></div></div><p class="hint">固定ソース d38a623 の用意済み原稿を表示します。AI は呼び出しません。既存の確認結果は消しません。</p>',act('書式を見る','template','ghost')+act('MCP で AI に依頼','go-ai','ghost')+act('サンプルの2冊を作成','do-generate','primary'));}
function agentModal(){dialogView='agent';openModal('ローカル Agent の流れ','AGENT HANDOFF · DEMO','<p>本製品では固定版と作業指示をローカル Agent に渡し、草稿を同じ案件へ戻します。</p><div class="modal-tabs" role="group" aria-label="Agent の種類">'+['Copilot','Codex','Claude Code'].map(a=>'<button data-act="agent-pick-'+a+'" aria-pressed="'+(state.agent===a)+'">'+a+'</button>').join('')+'</div><div class="modal-note">'+(state.agent?esc(state.agent)+' を選択 · 接続されていません。':'使用するクライアントを選ぶ流れを確認できます。')+'</div><p class="hint">この原型には MCP 接続先や実行権限がありません。エディターの起動やデータ送信は行いません。</p>',act('作成方法に戻る','generate','secondary'));}
function evModal(key,back=''){const [name,path,lines,summary]=EVIDENCE[key];dialogView='evidence';evidenceBack=back;
 openModal(name,'原文の根拠','<p>固定版 <code>d38a623</code> · '+lines.replaceAll('L','')+' 行</p><div class="path">'+esc(path)+'</div><div class="modal-note">'+summary+'</div><p class="hint">上記は根拠の要約です。固定版の原文は GitHub の行リンクで確認できます。</p>',(back?act('前の画面に戻る','evidence-back','ghost'):'')+'<a class="primary" href="'+ROOT+path+'#'+lines+'" target="_blank" rel="noopener noreferrer">GitHub で原文を開く</a>');}
function graphModal(){const d=BOOK[state.uc];dialogView='graph';openModal(d.short+'の関係図',d.id+' / RELATION MAP','<p>ノードを押すと、対応する固定版の根拠が開きます。</p>'+graph(d,true)+'<h3>この章の根拠</h3>'+d.refs.map(ref).join(''),'',true);}
function stashReturn(){if(dialogView==='return'&&$('#return-note'))returnDraft[reviewKey]=$('#return-note').value;}
function questionModal(id){stashReturn();const q=QUESTIONS.find(x=>x.id===id);if(!q)return;dialogView='question';reviewKey=id;const done=state.answers[id]==='confirmed';
 openModal(q.title,BOOK[q.uc].id+' / '+id,'<p>'+q.body+'</p>'+ref(q.ref)+'<div class="modal-note">'+q.detail+'</div>'+(id==='R02'?'<p class="hint">補足事項です。通知・配布先を範囲外として保留を記録すれば、本文を正式版として交付できます。</p>':'<p class="hint">判断を反映すると、同じ章の業務仕様書・詳細設計書が更新されます。</p>')+(state.notes[id]?'<p class="hint">前回メモ：'+esc(state.notes[id])+'</p>':''),done?act('閉じる','close','secondary'):act('差戻し','return-'+id,'ghost')+act(id==='R02'?'範囲外として保留':'保留（重要項目）','hold-'+id,'secondary')+(id==='R01'?act('照合して2冊に反映','confirm-'+id,'primary'):''));}
function returnModal(id){dialogView='return';reviewKey=id;openModal('根拠の追加を依頼する',id+' / REVIEW','<p>入力した理由はこのサンプルの確認記録に残ります。外部には送信しません。</p><label class="field">差戻しの理由<textarea id="return-note" maxlength="500" data-initial placeholder="例：実運用の配布先が分かる規程を確認する">'+esc(returnDraft[id]||'')+'</textarea></label><div class="error" role="alert"></div>',act('戻る','review-'+id,'ghost')+act('差戻しを記録','record-'+id,'primary'));}
const crcTable=Uint32Array.from({length:256},(_,i)=>{for(let j=0;j<8;j++)i=i&1?0xedb88320^(i>>>1):i>>>1;return i>>>0});
function zip(files){const encoder=new TextEncoder(),chunks=[],central=[];let size=0,cdSize=0;
 for(const [name,value] of Object.entries(files)){const n=encoder.encode(name),b=value instanceof Uint8Array?value:encoder.encode(value);let crc=0xffffffff;for(const byte of b)crc=crcTable[(crc^byte)&255]^(crc>>>8);crc=(crc^0xffffffff)>>>0;
 const l=new Uint8Array(30+n.length),v=new DataView(l.buffer);v.setUint32(0,0x04034b50,true);v.setUint16(4,20,true);v.setUint16(6,2048,true);v.setUint16(12,23951,true);v.setUint32(14,crc,true);v.setUint32(18,b.length,true);v.setUint32(22,b.length,true);v.setUint16(26,n.length,true);l.set(n,30);
 const h=new Uint8Array(46+n.length),w=new DataView(h.buffer);w.setUint32(0,0x02014b50,true);w.setUint16(4,20,true);w.setUint16(6,20,true);w.setUint16(8,2048,true);w.setUint16(14,23951,true);w.setUint32(16,crc,true);w.setUint32(20,b.length,true);w.setUint32(24,b.length,true);w.setUint16(28,n.length,true);w.setUint32(42,size,true);h.set(n,46);
 chunks.push(l,b);central.push(h);size+=l.length+b.length;cdSize+=h.length;}
 const tail=new Uint8Array(22),z=new DataView(tail.buffer);z.setUint32(0,0x06054b50,true);z.setUint16(8,central.length,true);z.setUint16(10,central.length,true);z.setUint32(12,cdSize,true);z.setUint32(16,size,true);return new Blob([...chunks,...central,tail],{type:'application/zip'});}
const allRefs=d=>[...new Set([...d.refs,...d.nodes.map(([,r])=>r)])];
function buildFiles(){const books=getIncluded(), warn='操作体験用。現行実装に基づくサンプルであり正式な承認・公開ではありません。', rev='d38a623de7ee6dfa9e052cd9c8de5a34613c77fd';
 const write=tech=>'# Shirube '+(tech?'詳細設計書':'業務仕様書')+'（'+exportLabels[state.mode]+'）\n\n'+warn+(tech?'':' 現行実装から復元した記述であり、顧客承認済みの業務仕様ではありません。')+'\n\n固定版: '+rev+'\n\n'+books.map(d=>{const follow=unresolved().filter(q=>BOOK[q.uc].id===d.id);
 const content=formatItems(d,tech).map(([k,v])=>'### '+k+'\n'+v).join('\n\n');
 return '## '+d.id+' '+d.title+'\n\n'+content+'\n\n'+(follow.length?'### 未確認\n'+follow.map(q=>'- '+openNote(q)).join('\n')+'\n\n':'')+'### 根拠\n'+allRefs(d).map(k=>{const [n,p,l]=EVIDENCE[k];return '- ['+n+']('+ROOT+p+'#'+l+')'}).join('\n');}).join('\n\n');
 const manifest={notice:warn,template:TEMPLATE_ID,selectedTemplateFields:selectedFormatMeta(),formats:['md','xlsx'],supplementalOpenItems:unresolved().filter(q=>q.id==='R02'&&state.answers[q.id]==='held').map(q=>({id:q.id,topic:q.title,disposition:'範囲外（未確認）'})),sourceRevision:rev,edition:state.mode,scope:books.map(x=>x.id),review:flowQuestions().filter(q=>books.includes(BOOK[q.uc])).map(q=>({id:q.id,uc:BOOK[q.uc].id,question:q.title,state:state.answers[q.id],needed:q.detail})),exclusions:BOOK.filter(d=>!books.includes(d)).map(d=>({id:d.id,title:d.title,reason:inFlow(d)?'未解消の確認項目があるため':'今回の生成範囲外'}))};
 return {books,manifest,warn,files:{'業務仕様書.md':write(false),'詳細設計書.md':write(true),'根拠一覧.csv':'\ufeff業務ID,根拠,ファイル,行,URL\r\n'+books.flatMap(d=>allRefs(d).map(k=>{const[n,p,l]=EVIDENCE[k];return [d.id,n,p,l,ROOT+p+'#'+l].map(x=>'"'+x.replaceAll('"','""')+'"').join(',')})).join('\r\n')+'\r\n','引渡し情報.json':JSON.stringify(manifest,null,2)}};}
async function readyPackage(){const {books,manifest,warn,files}=buildFiles();for(const [tech,name] of [[false,'業務仕様書'],[true,'詳細設計書']])files[name+'.xlsx']=new Uint8Array(await createExcel(books,tech,manifest,warn).arrayBuffer());return zip(files);}
function exportModal(){if(!canExport(state.mode)){render();return toast('指定された版は出力できません。出力範囲を確認してください。');}dialogView='export';openModal(exportLabels[state.mode]+'を書き出す','出力前の確認','<p>固定版 <code>d38a623</code>、'+getIncluded().length+' 業務、2冊の Markdown・Excel と根拠一覧を ZIP にまとめます。</p><div class="modal-note">'+(state.mode==='limited'?'除外された章と理由は引渡し情報に残ります。差戻しメモは含めません。':'未確認事項は文書と引渡し情報に明記します。')+'</div><p class="hint">手元で編集できます。差戻しメモの出力や、ナレッジベースへの登録は行いません。</p>',act('戻る','close','ghost')+act('ZIP をダウンロード','download','primary','export'));}
async function handle(a){
 if(flowHandler(a))return;
 if(a==='template')return templateInputModal();
 if(a.startsWith('tpl-'))return templateInputAction(a);
 if(a.startsWith('support-'))return referenceHandle(a);
 if(a.startsWith('ai-'))return aiHandle(a);
 if(a==='close')return closeModal();
 if(a.startsWith('go-')){closeModal(false);return navigate(a.slice(3));}
 if(a.startsWith('chapter-')){const i=Number(a.slice(8));if(!BOOK[i]||!inFlow(BOOK[i]))return;state.uc=i;closeModal(false);return navigate('reader');}
 if(a.startsWith('book-')){state.book=a.slice(5);render();$('[data-act="'+a+'"]')?.focus({preventScroll:true});return}
 if(a==='catalog'){dialogView='catalog';return openModal('業務目次','CHAPTERS',catalog())}
 if(a==='open-sample-book'){state.sourceReady=true;state.generated=true;state.uc=BOOK.findIndex(d=>d.id===chapterPrimary());state.book='business';closeModal(false);return navigate('reader');}
 if(a==='reader-evidence')return readerEvidence();
 if(a.startsWith('proof-source-'))return proofSource(a.slice(13));
 if(a.startsWith('reader-question-')){reviewSelected=a.slice(16);return navigate('review');}
 if(a==='graph')return graphModal();
 if(a==='code-graph')return openCodeGraph();
 if(a.startsWith('code-path-')&&Object.hasOwn(codeViews,a.slice(10))){codeSelected=a.slice(10);return openCodeGraph();}
 if(a.startsWith('ref-'))return evModal(a.slice(4),dialogView==='question'?'question':dialogView==='graph'?'graph':dialogView==='codegraph'?'codegraph':dialogView==='reader-evidence'?'reader':'');
 if(a==='evidence-back')return evidenceBack==='question'?questionModal(reviewKey):evidenceBack==='codegraph'?openCodeGraph():evidenceBack==='reader'?readerEvidence():graphModal();
 if(a==='import'){templateMode='sample';return importModal();}
 if(a.startsWith('source-')){templateMode=a.slice(7);return importModal();}
 if(a==='import-confirm'){if(templateMode==='sample'){return useFlowSample();}
 const value=templateMode==='url'?$('#src-url')?.value.trim():$('#src-file')?.files.length;
 if(!value){$('.error').textContent='入力してから確認してください。';return}
 if(templateMode==='url'){let good=false;try{const u=new URL(value);good=['https:','http:','svn:','svn+ssh:','ssh:'].includes(u.protocol)&&Boolean(u.hostname)&&!u.username&&!u.password}catch{}if(!good){$('.error').textContent='認証情報を含まない Git / SVN の URL を入力してください。';return}}
 closeModal();return toast('入力方法のみ確認しました。データは送信・解析していません。');}
 if(a==='snapshot'){dialogView='snapshot';return openModal('固定ソースの詳細','固定したソース','<p>Shirube のソース限定サンプル · 109 ファイル。既存設計書などは、別途「参考資料」として手元で確認できます。</p><div class="path">d38a623de7ee6dfa9e052cd9c8de5a34613c77fd</div><p class="hint">文書、関係図、原文のリンクは同じ固定版に紐づきます。</p>')}
 if(a==='generate')return state.sourceReady?generator():navigate('overview');
 if(a==='agent')return agentModal();
 if(a.startsWith('agent-pick-')){state.agent=a.slice(11);save();return agentModal();}
 if(a==='do-generate'){if(pendingBusy)return;pendingBusy=true;const bt=$('[data-act="do-generate"]');bt.disabled=true;bt.textContent='草稿を準備中…';setTimeout(()=>{pendingBusy=false;state.generated=true;state.book='business';state.uc=BOOK.findIndex(x=>x.id===chapterPrimary());closeModal(false);navigate('reader');toast('サンプルの設計書2冊を用意しました')},400);return;}
 if(a.startsWith('review-select-')){reviewSelected=a.slice(14);render();$('[data-act="'+a+'"]')?.focus({preventScroll:true});return;}
 if(a.startsWith('review-')){reviewSelected=a.slice(7);return questionModal(reviewSelected);}
 if(a.startsWith('return-'))return returnModal(a.slice(7));
 if(/^(confirm|hold|record)-/.test(a)){const [how,id]=a.split('-');if(how==='confirm'&&id!=='R01')return;
 if(how==='record'){const note=$('#return-note')?.value.trim();if(!note){$('.error').textContent='理由を入力してください。';return}state.notes[id]=note;if($('#return-note'))$('#return-note').value='';}
 state.answers[id]=how==='confirm'?'confirmed':how==='hold'?'held':'returned';closeModal(false);navigate('review');return toast(how==='confirm'?'照合した根拠を2冊に反映しました':how==='hold'?'未確認のまま保留しました':'差戻しを記録しました');}
 if(a==='export-confirm')return exportModal();
 if(a==='download'){if(!canExport(state.mode)){closeModal(false);render();return toast('この版では出力できません。出力範囲を確認してください。');}const btn=$('[data-act=download]');if(!btn||btn.disabled)return;btn.disabled=true;let bundle;try{bundle=await readyPackage()}catch{btn.disabled=false;return toast('ZIP を作成できませんでした。')};const url=URL.createObjectURL(bundle),anchor=document.createElement('a');anchor.href=url;anchor.download='Genzu_Shirube_'+state.mode+'_d38a623.zip';document.body.append(anchor);anchor.click();anchor.remove();setTimeout(()=>URL.revokeObjectURL(url),5000);state.downloads++;save();closeModal();return toast(exportLabels[state.mode]+'の ZIP ダウンロードを開始しました');}
 if(a==='guide'){dialogView='guide';return openModal('5つの作業','ご利用ガイド','<ol class="guide-list"><li><b>対象：</b>固定ソースと技術構成を確認。必要ならコード関係図を開く。</li><li><b>生成計画：</b>2冊の推奨書式を確認。必要な場合だけ業務の範囲を調整。</li><li><b>AI 生成：</b>サンプルは対象全章を一括表示。MCP 接続確認は1章の草稿を別枠で受け取る。</li><li><b>照合：</b>同じ業務の2冊と原文を見比べ、未確認事項を処理する。</li><li><b>引き渡し：</b>範囲が揃った Markdown・Excel を ZIP で出力。</li></ol><p class="hint">要確認の処理はブラウザーに保存します。MCP の依頼と返却草稿はサンプル専用で、配布する設計書に自動反映しません。任意のリポジトリを解析する機能ではありません。</p>');}
}
document.addEventListener('click',ev=>{const l=ev.target.closest('a[data-reading-section]');if(l){const block=document.querySelector(l.getAttribute('href'));if(block){ev.preventDefault();block.focus({preventScroll:true});block.scrollIntoView({block:'start'});}return;}const b=ev.target.closest('button[data-act]');if(b&&!b.disabled){if(pendingBusy&&['close','generate','agent'].includes(b.dataset.act))return;handle(b.dataset.act)}});
document.addEventListener('change',ev=>{if(ev.target.name==='scope'&&!ev.target.disabled){const v=ev.target.value;state.mode=v;render();$('input[name=scope][value="'+v+'"]')?.focus({preventScroll:true});}});
document.addEventListener('input',ev=>{if(ev.target.type==='search'){const q=ev.target.value.toLowerCase().trim(), parent=ev.target.closest('.catalog,.modal-body');let count=0;parent.querySelectorAll('.chapter').forEach(b=>{const entry=BOOK[Number(b.dataset.act.slice(8))];b.hidden=!(entry.id+' '+entry.short+' '+entry.title).toLowerCase().includes(q);if(!b.hidden)count++});parent.querySelector('[data-no-match]').hidden=count>0;}});
render();
