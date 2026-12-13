import GenerationRecovery, {type GenerationReview} from './GenerationRecovery';
import Investigation from './Investigation';
import { useEffect, useRef, useState } from 'react';
import './project-book.css';
import {LocalAgentHandoff, type AgentStage} from './LocalAgent';

export type GenerationPhase = 'planned' | 'in_progress' | 'ready_to_assemble' | 'assembled';
type BatchStatus = 'pending' | 'leased' | 'completed' | 'blocked';
type Unit = {
  incrementKind?:string;
  unitId: string;
  title: string;
  profileId: string;
  sectionId: string;
  status: BatchStatus;
  sourceIds: string[];
  sourcePaths?: string[];
  attempts?: number;
  statementCount?: number;
  reason?: string;
};
type NextAction = 'stop_cancelled'|'return_to_web'|'wait_for_lease'|'repair_only'|'check_plan_in_web'|'assemble'|'claim_next'|'resolve_blocked_in_web';
export type Generation = {nextAction?:NextAction;increment?:{baseRunId:string;reusedUnits:number;affectedFiles:number};runId: string; snapshotId: string; phase: GenerationPhase; units: Unit[]; plannedProfiles?: string[];
  scope?: {sourceSetIds: string[]; indexedCount: number; excludedCount?: number | null; unclassifiedCount?: number};
  startRevision?: number;
  reviewControl?: GenerationReview;
  workflowRevision?: number | null; uncoveredCount?: number;
  planRevision?: number; planAdditions?: {
    revision: number; unitId: string; title: string; reason: string;
    sourceRefs: {sourceId: string; evidenceId: string; startLine: number; endLine: number}[];
  }[];
};
type Scope = {
  snapshotId: string;
  target: string;
  files: {sourceId: string; sourceSetId: string; relativePath: string; lines?:number}[];
  excludedCount?: number;
};
type Props = {
  active?:boolean;
  caseId?:string;
  runId: string;
  scope: Scope;
  initial: Generation | null;
  onPlan: (plan: Generation | null) => void;
  onEvidence?: (sourceId: string, startLine: number, endLine: number) => void;
};

const statusNames: Record<BatchStatus, string> = {pending:'未着手',leased:'作業中',completed:'提出済み',blocked:'未確認・留保'};
const phases: ReadonlySet<string> = new Set(['planned','in_progress','ready_to_assemble','assembled']);

export const bookNames: Record<string,string> = {
  book_overview:'業務の全体像',technical_overview:'システム構成',use_case:'業務・技術の対応',business_rule:'業務ルール',implementation_map:'実装対応',
  screen_spec:'画面詳細設計',api_spec:'API 仕様',database:'DB 定義',screen_transition:'画面遷移',
  er:'ER 関係',report:'帳票定義',event_processing:'イベント処理',data_processing:'データ処理',
  interface:'外部インターフェース',batch:'バッチ処理',other:'その他',
};

const root = '/api/v1/projects/workspace/runs';
export async function getGeneration(runId: string, opts: {start?: boolean; sourceSetIds?: string[]; signal?: AbortSignal} = {}): Promise<Generation | null> {
  const res = await fetch(`${root}/${encodeURIComponent(runId)}/generation`, {
    headers: {'X-Genzu-Local':'1', ...(opts.start ? {'Content-Type':'application/json'} : {})},
    ...(opts.start ? {method:'POST',body:JSON.stringify(opts.sourceSetIds?.length ? {sourceSetIds:opts.sourceSetIds} : {})} : {}),
    signal:opts.signal,
  });
  if (res.status === 404 && !opts.start) return null;
  const data = await res.json().catch(() => null);
  if (!res.ok) throw Error(data?.message ?? `計画を取得できませんでした（HTTP ${res.status}）。`);
  if (!data || data.runId !== runId || !Array.isArray(data.units) || !phases.has(data.phase)) {
    throw Error('一式作成の状態を確認できませんでした。');
  }
  return data as Generation;
}

export default function ProjectBook({active,caseId,runId,scope,initial,onPlan,onEvidence}: Props) {
  const [plan,setPlan] = useState<Generation|null>(initial);
  const [busy,setBusy] = useState(false);
  const mutating = useRef(false);
  const [refreshing,setRefreshing] = useState(false);
  const [loaded,setLoaded] = useState(Boolean(initial));
  const [error,setError] = useState('');
  const [pollFailed,setPollFailed] = useState(false);
  const unitPanel=useRef<HTMLDetailsElement>(null);
  const [unitPage,setUnitPage]=useState(0);
  const [unitStatus,setUnitStatus]=useState('');
  const [unitSearch,setUnitSearch]=useState('');
  const [retry,setRetry] = useState(0);
  const version = useRef(0);
  const mounted = useRef(false);
  const output = useRef(onPlan);
  output.current = onPlan;

  const apply = (next: Generation | null) => {
    if (next && next.snapshotId !== scope.snapshotId) throw Error('計画の固定版がこの調査と一致しません。');
    setPlan(next);
    setLoaded(true);
    setError('');
    setPollFailed(false);
    output.current(next);
  };

  useEffect(() => {
    mounted.current=true;
    return ()=>{mounted.current=false;};
  }, []);
  useEffect(() => {
    if (initial?.runId === runId) apply(initial);
  }, [initial,runId]);

  useEffect(() => {
    const controller = new AbortController();
    let timer: number | undefined;
    async function refresh() {
      const seq = ++version.current;
      setRefreshing(true);
      let complete = false;
      try {
        const next = await getGeneration(runId, {signal:controller.signal});
        if (!controller.signal.aborted && seq === version.current) {
          apply(next);
          complete = next?.nextAction === 'stop_cancelled' || (next?.phase === 'assembled' && next.nextAction !== 'wait_for_lease');
        }
      } catch (e) {
        if (!controller.signal.aborted && seq === version.current) {
          setError(e instanceof Error ? e.message : '状態を読み込めません。');
          setPollFailed(true);
        }
      } finally {
        if (!controller.signal.aborted && seq === version.current) setRefreshing(false);
      }
      if (!controller.signal.aborted && !complete) timer = window.setTimeout(refresh, 3000);
    }
    if (!busy) void refresh();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [runId,retry,busy,active]);

  async function mutate(action: () => Promise<Generation|null>) {
    if (mutating.current) return;
    mutating.current=true;
    setBusy(true); setRefreshing(false); setError('');
    ++version.current;
    try {
      const next = await action();
      if (mounted.current) apply(next);
    } catch(e) {
      if (mounted.current) setError(e instanceof Error ? e.message : '計画を更新できません。');
    } finally {
      mutating.current=false;
      if (mounted.current) setBusy(false);
    }
  }
  const actionPath = `${root}/${encodeURIComponent(runId)}/generation`;
  async function action(path: string) {
    const res=await fetch(actionPath + path,{method:'POST',headers:{'X-Genzu-Local':'1'}});
    const body=await res.json().catch(()=>null);
    if (!res.ok) throw Error(body?.message ?? `計画を更新できませんでした（HTTP ${res.status}）。`);
    return getGeneration(runId);
  }

  const keys = useRef(new Map<string,string>());
  function reviewAction(path:string,body:object) {
    const signature=JSON.stringify([path,body]);
    const key=keys.current.get(signature)??crypto.randomUUID();
    if (keys.current.size>16) keys.current.clear();
    keys.current.set(signature,key);
    void mutate(async()=>{
      const response=await fetch(actionPath+path,{method:'POST',headers:{'X-Genzu-Local':'1','Content-Type':'application/json'},
        body:JSON.stringify({...body,idempotencyKey:key})});
      const result=await response.json().catch(()=>null);
      if (!response.ok || result?.runId!==runId) throw Error(result?.message??'調査範囲を保存できませんでした。');
      keys.current.delete(signature);
      return result as Generation;
    });
  }

  const withSource = new Map(scope.files.map(file=>[file.sourceId,file]));
  const needle=unitSearch.trim().toLowerCase();
  const units=plan?.units.filter(u=>(!unitStatus||u.status===unitStatus)&&(!needle||u.title.toLowerCase().includes(needle)||u.sourceIds.some((id,i)=>(withSource.get(id)?.relativePath??u.sourcePaths?.[i]??'').toLowerCase().includes(needle))))??[];
  const current=Math.min(unitPage,Math.max(0,Math.ceil(units.length/24)-1));
  const tally = Object.fromEntries(Object.keys(statusNames).map(status=>[status,plan?.units.filter(u=>u.status===status).length ?? 0])) as Record<BatchStatus,number>;
  const profiles = [...new Set(plan?.plannedProfiles ?? plan?.units.map(u=>u.profileId) ?? [])];
  const counts = plan?.scope ?? {indexedCount:scope.files.length,excludedCount:scope.excludedCount,unclassifiedCount:undefined};
  const blockedOverview = plan?.units.some(unit=>['book_overview','technical_overview','use_case'].includes(unit.profileId) && unit.status === 'blocked');
  const runLink = new URL(`/?run=${encodeURIComponent(runId)}#book`,window.location.href).href;
  // The same decision as genzu_resume; only old servers lack nextAction.
  const nextStages:Record<NextAction,AgentStage>={
    stop_cancelled:'cancelled',return_to_web:'review',wait_for_lease:'claimed',
    repair_only:'repair',check_plan_in_web:'check-plan',assemble:'assemble',
    claim_next:plan?.phase==='in_progress'?'paused':'waiting',resolve_blocked_in_web:'blocked'
  };
  const agentStage: AgentStage = pollFailed ? 'stale'
    : plan?.nextAction ? nextStages[plan.nextAction]??'check-plan'
    : plan?.phase === 'assembled' ? 'review'
    : plan?.phase === 'ready_to_assemble' ? 'assemble'
    : tally.leased ? 'claimed'
    : blockedOverview ? 'blocked'
    : plan?.phase === 'in_progress' ? 'paused'
    : 'waiting';
  function showBlocked(){
    const panel=unitPanel.current;
    if(!panel || !plan)return;
    // Do not leave the user on a filtered page that hides the blocking summary.
    const blocked=plan.units.filter(u=>u.status==='blocked');
    const index=blocked.findIndex(u=>['book_overview','technical_overview','use_case'].includes(u.profileId));
    setUnitSearch('');setUnitStatus(plan.units.length>24?'blocked':'');setUnitPage(Math.floor(Math.max(0,index)/24));
    panel.open=true;
    requestAnimationFrame(()=>panel.querySelector('summary')?.focus());
  }

  return <section className="panel pb-panel" id="book" aria-labelledby="book-heading">
    <div className="tag">02 / DESIGN BOOK</div>
    <h2 id="book-heading">設計書を一式にまとめる</h2>
    <p>一つの固定版から、業務仕様書とシステム詳細設計書をまとめて作成します。</p>
    <div className="pb-scope">
      <div><span>対象</span><strong>{scope.target}</strong></div>
      <div><span>使う資料</span><strong>固定版の {counts.indexedCount.toLocaleString('ja-JP')} 件</strong></div>
      <div><span>索引対象外</span><strong>{counts.excludedCount == null ? '記録なし・未確認' : `${counts.excludedCount.toLocaleString('ja-JP')} 件`}</strong></div>
    </div>
    {!plan && <p>計画を作ってからローカル Agent に一度渡すと、章ごとの作業を同じ調査に集約できます。</p>}
    {error && <p className="status error" role="alert">{error}</p>}
    {!plan && <div className="actions">
      <button type="button" disabled={busy || !loaded} onClick={()=>void mutate(()=>getGeneration(runId,{start:true}))}>{busy ? '計画を準備中…' : 'この範囲で一式作成を開始'}</button>
    </div>}
    {plan && <>
      {plan.increment&&<p role="status">差分調査を適用済み　比較元 {plan.increment.baseRunId.slice(0,12)} · 要確認 {plan.increment.affectedFiles} ファイル · 草案に再利用 {plan.increment.reusedUnits} 単位</p>}
      {Boolean(plan.scope?.sourceSetIds.length) && <p><strong>対象の資料群：</strong>{plan.scope!.sourceSetIds.join('、')}</p>}
      <p><strong>作成する章：</strong>{profiles.length ? profiles.map(id=>bookNames[id] ?? id).join('、') : '該当する章を確認できません。'}</p>
      <LocalAgentHandoff runId={runId} snapshotId={scope.snapshotId} stage={agentStage}/>
      {agentStage==='blocked' && <button type="button" className="secondary" onClick={showBlocked}>留保の理由を確認</button>}
      {(agentStage==='review'||agentStage==='repair') && <p className="pb-next"><a className="pb-review-link" href={`/?run=${encodeURIComponent(runId)}#review`}>一式の草案を開く</a></p>}
      <Investigation runId={runId} caseId={caseId} onEvidence={onEvidence} onApply={!busy&&agentStage==='waiting'&&!plan.increment&&plan.phase==='planned'?(baseRunId,baseRevision)=>void mutate(async()=>{
        const r=await fetch(actionPath+'/increment',{method:'POST',headers:{'X-Genzu-Local':'1','Content-Type':'application/json'},body:JSON.stringify({baseRunId,baseRevision})});
        if(!r.ok)throw Error('計画を更新できません。調査の開始状況と比較元の版をご確認ください。');
        return r.json();
      }):undefined}/>
      <div className="pb-phase">
        <strong>章ごとの作成状況</strong>
        <button type="button" className="secondary" disabled={busy || refreshing} onClick={()=>setRetry(x=>x+1)}>最新の状態を取得</button>
      </div>
      {Boolean(plan.planAdditions?.length) && <details className="pb-units">
        <summary>調査中に追加された章（{plan.planAdditions!.length} 件／計画 Rev. {plan.planRevision}）</summary>
        <ul>{plan.planAdditions!.map(addition => <li key={addition.revision}>
          <div className="pb-unit-head"><strong>{addition.title}</strong><span>Rev. {addition.revision}</span></div>
          <p>{addition.reason}</p>
          <ul className="rs-refs" aria-label="追加章の根拠">{addition.sourceRefs.map(ref => {
            const source = withSource.get(ref.sourceId);
            const path = source ? `${source.sourceSetId}/${source.relativePath}` : '固定版の原文';
            return <li key={ref.evidenceId}>{onEvidence
              ? <button type="button" className="secondary" onClick={()=>onEvidence(ref.sourceId,ref.startLine,ref.endLine)}>
                <code>{path}</code><span>{ref.startLine}–{ref.endLine} 行を表示</span></button>
              : <span>{path}: {ref.startLine}–{ref.endLine}</span>}</li>;
          })}</ul>
        </li>)}</ul>
      </details>}
      {plan.reviewControl && agentStage!=='cancelled' && <GenerationRecovery key={plan.reviewControl.revision} plan={plan} review={plan.reviewControl}
        files={withSource} open={onEvidence} busy={busy || refreshing} submit={reviewAction}/>}
      {!plan.reviewControl && Boolean(counts.unclassifiedCount) && <p className="muted">索引済みのうち {counts.unclassifiedCount?.toLocaleString('ja-JP')} 件は自動分類できませんでした。必要な資料は個別に確認してください。</p>}
      {agentStage==='blocked' && blockedOverview && <p className="status error">両冊に必要な概要またはユースケースを確認できていません。担当分を再試行に戻してください。</p>}
      <div className="pb-stats" aria-label="作業の進み具合">
        {(Object.keys(statusNames) as BatchStatus[]).map(status=><div key={status}><strong>{tally[status]}</strong><span>{statusNames[status]}</span></div>)}
      </div>
      <details ref={unitPanel} className="pb-units" open={Boolean(tally.blocked)}>
        <summary>章ごとの進捗と調査対象（{plan.units.length} 件）</summary>
        {plan.units.length>24 && <div className="actions">
          <label>章・ファイル名<input type="search" value={unitSearch} onChange={e=>{setUnitSearch(e.target.value);setUnitPage(0);}}/></label>
          <label>調査状況<select value={unitStatus} onChange={e=>{setUnitStatus(e.target.value);setUnitPage(0);}}><option value="">すべて</option>{Object.entries(statusNames).map(([k,v])=><option key={k} value={k}>{v}</option>)}</select></label>
          <button type="button" disabled={!current} onClick={()=>setUnitPage(current-1)}>前の担当分</button>
          <span>{units.length?current*24+1:0}–{Math.min(units.length,(current+1)*24)} / {units.length} 件</span>
          <button type="button" disabled={(current+1)*24>=units.length} onClick={()=>setUnitPage(current+1)}>次の担当分</button>
        </div>}
        <ul>{units.slice(current*24,current*24+24).map(unit=><li key={unit.unitId}>
          <div className="pb-unit-head"><strong>{unit.incrementKind==='reused'?'［再利用］':unit.incrementKind==='affected'?'［優先調査］':''}{unit.title}</strong><span>{statusNames[unit.status] ?? '状態不明'}</span></div>
          <p>{bookNames[unit.profileId] ?? unit.profileId} · 対象資料 {unit.sourceIds.length} 件{unit.statementCount !== undefined && unit.status === 'completed' && ` · 記述 ${unit.statementCount} 件`}</p>
          {unit.reason && <p><strong>未確認の理由：</strong>{unit.reason}</p>}
          {unit.status === 'blocked' && plan.phase !== 'assembled' && agentStage!=='cancelled' && <button type="button" className="secondary" disabled={busy}
            onClick={()=>void mutate(()=>action(`/units/${encodeURIComponent(unit.unitId)}/retry?expectedRevision=${plan.startRevision??0}`))}>この担当分を再試行に戻す</button>}
          {unit.sourceIds.length > 0 && <details><summary>固定された対象資料</summary><ul>{unit.sourceIds.map((id,index)=>{
            const f=withSource.get(id);
            return <li key={id}>{f ? `${f.sourceSetId} / ${f.relativePath}` : (unit.sourcePaths?.[index] ?? 'この資料の名称を取得できません。')}</li>;
          })}</ul></details>}
        </li>)}</ul>
      </details>
      {plan.phase !== 'assembled' && agentStage!=='cancelled' && <div className="pb-next">
          <a href={runLink}>再開用の Run リンク</a>
          {agentStage==='assemble' && <details><summary>Agent が統合前に停止した場合</summary>
            <p>提出済みの担当分と留保を一つにまとめます。AI による追加の処理は行いません。</p>
            <button type="button" className="secondary" disabled={busy} onClick={()=>void mutate(()=>action('/assemble'))}>提出済みの章を統合する</button>
          </details>}
        </div>}
    </>}
    <details className="pb-technical"><summary>固定版と Run の識別情報</summary><p>固定版 <code>{scope.snapshotId}</code></p><p>Run <code>{runId}</code></p></details>
  </section>;
}
