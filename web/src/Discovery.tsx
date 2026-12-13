import {useState} from 'react';

type Entry={id:string;sourceId:string;path:string;line:number;kind:string;label:string;linked:string[]};
export type Inventory={inventoryHash:string;entries:Entry[];confirmed:string[];eligible:boolean;duplicates:string[];incomplete:boolean;
  check?:{reviewer:string;basis:string;expected:string[];exclusions:Record<string,string>}};
export function Discovery({audit,revision,root,open,refresh}:{audit:Inventory;revision:number;root:string;open?:(id:string,a:number,b:number)=>void;refresh:()=>void}){
 const [basis,setBasis]=useState(audit.check?.basis??'');
 const [reviewer,setReviewer]=useState(audit.check?.reviewer??'');
 const [input,setInput]=useState(audit.check?.expected.join('\n')??'');
 const [exclusions,setExclusions]=useState<Record<string,string>>(audit.check?.exclusions??{});
 const [onlyMissing,setOnlyMissing]=useState(true);
 const [page,setPage]=useState(0);
 const [busy,setBusy]=useState(false);
 const [error,setError]=useState('');
 const expected=input.split(/[\n,、]+/).map(s=>s.trim()).filter(Boolean);
 const list=new Set(expected), confirmed=new Set(audit.confirmed);
 const missing=expected.filter(x=>!confirmed.has(x)),extra=audit.confirmed.filter(x=>!list.has(x));
 const pending=audit.entries.filter(e=>!e.linked.length);
 const visible=onlyMissing?pending:audit.entries;
 const invalid=!audit.eligible||audit.incomplete||audit.duplicates.length>0||!expected.length||list.size!==expected.length||
   missing.length>0||extra.length>0||pending.some(e=>!exclusions[e.id]?.trim())||!reviewer.trim()||!basis.trim();
 async function attest(){
  if(invalid||busy||audit.check)return;
  setBusy(true);setError('');
  try{
   const res=await fetch(root+'/coverage',{method:'POST',headers:{'Content-Type':'application/json','X-Genzu-Local':'1'},
    body:JSON.stringify({revision,inventoryHash:audit.inventoryHash,reviewer,basis,expected,exclusions})});
   const data=await res.json();
   if(!res.ok||data.revision!==revision||!data.discoveryComplete)throw Error(data.message??'版が変わりました。再読込してください。');
   refresh();
  }catch(e){setError(e instanceof Error?e.message:'保存できません。')}finally{setBusy(false);}
 }
 return <details className="audit"><summary>業務一覧と実装入口の照合　{audit.check?'記録済み':'未完了'} · 入口 {audit.entries.length} 件 / 引用なし {pending.length} 件</summary>
 <p>正式交付の前に、別途用意した業務一覧を照合します。引用行の一致だけでは、処理の正しさや全業務の発見を保証できません。</p>
 {audit.incomplete&&<p role="alert">読取不能な資料、または入口の上限超過があります。資料の復旧・範囲の見直しが必要です。</p>}
 {audit.duplicates.length>0&&<p role="alert">草案の重複：{audit.duplicates.join('、')}</p>}
 <fieldset disabled={!!audit.check||busy}>
  <legend>照合基準</legend>
  <label>業務一覧の出典・版<input value={basis} onChange={e=>setBasis(e.target.value)}/></label>
  <label>業務一覧の用例 ID（1 行に 1 件）<textarea rows={3} value={input} onChange={e=>setInput(e.target.value)}/></label>
  <p>確認済み {confirmed.size} 件 · 一覧 {list.size} 件</p>
  {list.size!==expected.length&&<p>入力に重複があります。</p>}
  {!!missing.length&&<p>未確認・未復元：{missing.join('、')}</p>}
  {!!extra.length&&<p>一覧にない用例：{extra.join('、')}</p>}
  <label>網羅性の確認者<input value={reviewer} onChange={e=>setReviewer(e.target.value)}/></label>
 </fieldset>
 <div className="rr-actions"><button type="button" className="secondary" onClick={()=>{setOnlyMissing(!onlyMissing);setPage(0)}}>{onlyMissing?'全入口を表示':'引用なしのみ表示'}</button>
 <button type="button" disabled={!page} onClick={()=>setPage(page-1)}>前へ</button>
 <span>{page+1} / {Math.max(1,Math.ceil(visible.length/15))}</span>
 <button type="button" disabled={(page+1)*15>=visible.length} onClick={()=>setPage(page+1)}>次へ</button></div>
 {visible.slice(page*15,page*15+15).map(e=><article key={e.id}>
   <button type="button" className="secondary" onClick={()=>open?.(e.sourceId,e.line,e.line)}>{e.kind} · {e.label}　{e.path} L{e.line}</button>
   {e.linked.length? <span>{e.linked.join('、')}</span>:<label>対象外の理由（復元漏れの場合は再調査）<input disabled={!!audit.check||busy} value={exclusions[e.id]??''} onChange={ev=>setExclusions({...exclusions,[e.id]:ev.target.value})}/></label>}
 </article>)}
 {!audit.check&&<><p>{audit.eligible?'確定後はこの改訂の記録を変更できません。':'先に本文の照合と他の交付条件を解決してください。'}</p>
 <button type="button" disabled={invalid||busy} onClick={()=>void attest()}>この改訂の照合を確定</button></>}
 {error&&<p role="alert">{error}</p>}
 </details>
}
