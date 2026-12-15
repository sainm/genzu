'use strict';
const FLOW=[
 {view:'overview',title:'対象ソース',description:'範囲・参考資料'},
 {view:'plan',title:'生成計画',description:'作成する章と様式'},
 {view:'ai',title:'草稿作成',description:'AI 連携'},
 {view:'reader',title:'照合',description:'原文と突き合わせ'},
 {view:'export',title:'引き渡し',description:'Markdown・Excel'}
];
const flowAll=()=>BOOK.map(d=>d.id);
const inFlow=d=>state.scope.includes(d.id);
const flowBooks=()=>BOOK.filter(inFlow);
const flowQuestions=()=>QUESTIONS.filter(q=>inFlow(BOOK[q.uc]));
const chapterPrimary=()=>inFlow(BOOK[3])?'UC-04':flowBooks()[0]?.id;
const phaseIndex=()=>Math.max(0,FLOW.findIndex(f=>f.view===(state.view==='review'?'reader':state.view)));
function phaseHead(title,desc,extra=''){
 const step=phaseIndex()+1;
 return '<section class="flow-head"><div><div class="eyebrow">作業の流れ <span class="flow-head-part">/ '+step+' / 5</span></div><h2>'+title+'</h2><p>'+desc+'</p></div>'+extra+'</section>';
}
function flowNav(){
 const i=phaseIndex();
 $('#nav').innerHTML=FLOW.map((f,k)=>'<button class="flow-step" '+(i===k?'aria-current="step"':'')+' data-act="go-'+f.view+'"><span class="flow-num">'+(k+1)+'</span><span><b>'+f.title+'</b><small>'+f.description+'</small></span>'+(f.view==='reader'&&state.generated&&unresolved().length?badge(unresolved().length,'warm'):'')+'</button>').join('');
 const title=$('#project-title'), caption=$('#project-caption'), status=$('#project-status');
 title.textContent=state.sourceReady?'設計書レビュー管理台帳':'新しい設計書';
 caption.textContent=state.sourceReady?'Shirube · 日本向け業務システムの現行実装を復元':'ソースコードから、引き渡せる日本語の設計書をつくる';
 status.textContent=state.sourceReady?'入力ソース：Shirube':'設計書の復元';
 $('#fixed-source').hidden=!state.sourceReady;
 const next=$('#next');
 const spec=!state.sourceReady?['start-import','ソースを選ぶ']:state.view==='overview'?['go-plan','生成計画を見る']:state.view==='plan'?['go-ai','草稿作成へ']:state.view==='ai'?state.generated?['go-reader','設計書を照合する']:['generate','サンプルで一括作成']:state.view==='reader'||state.view==='review'?['go-export','引き渡しへ']:['export-confirm','出力内容を確認'];
 next.dataset.act=spec[0];next.textContent=spec[1];next.hidden=!state.sourceReady||state.view==='export';
}
function sourceScreen(){
 if(!state.sourceReady)return renderSpecLanding();
 return readySourceScreen()+referencePanel();
}
function readySourceScreen(){
 const trace=[
  ['画面','publication.html','ui'],
  ['受付','ChangeReleaseController.java','route'],
  ['判定','ChangeReleaseService.java','svc'],
  ['登録','change_release','insert']
 ];
 return phaseHead('設計書の根拠にするソース','入力に含まれるものと、ソースから確認できる構成を見てから進みます。')+
 '<div class="workgrid" style="align-items:stretch">'+
 '<section class="panel card" aria-labelledby="source-receipt-title" style="display:flex;flex-direction:column;gap:12px">'+
 '<div class="panel-head"><div class="eyebrow">読み込んだソース</div>'+badge('固定サンプル')+'</div>'+
 '<div><h2 id="source-receipt-title" style="font-size:clamp(1.6rem,4vw,2.55rem);line-height:1.15;letter-spacing:-.04em;margin-bottom:4px">Shirube</h2><p style="margin:0">設計変更の起案から、確認・是正・レビュー・公開までを管理するシステム。</p></div>'+
 '<div class="flow-quick" style="margin-top:0"><div><small>ソース限定の入力</small><b>109 ファイル</b></div><div><small>この体験の題材</small><b>設計変更の5業務</b></div><div><small>根拠の固定版</small>'+act('<code>d38a623</code>','snapshot','plain')+'</div></div>'+
 '<ul class="line-list" aria-label="根拠の範囲" style="margin:0"><li><b style="flex:none">含める</b><span>実装コード・画面テンプレート・構成ファイル</span></li><li><b style="flex:none">含めない</b><span>既存設計書・README・テスト・正解資料</span></li></ul>'+
 '<div class="row-actions" style="margin-top:auto">'+act('生成計画へ進む','go-plan','primary')+act('ほかの入力方法を見る','start-import','plain')+'</div>'+
 '</section>'+
 '<section class="panel card" aria-labelledby="source-structure-title">'+
 '<div class="eyebrow">システム構成</div><h2 id="source-structure-title">実装の入口とつながり</h2>'+
 '<p>画面とサーバーが一体の Java Web システムです。以下は公開処理をたどる例です。</p>'+
 '<div class="tags" aria-label="技術構成"><span class="tag">Maven</span><span class="tag">Spring Boot</span><span class="tag">Thymeleaf</span><span class="tag">JDBC / H2</span></div>'+
 '<div class="graph" role="group" aria-label="公開処理のコードとデータのつながり">'+trace.map(([kind,name,id])=>'<button type="button" class="node" data-act="ref-'+id+'"><span>'+kind+'</span><code style="overflow-wrap:anywhere;font-size:.78em">'+name+'</code></button>').join('<i class="wire" aria-hidden="true"></i>')+'</div>'+
 '<div class="row-actions" style="margin-top:12px">'+act('コード関係図を開く','code-graph','secondary','graph')+'</div>'+
 '</section></div>';
}
const docsPlan=[
 ['画面・イベント処理','公開画面と Controller の対応を確認','採用','詳細設計書の章','ui'],
 ['データ参照・更新','公開履歴の参照と登録に限定','採用','詳細設計書の章','insert'],
 ['画面遷移図','遷移元と遷移条件を特定できない箇所がある','未確認','今回は出力しない',null],
 ['テーブル定義・ER図','すべての物理項目と制約を確認できない','未確認','今回は出力しない',null],
 ['外部インターフェース仕様','サンプルで扱う業務の範囲外','対象外','出力しない',null]
];
function flowPlan(){
 const books=flowBooks();
 const rows=docsPlan.map(([n,why,status,dest,refId])=>{
 if(refId==='insert'&&!inFlow(BOOK[3])&&inFlow(BOOK[4])){why='公開履歴の参照のみ。登録処理は選択範囲外';refId='pending';}else if(refId&&!inFlow(BOOK[3])){why='公開判定が選択範囲に含まれていない';status='対象外';dest='出力しない';refId=null;}
 return '<div class="plan-row"><div><b>'+n+'</b><small>'+why+'</small></div><span>'+badge(status,status==='未確認'?'warm':status==='対象外'?'mute':'')+'</span><span class="plan-dest">'+dest+'</span><span>'+ (refId?act('根拠','ref-'+refId,'plain'):'')+'</span></div>';
 }).join('');
 return phaseHead('このソースから作る設計書','Shirube の解析済みサンプルに基づく提案です。選んだ業務を同じ章番号で2冊にまとめます。')+
 '<div class="workgrid plan-layout"><div class="stack"><section class="panel card"><div class="panel-head"><h2>推奨の2冊</h2>'+act('書式を確認','template','plain')+'</div><div class="books-list">'+Object.values(TEMPLATES).map(t=>'<div class="mini-book"><i class="bookmark"></i><div><b>'+t.name+'</b><small>'+t.description+'</small></div>'+badge('Markdown・Excel','mute')+'</div>').join('')+'</div>'+formatSummaryPanel()+'</section><section class="panel card"><div class="panel-head"><h2>文書化できる範囲</h2>'+act('コード関係図','code-graph','plain')+'</div><p>機能の存在を示す根拠と、仕様を確定する根拠を分けます。</p>'+rows+'</section></div><aside class="panel card"><div class="eyebrow">生成対象</div><h2>'+books.length+'業務を対象にする</h2><ul class="line-list">'+books.map(d=>'<li><span>'+d.short+'</span><code>'+d.id+'</code></li>').join('')+'</ul><div class="row-actions">'+act('草稿作成へ','go-ai','primary')+act('範囲を調整','scope','secondary')+'</div><p class="hint plan-foot">d38a623 の同一ソース。対象外にした章は出力に含みません。</p></aside></div>';
}
function scopeModal(){
 dialogView='scope';openModal('生成する業務の範囲','生成計画 / 固定版 d38a623','<p>今回の設計書に含める業務を選びます。初期設定はサンプルの5業務すべてです。</p><div class="export-choice">'+BOOK.map(d=>'<label class="choice"><input type="checkbox" name="flow-scope" value="'+d.id+'" '+(inFlow(d)?'checked':'')+'><span><b>'+d.short+'</b><small>'+d.id+' · '+d.actor+'</small></span></label>').join('')+'</div><p class="hint">照合結果は保持します。作成後に業務を追加した場合のみ、草稿を作り直してください。</p><div class="error" role="alert"></div>',act('キャンセル','close','ghost')+act('この範囲にする','scope-save','primary'));}
function reviewTabs(){
 return '<div class="flow-review-tabs" role="navigation" aria-label="照合の表示切替"><button class="'+(state.view==='reader'?'active':'')+'" aria-current="'+(state.view==='reader'?'page':'false')+'" data-act="go-reader">'+ic('book')+'設計書と根拠</button><button class="'+(state.view==='review'?'active':'')+'" aria-current="'+(state.view==='review'?'page':'false')+'" data-act="go-review">'+ic('review')+'要確認 '+unresolved().length+'</button></div>';
}
function flowWaiting(kind){
 if(state.sourceReady&&!['reader','review','export'].includes(kind))return '';
 if(!state.sourceReady)return phaseHead('ソースを選んでから続ける','入力と固定版が分からないまま生成は始めません。')+'<section class="panel empty">'+act('対象へ戻る','go-overview','primary')+'</section>';
 return phaseHead('草稿を用意してから確認する','生成対象とテンプレートは「生成計画」でいつでも確認できます。')+'<section class="panel empty">'+act('草稿作成へ','go-ai','primary')+'</section>';
}
function stageView(){
 if(state.view==='overview')return sourceScreen();
 if(!state.sourceReady)return flowWaiting(state.view);
 if(state.view==='plan')return flowPlan();
 if(state.view==='ai')return aiView();
 if(!state.generated)return flowWaiting(state.view);
 if(state.view==='reader'||state.view==='review')return '<div class="desk-heading edition-context"><div><h2>設計書</h2><p>Shirube の業務と実装</p></div>'+reviewTabs()+'</div>'+(state.view==='reader'?reader():review());
 return phaseHead('設計書を引き渡す','収録する章を確認し、Markdown と Excel をまとめて出力します。')+exportView();
}
function useFlowSample(){
 state.sourceReady=true;if(!inFlow(BOOK[state.uc]))state.uc=BOOK.findIndex(inFlow);
 closeModal(false);navigate('overview');toast('Shirube の固定版を読み込みました');
}
function flowHandler(a){
 if(a==='start-import'){templateMode='sample';importModal();return true;}
 if(a==='start-sample'){useFlowSample();return true;}
 if(a==='scope'){if(state.sourceReady)scopeModal();return true;}
 if(a==='scope-save'){
 const picks=[...document.querySelectorAll('[name=flow-scope]:checked')].map(x=>x.value).filter(x=>flowAll().includes(x));
 if(!picks.length){$('.error').textContent='1件以上の業務を選んでください。';return true}
 const needsDraft=state.generated&&picks.some(id=>!state.scope.includes(id));
 if(needsDraft){
  state.generated=false;
  if(ai.phase==='demo'){ai.phase='none';aiSave()}
 }
 state.scope=picks;if(!inFlow(BOOK[state.uc]))state.uc=BOOK.findIndex(inFlow);
 if(state.mode==='formal'&&blockers().length)state.mode='limited';
 closeModal(false);navigate('plan');toast(needsDraft?'業務を追加しました。草稿を作り直してください。':picks.length+'業務を生成範囲に設定しました');return true;
 }
 return false;
}
