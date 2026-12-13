import {useRef, useState} from 'react';

type Entry = {
  id:string; sourceId:string; path:string; line:number; endLine?:number; kind:string; label:string;
  candidates?:string[]; entryCandidates?:string[]; linked:string[];
};
type Bindings = Record<string,string[]>;
export type Inventory = {
  inventoryHash:string; entries:Entry[]; confirmed:string[]; eligible:boolean; canRequest?:boolean; duplicates:string[]; incomplete:boolean;
  check?:{reviewer:string; basis:string; expected:string[]; exclusions:Record<string,string>; bindings?:Bindings};
};
const kinds:Record<string,string> = {
  screen:'画面', screen_operation:'画面操作', form_operation:'フォーム', java_batch_entry:'定期・一括処理',
  message_listener:'メッセージ受信', batch:'一括処理', jsp_form_action:'フォーム', jsp_struts_action:'画面操作',
};
const pageSize=15;
export function Discovery({audit,reviewBlock,revision,root,open,refresh}:{
  audit:Inventory; reviewBlock:string; revision:number; root:string; open?:(id:string,a:number,b:number)=>void; refresh:()=>void;
}) {
  const [basis,setBasis]=useState(audit.check?.basis??'');
  const [reviewer,setReviewer]=useState(audit.check?.reviewer??'');
  const [input,setInput]=useState(audit.check?.expected.join('\n')??'');
  const [proposed,setProposed]=useState(false);
  const [compared,setCompared]=useState(false);
  const [bindings,setBindings]=useState<Bindings>(audit.check?.bindings??{});
  const [exclusions,setExclusions]=useState<Record<string,string>>(audit.check?.exclusions??{});
  const [onlyMissing,setOnlyMissing]=useState(false);
  const [page,setPage]=useState(0);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState('');
  const [ucId,setUcId]=useState('');
  const [requestReviewer,setRequestReviewer]=useState('');
  const [reason,setReason]=useState('');
  const pendingKey=useRef<{signature:string;key:string} | null>(null);
  const [requested,setRequested]=useState(false);
  const readOnly=!!audit.check||busy||requested;
  const requester=(audit.check?requestReviewer:reviewer).trim();
  const expected=input.split(/[\n,、]+/).map(s=>s.trim()).filter(Boolean);
  const list=new Set(expected), confirmed=new Set(audit.confirmed);
  const requestBlocked=!audit.canRequest||!!reviewBlock||busy||requested||!ucId.trim()||confirmed.has(ucId.trim())||!requester||!reason.trim();
  const missing=expected.filter(x=>!confirmed.has(x)),extra=audit.confirmed.filter(x=>!list.has(x));
  const pending=audit.entries.filter(e=>!bindings[e.id]?.length&&!exclusions[e.id]?.trim());
  const visible=onlyMissing?audit.entries.filter(e=>!bindings[e.id]?.length):audit.entries;
  const pages=Math.max(1,Math.ceil(visible.length/pageSize));
  const current=Math.min(page,pages-1);
  const invalid=!audit.eligible||audit.incomplete||audit.duplicates.length>0||!expected.length||list.size!==expected.length||
    missing.length>0||extra.length>0||pending.length>0||!reviewer.trim()||!basis.trim()||(proposed&&!compared);

  async function attest() {
    if(invalid||readOnly)return;
    setBusy(true); setError('');
    try {
      const res=await fetch(root+'/coverage',{method:'POST',headers:{'Content-Type':'application/json','X-Genzu-Local':'1'},
        body:JSON.stringify({revision,inventoryHash:audit.inventoryHash,reviewer,basis,expected,bindings,exclusions})});
      const data=await res.json();
      if(!res.ok||data.revision!==revision||!data.discoveryComplete)throw Error(data.message??'版が変わりました。再読込してください。');
      refresh();
    } catch(e) { setError(e instanceof Error?e.message:'保存できません。'); }
    finally { setBusy(false); }
  }
  async function requestMissing() {
    if(requestBlocked)return;
    const body={expectedRevision:revision,reviewer:requester,useCaseId:ucId.trim(),reason:reason.trim()};
    const signature=JSON.stringify(body);
    if(pendingKey.current?.signature!==signature)pendingKey.current={signature,key:crypto.randomUUID()};
    setBusy(true); setError('');
    try {
      const res=await fetch(root+'/missing-use-case',{method:'POST',headers:{'Content-Type':'application/json','X-Genzu-Local':'1'},
        body:JSON.stringify({...body,idempotencyKey:pendingKey.current.key})});
      const data=await res.json();
      if(!res.ok||!(data.revision>revision))throw Error(data.message??'改訂を再確認してください。');
      // RunReview polls the workflow and switches to the new revision.
      // Reloading just the coverage here would request the outdated revision.
      setRequested(true);
    } catch(e) { setError(e instanceof Error?e.message:'追加調査を登録できません。'); }
    finally { setBusy(false); }
  }
  function bind(entry:string,id:string,checked:boolean) {
    const ids=bindings[entry]??[];
    const next=checked?[...ids,id]:ids.filter(x=>x!==id);
    const map={...bindings};
    if(next.length)map[entry]=next; else delete map[entry];
    setBindings(map);
  }
  function exclude(entry:string,reason:string) {
    const map={...exclusions};
    if(reason.trim())map[entry]=reason; else delete map[entry];
    setExclusions(map);
  }

  return <details className="audit">
    <summary>業務一覧と実装入口の照合　{audit.check?'記録済み':'未完了'} · 入口 {audit.entries.length} 件 / 未処置 {pending.length} 件</summary>
    <p>手元の業務一覧と突き合わせ、画面操作・経路・ジョブごとに対応を確認します。原文の引用が重なるだけでは確認済みになりません。</p>
    {audit.incomplete&&<p role="alert">読取不能な資料、または入口の上限超過があります。資料の復旧・範囲の見直しが必要です。</p>}
    {audit.duplicates.length>0&&<p role="alert">草案の重複：{audit.duplicates.join('、')}</p>}
    {!audit.eligible&&!readOnly&&<button type="button" className="secondary" onClick={refresh}>最新の交付条件を再取得</button>}
    <fieldset disabled={readOnly}>
      <legend>照合基準</legend>
      <label>業務一覧の出典・版<input value={basis} onChange={e=>{setBasis(e.target.value);setCompared(false);}}/></label>
      <label>業務一覧の用例 ID（1 行に 1 件）<textarea rows={3} value={input} onChange={e=>{setInput(e.target.value);setCompared(false);}}/></label>
      {!input.trim()&&!!confirmed.size&&<button type="button" className="secondary" onClick={()=>{
        setInput(audit.confirmed.join('\n'));setProposed(true);setCompared(false);
      }}>確認済み ID を照合候補として入力</button>}
      {proposed&&<label className="rr-check"><input type="checkbox" checked={compared} onChange={e=>setCompared(e.target.checked)}/>
        別途用意した業務一覧と照合し、過不足がないことを確認した</label>}
      <p>確認済み {confirmed.size} 件 · 一覧 {list.size} 件</p>
      {list.size!==expected.length&&<p>入力に重複があります。</p>}
      {!!missing.length&&<p>未確認・未復元：{missing.join('、')}</p>}
      {!!extra.length&&<p>一覧にない用例：{extra.join('、')}</p>}
      <label>網羅性の確認者<input value={reviewer} onChange={e=>setReviewer(e.target.value)}/></label>
    </fieldset>
    {audit.canRequest&&<details id="missing-use-case" className="rr-band">
      <summary>見つかった未復元の用例を同じ調査に追加</summary>
      <p>既存の用例は差し戻しで修正します。新しい用例を依頼すると改訂が進み、概要・資料判定・入口の照合が再度必要です。発行済みの交付記録は残ります。</p>
      <fieldset disabled={busy||requested}>
        {audit.check?<label>追加調査の確認者（本文と同じ確認者名）<input value={requestReviewer} onChange={e=>setRequestReviewer(e.target.value)}/></label>:
          <p>上の「網羅性の確認者」に本文と同じ確認者名を入力してください。</p>}
        <label>追加する用例 ID<input value={ucId} list="missing-case-ids" placeholder="UC-RECHECK" onChange={e=>setUcId(e.target.value)}/></label>
        <datalist id="missing-case-ids">{Array.from(new Set(missing)).map(id=><option key={id} value={id}/>)}</datalist>
        <label>追加する業務と確認箇所<textarea value={reason} rows={2} onChange={e=>setReason(e.target.value)}/></label>
        {reviewBlock&&<p role="status">{reviewBlock}</p>}
        <button type="button" disabled={requestBlocked} onClick={()=>void requestMissing()}>同じ Run に追加調査を登録</button>
      </fieldset>
      {requested&&<p role="status">登録しました。改訂後の再調査の依頼を Agent に送信してください。</p>}
    </details>}
    <div className="rr-actions">
      <button type="button" className="secondary" onClick={()=>{setOnlyMissing(!onlyMissing);setPage(0)}}>{onlyMissing?'全入口を表示':'用例未割当のみ表示'}</button>
      <button type="button" disabled={!current} onClick={()=>setPage(current-1)}>前へ</button>
      <span>{current+1} / {pages}</span>
      <button type="button" disabled={current+1>=pages} onClick={()=>setPage(current+1)}>次へ</button>
    </div>
    {visible.slice(current*pageSize,(current+1)*pageSize).map(e=>{
      const candidates=e.candidates??[];
      const selected=bindings[e.id]??[];
      return <article key={e.id}>
        <button type="button" className="secondary" onClick={()=>open?.(e.sourceId,e.line,Math.min(e.endLine??e.line,e.line+99))}>
          {kinds[e.kind]??e.kind} · {e.label}　{e.path} L{e.line}
        </button>
        <fieldset disabled={readOnly}>
          <legend>{candidates.length?'この入口に対応する用例を選択':'対応する引用なし。復元漏れは追加調査してください。'}</legend>
          {candidates.map(id=><label key={id} className="rr-check">
            <input type="checkbox" checked={selected.includes(id)} disabled={!!exclusions[e.id]}
              onChange={ev=>bind(e.id,id,ev.target.checked)}/>
            {e.label} → {id}（{e.entryCandidates?.includes(id)?'入口欄の引用':'関連する引用'}）
          </label>)}
          {!selected.length&&<label>対象外の理由（復元漏れの場合は再調査）<input value={exclusions[e.id]??''} onChange={ev=>exclude(e.id,ev.target.value)}/></label>}
        </fieldset>
      </article>;
    })}
    {!audit.check&&<>
      <p>{audit.eligible?'確定後はこの改訂の記録を変更できません。':'先に本文の照合と他の交付条件を解決してください。'}</p>
      <button type="button" disabled={invalid||readOnly} onClick={()=>void attest()}>この改訂の照合を確定</button>
    </>}
    {error&&<p role="alert">{error}</p>}
  </details>;
}
