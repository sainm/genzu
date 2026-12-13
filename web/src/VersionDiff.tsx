import {useEffect,useState} from 'react';

type SourcePath={relativePath:string;sourceSetId:string};
type FileRow=SourcePath & {sourceId:string;contentHash:string};
type Snapshot={snapshotId:string;files:FileRow[];excluded?:SourcePath[]};
type Flow={snapshotId:string;runId:string;revision:number;draft?:{statements:{id:string;text:string;fields?:Record<string,string>;sourceRefs:{sourceId:string}[]}[]}};
const key=(f:SourcePath)=>f.sourceSetId+' / '+f.relativePath;
async function get<T>(path:string,signal:AbortSignal):Promise<T>{
 const res=await fetch('/api/v1/projects/workspace'+path,{headers:{'X-Genzu-Local':'1'},signal});
 if(!res.ok)throw Error('比較対象を取得できません。保存状態を確認してください。');
 return res.json();
}
export function VersionDiff({caseId,current,runId}:{caseId:string;current:Snapshot;runId?:string}){
 const [runs,setRuns]=useState<string[]>([]);
 const [base,setBase]=useState('');
 const [error,setError]=useState('');
 const [data,setData]=useState<{flow:Flow;snap:Snapshot}>();
 const [filter,setFilter]=useState('');
 useEffect(()=>{
   const c=new AbortController();
   get<{caseId:string;runIds:string[]}>('/cases/'+caseId,c.signal).then(r=>{
     if(r.caseId!==caseId)throw Error('案件が一致しません。');
     if(!c.signal.aborted)setRuns(r.runIds.filter(id=>id!==runId && /^[a-f0-9]{64}$/.test(id)));
   }).catch(e=>{if(!c.signal.aborted)setError(e.message)});
   return ()=>c.abort();
 },[caseId,runId]);
 useEffect(()=>{
   if(!base)return;
   const c=new AbortController();
   (async()=>{
    const flow=await get<Flow>('/runs/'+base+'/workflow',c.signal);
    if(flow.runId!==base||!/^[a-f0-9]{64}$/.test(flow.snapshotId))throw Error('比較元を確認できません。');
    const snap=await get<Snapshot>('/runs/'+base+'/sources',c.signal);
    if(flow.snapshotId!==snap.snapshotId)throw Error('比較元の版が異なります。');
    if(!c.signal.aborted)setData({flow,snap});
   })().catch(e=>{if(!c.signal.aborted)setError(e.message)});
   return ()=>c.abort();
 },[base]);
 if(!runs.length&&!error)return null;
 const groups=(snap:Snapshot)=>JSON.stringify([...new Set([...snap.files,...(snap.excluded??[])].map(f=>f.sourceSetId))].sort());
 const comparable=data && groups(data.snap)===groups(current);
 const before=new Map(data?.snap.files.map(f=>[key(f),f])),after=new Map(current.files.map(f=>[key(f),f]));
 const oldExcluded=data?.snap.excluded && new Set(data.snap.excluded.map(key));
 const currentExcluded=current.excluded && new Set(current.excluded.map(key));
 const changes=comparable?[...new Set([...before.keys(),...after.keys()])].sort().flatMap(path=>{
    const a=before.get(path),b=after.get(path);
    if(a?.contentHash===b?.contentHash)return [];
    let type='変更';
    if(!a)type=!oldExcluded?'取込範囲不明':oldExcluded.has(path)?'比較元未索引':'追加';
    if(!b)type=!currentExcluded?'取込範囲不明':currentExcluded.has(path)?'今回未索引':'削除';
    return [{path,type,old:a?.sourceId}];
 }):[];
 const uncertain=changes.filter(c=>!['追加','変更','削除'].includes(c.type)).length;
 const impacted=new Set(changes.map(c=>c.old).filter(Boolean));
 const affected=data?.flow.draft?.statements.filter(s=>s.sourceRefs.some(r=>impacted.has(r.sourceId)))??[];
 return <details className="audit"><summary>同じ案件の固定版と比較　{runs.length} 件の作成記録</summary>
 <label>比較元の Run<select value={base} onChange={e=>{setData(undefined);setError('');setBase(e.target.value)}}>
 <option value="">選択してください</option>{runs.map(id=><option key={id} value={id}>{id.slice(0,16)}</option>)}</select></label>
 {error&&<p role="alert">{error}</p>}
 {base&&!data&&!error&&<p>比較しています…</p>}
 {data&&!comparable&&<p role="status">比較元と今回の対象資料群が異なるため、範囲外の資料を追加・削除とは判定しません。同じ資料群で比較してください。</p>}
 {data&&comparable&&<>
 <p>固定版 {data.snap.snapshotId.slice(0,12)} → {current.snapshotId.slice(0,12)} · 比較元の改訂 {data.flow.revision}</p>
 <dl className="rs-facts">{['追加','変更','削除'].map(k=><div key={k}><dt>{k}</dt><dd>{changes.filter(c=>c.type===k).length}</dd></div>)}<div><dt>再照合候補</dt><dd>{affected.length}</dd></div></dl>
 {uncertain>0&&<p role="status">比較できない資料 {uncertain} 件。片方の版が未索引、または取込記録がないため、追加・削除には数えません。元資料を確認してください。</p>}
 <p>調査対象の索引済み資料を資料群・パス・内容ハッシュで比較します。移動は削除と追加です。間接依存や未索引資料は別途確認してください。判断は引き継ぎません。</p>
 <label>差分ファイルを検索<input type="search" value={filter} onChange={e=>setFilter(e.target.value)}/></label>
 <ul className="change-list">{changes.filter(c=>c.path.includes(filter)).map(c=><li key={c.path}><strong>{c.type}</strong>　{c.path}</li>)}</ul>
 <h4>変更・削除・比較不能の資料を根拠とする旧版の記述</h4>
 <ul className="change-list">{affected.map(s=><li key={s.id}><a href={'/?run='+base+'&focus='+encodeURIComponent(s.id)+'#review'} target="_blank" rel="noreferrer">{s.fields?.useCaseId} {s.fields?.title??s.text.slice(0,100)}</a></li>)}</ul>
 </>}
 </details>
}
