import { useEffect, useRef, useState } from 'react';
import './project-book.css';

export type GenerationPhase = 'planned' | 'in_progress' | 'ready_to_assemble' | 'assembled';
type BatchStatus = 'pending' | 'leased' | 'completed' | 'blocked';
type Unit = {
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
export type Generation = {runId: string; snapshotId: string; phase: GenerationPhase; units: Unit[]; plannedProfiles?: string[];
  scope?: {sourceSetIds: string[]; indexedCount: number; excludedCount?: number | null; unclassifiedCount?: number};
  workflowRevision?: number | null; uncoveredCount?: number;
};
type Scope = {
  snapshotId: string;
  target: string;
  files: {sourceId: string; sourceSetId: string; relativePath: string}[];
  excludedCount?: number;
};
type Props = {
  runId: string;
  scope: Scope;
  initial: Generation | null;
  onPlan: (plan: Generation | null) => void;
};

const statusNames: Record<BatchStatus, string> = {pending:'未着手',leased:'作業中',completed:'提出済み',blocked:'未確認・留保'};
const phases: Record<GenerationPhase,string> = {
  planned:'計画済み · Agent の接続待ち',
  in_progress:'調査・執筆中',
  ready_to_assemble:'全担当分を受領 · 統合待ち',
  assembled:'一式の草案を作成済み',
};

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
  if (!data || data.runId !== runId || !Array.isArray(data.units) || !Object.hasOwn(phases, data.phase)) {
    throw Error('一式作成の状態を確認できませんでした。');
  }
  return data as Generation;
}

export default function ProjectBook({runId,scope,initial,onPlan}: Props) {
  const [plan,setPlan] = useState<Generation|null>(initial);
  const [busy,setBusy] = useState(false);
  const mutating = useRef(false);
  const [refreshing,setRefreshing] = useState(false);
  const [loaded,setLoaded] = useState(Boolean(initial));
  const [error,setError] = useState('');
  const [notice,setNotice] = useState('');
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
          complete = next?.phase === 'assembled';
        }
      } catch (e) {
        if (!controller.signal.aborted && seq === version.current) setError(e instanceof Error ? e.message : '状態を読み込めません。');
      } finally {
        if (!controller.signal.aborted && seq === version.current) setRefreshing(false);
      }
      if (!controller.signal.aborted && !complete) timer = window.setTimeout(refresh, 3000);
    }
    if (!busy) void refresh();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [runId,retry,busy]);

  async function mutate(action: () => Promise<Generation|null>) {
    if (mutating.current) return;
    mutating.current=true;
    setBusy(true); setRefreshing(false); setError(''); setNotice('');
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

  const withSource = new Map(scope.files.map(file=>[file.sourceId,file]));
  const tally = Object.fromEntries(Object.keys(statusNames).map(status=>[status,plan?.units.filter(u=>u.status===status).length ?? 0])) as Record<BatchStatus,number>;
  const profiles = [...new Set(plan?.plannedProfiles ?? plan?.units.map(u=>u.profileId) ?? [])];
  const counts = plan?.scope ?? {indexedCount:scope.files.length,excludedCount:scope.excludedCount,unclassifiedCount:undefined};
  const blockedOverview = plan?.units.some(unit=>['book_overview','technical_overview','use_case'].includes(unit.profileId) && unit.status === 'blocked');
  const runLink = new URL(`/?run=${encodeURIComponent(runId)}#book`,window.location.href).href;
  const agentText = `Genzu の一式作成をこの Run で続けてください。Run ID: ${runId}\n`
    + 'genzu_get_generation で保存済み計画を確認し、genzu_claim_generation_unit で担当を取得してください。'
    + '同じ固定版から原文を照合し、章ごとの記述を genzu_complete_generation_unit で提出してください。'
    + 'Genzu Skill に従い、業務仕様とシステム詳細を同じ useCaseId の use_case 記述としてまとめてください。'
    + '確認できない内容は理由を記録してください。全作業単位を処理後、genzu_assemble_generation で一式の草案に統合してください。'
    + '人の照合・承認・交付は実行しないでください。';
  async function copy() {
    try {
      await navigator.clipboard.writeText(agentText);
      setNotice('Agent への指示をコピーしました。');
    } catch {
      setNotice('コピーできませんでした。下の指示を選択してコピーしてください。');
    }
  }

  return <section className="panel pb-panel" id="book" aria-labelledby="book-heading">
    <div className="tag">03 / DESIGN BOOK</div>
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
      <div className="pb-phase">
        <div><span className="pb-kicker">現在の状態</span><strong role="status">{phases[plan.phase]}</strong></div>
        <button type="button" className="secondary" disabled={busy || refreshing} onClick={()=>setRetry(x=>x+1)}>最新の状態を取得</button>
      </div>
      {Boolean(plan.scope?.sourceSetIds.length) && <p><strong>対象の資料群：</strong>{plan.scope!.sourceSetIds.join('、')}</p>}
      <p><strong>作成する章：</strong>{profiles.length ? profiles.map(id=>bookNames[id] ?? id).join('、') : '該当する章を確認できません。'}</p>
      {Boolean(counts.unclassifiedCount) && <p className="muted">索引済みのうち {counts.unclassifiedCount?.toLocaleString('ja-JP')} 件は自動分類できませんでした。必要な資料は個別に確認してください。</p>}
      {blockedOverview && <p className="status error">両冊に必要な概要またはユースケースを確認できていません。担当分を再試行に戻してください。</p>}
      <div className="pb-stats" aria-label="作業の進み具合">
        {(Object.keys(statusNames) as BatchStatus[]).map(status=><div key={status}><strong>{tally[status]}</strong><span>{statusNames[status]}</span></div>)}
      </div>
      <details className="pb-units" open={Boolean(tally.blocked)}>
        <summary>章ごとの進捗と調査対象（{plan.units.length} 件）</summary>
        <ul>{plan.units.map(unit=><li key={unit.unitId}>
          <div className="pb-unit-head"><strong>{unit.title}</strong><span>{statusNames[unit.status] ?? '状態不明'}</span></div>
          <p>{bookNames[unit.profileId] ?? unit.profileId} · 対象資料 {unit.sourceIds.length} 件{unit.statementCount !== undefined && unit.status === 'completed' && ` · 記述 ${unit.statementCount} 件`}</p>
          {unit.reason && <p><strong>未確認の理由：</strong>{unit.reason}</p>}
          {unit.status === 'blocked' && plan.phase !== 'assembled' && <button type="button" className="secondary" disabled={busy}
            onClick={()=>void mutate(()=>action(`/units/${encodeURIComponent(unit.unitId)}/retry`))}>この担当分を再試行に戻す</button>}
          {unit.sourceIds.length > 0 && <details><summary>固定された対象資料</summary><ul>{unit.sourceIds.map((id,index)=>{
            const f=withSource.get(id);
            return <li key={id}>{f ? `${f.sourceSetId} / ${f.relativePath}` : (unit.sourcePaths?.[index] ?? 'この資料の名称を取得できません。')}</li>;
          })}</ul></details>}
        </li>)}</ul>
      </details>
      {plan.phase === 'assembled'
        ? <p className="pb-next"><strong>次：人が読み、記述と留保を照合します。</strong><br/><a className="pb-review-link" href={`/?run=${encodeURIComponent(runId)}#review`}>一式の草案を開く</a></p>
        : <div className="pb-next">
          <strong>{plan.phase === 'ready_to_assemble' ? '次：Agent で全章を統合してください。' : '次：この Run の指示を MCP 接続済みの Agent に渡してください。'}</strong>
          <p>この画面はモデルを起動しません。すでに作業中なら同じ Agent を使い、別の調査を作る必要はありません。</p>
          <div className="actions"><button type="button" className="secondary" onClick={()=>void copy()}>Agent への指示をコピー</button><a href={runLink}>再開用の Run リンク</a></div>
          {notice && <p role="status">{notice}</p>}
          <details><summary>Agent への指示を表示</summary><pre>{agentText}</pre></details>
          {plan.phase === 'ready_to_assemble' && <details><summary>Agent が統合前に停止した場合</summary>
            <p>提出済みの担当分と留保を一つにまとめます。AI による追加の処理は行いません。</p>
            <button type="button" className="secondary" disabled={busy} onClick={()=>void mutate(()=>action('/assemble'))}>提出済みの章を統合する</button>
          </details>}
        </div>}
    </>}
    <details className="pb-technical"><summary>固定版と Run の識別情報</summary><p>固定版 <code>{scope.snapshotId}</code></p><p>Run <code>{runId}</code></p></details>
  </section>;
}
