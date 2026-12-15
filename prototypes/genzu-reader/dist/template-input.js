'use strict';
// Keep the derived field mapping in the current tab. Input files never leave the browser.
const selectedFormats={business:null,technical:null};
const labelsFor={
 担当:['担当者','アクター','業務担当','操作担当'],
 目的:['業務目的','処理目的','概要','機能概要'],
 業務の流れ:['業務フロー','業務手順','処理手順','操作手順'],
 判断ルール:['業務ルール','判定条件','処理条件','判断条件'],
 例外時:['例外','例外処理','エラー時','例外時の対応'],
 '画面・入力':['画面入力','入力項目','画面項目','画面仕様','入力'],
 イベント処理:['イベント処理定義','イベント','処理内容','詳細処理','処理仕様'],
 'データ参照・更新':['データ参照更新','データ更新','DB更新','DB処理','入出力データ','データ'],
 異常時:['異常処理','異常時処理','例外処理','例外時','エラー時'],
 回帰確認:['回帰テスト','確認観点','テスト観点','回帰観点'],
 根拠:['出典','参照根拠','ソース参照','根拠資料','参照元','原文']
};
const normFormatLabel=v=>String(v??'').normalize('NFKC').trim().replace(/^[0-9]{1,3}[.\s\-、]+/,'').replace(/[\s:：・／/／　]+/g,'').toLowerCase();
function formatOrder(kind,sequence){
 const template=TEMPLATES[kind], by=new Map();
 for(const k of template.labels)for(const alias of [k,...(labelsFor[k]||[])])by.set(normFormatLabel(alias),k);
 const chosen=[];
 for(const raw of sequence){const key=by.get(normFormatLabel(raw));if(key&&!chosen.some(x=>x.key===key)){const label=String(raw).normalize('NFKC').trim().replace(/^[0-9]{1,3}[.\s\-、]+/,'');chosen.push({key,label});}}
 return chosen;
}
function scoreFormat(map){return map.filter(x=>x.key!=='根拠').length}
function pickWorkbookFormat(kind,sheets){
 let candidate={names:[],sheet:null};
 for(const sheet of sheets){
  const rows=sheet.rows.slice(0,120);
  const width=Math.min(40,Math.max(0,...rows.map(r=>r.length)));
  const probes=[...rows.slice(0,25),...Array.from({length:width},(_,i)=>rows.map(r=>r[i])),rows.flat()];
  for(const probe of probes){const names=formatOrder(kind,probe);if(scoreFormat(names)>scoreFormat(candidate.names))candidate={names,sheet:sheet.name};}
 }
 return candidate;
}
async function readTemplateMap(kind,file){
 if(!Object.hasOwn(TEMPLATES,kind))throw Error('書式を使う設計書を選んでください。');
 if(!file?.name||!file.size)throw Error('空ではないファイルを選んでください。');
 if(file.size>10*1024*1024)throw Error('10 MB 以下のファイルを選んでください。');
 let result;
 if(/\.xlsx$/i.test(file.name))result=pickWorkbookFormat(kind,await readXlsxSheets(file));
 else if(/\.md$/i.test(file.name)){
  const value=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer());
  if(value.includes('\0'))throw Error('UTF-8 の Markdown ファイルを選んでください。');
  result={names:formatOrder(kind,value.split(/\r?\n/).map(l=>l.match(/^\s{0,3}#{1,6}\s+(.+?)(?:\s+#+)?\s*$/)?.[1]).filter(Boolean)),sheet:null};
 }else throw Error('対応形式は .xlsx と .md です。');
 if(scoreFormat(result.names)<2)throw Error('対応する項目名が2つ以上必要です。「目的」「画面・入力」「処理内容」などを見出しに記載してください。');
 const remaining=TEMPLATES[kind].labels.filter(k=>!result.names.some(x=>x.key===k));
 return {file:file.name,sheet:result.sheet,chosen:result.names,remaining,kind};
}
const formatFieldMap=kind=>selectedFormats[kind]?.chosen||[];
function selectedFormatMeta(){
 const out={};for(const [k,v] of Object.entries(selectedFormats)){if(v)out[k]={columnOrder:v.chosen.map(x=>x.key),headings:v.chosen.map(x=>x.label),standardFallback:v.remaining};}return out;
}
function formatItems(d,tech,withoutCover=false){
 const r=specParts(d,tech).filter(([k])=>!withoutCover||!['担当','目的'].includes(k)), kind=tech?'technical':'business', picked=formatFieldMap(kind);
 if(!picked.length)return r;
 return [...picked.filter(x=>r.some(([k])=>k===x.key)).map(x=>[x.label,r.find(([k])=>k===x.key)[1]]),...r.filter(([k])=>!picked.some(x=>x.key===k))];
}
function formatSummaryPanel(){
 const active=Object.values(selectedFormats).filter(Boolean);
 return '<div class="template-plan-note"><div><b>設計書の書式</b><small>'+(active.length?active.map(v=>TEMPLATES[v.kind].name+'：'+esc(v.file)).join(' / '):'指定がなければ、日文の内蔵書式を使います。')+'</small></div>'+act('書式を確認・変更','template','secondary')+'</div>';
}
let templatePending=null,templateReadSerial=0;
async function templateFileRead(file,errEl){
 const serial=++templateReadSerial,kind=$('#template-kind')?.value, btn=$('[data-act=tpl-apply]');templatePending=null;
 if(!file||!kind){if(btn)btn.disabled=true;return}
 if(btn)btn.disabled=true;errEl.textContent='';
 try{
  const result=await readTemplateMap(kind,file);
  if(serial!==templateReadSerial||dialogView!=='template')return;
  templatePending=result;$('#template-result').innerHTML='<p><b>'+esc(result.file)+'</b>'+(result.sheet?' · '+esc(result.sheet):'')+'</p><p>採用する見出し：'+result.chosen.map(x=>esc(x.label)).join('、')+'</p>'+(result.remaining.length?'<p class="hint">標準項目として補足：'+result.remaining.map(esc).join('、')+'</p>':'');
  if(btn)btn.disabled=false;
 }catch(e){
  if(serial!==templateReadSerial||dialogView!=='template')return;
  $('#template-result').replaceChildren();errEl.textContent=e.message||'書式を読めませんでした。';
 }
}
function templateInputModal(){
 templatePending=null;templateReadSerial++;dialogView='template';
 const contents=Object.entries(TEMPLATES).map(([kind,t])=>{const v=selectedFormats[kind];return '<section class="format-card"><h3>'+t.name+' '+badge(v?'指定書式':'内蔵書式',v?'':'mute')+'</h3><p>'+t.description+'</p>'+(v?'<p class="hint">選択中：'+esc(v.file)+' '+act('内蔵に戻す','tpl-clear-'+kind,'plain')+'</p>':'')+'<div class="tags">'+(v?[...v.chosen.map(x=>x.label),...v.remaining]:t.labels).map(l=>'<span class="tag">'+esc(l)+'</span>').join('')+'</div></section>';}).join('');
 openModal('設計書の書式','生成計画 / 書式','<p>指定がなければ内蔵書式を使います。お手元の Excel や Markdown から、見出しと並び順だけを取り込むこともできます。</p>'+contents+'<section class="format-upload"><h3>会社指定の書式を追加</h3><div class="format-fields"><label class="field">適用先<select id="template-kind"><option value="business">業務仕様書</option><option value="technical">詳細設計書</option></select></label><label class="field">書式ファイル（.xlsx / .md）<input id="template-file" type="file" accept=".xlsx,.md"></label></div><div id="template-result" aria-live="polite"></div><div class="error" id="template-error" role="alert"></div><p class="hint">取り込むのは対応する項目名と順序のみ。旧形式の .xls は .xlsx で保存し直してから選んでください。罫線、結合セル、数式、既存の本文は引き継がず、足りない標準項目は末尾に補います。選んだファイルは外部へ送信せず、タブを閉じると破棄します。</p></section>',act('閉じる','close','secondary')+'<button type="button" class="primary" data-act="tpl-apply" disabled>この書式を使う</button>',true);
}
function templateInputAction(a){
 if(a==='tpl-apply'){
  if(!templatePending)return;
  selectedFormats[templatePending.kind]=templatePending;
  templatePending=null;closeModal(false);render();toast('指定書式を選びました。Markdown・Excel に同じ項目順を使います。');return;
 }
 if(a.startsWith('tpl-clear-')){const k=a.slice(10);if(Object.hasOwn(selectedFormats,k)){selectedFormats[k]=null;templateInputModal();render();toast('内蔵書式に戻しました。');}}
}
document.addEventListener('change',event=>{
 const id=event.target.id;
 if(id!=='template-file'&&id!=='template-kind')return;
 const input=$('#template-file'),error=$('#template-error');
 if(input&&error)templateFileRead(input.files?.[0],error);
});
