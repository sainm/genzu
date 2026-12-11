import { useEffect, useRef, useState, type FormEvent } from 'react';
import './run-review.css';
import type {GenerationPhase} from './ProjectBook';

type Evidence = { evidenceId: string; file: { sourceId: string }; startLine: number; endLine: number };
type Side = 'business' | 'implementation';
type SourceRef = { sourceId: string; startLine: number; endLine: number; evidenceId: string; side: Side };
type Finding = 'observed' | 'candidate' | 'unresolved' | 'conflict';
type Statement = { id: string; profileId: string; sectionId: string; text: string; status: Finding; reason?: string; sourceRefs: SourceRef[]; fields?: Record<string,string> };
type TemplateField = { key:string; label:string; required:boolean };
type TemplateSection = {sectionId:string; sheet:string; fields:TemplateField[]};
type TemplateProfile = {profileId:string; label:string; sections:TemplateSection[]};
type Disposition = 'confirmed' | 'deferred' | 'rejected';
type Decision = { statementId: string; decision: Disposition; reason?: string; nextOwner?: string; nextAction?: string };
type Workflow = {
  runId: string;
  snapshotId: string;
  revision: number;
  state: 'scope_frozen' | 'investigating' | 'review_ready' | 'reviewed' | 'cancelled';
  leaseUntil?: number | null;
  draft?: { origin: 'human' | 'agent' | 'generated'; statements: Statement[] } | null;
  review?: { reviewer: string; decisions: Decision[] } | null;
};
type Props = {
  runId: string;
  generationPhase?: GenerationPhase;
  generationStarting?: boolean;
  evidence?: Evidence | null;
  onEvidence?: (sourceId: string, startLine: number, endLine: number) => void;
};

const statusLabels: Record<Finding, string> = { observed: '観測済み', candidate: '候補', unresolved: '未確認', conflict: '不一致' };
const sideLabels: Record<Side, string> = { business: '業務資料', implementation: '実装' };
const decisionLabels: Record<Disposition, string> = { confirmed: '確認済み', deferred: '留保付きで引継ぎ', rejected: '差し戻し' };
const workflowLabels: Record<Workflow['state'], string> = { scope_frozen: '草案作成前', investigating: 'Agent 調査中', review_ready: '照合待ち', reviewed: '照合済み', cancelled: '中断済み' };
const profiles = [
  ['book_overview', '業務の全体像'],
  ['technical_overview', 'システム構成と共通処理'],
  ['use_case', '業務と技術の対応'],
  ['business_rule', '業務ルール'],
  ['implementation_map', '実装対応'],
  ['screen_spec', '画面詳細設計'],
  ['api_spec', 'API 仕様書'],
  ['database', 'DB 定義書'],
  ['screen_transition', '画面遷移'],
  ['er', 'ER 関係'],
  ['report', '帳票定義'],
  ['event_processing', 'イベント処理'],
  ['data_processing', 'データ処理'],
  ['interface', '外部インターフェース'],
  ['batch', 'バッチ処理'],
  ['other', 'その他'],
];
const profileName = (id: string) => profiles.find(([key]) => key === id)?.[1] ?? id;
const short = (id: string) => id.slice(0, 12);
const sameRef = (a: SourceRef, b: SourceRef) => a.evidenceId === b.evidenceId;
const encoder = new TextEncoder();
const bytes = (text?: string) => encoder.encode(text ?? '').length;
const canAuthor = (workflow: Workflow) => workflow.state === 'scope_frozen' || (workflow.state === 'investigating' && workflow.leaseUntil != null && workflow.leaseUntil <= Date.now() / 1000);
const newStatement = (): Statement => ({
  id: crypto.randomUUID(),
  profileId: 'business_rule',
  sectionId: 'main',
  text: '',
  status: 'candidate',
  sourceRefs: [],
});

class RequestFailure extends Error {
  status: number;

  constructor(status: number, message: string) {
    super(message); this.status = status;
  }
}
async function responseError(res: Response) {
  const data = await res.json().catch(() => null) as { message?: string } | null;
  return new RequestFailure(res.status, data?.message ?? `リクエストに失敗しました（HTTP ${res.status}）`);
}

function validateDraft(rows: Statement[], generated: boolean): string | undefined {
  const rowLimit = generated ? 750 : 250, quoteLimit = generated ? 2500 : 500;
  if (!rows.length || rows.length > rowLimit) return `記述は 1〜${rowLimit} 件にしてください。`;
  if (rows.reduce((n, row) => n + row.sourceRefs.length, 0) > quoteLimit) return `草案全体の根拠は ${quoteLimit} 件までです。`;
  for (const [i, row] of rows.entries()) {
    const field = `記述 ${i + 1}`;
    if (!row.text.trim()) return `${field}の本文を入力してください。`;
    if (!row.sectionId.trim() || bytes(row.sectionId.trim()) > 160) return `${field}のセクションを 160 バイト以内で入力してください。`;
    if (bytes(row.text.trim()) > 4000 || bytes(row.reason?.trim()) > 1500) return `${field}の本文（4,000 バイト）または理由（1,500 バイト）が長すぎます。`;
    if (row.status === 'observed' && !row.sourceRefs.length) return `${field}に原文の根拠を添えてください。`;
    if (row.status !== 'observed' && !row.reason?.trim()) return `${field}に判定の理由を入力してください。`;
    if (row.status === 'conflict' && !Object.keys(sideLabels).every(side => row.sourceRefs.some(ref => ref.side === side))) {
      return `${field}の不一致には、業務資料と実装それぞれの根拠が必要です。`;
    }
  }
}

function deliverable(flow: Workflow | null) {
  const count = flow?.draft?.statements.length ?? 0;
  if (flow?.state !== 'reviewed' || !count || flow.review?.decisions.length !== count || flow.review.decisions.some(x => x.decision === 'rejected')) return false;
  const rows = flow.draft?.statements ?? [];
  if (flow.draft?.origin !== 'generated' || !rows.some(row => row.profileId === 'use_case')) return true;
  const confirmed = new Set(flow.review.decisions.filter(d=>d.decision==='confirmed').map(d=>d.statementId));
  return ['book_overview','technical_overview','use_case'].every(profile => rows.some(row=>row.profileId===profile && confirmed.has(row.id)));
}

function DecisionsView({ decisions }: { decisions: Decision[] }) {
  return <ul className="rr-review-list">
    {decisions.map(item => <li key={item.statementId}>
      <span className={`rr-pill rr-${item.decision}`}>{decisionLabels[item.decision]}</span>
      {item.reason && <p>{item.reason}</p>}
      {item.nextOwner && <p>次担当：{item.nextOwner}</p>}
      {item.nextAction && <p>次の確認：{item.nextAction}</p>}
    </li>)}
  </ul>;
}

export default function RunReview({ runId, evidence, onEvidence, generationPhase, generationStarting }: Props) {
  const root = `/api/v1/projects/workspace/runs/${encodeURIComponent(runId)}`;
  const [templates, setTemplates] = useState<TemplateProfile[]>([]);
  const [graphRevision, setGraphRevision] = useState('');
  useEffect(() => {
    const signal = new AbortController();
    fetch('/api/v1/templates', {headers:{'X-Genzu-Local':'1'},signal:signal.signal})
      .then(r=>r.ok ? r.json() : null).then(data=>{if(data?.profiles && !signal.signal.aborted) setTemplates(data.profiles);})
      .catch(()=>{});
    return () => signal.abort();
  }, []);
  const templateProfile = (id:string) => templates.find(t=>t.profileId===id);
  function templateSection(row:Statement) {
    return templateProfile(row.profileId)?.sections.find(t=>t.sectionId===row.sectionId);
  }
  function displayedFields(row: Statement) {
    const values = row.fields ?? {};
    const schema = templateSection(row)?.fields ?? [];
    const render = (keys: string[]) => <dl>{keys.filter(key=>values[key]?.trim()).map(key=>{
      const value = values[key];
      const shown = key !== 'businessBasis' ? value : value === 'documented' ? '提供された業務資料あり' : value === 'implementation' ? '現行実装の観測（正式な業務要件ではない）' : value;
      return <div key={key}><dt>{schema.find(f=>f.key===key)?.label ?? key}</dt><dd style={{whiteSpace:'pre-wrap'}}>{shown}</dd></div>;
    })}</dl>;
    if (row.profileId === 'use_case') return <>
      <section><h4>業務仕様書</h4>{render(['businessBasis','actors','workflow','rules','exceptions'])}</section>
      <section><h4>システム詳細設計書</h4>{render(['entry','processing','data','transaction','failure','regression'])}</section>
    </>;
    const pairs = schema.length ? schema.map(f=>f.key) : Object.keys(values);
    return pairs.some(key=>values[key]?.trim()) ? render(pairs) : null;
  }
  const [workflow, setWorkflow] = useState<Workflow | null>(null);
  const [historical, setHistorical] = useState<Workflow | null>(null);
  const [historyRev, setHistoryRev] = useState('');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const [error, setError] = useState('');
  const [pollError, setPollError] = useState('');
  const [rows, setRows] = useState<Statement[]>([]);
  const [draftBase, setDraftBase] = useState<number | null>(null);
  const [reviewBase, setReviewBase] = useState<number | null>(null);
  const [decisions, setDecisions] = useState<Record<string, Decision | undefined>>({});
  const [reviewer, setReviewer] = useState('');
  const [citeSide, setCiteSide] = useState<Side>('implementation');
  const [ack, setAck] = useState(false);
  const [overwrite, setOverwrite] = useState(false);
  const retryKeys = useRef(new Map<string, string>());
  const inFlight = useRef(false);
  const loadVersion = useRef(0);
  const currentRun = useRef(runId);
  currentRun.current = runId;

  async function requestFlow(signal?: AbortSignal) {
    const version = ++loadVersion.current;
    try {
      const res = await fetch(root + '/workflow', { headers: { 'X-Genzu-Local': '1' }, signal });
      if (!res.ok) throw await responseError(res);
      const next = await res.json() as Workflow;
      if (signal?.aborted || currentRun.current !== runId) return;
      setWorkflow(previous => previous?.runId === next.runId && previous.revision > next.revision ? previous : next);
      if (version === loadVersion.current) setPollError('');
      return next;
    } catch (e) {
      if (!signal?.aborted && currentRun.current === runId && version === loadVersion.current) {
        setPollError(e instanceof Error ? e.message : 'Run を読み込めません。');
      }
    }
  }

  useEffect(() => {
    const controller = new AbortController();
    let timer: number;
    async function poll() {
      if (!inFlight.current) await requestFlow(controller.signal);
      if (!controller.signal.aborted) timer = window.setTimeout(poll, 2500);
    }
    retryKeys.current = new Map();
    setWorkflow(null); setHistorical(null); setHistoryRev(''); setRows([]); setDraftBase(null); setReviewBase(null); setDecisions({});
    setNotice(''); setError(''); setPollError(''); setReviewer(''); setAck(false); setOverwrite(false);
    void poll();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [runId]);

  async function perform(fn: () => Promise<void>) {
    if (inFlight.current) return;
    inFlight.current = true;
    setBusy(true); setError(''); setNotice('');
    try { await fn(); }
    catch (e) {
      if (currentRun.current === runId) setError(e instanceof Error ? e.message : '操作に失敗しました。');
    } finally {
      inFlight.current = false;
      if (currentRun.current === runId) setBusy(false);
    }
  }

  async function mutate(path: string, payload: object) {
    const signature = JSON.stringify([path, payload]);
    const key = retryKeys.current.get(signature) ?? crypto.randomUUID();
    if (retryKeys.current.size >= 16 && !retryKeys.current.has(signature)) {
      const oldest = retryKeys.current.keys().next().value;
      if (oldest !== undefined) retryKeys.current.delete(oldest);
    }
    retryKeys.current.set(signature, key);
    const res = await fetch(root + path, {
      method: 'POST',
      headers: { 'X-Genzu-Local': '1', 'Content-Type': 'application/json' },
      body: JSON.stringify({ ...payload, idempotencyKey: key }),
    });
    if (!res.ok) {
      const problem = await responseError(res);
      if (problem.status === 409) await requestFlow();
      throw problem;
    }
    retryKeys.current.delete(signature);
    const next = await res.json().catch(() => null) as Workflow | null;
    if (next?.runId === runId && currentRun.current === runId) {
      setWorkflow(previous => previous?.runId === next.runId && previous.revision > next.revision ? previous : next);
      setPollError('');
      return next;
    }
    return requestFlow();
  }

  function openAuthor(revision: number, copy: Statement[] = []) {
    setDraftBase(revision);
    setRows(copy.length ? copy.map(row => ({ ...row, sourceRefs: [...row.sourceRefs] })) : [newStatement()]);
    setNotice(''); setError('');
  }

  function changeRow(id: string, patch: Partial<Statement>) {
    setRows(previous => previous.map(row => row.id === id ? { ...row, ...patch } : row));
  }
  function cite(row: Statement, side: Side) {
    if (!evidence || row.sourceRefs.length >= 12) return;
    const ref: SourceRef = { side, sourceId: evidence.file.sourceId, evidenceId: evidence.evidenceId, startLine: evidence.startLine, endLine: evidence.endLine };
    if (!row.sourceRefs.some(x => sameRef(x, ref))) changeRow(row.id, { sourceRefs: [...row.sourceRefs, ref] });
  }
  function saveDraft(event: FormEvent) {
    event.preventDefault();
    if (draftBase === null || draftBase !== workflow?.revision || !canAuthor(workflow) || generationActive) return;
    const issue = validateDraft(rows,workflow.draft?.origin === 'generated');
    if (issue) { setError(issue); return; }
    const statements = rows.map(row => ({
      ...row, text: row.text.trim(), sectionId: row.sectionId.trim(), reason: row.reason?.trim() || undefined,
      fields: row.fields && Object.fromEntries(Object.entries(row.fields).filter(([,v])=>v.trim()).map(([k,v])=>[k,v.trim()])),
    }));
    void perform(async () => {
      const updated = await mutate('/draft', { expectedRevision: draftBase, statements });
      if (updated?.state !== 'review_ready') return;
      setDraftBase(null); setRows([]);
      setNotice('草案を保存しました。記述ごとに照合できます。');
    });
  }

  function setDecision(id: string, change: Partial<Decision> | null) {
    setAck(false);
    setDecisions(previous => ({
      ...previous, [id]: change === null ? undefined : ({
        statementId: id, decision: previous[id]?.decision ?? 'deferred',
        ...previous[id], ...change,
      }),
    }));
  }

  function saveReview(event: FormEvent) {
    event.preventDefault();
    if (!workflow?.draft || workflow.state !== 'review_ready' || reviewBase !== workflow.revision) return;
    if (!reviewer.trim() || bytes(reviewer.trim()) > 200 || !ack) { setError('確認者名（200 バイト以内）と確認チェックが必要です。'); return; }
    const ordered: Decision[] = [];
    for (const [i, row] of workflow.draft.statements.entries()) {
      const item = decisions[row.id];
      const label = `記述 ${i + 1}`;
      if (!item) { setError(`${label}の処置を選択してください。`); return; }
      const reason = item.reason?.trim() || undefined;
      const nextOwner = item.nextOwner?.trim() || undefined;
      const nextAction = item.nextAction?.trim() || undefined;
      if (bytes(reason) > 1500 || bytes(nextOwner) > 200 || bytes(nextAction) > 1500) { setError(`${label}の処置内容が長すぎます。`); return; }
      if ((item.decision === 'confirmed' && row.status !== 'observed') ||
          (item.decision === 'rejected' && !reason) ||
          (item.decision === 'deferred' && (!reason || !nextOwner || !nextAction))) {
        setError(`${label}の処置と必須項目を確認してください。`); return;
      }
      ordered.push({
        statementId: item.statementId, decision: item.decision,
        ...(item.decision !== 'confirmed' && { reason }),
        ...(item.decision === 'deferred' && { nextOwner, nextAction }),
      });
    }
    void perform(async () => {
      const updated = await mutate('/review', { expectedRevision: reviewBase, reviewer: reviewer.trim(), decisions: ordered });
      if (updated?.state !== 'reviewed') return;
      setReviewBase(null); setDecisions({}); setAck(false);
      setNotice(ordered.some(x => x.decision === 'rejected') ? '照合を保存しました。差し戻しがあるため交付版は出力できません。' : '照合を保存しました。交付版を出力できます。');
    });
  }

  function transition(path: '/reopen' | '/cancel') {
    if (!workflow || !overwrite) return;
    const was = workflow;
    void perform(async () => {
      const updated = await mutate(path, { expectedRevision: was.revision });
      if (!updated) return;
      setOverwrite(false);
      if (path === '/reopen' && updated.state === 'scope_frozen') {
        setReviewBase(null); setDecisions({}); setAck(false);
        openAuthor(updated.revision, updated.draft?.statements ?? was.draft?.statements);
        setNotice('改訂を開始しました。以前の判断は履歴に残り、新しい草案を照合し直します。');
      } else if (path === '/cancel' && updated.state === 'cancelled') {
        setReviewBase(null); setDraftBase(null); setDecisions({}); setRows([]);
        setNotice('Run を中断しました。');
      }
    });
  }

  function loadHistory(event: FormEvent) {
    event.preventDefault();
    if (!workflow || !historyRev.trim()) return;
    const revision = Number(historyRev);
    if (!Number.isInteger(revision) || revision < 1 || revision >= workflow.revision) {
      setError('表示する過去の改訂番号を確認してください。'); return;
    }
    setHistorical(null);
    void perform(async () => {
      const res = await fetch(`${root}/workflow?revision=${revision}`, { headers: { 'X-Genzu-Local': '1' } });
      if (!res.ok) throw await responseError(res);
      const next = await res.json() as Workflow;
      if (next.revision !== revision || next.runId !== runId || next.snapshotId !== workflow.snapshotId) {
        throw Error('指定した過去の改訂を取得できませんでした。');
      }
      if (currentRun.current === runId) setHistorical(next);
    });
  }

  function download(kind: 'draft' | 'handoff', record = workflow) {
    if (!record?.draft || record.state === 'scope_frozen' || (kind === 'handoff' && !deliverable(record))) return;
    const revision = record.revision;
    if (graphRevision.trim() && (!/^[1-9]\d{0,3}$/.test(graphRevision.trim()) || Number(graphRevision)>1000)) {setError('Graph 版番号を確認してください。');return;}
    const graph = graphRevision.trim() ? `&graphRevision=${encodeURIComponent(graphRevision.trim())}` : '';
    void perform(async () => {
      const res = await fetch(`${root}/export?kind=${kind}&revision=${revision}${graph}`, { headers: { 'X-Genzu-Local': '1' } });
      if (!res.ok) throw await responseError(res);
      const blob = await res.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url; a.download = `genzu-${kind}-${short(runId)}-r${revision}.zip`;
      document.body.append(a); a.click(); a.remove();
      window.setTimeout(() => URL.revokeObjectURL(url), 1500);
      setNotice(kind === 'draft' ? '草案 ZIP をダウンロードしました。' : '交付 ZIP をダウンロードしました。');
    });
  }

  function refs(row: Statement, edit = false) {
    if (!row.sourceRefs.length) return <p className="rr-small">原文の根拠なし</p>;
    return <ul className="rr-refs">
      {row.sourceRefs.map(ref => <li key={`${ref.side}:${ref.evidenceId}`}>
        <span className="rr-pill">{sideLabels[ref.side]}</span>
        {onEvidence ? <button className="secondary rr-link" type="button" onClick={() => onEvidence(ref.sourceId, ref.startLine, ref.endLine)}>
          {ref.startLine}–{ref.endLine} 行 · <code title={ref.evidenceId}>{short(ref.evidenceId)}</code> を表示
        </button> : <code title={ref.evidenceId}>{short(ref.evidenceId)} · {ref.startLine}–{ref.endLine} 行</code>}
        {edit && <button className="secondary" type="button" onClick={() => changeRow(row.id, { sourceRefs: row.sourceRefs.filter(x => !sameRef(x, ref)) })}>根拠を外す</button>}
      </li>)}
    </ul>;
  }

  const statements = workflow?.draft?.statements ?? [];
  const generationActive = Boolean(generationStarting || (generationPhase && generationPhase !== 'assembled'));
  const wholeBook = Boolean(workflow?.draft && (workflow.draft.origin === 'generated' || generationPhase === 'assembled'));
  const overview = wholeBook ? statements.find(row => row.profileId === 'book_overview' && row.sectionId === 'main') : undefined;
  const overviewFields = [['purpose','何のための業務か'],['actors','誰が何をするか'],['workflow','業務の流れ'],['rules','主な判断・条件'],['exceptions','例外・確認が必要な点']];
  const outline = wholeBook ? [...new Set(statements.map(row=>row.profileId))].map(id=>({id, index: statements.findIndex(row=>row.profileId===id)})) : [];
  const chapterStart = new Set(outline.map(chapter=>chapter.index));
  const staleDraft = draftBase !== null && (draftBase !== workflow?.revision || !canAuthor(workflow) || generationActive);
  const staleReview = reviewBase !== null && (reviewBase !== workflow?.revision || workflow.state !== 'review_ready');
  const hasReturned = workflow?.review?.decisions.some(x => x.decision === 'rejected') ?? false;
  const canDeliver = deliverable(workflow);
  const dual = wholeBook && statements.some(row => row.profileId === 'use_case');
  const allowReopen = workflow?.state === 'review_ready' || workflow?.state === 'reviewed' || workflow?.state === 'cancelled';
  const allowCancel = !generationActive && (workflow?.state === 'scope_frozen' || workflow?.state === 'investigating');
  const completeCount = statements.filter(row => decisions[row.id]?.decision).length;
  const problem = error || pollError;

  return <section className="panel rr-panel" id="review" aria-labelledby="review-heading">
    <div className="rr-head">
      <div><div className="tag">04 / DOCUMENT REVIEW</div><h2 id="review-heading">設計書の草案・照合・交付</h2><p>固定された原文を見ながら記述を整え、人の判断を残して引き継ぎます。</p></div>
      {workflow && <div className="rr-meta"><span className="rr-pill">{workflowLabels[workflow.state]}</span><details><summary>改訂 {workflow.revision}</summary><p>固定版 <code>{short(workflow.snapshotId)}</code></p></details></div>}
    </div>
    {(problem || notice) && <div className={`status${problem ? ' error' : ''}`} role={problem ? 'alert' : 'status'}>{problem || notice}</div>}
    {!workflow && <p className="muted">{pollError ? 'Run を取得できません。自動で再試行します。' : 'Run の状態を取得しています…'}</p>}
    {workflow && <div className="rr-body">
      {generationActive && !workflow.draft && <p className="rr-band">集約済みの草案ができると、ここに全章を表示します。<a href="#book">一式作成の状況を確認</a></p>}
      {!generationActive && canAuthor(workflow) && draftBase === null && <div className="rr-actions">
        <button type="button" disabled={busy} onClick={() => openAuthor(workflow.revision, workflow.draft?.origin==='generated' ? workflow.draft.statements : undefined)}>{workflow.draft?.origin==='generated' ? '一式の草案の改訂を再開' : '手入力で草案を作成'}</button>
        <p>ローカル Agent に渡した場合、提出されると自動で表示します。</p>
      </div>}
      {!generationActive && workflow.state === 'investigating' && <p className="rr-band">{canAuthor(workflow) ? 'Agent の調査期限が切れました。手動で草案を作成するか、Agent で調査を取得し直せます。' : 'ローカル Agent が調査しています。草案の提出を待つか、下から中断できます。'}</p>}
      {workflow.state === 'cancelled' && <p className="rr-band">この Run は中断済みです。続ける場合は改訂を開始してください。</p>}

      {draftBase !== null && <form className="rr-editor" onSubmit={saveDraft}>
        {staleDraft && <p className="rr-band rr-warning" role="status">別の操作で Run が更新されました。入力はこの画面に保持していますが、この改訂には保存できません。</p>}
        <div className="rr-evidence">
          <p>{evidence ? <>引用候補：<code title={evidence.evidenceId}>{short(evidence.evidenceId)}</code> · {evidence.startLine}–{evidence.endLine} 行</> : <>根拠を添えるには、先に原文検索で行を開いてください。</>}</p>
          <label>引用の区分<select value={citeSide} onChange={e => setCiteSide(e.target.value as Side)} disabled={busy}><option value="implementation">実装</option><option value="business">業務資料</option></select></label>
        </div>
        {rows.map((row, i) => <fieldset key={row.id} disabled={busy} className="rr-card">
          <legend>記述 {i + 1}</legend>
          <div className="rr-fields">
            <label>文書種別<select value={row.profileId} onChange={e => {
                const profileId=e.target.value; const profile=templateProfile(profileId);
                changeRow(row.id,{profileId,sectionId:profile?.sections[0]?.sectionId ?? 'main',fields:profile?{}:undefined});
              }}>
              {!profiles.some(([key]) => key === row.profileId) && <option value={row.profileId}>{row.profileId}</option>}
              {profiles.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
            </select></label>
            {templateProfile(row.profileId) ? <label>セクション<select value={row.sectionId} onChange={e=>changeRow(row.id,{sectionId:e.target.value,fields:{}})}>
              {!templateSection(row) && <option value={row.sectionId}>{row.sectionId}（汎用）</option>}
              {templateProfile(row.profileId)!.sections.map(x=><option key={x.sectionId} value={x.sectionId}>{x.sheet}</option>)}
            </select></label> : <label>セクション<input value={row.sectionId} maxLength={160} required onChange={e => changeRow(row.id, { sectionId: e.target.value })}/></label>}
            <label>記述の状態<select value={row.status} onChange={e => changeRow(row.id, { status: e.target.value as Finding })}>
              {Object.entries(statusLabels).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
            </select></label>
          </div>
          {templateSection(row) && <fieldset><legend>設計書の項目（※は確認時に必須）</legend>
            {templateSection(row)!.fields.map(f=><label key={f.key}>{f.label}{f.required ? ' ※' : ''}<input value={row.fields?.[f.key] ?? ''} maxLength={650}
              onChange={e=>changeRow(row.id,{fields:{...row.fields,[f.key]:e.target.value}})}/></label>)}
          </fieldset>}
          <label>記述本文<textarea value={row.text} onChange={e => changeRow(row.id, { text: e.target.value })} rows={4} required maxLength={4000}/></label>
          <label>判定の理由{row.status === 'observed' ? '（任意）' : ''}<textarea value={row.reason ?? ''} onChange={e => changeRow(row.id, { reason: e.target.value })} required={row.status !== 'observed'} rows={2} maxLength={1000}/></label>
          {refs(row, true)}
          <div className="rr-actions">
            <button type="button" className="secondary" disabled={!evidence || row.sourceRefs.length >= 12 || row.sourceRefs.some(x => x.evidenceId === evidence.evidenceId)} onClick={() => cite(row, citeSide)}>表示中の原文を根拠に追加</button>
            <button type="button" className="secondary" onClick={() => setRows(previous => previous.filter(x => x.id !== row.id))}>記述を外す</button>
          </div>
        </fieldset>)}
        <div className="rr-actions">
          <button type="button" className="secondary" disabled={busy || staleDraft || rows.length >= (workflow.draft?.origin === 'generated' ? 750 : 250)} onClick={() => setRows(old => [...old, newStatement()])}>記述を追加</button>
          <button type="submit" disabled={busy || staleDraft || !rows.length}>草案を保存</button>
          <button type="button" className="secondary" disabled={busy} onClick={() => {
            if (rows.some(row => row.text.trim() || row.reason?.trim() || row.sourceRefs.length) &&
                !window.confirm('編集中の草案を破棄しますか？')) return;
            setDraftBase(null); setRows([]);
          }}>草案入力を閉じる</button>
        </div>
      </form>}

      {statements.length > 0 && <div className="rr-current">
        <div className="rr-title-line"><h3>{wholeBook ? '設計書一式の草案' : '保存済みの草案'}</h3><span className="rr-pill">{wholeBook ? '固定版から統合' : workflow.draft?.origin === 'agent' ? 'ローカル Agent 提出' : '人の入力'}</span></div>
        {wholeBook && <div className="rr-book-intro">
          <p>{dual ? "業務仕様書とシステム詳細設計書を、同じユースケース ID で照合します。根拠は各記述から開けます。" : "まず業務の全体像を読み、必要な章と判断を確認します。根拠は各記述から開けます。"}</p>
          {overview && <section aria-labelledby="rr-overview-title">
            <h4 id="rr-overview-title">業務の全体像</h4>
            <p className="rr-statement">{overview.text}</p>
            <dl>{overviewFields.map(([id,label]) => overview.fields?.[id] && <div key={id}><dt>{label}</dt><dd>{overview.fields[id]}</dd></div>)}</dl>
          </section>}
          <nav aria-label="設計書一式の目次"><strong>章の目次</strong><ul>{outline.map(chapter=><li key={chapter.id}><a href={`#rr-chapter-${chapter.index}`}>{profileName(chapter.id)}</a></li>)}</ul></nav>
        </div>}
        {workflow.state === 'review_ready' && reviewBase === null && <button type="button" disabled={busy} onClick={() => {
          setReviewBase(workflow.revision); setDecisions({}); setAck(false);
        }}>照合を開始</button>}
        {staleReview && <p className="rr-band rr-warning" role="status">別の操作で草案が更新されました。現在の照合は保存できません。再開する場合は最初から照合してください。</p>}
        <form className="rr-editor" onSubmit={saveReview}>
          {statements.map((row, i) => {
            const existing = workflow.review?.decisions.find(x => x.statementId === row.id);
            const local = decisions[row.id];
            return <article className="rr-card" key={row.id} id={wholeBook && chapterStart.has(i) ? `rr-chapter-${i}` : undefined}>
              <div className="rr-title-line"><strong>{wholeBook ? (templateSection(row)?.sheet ?? profileName(row.profileId)) : `記述 ${i + 1} · ${profileName(row.profileId)} / ${row.sectionId}`}</strong><span className={`rr-pill rr-${row.status}`}>{statusLabels[row.status]}</span></div>
              {row.id === overview?.id ? <p><a href="#rr-overview-title">上段の全体像を読み直す</a></p> : <>
                <p className="rr-statement">{row.profileId === 'use_case' ? `${row.fields?.useCaseId ?? ''} · ${row.fields?.title ?? row.text}` : row.text}</p>
                {displayedFields(row)}
              </>}
              {row.reason && <p>{wholeBook ? '判断・未確認の理由：' : '判定理由：'}{row.reason}</p>}
              {wholeBook ? <details className="rr-book-evidence"><summary>根拠と原文位置（{row.sourceRefs.length} 件）</summary>{refs(row)}</details> : refs(row)}
              {existing && <DecisionsView decisions={[existing]}/>}
              {reviewBase !== null && <fieldset disabled={busy || staleReview} className="rr-disposition">
                <legend>記述 {i + 1} の人による処置</legend>
                <label>処置<select aria-label="処置" value={local?.decision ?? ''} required onChange={e => setDecision(row.id, e.target.value ? { decision: e.target.value as Disposition } : null)}>
                  <option value="">処置を選択</option>
                  <option value="confirmed" disabled={row.status !== 'observed'}>確認済み</option>
                  <option value="deferred">留保付きで引継ぎ</option>
                  <option value="rejected">差し戻し</option>
                </select></label>
                {local && local.decision !== 'confirmed' && <label>処置の理由<textarea required rows={2} maxLength={1000} value={local.reason ?? ''} onChange={e => setDecision(row.id, { reason: e.target.value })}/></label>}
                {local?.decision === 'deferred' && <div className="rr-fields">
                  <label>次担当<input required maxLength={120} value={local.nextOwner ?? ''} onChange={e => setDecision(row.id, { nextOwner: e.target.value })}/></label>
                  <label>次の確認<input required maxLength={400} value={local.nextAction ?? ''} onChange={e => setDecision(row.id, { nextAction: e.target.value })}/></label>
                </div>}
              </fieldset>}
            </article>;
          })}
          {reviewBase !== null && <>
            <div className="rr-attest">
              <p>処置 {completeCount} / {statements.length} 件</p>
              <label>確認者名<input required maxLength={120} disabled={busy || staleReview} value={reviewer} onChange={e => { setReviewer(e.target.value); setAck(false); }}/></label>
              <label className="rr-check"><input type="checkbox" required checked={ack} disabled={busy || staleReview} onChange={e => setAck(e.target.checked)}/>原文と留保の内容を照合しました。</label>
            </div>
            <div className="rr-actions">
              <button type="submit" disabled={busy || staleReview || completeCount !== statements.length || !ack}>照合結果を保存</button>
              <button type="button" className="secondary" disabled={busy} onClick={() => {
                if (completeCount && !window.confirm('保存していない照合入力を破棄しますか？')) return;
                setReviewBase(null); setDecisions({}); setAck(false);
              }}>照合入力を閉じる</button>
            </div>
          </>}
        </form>
        {workflow.review && <p className="muted">保存済みの確認者：{workflow.review.reviewer}</p>}
        {workflow.state !== 'scope_frozen' && <div className="rr-delivery">
          <div><strong>オフライン引継ぎ</strong><p>{canDeliver ? (dual ? '両冊を編集可能な Excel・Markdown として同じ ZIP にまとめます。' : '確認済みの記述と留保を、編集可能な Excel と台帳にまとめます。') : hasReturned ? '差し戻しがあるため、交付版は出力できません。改訂してください。' : dual && workflow.state === 'reviewed' ? '正式交付には両冊の概要と、対応するユースケース 1 件以上の確認が必要です。' : '照合済みになるまでは草案版のみ出力できます。'}</p></div>
          <div className="rr-actions">
            <details className="rr-book-evidence"><summary>根拠の付録オプション</summary><label>ZIP に追加する Graph 版（任意）<input inputMode="numeric" value={graphRevision} size={6} onChange={e=>setGraphRevision(e.target.value)} placeholder="なし"/></label></details>
            <button type="button" className="secondary" onClick={() => download('draft')} disabled={busy}>草案 ZIP</button>
            <button type="button" onClick={() => download('handoff')} disabled={busy || !canDeliver}>交付 ZIP</button>
          </div>
        </div>}
      </div>}

      {workflow.revision > 1 && <details className="rr-admin rr-history">
        <summary>過去の改訂を開く</summary>
        <form className="rr-actions" onSubmit={loadHistory}>
          <label>過去の改訂番号<input type="number" min="1" max={workflow.revision - 1} required value={historyRev} onChange={e => setHistoryRev(e.target.value)} disabled={busy}/></label>
          <button type="submit" className="secondary" disabled={busy}>履歴を表示</button>
        </form>
        {historical && <div className="rr-current rr-history-record" aria-label="保存済み改訂">
          <div className="rr-title-line"><h3>改訂 {historical.revision} の記録</h3><span className="rr-pill">{workflowLabels[historical.state]}</span></div>
          <p>履歴は変更できません。現在の作業とは別に参照できます。</p>
          {historical.review && <p>確認者：{historical.review.reviewer}</p>}
          {historical.draft?.statements.map((row, i) => {
            const outcome = historical.review?.decisions.find(x => x.statementId === row.id);
            return <article className="rr-card" key={row.id}>
              <div className="rr-title-line"><strong>記述 {i + 1} · {profileName(row.profileId)} / {row.sectionId}</strong><span className={`rr-pill rr-${row.status}`}>{statusLabels[row.status]}</span></div>
              <p className="rr-statement">{row.text}</p>
              {displayedFields(row)}
              {row.reason && <p>判定理由：{row.reason}</p>}
              {refs(row)}
              {outcome && <DecisionsView decisions={[outcome]}/>}
            </article>;
          })}
          {historical.draft ? <div className="rr-actions">
            <button type="button" className="secondary" onClick={() => download('draft', historical)} disabled={busy}>履歴の草案 ZIP</button>
            <button type="button" onClick={() => download('handoff', historical)} disabled={busy || !deliverable(historical)}>履歴の交付 ZIP</button>
          </div> : <p>この改訂には草案がありません。</p>}
        </div>}
      </details>}

      {(allowReopen || allowCancel) && <details className="rr-admin">
        <summary>{allowReopen ? '改訂操作' : '中断操作'}</summary>
        <div className="rr-actions">
          <label className="rr-check"><input type="checkbox" checked={overwrite} disabled={busy} onChange={e => setOverwrite(e.target.checked)}/>{allowReopen ? '現在の照合結果は履歴として残し、新しい草案を作る' : 'この Run の現在の調査を中断する'}</label>
          {allowReopen ? <button type="button" className="secondary" disabled={busy || !overwrite} onClick={() => transition('/reopen')}>改訂を開始</button>
            : <button type="button" className="secondary" disabled={busy || !overwrite} onClick={() => transition('/cancel')}>Run を中断</button>}
        </div>
      </details>}
    </div>}
  </section>;
}
