'use strict';
const xmlHeader='<?xml version="1.0" encoding="UTF-8" standalone="yes"?>';
const OO='http://schemas.openxmlformats.org/spreadsheetml/2006/main';
const R='http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const P='http://schemas.openxmlformats.org/package/2006/relationships';
const X='http://schemas.openxmlformats.org/package/2006/content-types';
const xe=value=>String(value??'').replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g,'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&apos;'}[c]));
const cell=(value,style=0,href)=>({value,style,href});
function col(i){let label='';for(i++;i;i=Math.floor((i-1)/26))label=String.fromCharCode(65+(i-1)%26)+label;return label}
function workbookStyles(){return '<styleSheet xmlns="'+OO+'"><fonts count="4"><font><sz val="10"/><name val="Yu Gothic"/></font><font><b/><sz val="10"/><color rgb="FFFFFFFF"/><name val="Yu Gothic"/></font><font><b/><sz val="14"/><color rgb="FF172A51"/><name val="Yu Gothic"/></font><font><u/><sz val="10"/><color rgb="FF174FF5"/><name val="Yu Gothic"/></font></fonts><fills count="4"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF172A51"/><bgColor indexed="64"/></patternFill></fill><fill><patternFill patternType="solid"><fgColor rgb="FFEDF3FF"/><bgColor indexed="64"/></patternFill></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="5"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf><xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf><xf numFmtId="0" fontId="2" fillId="0" borderId="0" xfId="0" applyFont="1"/><xf numFmtId="0" fontId="3" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf><xf numFmtId="0" fontId="0" fillId="3" borderId="0" xfId="0" applyFill="1" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>'}
function workbookFiles(sheets){
 const out={};
 const rel=(id,type,target,extra='')=>'<Relationship Id="'+id+'" Type="'+R+'/'+type+'" Target="'+xe(target)+'"'+extra+'/>';
 const relationships=(text)=>xmlHeader+'<Relationships xmlns="'+P+'">'+text+'</Relationships>';
 out['[Content_Types].xml']=xmlHeader+'<Types xmlns="'+X+'"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>'+sheets.map((_,i)=>'<Override PartName="/xl/worksheets/sheet'+(i+1)+'.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>').join('')+'</Types>';
 out['_rels/.rels']=relationships(rel('rId1','officeDocument','xl/workbook.xml'));
 out['xl/workbook.xml']=xmlHeader+'<workbook xmlns="'+OO+'" xmlns:r="'+R+'"><sheets>'+sheets.map((s,i)=>'<sheet name="'+xe(s.name)+'" sheetId="'+(i+1)+'" r:id="rId'+(i+1)+'"/>').join('')+'</sheets></workbook>';
 out['xl/_rels/workbook.xml.rels']=relationships(sheets.map((_,i)=>rel('rId'+(i+1),'worksheet','worksheets/sheet'+(i+1)+'.xml')).join('')+rel('rId'+(sheets.length+1),'styles','styles.xml'));
 out['xl/styles.xml']=xmlHeader+workbookStyles();
 sheets.forEach((s,i)=>{
 const h=[];const rows=s.rows.map((row,ri)=>'<row r="'+(ri+1)+'" ht="'+(s.height?.[ri]??26)+'" customHeight="1">'+row.map((item,ci)=>{const c=typeof item==='object'?item:cell(item);const ref=col(ci)+(ri+1);if(c.href)h.push([ref,c.href]);return '<c r="'+ref+'" s="'+c.style+'" t="inlineStr"><is><t xml:space="preserve">'+xe(c.value)+'</t></is></c>'}).join('')+'</row>').join('');
 out['xl/worksheets/sheet'+(i+1)+'.xml']=xmlHeader+'<worksheet xmlns="'+OO+'" xmlns:r="'+R+'"><sheetViews><sheetView tabSelected="'+(i===0?'1':'0')+'" workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="16"/><cols>'+s.widths.map((w,j)=>'<col min="'+(j+1)+'" max="'+(j+1)+'" width="'+w+'" customWidth="1"/>').join('')+'</cols><sheetData>'+rows+'</sheetData>'+(h.length?'<hyperlinks>'+h.map(([ref],j)=>'<hyperlink ref="'+ref+'" r:id="rId'+(j+1)+'"/>').join('')+'</hyperlinks>':'')+'</worksheet>';
 if(h.length)out['xl/worksheets/_rels/sheet'+(i+1)+'.xml.rels']=relationships(h.map(([,url],j)=>rel('rId'+(j+1),'hyperlink',url,' TargetMode="External"')).join(''));
 });
 return out;
}
const TEMPLATE_ID='ja-business-system-v1';
const TEMPLATES={business:{name:'業務仕様書',labels:['担当','目的','業務の流れ','判断ルール','例外時','根拠'],description:'現行実装から復元した業務の流れと判断。顧客承認済みの仕様とは区別。'},technical:{name:'詳細設計書',labels:['担当','目的','画面・入力','イベント処理','データ参照・更新','異常時','回帰確認','根拠'],description:'保守担当が画面・処理・DB を追い、変更時の確認に使う。'}};
function specParts(d,tech){
 const open=d.id==='UC-04'&&state.answers.R01!=='confirmed';
 const common=[['担当',d.actor],['目的',d.goal]];
 if(!tech)return [...common,['業務の流れ',d.flow.map((x,i)=>(i+1)+'. '+x).join('\n')],['判断ルール',open?'必須チェックの合格と対象版の承認が必要です。任意チェックの指摘の扱いは確認中です。':d.rule],['例外時',d.exception]];
 const screen=d.id==='UC-04'?'公開確認画面で公開対象の設計書・版を指定する。':'本章では上記対象に対する業務処理を追跡する。画面項目の網羅は対象外。';
 const db=d.id==='UC-04'?'条件成立時のみ change_release に公開履歴を追加する。拒否時は公開履歴を追加しない。':d.id==='UC-05'?'対象変更の公開履歴を照会する。この根拠はデータ更新を示さない。':'当該処理の判断を記載する。個別 SQL・列の網羅はこのサンプルの対象外。';
 return [...common,['画面・入力',screen],['イベント処理',open?'対象版について公開条件を照合してから登録する。任意チェックの指摘の扱いは確認中。':d.tech],['データ参照・更新',db],['異常時',d.exception],['回帰確認',open?'任意チェックのケースは判定を確定してから確認する。':d.test]];
}
const openNote=q=>q.title+' '+q.detail;
function createExcel(books,tech,manifest,warn){
 const template=TEMPLATES[tech?'technical':'business'];
 const header=(...a)=>a.map(x=>cell(x,1));
 const cover=[header('項目','内容'),[cell('文書名',4),cell('Shirube '+template.name,2)],['出力区分',exportLabels[manifest.edition]],['書式',selectedFormats[tech?'technical':'business']?'指定書式の項目順を適用':TEMPLATE_ID],['原本固定版',manifest.sourceRevision],['対象業務',manifest.scope.join(' / ')],['注意事項',warn+' '+template.description]];
 (manifest.exclusions??[]).forEach(o=>cover.push(['範囲外 '+o.id,o.reason]));
 (manifest.supplementalOpenItems??[]).forEach(o=>cover.push([o.id+' '+o.disposition,o.topic]));
 const spec=[header('業務ID','業務名','記載項目','内容')];
 const evidence=[header('業務ID','根拠','原文ファイル','行','固定版の原文')];
 for(const d of books){
   formatItems(d,tech).forEach(([k,v])=>spec.push([cell(d.id,4),d.title,k,v]));
   unresolved().filter(q=>BOOK[q.uc].id===d.id).forEach(q=>spec.push([cell(d.id,4),d.title,'未確認',openNote(q)]));
   allRefs(d).forEach(k=>{const [n,path,l]=EVIDENCE[k];evidence.push([cell(d.id,4),n,path,l,cell('GitHub で原文を開く',3,ROOT+path+'#'+l)])});
 }
 const sheets=[{name:tech?'表紙':'表紙・引渡し',widths:[28,92],rows:cover,height:[24,30,29,29,29,29,43,31]},{name:template.name,widths:[15,34,24,87],rows:spec,height:spec.map((_,i)=>i===0?24:52)},{name:'根拠一覧',widths:[14,34,79,15,29],rows:evidence,height:evidence.map((_,i)=>i===0?24:37)}];
 if(tech){
  const source=(id,label='固定版の根拠')=>{const [_,path,l]=EVIDENCE[id];return cell(label,3,ROOT+path+'#'+l)};
  const sc=(name,widths,...rows)=>({name,widths,rows,height:rows.map((_,i)=>i===0?26:54)});
  sheets.push(
   sc('改訂履歴',[14,26,32,80],header('版','改訂者','対象','改訂内容'),[exportLabels[manifest.edition],'未記入（引き渡し時に記入）',manifest.scope.join(' / '),'固定版 '+manifest.sourceRevision+' に基づく初回復元。既存設計書の改訂ではありません。']),
   sc('画面イメージ',[20,36,68,28],header('業務ID','論理名称','画面の確認状況','根拠'),...(books.some(x=>x.id==='UC-04')?[['UC-04','公開確認','画面画像は取得していません。画面の原本はテンプレートで確認します。',source('ui','画面テンプレート')]]:[['対象外','','選択した業務では、画面イメージを収録していません。','']])),
   sc('IO関連',[16,32,32,55,26],header('業務ID','入力','出力・結果','条件・補足','根拠'),...(books.some(x=>x.id==='UC-04')?[['UC-04','公開対象の変更 ID／版','公開履歴','条件を満たした場合のみ登録。拒否時は履歴を追加しない。',source('svc')]]:[['対象外','','','この範囲で確認した入出力の図はありません。','']])),
   sc('画面項目',[16,30,18,15,14,24,23,38],header('業務ID','項目名称','分類','必須','桁数','フォーマット','根拠','備考'),...(books.some(x=>x.id==='UC-04')?[['UC-04','公開操作','操作ボタン','対象外','対象外','対象外',source('ui'),'画面項目の網羅や画面キャプチャは未実施。']]:[['対象外','','','','','','','']])),
   sc('イベント処理',[16,33,66,52,26],header('業務ID','イベント・処理','処理内容','異常時','根拠'),...books.map(d=>{const p=specParts(d,true);return [d.id,d.title,p.find(([k])=>k==='イベント処理')[1],d.exception,source(d.refs[0])]})),
   sc('DB処理',[16,33,62,48,26],header('業務ID','処理名','データ参照・更新','制約・補足','根拠'),...books.filter(d=>['UC-04','UC-05'].includes(d.id)).map(d=>[d.id,d.title,specParts(d,true).find(([k])=>k==='データ参照・更新')[1],'物理列・制約の全件確認は対象外。',source(d.id==='UC-04'?'insert':'pending')]))
  );
 }
 return zip(workbookFiles(sheets));
}
function templateModal(){
 dialogView='template';
 const content=Object.values(TEMPLATES).map(t=>'<h3>'+t.name+'</h3><p>'+t.description+'</p><div class="tags">'+t.labels.map(l=>'<span class="tag">'+l+'</span>').join('')+'</div>').join('');
 openModal('設計書テンプレート','日本向け業務システム標準・内蔵','<p>同じテンプレートの章立てを Markdown と Excel に使います。AI へ依頼する前に確認できます。</p>'+content+'<p class="hint">会社指定の Excel テンプレートの取り込みは、この原型では行いません。</p>',act('閉じる','close','secondary'));
}
