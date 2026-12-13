import {useState} from 'react';
import type {Generation} from './ProjectBook';

type Treatment = 'included' | 'out_of_scope';
type ReviewSource = {
  sourceId:string;
  cited:boolean;
  confirmedStatement?:string|null;
  disposition?:{reviewer:string; reason:string; revision:number; treatment:Treatment}|null;
};
export type GenerationReview = {revision:number; editable:boolean; sources:ReviewSource[]};

type Props = {
  plan:Generation;
  review:GenerationReview;
  busy:boolean;
  files:Map<string,{sourceSetId:string; relativePath:string; lines?:number}>;
  open?:(sourceId:string, start:number, end:number)=>void;
  submit:(path:string, body:object)=>void;
};

export default function GenerationRecovery({plan, review, busy, files, open, submit}:Props) {
  const [reviewer,setReviewer] = useState('');
  const [reason,setReason] = useState('');
  const [units,setUnits] = useState<string[]>([]);
  const [query,setQuery] = useState('');
  const [page,setPage] = useState(0);
  const [decisions,setDecisions] = useState<Record<string,string>>({});
  const [includeSaved,setIncludeSaved] = useState(false);
  const blocked = plan.units.filter(u=>u.status==='blocked');
  if (!blocked.length && !review.sources.length) return null;
  const path = (id:string)=>{
    const file=files.get(id);
    return file ? file.sourceSetId+'/'+file.relativePath : id;
  };
  const pending = review.sources.filter(s=>!s.disposition);
  const filtered = (includeSaved ? review.sources : pending).filter(s=>
    path(s.sourceId).toLowerCase().includes(query.trim().toLowerCase()));
  const selected = review.sources.flatMap(({sourceId,confirmedStatement,cited})=>{
    const note=decisions[sourceId]?.trim();
    return note && (confirmedStatement || !cited)
      ? [{sourceId,reason:note,treatment:confirmedStatement?'included':'out_of_scope'}] : [];
  });
  const disabled = busy || !review.editable || !reviewer.trim();
  function save(endpoint:string, body:object) {
    submit(endpoint,{...body, reviewer:reviewer.trim(), snapshotId:plan.snapshotId,
      expectedRevision:review.revision, assemblyRevision:plan.workflowRevision});
  }
  return <section className="pb-recovery" aria-label="調査範囲の確認">
    <div className="pb-unit-head"><h3>調査範囲の確認</h3><span>改訂 {review.revision} · 同じ Run で対応</span></div>
    {!review.editable && <p>草案の改訂を完了してから、調査範囲を確認してください。</p>}
    {review.editable && (blocked.length>0 || review.sources.length>0) &&
      <label>範囲の確認者<input autoComplete="off" value={reviewer} maxLength={64}
        onChange={e=>setReviewer(e.target.value)} placeholder="確認者名"/></label>}
    {!!blocked.length && <div className="pb-retry">
      <strong>停止した明細 · {blocked.length} 件</strong>
      <p>選んだ明細と両冊の概要・用例を Agent が再作成します。他の明細と交付済みの ZIP は残ります。
        再作成箇所の照合と資料判定はやり直しです。先に編集中の内容を保存してください。</p>
      <div className="pb-choices">{blocked.map(u=><label key={u.unitId}>
        <input type="checkbox" checked={units.includes(u.unitId)} disabled={busy || !review.editable}
          onChange={e=>setUnits(e.target.checked?[...units,u.unitId]:units.filter(x=>x!==u.unitId))}/>
        <span>{u.title}{u.reason && <small>{u.reason}</small>}</span>
      </label>)}</div>
      <label>再調査の理由<input maxLength={490} placeholder="確認できるようになった根拠など" value={reason}
        onChange={e=>setReason(e.target.value)} disabled={busy || !review.editable}/></label>
      <button type="button" disabled={disabled || !reason.trim() || !units.length}
        onClick={()=>save('/recover',{unitIds:units,reason:reason.trim()})}>選択した明細を再調査に戻す</button>
    </div>}
    {!!review.sources.length && <details open={!!pending.length && !blocked.length}>
      <summary>自動分類できなかった資料 · 未判定 {pending.length} / {review.sources.length} 件</summary>
      <p>確認済みの引用がある資料は採用できます。引用のない資料を対象外にする場合は、原文を読み理由を記入してください。
      必要な資料に引用がなければ、<a href="#review">草案の改訂</a>で根拠を追加してください。入力した行だけを記録します。</p>
      <div className="actions">
        <label>資料名で検索<input type="search" value={query} onChange={e=>{setQuery(e.target.value);setPage(0);}}/></label>
        <label className="pb-saved"><input type="checkbox" checked={includeSaved}
          onChange={e=>{setIncludeSaved(e.target.checked);setPage(0);}}/>判定済みも表示</label>
      </div>
      {!filtered.length && <p>{pending.length || includeSaved?'該当する資料はありません。':'すべての資料を判定しました。'}</p>}
      {filtered.slice(page*12,page*12+12).map(s=>{
        const name=path(s.sourceId);
        const action = s.confirmedStatement ? '採用' : s.cited ? null : '対象外';
        const prior=s.disposition;
        return <article key={s.sourceId}>
          <div className="pb-unit-head"><strong>{name}</strong>{open && files.get(s.sourceId)?.lines !== 0 &&
            <button type="button" className="secondary" onClick={()=>open(s.sourceId,1,Math.min(30,files.get(s.sourceId)?.lines || 1))}>原文を見る</button>}</div>
          {prior && <p>改訂 {prior.revision} / {prior.reviewer} / {prior.treatment==='included'?'採用':'対象外'}：{prior.reason}</p>}
          {s.confirmedStatement && <p>確認済みの記述：{s.confirmedStatement}</p>}
          {action ? <label>{action}の理由<input type="text" maxLength={490} value={decisions[s.sourceId]??''}
            disabled={busy || !review.editable} aria-label={name+' の'+action+'理由'}
            onChange={e=>setDecisions({...decisions,[s.sourceId]:e.target.value})}/></label>
            : <p>引用あり・未照合。<a href="#review">引用した記述を先に確認</a>してください。</p>}
        </article>;
      })}
      {filtered.length>12 && <div className="actions">
        <button type="button" className="secondary" disabled={page===0} onClick={()=>setPage(page-1)}>前の資料</button>
        <span>{page+1} / {Math.ceil(filtered.length/12)}</span>
        <button type="button" className="secondary" disabled={(page+1)*12>=filtered.length} onClick={()=>setPage(page+1)}>次の資料</button>
      </div>}
      <button type="button" disabled={disabled || !selected.length}
        onClick={()=>save('/source-decisions',{decisions:selected})}>資料判定を保存（{selected.length} 件）</button>
    </details>}
  </section>;
}
