import Evaluation from './Evaluation';
import ReviewPriorities from './ReviewPriorities';
import Investigation from './Investigation';
import {Discovery} from './Discovery';
import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import './run-review.css';
import {LocalAgentRepair} from './LocalAgent';
import {RestorationStatus,useCoverage} from './RestorationOverview';
import type {GenerationPhase} from './ProjectBook';

type Evidence = { evidenceId: string; file: { sourceId: string }; startLine: number; endLine: number };
type Side = 'business' | 'implementation';
type SourceRef = { sourceId: string; startLine: number; endLine: number; evidenceId: string; side: Side };
type Finding = 'observed' | 'candidate' | 'unresolved' | 'conflict';
export type Statement = { id: string; profileId: string; sectionId: string; text: string; status: Finding; reason?: string; sourceRefs: SourceRef[]; claimEvidence?: Record<string,string[]>; fields?: Record<string,string> };
type TemplateField = { key:string; label:string; required:boolean };
type TemplateSection = {sectionId:string; sheet:string; fields:TemplateField[]};
type TemplateProfile = {profileId:string; label:string; sections:TemplateSection[]};
type Disposition = 'confirmed' | 'deferred' | 'rejected';
type DeliveryReceipt={deliveryId:string;revision:number;mode:'formal'|'limited';issuedAt:number;sha256:string;bytes:number;useCaseIds?:string[]};
export type Decision = { statementId: string; decision: Disposition; reason?: string; nextOwner?: string; nextAction?: string };
type Workflow = {
  runId: string;
  snapshotId: string;
  revision: number;
  state: 'scope_frozen' | 'investigating' | 'review_ready' | 'reviewed' | 'cancelled';
  leaseUntil?: number | null;
  draft?: { draftId?:string; origin: 'human' | 'agent' | 'generated'; statements: Statement[] } | null;
  review?: { reviewer: string; decisions: Decision[] } | null;
};
type Props = {
  runId: string;
  generationPhase?: GenerationPhase;
  generationStarting?: boolean;
  studioRun?: boolean;
  deliveryOnly?: boolean;
  focusStatement?: string;
  onFocusStatement?: (id:string)=>void;
  onProgress?:(progress:{runId:string;draft:boolean;formal:boolean;limited:boolean})=>void;
  onOpenGraph?:()=>void;
  onOpenEvidenceWorkspace?:()=>void;
  sources?: {sourceId:string;sourceSetId:string;relativePath:string}[];
  evidence?: Evidence | null;
  onEvidence?: (sourceId: string, startLine: number, endLine: number) => void;
};

const roleLabel=(value?:string)=>({
  business_document:'業務資料（作成開始時に指定）', reference_document:'参考資料（業務資料の指定なし）',
  implementation:'実装資料', supporting:'補助資料', unknown:'資料種別未確認',
} as Record<string,string>)[value??'']??'資料区分の確認前';
const recoveryKeys=['writeOutcome','reconcileBy','reconcileAt','retryPolicy','retryWhen'];
const recoveryOptions: Record<string,Record<string,string>>={
  writeOutcome:{read_only:'参照専用',verified:'更新結果の判定方法を確認済み',unknown:'未確認'},
  retryPolicy:{prohibited:'再実行禁止',verified:'条件付きで再実行可',unknown:'未確認'},
};
const claimKeys = new Set([...recoveryKeys,'workflow','entry','processing','rules','exceptions','data','transaction','failure','preconditions','postconditions','readSet','writeSet','normalCondition','normalExpected','errorCondition','errorExpected','boundaryCondition','boundaryExpected']);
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

function validateDraft(rows: Statement[], generated: boolean, refLimit: (row: Statement) => number): string | undefined {
  const rowLimit = generated ? 10000 : 250, quoteLimit = generated ? 30000 : 500;
  if (!rows.length || rows.length > rowLimit) return `記述は 1〜${rowLimit} 件にしてください。`;
  if (rows.reduce((n, row) => n + row.sourceRefs.length, 0) > quoteLimit) return `草案全体の根拠は ${quoteLimit} 件までです。`;
  for (const [i, row] of rows.entries()) {
    const field = `記述 ${i + 1}`;
    if (row.sourceRefs.length > refLimit(row)) return `${field}の根拠は ${refLimit(row)} 箇所までです。文書種別を確認するか、不要な引用を外してください。`;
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

export default function RunReview({ onProgress, runId, sources, evidence, onEvidence, generationPhase, generationStarting, studioRun=false, deliveryOnly=false, focusStatement='', onFocusStatement, onOpenGraph, onOpenEvidenceWorkspace }: Props) {
  const root = `/api/v1/projects/workspace/runs/${encodeURIComponent(runId)}`;
  const [templates, setTemplates] = useState<TemplateProfile[]>([]);
  const [limits, setLimits] = useState<{default: number; use_case?: number}>({default: 12});
  const refLimit = (row: Statement) => row.profileId === 'use_case' ? limits.use_case ?? limits.default : limits.default;
  const [graphRevision, setGraphRevision] = useState('');
  useEffect(() => {
    const signal = new AbortController();
    fetch('/api/v1/templates', {headers:{'X-Genzu-Local':'1'},signal:signal.signal})
      .then(r=>r.ok ? r.json() : null).then(data=>{
        if (!data?.profiles || signal.signal.aborted) return;
        setTemplates(data.profiles);
        if (data.sourceRefLimits) setLimits(data.sourceRefLimits);
      })
      .catch(()=>{});
    return () => signal.abort();
  }, []);
  const templateProfile = (id:string) => templates.find(t=>t.profileId===id);
  function templateSection(row:Statement) {
    return templateProfile(row.profileId)?.sections.find(t=>t.sectionId===row.sectionId);
  }
  function displayedFields(row: Statement, side?: 'business' | 'technical', historical=false) {
    const values = row.fields ?? {};
    const schema = templateSection(row)?.fields ?? [];
    const audit=historical?undefined:audits.get(row.id);
    // A prior revision's decision is not evidence for the current recovery procedure.
    const pauseRetry=!audit || row.status!=='observed' || audit.claimIssue ||
      audit.qualityFindings?.some(issue=>issue.blocking) ||
      !['read_only','verified'].includes(values.writeOutcome);
    const render = (keys: string[]) => <dl>{keys.filter(key=>values[key]?.trim()).map(key=>{
      const value = values[key];
      const label=schema.find(f=>f.key===key)?.label ?? key;
      const mapped=row.sourceRefs.filter(ref=>row.claimEvidence?.[key]?.includes(ref.evidenceId));
      const designated=row.sourceRefs.some(r=>row.claimEvidence?.rules?.includes(r.evidenceId)&&audit?.sourceRoles?.[r.evidenceId]==='business_document');
      const shown = key !== 'businessBasis' ? (recoveryOptions[key]?.[value]??value) : value === 'documented' ?
        (designated && !audit?.claimIssue && row.status==='observed'?'作成開始時に指定した業務資料と実装を引用':'業務資料の申告あり（指定・引用は未確認）') :
        value === 'implementation' ? '現行実装の観測（正式な業務要件ではない）' : value;
      return <div key={key}><dt>{label}</dt><dd style={{whiteSpace:'pre-wrap'}}><span>{shown}</span>
        {row.profileId==='use_case' && claimKeys.has(key) && <div className="rr-claim-links">
          {!mapped.length && <small>項目別の根拠なし</small>}
          {mapped.map((ref,i)=><button type="button" key={ref.evidenceId}
            aria-label={label+'の根拠 '+(i+1)+'：'+ref.startLine+'–'+ref.endLine+' 行'} title={ref.evidenceId}
            disabled={!onEvidence} className="secondary rr-link" onClick={()=>onEvidence?.(ref.sourceId,ref.startLine,ref.endLine)}>
            {roleLabel(audit?.sourceRoles?.[ref.evidenceId])} · {ref.startLine}–{ref.endLine} 行 · {short(ref.evidenceId)}
          </button>)}
        </div>}
      </dd></div>;
    })}</dl>;
    if (row.profileId === 'use_case') return <>
      {side!=='technical' && <section><h4>業務仕様書</h4>{render(['businessBasis','actors','preconditions','workflow','rules','ruleIds','exceptions','postconditions'])}</section>}
      {side!=='business' && <section><h4>システム詳細設計書</h4>{render(['entry','processing','data','readSet','writeSet','transaction','failure','regression','normalCondition','normalExpected','errorCondition','errorExpected','boundaryCondition','boundaryExpected','ruleIds'])}</section>}
      {recoveryKeys.some(key=>values[key]?.trim()) && <section><h4>更新結果の照合</h4>
        {pauseRetry ? <p className="rr-claim-issue">再送保留（安全上の注意）：更新結果と根拠を照合できるまでは再送せず、担当者に確認してください。</p> : <>
          {values.writeOutcome!=='read_only' && <p>応答が途絶えたときは再送せず、先に記録を照合してください。登録済みなら再送せず、判断できなければ担当者に確認してください。</p>}
          {render(recoveryKeys)}
        </>}
      </section>}
    </>;
    const pairs = schema.length ? schema.map(f=>f.key) : Object.keys(values);
    return pairs.some(key=>values[key]?.trim()) ? render(pairs) : null;
  }
  const [workflow, setWorkflow] = useState<Workflow | null>(null);
  const [bookSide,setBookSide]=useState<'business'|'technical'>('business');
  const [gapPage,setGapPage]=useState(0);
  const [search,setSearch]=useState('');
  const [reviewFilter,setReviewFilter]=useState<'all'|'attention'|'cases'>('all');
  const [selectedLimited,setSelectedLimited]=useState<string[]>([]);
  const [limitedQuery,setLimitedQuery]=useState('');
  const [receiptList,setReceiptList]=useState<DeliveryReceipt[]>([]);
  const [refreshReceipts,setRefreshReceipts]=useState(0);
  const [receiptError,setReceiptError]=useState(false);
  useEffect(()=>{
    setReceiptList([]);
    if(!deliveryOnly || !studioRun)return;
    const controller=new AbortController();
    setReceiptError(false);
    fetch(root+'/deliveries',{signal:controller.signal,headers:{'X-Genzu-Local':'1'}})
      .then(async r=>{if(!r.ok)throw await responseError(r);return r.json();})
      .then(rows=>{if(!controller.signal.aborted && Array.isArray(rows))setReceiptList(rows);})
      .catch(()=>{if(!controller.signal.aborted)setReceiptError(true);});
    return()=>controller.abort();
  },[root,deliveryOnly,studioRun,refreshReceipts]);
  const [refresh,setRefresh]=useState(0);
  const [qualityOnly,setQualityOnly]=useState(false);
  const [casePage,setCasePage]=useState(0);
  const [caseQuery,setCaseQuery]=useState('');
  const coverage=useCoverage(runId,workflow?.snapshotId,workflow?.revision,refresh);
  const audits=new Map(coverage.value?.rows.map(row=>[row.statementId,row]));
  useEffect(()=>{setSelectedLimited([]);setLimitedQuery('');},[workflow?.revision]);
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
  const repairAction = useRef<HTMLButtonElement>(null);
  const loadVersion = useRef(0);
  const currentRun = useRef(runId);
  currentRun.current = runId;

  const storageKey=(rev:number)=>`genzu.review.v1.${runId}.${workflow?.snapshotId}.${rev}`;
  const [recovery,setRecovery]=useState('');
  // A new revision detaches the current tab's unsaved decisions. After reload,
  // keep the same guard until the reviewer restores and saves or discards them.
  const restoreKey=workflow?.state==='review_ready'&&workflow.draft&&reviewBase===null
    ? storageKey(workflow.revision) : null;
  const awaitingRestore=useMemo(()=>{
    try {return !!restoreKey&&sessionStorage.getItem(restoreKey)!==null;}
    catch {return false;}
  },[restoreKey]);
  const reviewBlock=reviewBase!==null?'入力した判断を保存するか、照合入力を閉じてから改訂してください。':
    awaitingRestore?'一時保存された判断があります。「照合を開始」で復元し、保存するか照合入力を閉じてください。':'';
  function clearReview(){
    if(reviewBase!==null)try{sessionStorage.removeItem(storageKey(reviewBase));}catch{/* no browser storage */}
    setRecovery('');setReviewBase(null);setDecisions({});setAck(false);
  }
  function beginReview(record:Workflow){
    setReviewBase(record.revision);setAck(false);setRecovery('');setOverwrite(false);
    const prior=studioRun?Object.fromEntries(record.review?.decisions.map(d=>[d.statementId,d])??[]):{};
    setDecisions(prior);setReviewer(record.review?.reviewer??'');
    try{
      const saved=JSON.parse(sessionStorage.getItem(storageKey(record.revision))??'null');
      if(saved && saved.draftId===record.draft?.draftId && typeof saved.reviewer==='string' && saved.decisions){
        const allowed=new Set(record.draft?.statements.map(s=>s.id));
        if(Object.entries(saved.decisions as Record<string,Decision>).every(([id,d])=>allowed.has(id)&&d?.statementId===id&&['confirmed','rejected','deferred'].includes(d.decision)
          &&[d.reason,d.nextAction,d.nextOwner].every(v=>v==null||typeof v==='string'))){
          setDecisions(saved.decisions);setReviewer(saved.reviewer);setRecovery('入力を復元しました。内容を再確認してから保存してください。');
        }
      }
    }catch{setRecovery('ブラウザーの一時保存を利用できません。');}
  }
  useEffect(()=>{
    if(reviewBase===null||reviewBase!==workflow?.revision)return;
    try{sessionStorage.setItem(storageKey(reviewBase),JSON.stringify({draftId:workflow.draft?.draftId,reviewer,decisions}));}
    catch{setRecovery('一時保存ができません。移動前に入力した判断を保存してください。');}
    const warn=(e:BeforeUnloadEvent)=>{e.preventDefault();e.returnValue=true;};
    window.addEventListener('beforeunload',warn);
    return ()=>window.removeEventListener('beforeunload',warn);
  },[reviewBase,workflow?.revision,reviewer,decisions,runId]);

  const tag=useRef<string|null>(null);
  async function requestFlow(signal?: AbortSignal) {
    const version = ++loadVersion.current;
    try {
      const res = await fetch(root + '/workflow', { headers: { 'X-Genzu-Local': '1', ...(signal&&tag.current?{'If-None-Match':tag.current}:{}) }, signal });
      if(res.status===304){if(!signal?.aborted&&version===loadVersion.current)setPollError('');return;}
      if (!res.ok) throw await responseError(res);
      const next = await res.json() as Workflow;
      if (signal?.aborted || currentRun.current !== runId) return;
      if(next.runId!==runId)throw Error('Run が一致しません。');
      if(version===loadVersion.current)tag.current=res.headers.get('etag');
      setWorkflow(previous => previous?.runId === next.runId && previous.revision >= next.revision ? previous : next);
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
      if (!inFlight.current && !document.hidden) await requestFlow(controller.signal);
      if (!controller.signal.aborted) timer = window.setTimeout(poll, 2500);
    }
    tag.current=null;retryKeys.current = new Map();
    setWorkflow(null); setHistorical(null); setHistoryRev(''); setRows([]); setDraftBase(null); setReviewBase(null); setDecisions({});
    setNotice(''); setError(''); setPollError(''); setReviewer(''); setAck(false); setOverwrite(false);
    const resume=()=>{if(!document.hidden&&!inFlight.current)void requestFlow(controller.signal);};
    document.addEventListener('visibilitychange',resume);
    void poll();
    return () => { document.removeEventListener('visibilitychange',resume);controller.abort(); window.clearTimeout(timer); };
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
      setWorkflow(previous => previous?.runId === next.runId && previous.revision >= next.revision ? previous : next);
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
    if (!evidence || row.sourceRefs.length >= refLimit(row)) return;
    const ref: SourceRef = { side, sourceId: evidence.file.sourceId, evidenceId: evidence.evidenceId, startLine: evidence.startLine, endLine: evidence.endLine };
    if (!row.sourceRefs.some(x => sameRef(x, ref))) changeRow(row.id, { sourceRefs: [...row.sourceRefs, ref] });
  }
  function saveDraft(event: FormEvent) {
    event.preventDefault();
    if (draftBase === null || draftBase !== workflow?.revision || !canAuthor(workflow) || generationActive) return;
    const issue = validateDraft(rows,workflow.draft?.origin === 'generated',refLimit);
    if (issue) { setError(issue); return; }
    const statements = rows.map(row => ({
      ...row, text: row.text.trim(), sectionId: row.sectionId.trim(), reason: row.reason?.trim() || undefined,
      claimEvidence: row.profileId==='use_case' ? Object.fromEntries(Object.entries(row.claimEvidence??{})
        .map(([key,ids]):[string,string[]]=>[key,ids.filter(id=>row.sourceRefs.some(ref=>ref.evidenceId===id))])
        .filter(([key,ids])=>row.fields?.[key]?.trim()&&ids.length>0)) : undefined,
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
    const prior = new Map(workflow.review?.decisions.map(d=>[d.statementId,d]));
    for (const [i, row] of workflow.draft.statements.entries()) {
      const item = decisions[row.id];
      const label = `記述 ${i + 1}`;
      if (!item) {
        if(studioRun)continue;
        setError(`${label}の処置を選択してください。`);return;
      }
      if(studioRun && JSON.stringify(item)===JSON.stringify(prior.get(row.id)))continue;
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
      if(!ordered.length){setError('保存する照合内容を選択してください。');return;}
      const updated = await mutate(studioRun?'/review-decisions':'/review', { expectedRevision: reviewBase, reviewer: reviewer.trim(), decisions: ordered });
      if (updated?.state !== 'reviewed' && !(studioRun && updated?.state==='review_ready')) return;
      clearReview();
      const returned=new Set(ordered.filter(d=>d.decision!=='confirmed').map(d=>d.statementId));
      if(studioRun && updated.draft?.origin==='generated' && updated.draft.statements.some(row=>
        row.profileId!=='book_coverage'&&returned.has(row.id))){
        setNotice('照合を保存しました。差し戻し・留保を再調査するには、対象件数を確認して同じ Run で続けてください。');
        requestAnimationFrame(()=>repairAction.current?.focus());
      } else {
        setNotice(ordered.some(x => x.decision === 'rejected') ? '照合を保存しました。差し戻しがあるため、交付範囲を再確認してください。' : '照合を保存しました。引継ぎパッケージで交付可否を確認してください。');
      }
    });
  }

  function transition(path: '/reopen' | '/cancel') {
    if (!workflow || !overwrite || (path==='/reopen' && reviewBlock)) return;
    const was = workflow;
    void perform(async () => {
      const updated = await mutate(path, { expectedRevision: was.revision });
      if (!updated) return;
      setOverwrite(false);
      if (path === '/reopen' && updated.state === 'scope_frozen') {
        clearReview();
        openAuthor(updated.revision, updated.draft?.statements ?? was.draft?.statements);
        setNotice('改訂を開始しました。以前の判断は履歴に残り、新しい草案を照合し直します。');
      } else if (path === '/cancel' && updated.state === 'cancelled') {
        setReviewBase(null); setDraftBase(null); setDecisions({}); setRows([]);
        setNotice('Run を中断しました。');
      }
    });
  }

  function reopenForRepair() {
    if (!workflow || busy || reviewBlock || !window.confirm('確認済みの記述は維持し、差戻し・留保箇所だけを同じ Run で再調査しますか？')) return;
    void perform(async () => {
      const updated = await mutate('/reopen', {expectedRevision:workflow.revision});
      if (updated?.state==='scope_frozen') {
        setReviewBase(null);setDecisions({});setAck(false);setDraftBase(null);
        setNotice('固定版を変えずに、差戻し・留保だけを再調査できます。');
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

  function download(kind: 'draft' | 'handoff' | 'limited', record = workflow) {
    if (!record?.draft || record.state === 'scope_frozen') return;
    if(kind==='handoff' && (record===workflow ? !canDeliver : studioRun || !deliverable(record)))return;
    if(kind==='limited' && (record!==workflow || !coverage.value?.limitedAllowed || !selectedLimited.length))return;
    const revision = record.revision;
    if (graphRevision.trim() && (!/^[1-9]\d{0,3}$/.test(graphRevision.trim()) || Number(graphRevision)>1000)) {setError('Graph 版番号を確認してください。');return;}
    const graph = graphRevision.trim() ? `&graphRevision=${encodeURIComponent(graphRevision.trim())}` : '';
    void perform(async () => {
      const res = kind==='limited' ? await fetch(root+'/deliveries/limited',{
        method:'POST',headers:{'X-Genzu-Local':'1','Content-Type':'application/json'},
        body:JSON.stringify({revision,useCaseIds:selectedLimited}),
      }) : await fetch(`${root}/export?kind=${kind}&revision=${revision}${graph}`, { headers: { 'X-Genzu-Local': '1' } });
      if (!res.ok) throw await responseError(res);
      const receiptId=res.headers.get('x-genzu-delivery-id');
      const filename=kind!=='draft'&&receiptId&&/^[a-f0-9]{64}$/.test(receiptId)
        ? issuedName(kind==='limited'?'limited':'formal',revision,receiptId)
        : `genzu-${kind}-${short(runId)}-r${revision}.zip`;
      saveBlob(await res.blob(),filename);
      if(kind!=='draft')setRefreshReceipts(i=>i+1);
      setNotice(kind === 'draft' ? '草案 ZIP をダウンロードしました。' : kind==='limited' ? '限定交付 ZIP をダウンロードしました。' : '正式交付 ZIP をダウンロードしました。');
    });
  }

  function saveBlob(blob:Blob,name:string) {
    const url=URL.createObjectURL(blob);
    const a=document.createElement('a');
    a.href=url;a.download=name;
    document.body.append(a);a.click();a.remove();
    window.setTimeout(()=>URL.revokeObjectURL(url),1500);
  }
  function issuedName(mode:DeliveryReceipt['mode'],revision:number,id:string) {
    return `genzu-${mode}-${short(runId)}-r${revision}-${short(id)}.zip`;
  }
  function downloadReceipt(receipt:DeliveryReceipt) {
    if(!/^[a-f0-9]{64}$/.test(receipt.deliveryId))return;
    void perform(async ()=>{
      const res=await fetch(`${root}/deliveries/${receipt.deliveryId}/download`,{headers:{'X-Genzu-Local':'1'}});
      if(!res.ok)throw await responseError(res);
      if(res.headers.get('x-genzu-delivery-id')!==receipt.deliveryId)throw new Error('発行番号が一致しないため保存を中止しました。');
      saveBlob(await res.blob(),issuedName(receipt.mode,receipt.revision,receipt.deliveryId));
      setNotice('保存済みの交付 ZIP をダウンロードしました。');
    });
  }

  function refs(row: Statement, edit = false) {
    if (!row.sourceRefs.length) return <p className="rr-small">原文の根拠なし</p>;
    return <ul className="rr-refs">
      {row.sourceRefs.map(ref => <li key={`${ref.side}:${ref.evidenceId}`}>
        <span className="rr-pill">{roleLabel(audits.get(row.id)?.sourceRoles?.[ref.evidenceId])}</span>
        <small>引用時の申告：{sideLabels[ref.side]}</small>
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
  const legacyBlocked=coverage.value?.studioRequired===true;
  const canDeliver = !legacyBlocked && (studioRun ? coverage.value?.formalAllowed===true : deliverable(workflow));
  const limited=Boolean(coverage.value?.limitedAllowed);
  const hasDraft=Boolean(workflow?.draft && workflow.state!=='scope_frozen');
  useEffect(()=>{
    onProgress?.({runId,draft:hasDraft,formal:canDeliver,limited});
  },[runId,hasDraft,canDeliver,limited,onProgress]);
  const savedDecisions=new Map(workflow?.review?.decisions.map(d=>[d.statementId,d]));
  const reviewed = new Map(workflow?.review?.decisions.map(d=>[d.statementId,d.decision]));
  const limitedCases=(coverage.value?.rows??[]).filter(r=>r.useCaseId && (r.profileId==null||r.profileId==='use_case') && r.status==='confirmed' && !r.pendingRuleIds?.length && !r.claimIssue && !r.qualityFindings?.some(f=>f.blocking))
    .map(r=>({...r,useCaseId:r.useCaseId!}));
  const foundFocus=statements.find(s=>s.id===focusStatement);
  const term=search.trim().toLocaleLowerCase();
  const visibleStatements=statements.map((row,i)=>({row,i})).filter(({row})=>foundFocus ? row.id===foundFocus.id :
    reviewFilter==='cases' ? row.profileId==='use_case' :
    reviewFilter==='attention' ? Boolean(audits.get(row.id)?.claimIssue) || audits.get(row.id)?.qualityFindings?.some(f=>f.blocking) || (row.status!=='observed' && reviewed.get(row.id)!=='deferred') || (reviewBase!==null && !decisions[row.id]?.decision) : true)
    .filter(({row})=>foundFocus || !term || [row.id,row.text,...Object.values(row.fields??{})]
      .some(value=>value.toLocaleLowerCase().includes(term)));
  const caseRows=(coverage.value?.rows??[]).filter(r=>r.useCaseId&&(!qualityOnly||r.claimIssue||r.qualityFindings?.length||r.pendingRuleIds?.length)&&[r.title,r.useCaseId].some(v=>v.toLowerCase().includes(caseQuery.trim().toLowerCase())));
  const caseIndex=Math.min(casePage,Math.max(0,Math.ceil(caseRows.length/30)-1));
  const reviewGaps=coverage.value?.gaps??[];
  const pageSize=12;
  const pageCount=Math.ceil(reviewGaps.length/pageSize);
  const page=Math.max(0,Math.min(gapPage,pageCount-1));
  const statementIds=new Set(statements.map(s=>s.id));
  const repairCount=statements.filter(row=>row.profileId!=='book_coverage' &&
    (reviewed.get(row.id)==='rejected'||reviewed.get(row.id)==='deferred')).length;
  const focusCases=statements.filter(r=>r.profileId==='use_case');
  const dual = wholeBook && statements.some(row => row.profileId === 'use_case');
  const allowReopen = workflow?.state === 'review_ready' || workflow?.state === 'reviewed' || workflow?.state === 'cancelled';
  const allowCancel = !generationActive && (workflow?.state === 'scope_frozen' || workflow?.state === 'investigating');
  const completeCount = statements.filter(row => decisions[row.id]?.decision).length;
  const changedCount = statements.filter(row=> {
    const current=decisions[row.id];
    return current && JSON.stringify(current)!==JSON.stringify(savedDecisions.get(row.id));
  }).length;
  const problem = error || pollError;
  const managedReview = studioRun && workflow?.draft?.origin==='generated' &&
    (workflow.state==='review_ready'||workflow.state==='reviewed');
  function inspect(row:Statement, technical:boolean) {
    if(!workflow||!managedReview||busy||staleReview||draftBase!==null)return;
    if(workflow.state==='review_ready'&&reviewBase===null)beginReview(workflow);
    setBookSide(technical?'technical':'business');
    onFocusStatement?.(row.id);
    requestAnimationFrame(()=>document.querySelector<HTMLElement>('#review .compare-mode .rr-card')?.focus());
  }

  return <section className="panel rr-panel" id={deliveryOnly?'deliver':'review'} aria-labelledby="review-heading">
    <div className="rr-head">
      <div><h2 id="review-heading">{deliveryOnly?'引継ぎパッケージ':'設計書の草案・照合'}</h2>
      {deliveryOnly && <p>確認済みの範囲と留保を確認し、Genzu なしで引き継げる ZIP にまとめます。</p>}</div>
      {workflow && <div className="rr-meta"><span className="rr-pill">{workflowLabels[workflow.state]}</span><details><summary>改訂 {workflow.revision}</summary><p>固定版 <code>{short(workflow.snapshotId)}</code></p></details></div>}
    </div>
    {(problem || notice) && <div className={`status${problem ? ' error' : ''}`} role={problem ? 'alert' : 'status'}>{problem || notice}</div>}
    {!workflow && <p className="muted">{pollError ? 'Run を取得できません。自動で再試行します。' : 'Run の状態を取得しています…'}</p>}
    {workflow && <div className="rr-body">
      {deliveryOnly && <div className="rs-delivery">
        <div className="rs-banner" role="status"><strong>{canDeliver?'正式交付可能':coverage.value?.limitedAllowed?'限定交付可能':'正式交付はまだできません'}</strong>
          <p>{coverage.status==='pending'?'固定版の交付条件を確認しています。':coverage.status==='unavailable' || (studioRun && coverage.status==='legacy')?'交付条件を取得できません。草案のみ取得するか、再読み込みしてください。':'正式交付と草案は別の出力です。限定交付は選択した確定範囲のみです。'}</p>
          {!workflow.draft&&<a href="#book">AI 調査の進捗を確認する</a>}
          {studioRun&&workflow.draft&&coverage.value?.reasons.some(r=>/未分類資料|停止中の調査単位/.test(r))&&<a href="#book">停止した明細の再調査・未分類資料の判定へ</a>}
          {Boolean(coverage.value?.reasons.length) && <ul>{coverage.value!.reasons.map((x,i)=><li key={i}>{x}</li>)}</ul>}
        </div>
        {workflow.draft && workflow.state!=='scope_frozen' && <div className="rr-actions">
          <button type="button" className="secondary" onClick={()=>download('draft')} disabled={busy}>草案 ZIP</button>
          <button type="button" onClick={()=>download('handoff')} disabled={busy||!canDeliver}>正式交付 ZIP</button>
          <a href="#review">用例の照合へ戻る</a>
        </div>}
        {coverage.value?.limitedAllowed && limitedCases.length>0 && <fieldset className="rs-limited">
          <legend>限定交付する確認済みの用例</legend>
          <p>選択していない用例は正式な引継ぎ範囲に含まれません。</p>
          {limitedCases.length>8 && <label>用例を絞り込む<input value={limitedQuery} onChange={e=>setLimitedQuery(e.target.value)} maxLength={150}/></label>}
          <p className="muted">選択中：{selectedLimited.length} 件</p>
          <div className="rs-limited-list">{limitedCases.filter(r=>!limitedQuery.trim() ||
            `${r.useCaseId} ${r.title}`.toLocaleLowerCase().includes(limitedQuery.trim().toLocaleLowerCase())).map(r=><label key={r.useCaseId}><input type="checkbox" checked={selectedLimited.includes(r.useCaseId)} onChange={e=>{
            const checked=e.target.checked;
            setSelectedLimited(old=>checked?[...old,r.useCaseId]:old.filter(id=>id!==r.useCaseId));
          }}/> {r.useCaseId} · {r.title}</label>)}</div>
          <button type="button" className="secondary" disabled={busy||!selectedLimited.length} onClick={()=>download('limited')}>限定交付 ZIP</button>
        </fieldset>}
        {studioRun && <details className="studio-extra"><summary>発行済みパッケージ（{receiptList.length} 件）</summary>
          {receiptError && <p>交付履歴を取得できませんでした。<button type="button" className="secondary" onClick={()=>setRefreshReceipts(i=>i+1)}>履歴を再読込</button></p>}
          {!receiptList.length && !receiptError && <p>この作業ではまだ交付していません。</p>}
          {receiptList.map(r=><article className="rs-claim" key={r.deliveryId}>
            <p><strong>{r.mode==='formal'?'正式交付':'限定交付'}</strong> · 改訂 {r.revision} · {new Date(r.issuedAt*1000).toLocaleString('ja-JP')}</p>
            <p>発行番号 <code title={r.deliveryId}>{short(r.deliveryId)}</code></p>
            {r.useCaseIds
              ? <details open={r.useCaseIds.length<=5}><summary>発行時の対象用例 {r.useCaseIds.length} 件</summary><p style={{overflowWrap:'anywhere'}}>{r.useCaseIds.join('、')}</p></details>
              : <p>旧記録：発行時の範囲は保存済み ZIP 内の交付台帳で確認してください。</p>}
            <button type="button" className="secondary" aria-label={'保存済み ZIP を取得：'+short(r.deliveryId)} disabled={busy} onClick={()=>downloadReceipt(r)}>保存済み ZIP を取得</button>
            <details><summary>配布記録</summary><p>{r.bytes.toLocaleString('ja-JP')} bytes · SHA-256 <code>{r.sha256}</code></p></details>
          </article>)}
        </details>}
      </div>}
      <div hidden={deliveryOnly} className="rs-workspace">
      {!deliveryOnly && managedReview && <div className="review-start">
        {coverage.value ? <ReviewPriorities key={workflow.revision} coverage={coverage.value}
          statements={statements} sources={sources} decisions={workflow.review?.decisions}
          missingClaims={row=>(templateSection(row)?.fields??[]).filter(f=>claimKeys.has(f.key) &&
            (f.required||row.fields?.[f.key]?.trim()) && !row.sourceRefs.some(r=>row.claimEvidence?.[f.key]?.includes(r.evidenceId)))}
          canReview={workflow.state==='review_ready'} disabled={busy||staleReview||draftBase!==null}
          onRead={onEvidence} onFind={onOpenEvidenceWorkspace} onSelect={inspect}/>
          : coverage.status==='pending'?<p role="status">未確認の記述を照合中です。</p>:
          <p role="alert">最新の照合状況を確認できません。<button type="button" className="secondary" onClick={()=>setRefresh(x=>x+1)}>照合状況を再取得</button></p>}
        {repairCount>0 && <div className="rr-actions">
          <button ref={repairAction} type="button" className="secondary" disabled={busy||!!reviewBlock||draftBase!==null} onClick={reopenForRepair}>差戻し・留保を同じ Run で再調査</button>
          <small>保存済み {repairCount} 件が対象です。{reviewBlock}</small>
        </div>}
      </div>}
      {generationActive && !workflow.draft && <p className="rr-band">集約済みの草案ができると、ここに全章を表示します。<a href="#book">一式作成の状況を確認</a></p>}
      {studioRun && workflow.draft?.origin==='generated' && (repairCount>0) &&
        (workflow.state==='scope_frozen'||workflow.state==='investigating') && <LocalAgentRepair runId={runId} snapshotId={workflow.snapshotId}
          count={repairCount}
          active={workflow.state==='investigating' && (workflow.leaseUntil??0)>Date.now()/1000}/>}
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
          {onOpenEvidenceWorkspace && <button type="button" className="secondary" onClick={onOpenEvidenceWorkspace}>原文を検索・選択</button>}
          <label>引用の区分<select value={citeSide} onChange={e => setCiteSide(e.target.value as Side)} disabled={busy}><option value="implementation">実装</option><option value="business">業務資料</option></select></label>
        </div>
        {rows.map((row, i) => <fieldset key={row.id} disabled={busy} className="rr-card">
          <legend>記述 {i + 1}</legend>
          <div className="rr-fields">
            <label>文書種別<select value={row.profileId} onChange={e => {
                const profileId=e.target.value; const profile=templateProfile(profileId);
                changeRow(row.id,{profileId,claimEvidence:undefined,sectionId:profile?.sections[0]?.sectionId ?? 'main',fields:profile?{}:undefined});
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
            {templateSection(row)!.fields.map(f=><label key={f.key}>{f.label}{f.required ? ' ※' : ''}
              {recoveryOptions[f.key] ? <select value={row.fields?.[f.key]??''} onChange={e=>changeRow(row.id,{fields:{...row.fields,[f.key]:e.target.value}})}>
                <option value="">未指定</option>
                {Object.entries(recoveryOptions[f.key]).map(([id,label])=><option key={id} value={id}>{label}</option>)}
              </select> : <input value={row.fields?.[f.key] ?? ''} maxLength={650}
                onChange={e=>changeRow(row.id,{fields:{...row.fields,[f.key]:e.target.value}})}/>}
            </label>)}
          </fieldset>}
          <label>記述本文<textarea value={row.text} onChange={e => changeRow(row.id, { text: e.target.value })} rows={4} required maxLength={4000}/></label>
          <label>判定の理由{row.status === 'observed' ? '（任意）' : ''}<textarea value={row.reason ?? ''} onChange={e => changeRow(row.id, { reason: e.target.value })} required={row.status !== 'observed'} rows={2} maxLength={1000}/></label>
          {refs(row, true)}
          {row.profileId==='use_case' && row.sourceRefs.length>0 && <details>
            <summary>主要項目と原文を対応づける</summary>
            <p>各項目を裏付ける実装の原文を選択してください。業務資料に基づく場合は「業務判断」に指定済みの資料も追加します。</p>
            {templateSection(row)?.fields.filter(f=>claimKeys.has(f.key)&&row.fields?.[f.key]?.trim()).map(f=>
              <fieldset key={f.key}><legend>{f.label}</legend>
                {row.sourceRefs.map(ref=><label className="rr-check" key={ref.evidenceId}>
                  <input type="checkbox" checked={row.claimEvidence?.[f.key]?.includes(ref.evidenceId)??false}
                    onChange={e=>{const ids=row.claimEvidence?.[f.key]??[];
                      changeRow(row.id,{claimEvidence:{...row.claimEvidence,[f.key]:e.target.checked?[...ids,ref.evidenceId]:ids.filter(id=>id!==ref.evidenceId)}});}}/>
                  {sideLabels[ref.side]} · {ref.startLine}–{ref.endLine} 行 · {short(ref.evidenceId)}
                </label>)}
              </fieldset>)}
          </details>}
          <div className="rr-actions">
            <span className="rr-small">根拠 {row.sourceRefs.length} / {refLimit(row)} 箇所</span>
            <button type="button" className="secondary" disabled={!evidence || row.sourceRefs.length >= refLimit(row) || row.sourceRefs.some(x => x.evidenceId === evidence.evidenceId)} onClick={() => cite(row, citeSide)}>表示中の原文を根拠に追加</button>
            <button type="button" className="secondary" onClick={() => setRows(previous => previous.filter(x => x.id !== row.id))}>記述を外す</button>
          </div>
        </fieldset>)}
        <div className="rr-actions">
          <button type="button" className="secondary" disabled={busy || staleDraft || rows.length >= (workflow.draft?.origin === 'generated' ? 10000 : 250)} onClick={() => setRows(old => [...old, newStatement()])}>記述を追加</button>
          <button type="submit" disabled={busy || staleDraft || !rows.length}>草案を保存</button>
          <button type="button" className="secondary" disabled={busy} onClick={() => {
            if (rows.some(row => row.text.trim() || row.reason?.trim() || row.sourceRefs.length) &&
                !window.confirm('編集中の草案を破棄しますか？')) return;
            setDraftBase(null); setRows([]);
          }}>草案入力を閉じる</button>
        </div>
      </form>}

      {studioRun&&!deliveryOnly&&workflow.draft?.origin==='generated'&&<Evaluation key={'eval-'+workflow.revision} runId={runId} revision={workflow.revision} onEvidence={onEvidence} cases={workflow.draft.statements.flatMap(s=>s.profileId==='use_case'&&s.fields?.useCaseId?[{id:s.fields.useCaseId,name:s.fields.title??''}]:[])}/>}
      {studioRun&&!deliveryOnly&&workflow.draft&&<Investigation key={workflow.revision} runId={runId} revision={workflow.revision} onEvidence={onEvidence} onFocus={onFocusStatement}/>}
      {studioRun&&coverage.value?.discovery&&<Discovery key={coverage.value.discovery.inventoryHash} audit={coverage.value.discovery} reviewBlock={reviewBlock} revision={workflow.revision} root={root} open={onEvidence} refresh={()=>setRefresh(x=>x+1)}/>}
      {statements.length > 0 && <div className="rr-current">
        <div className="rr-title-line"><h3>{wholeBook ? '設計書一式の草案' : '保存済みの草案'}</h3><span className="rr-pill">{wholeBook ? '固定版から統合' : workflow.draft?.origin === 'agent' ? 'ローカル Agent 提出' : '人の入力'}</span></div>
        {wholeBook && <div className="rr-book-intro">
          <p>{dual ? "業務仕様書とシステム詳細設計書を、同じユースケース ID で照合します。根拠は各記述から開けます。" : "まず業務の全体像を読み、必要な章と判断を確認します。根拠は各記述から開けます。"}</p>
          {overview && <section aria-labelledby="rr-overview-title">
            <h4 id="rr-overview-title">業務の全体像</h4>
            <p className="rr-statement">{overview.text}</p>
            <dl>{overviewFields.map(([id,label]) => overview.fields?.[id] && <div key={id}><dt>{label}</dt><dd>{overview.fields[id]}</dd></div>)}</dl>
          </section>}
          <nav aria-label="設計書一式の目次"><strong>章の目次</strong><ul>{outline.map(chapter=><li key={chapter.id}><a href={`#rr-chapter-${chapter.index}`} onClick={()=>{onFocusStatement?.('');setSearch('');setReviewFilter('all');requestAnimationFrame(()=>document.getElementById(`rr-chapter-${chapter.index}`)?.scrollIntoView());}}>{profileName(chapter.id)}</a></li>)}</ul></nav>
        </div>}
        {studioRun && <div className="rs-review-tool">
          <div className="rs-heading"><div><h4>用例別の復元・照合状況</h4><p>検出された用例を表示します。未検出の業務がないか、原資料と照合してください。</p></div>
            <button type="button" className="secondary" disabled={!foundFocus} onClick={()=>onFocusStatement?.('')}>用例の選択を解除</button></div>
          <div className="rr-actions">
            <label>用例名・ID<input type="search" value={caseQuery} onChange={e=>{setCaseQuery(e.target.value);setCasePage(0);}}/></label>
            <label><input type="checkbox" checked={qualityOnly} onChange={e=>{setQualityOnly(e.target.checked);setCasePage(0);}}/>記載内容に指摘がある用例のみ</label>
            <button type="button" disabled={!caseIndex} onClick={()=>setCasePage(caseIndex-1)}>前の用例</button>
            <span>{caseRows.length?caseIndex*30+1:0}–{Math.min(caseRows.length,(caseIndex+1)*30)} / {caseRows.length} 件</span>
            <button type="button" disabled={(caseIndex+1)*30>=caseRows.length} onClick={()=>setCasePage(caseIndex+1)}>次の用例</button>
          </div>
          {coverage.value && coverage.value.rows.length>0 ? <div className="rs-coverage-scroll"><table><thead><tr><th scope="col">用例</th><th scope="col">状態</th><th scope="col">業務・例外</th><th scope="col">入口</th><th scope="col">実装</th><th scope="col">データ・失敗</th><th scope="col">回帰試験</th><th scope="col">根拠</th><th scope="col">記載内容の点検</th></tr></thead>
            <tbody>{caseRows.slice(caseIndex*30,caseIndex*30+30).map(r=><tr key={r.statementId}>
              <th scope="row">{r.statementId && statementIds.has(r.statementId) ? <button type="button" className="secondary" aria-pressed={focusStatement===r.statementId} onClick={()=>onFocusStatement?.(r.statementId)}>{r.useCaseId} · {r.title}</button> : <>{r.useCaseId} · {r.title}</>}</th>
              <td><RestorationStatus code={r.status}/></td>{['business','entry','implementation','dataFailure','regression'].map(key=>
                <td key={key}>{r.facets?.[key]==='written'?'記述あり':r.facets?.[key]==='open'?'要確認':r.facets?.[key]==='missing'?'未記述':'—'}</td>)}
              <td>{r.evidenceCount}</td>
              <td>{r.claimIssue&&<p>要修正：{r.claimIssue}</p>}{Boolean(r.pendingRuleIds?.length)&&<p>未確認の共通ルール：{r.pendingRuleIds?.join('、')}</p>}{r.qualityFindings?.length?<details><summary>{r.qualityFindings.length} 件</summary>{r.qualityFindings.map((f,i)=><p key={i}><strong>{f.blocking?'要修正':'確認推奨'}・{f.label}</strong>　{f.action}</p>)}</details>:'—'}</td>
            </tr>)}</tbody></table></div> : <p className="muted">{coverage.status==='pending'?'照合状況を確認しています。':'確認できる用例の照合状況がありません。草案の記述は下で確認できます。'}</p>}
          {reviewGaps.length>0 && <details className="studio-extra"><summary>根拠不足と次の確認（{reviewGaps.length} 件）</summary>
            <ul>{reviewGaps.slice(page*pageSize,(page+1)*pageSize).map(gap=><li key={gap.gapId}>
              {gap.blocking && <RestorationStatus code="blocked"/>} <strong>{gap.reason}</strong>
              {gap.nextAction && <p>次の確認：{gap.nextAction}</p>}
              {gap.useCaseIds.length>0 && <p>影響：{gap.useCaseIds.join('、')}</p>}
              {gap.statementIds.some(id=>statementIds.has(id)) && <button type="button" className="secondary"
                onClick={()=>onFocusStatement?.(gap.statementIds.find(id=>statementIds.has(id))??'')}>関連する記述を開く</button>}
            </li>)}</ul>
            {pageCount>1 && <div className="rr-actions">
              <button type="button" className="secondary" disabled={!page} onClick={()=>setGapPage(page-1)}>前の課題</button>
              <output>{page+1} / {pageCount} ページ</output>
              <button type="button" className="secondary" disabled={page+1>=pageCount} onClick={()=>setGapPage(page+1)}>次の課題</button>
            </div>}
          </details>}
          {focusCases.length>0 && <label className="rs-select">表示する用例<select value={foundFocus?.profileId==='use_case'?foundFocus.id:''} onChange={e=>onFocusStatement?.(e.target.value)}>
            <option value="">選択なし</option>{focusCases.map(c=><option key={c.id} value={c.id}>{c.fields?.useCaseId ?? ''} · {c.fields?.title ?? c.text}</option>)}
          </select></label>}
        </div>}
        {workflow.state === 'review_ready' && reviewBase === null && <button type="button" disabled={busy} onClick={() => {
          beginReview(workflow);
        }}>照合を開始</button>}
        {reviewBase!==null && <p className="muted" role="status">{recovery||'このタブ内に一時保存します。再読込後は「照合を開始」で復元できます。'}</p>}
        {staleReview && <p className="rr-band rr-warning" role="status">別の操作で草案が更新されました。現在の照合は保存できません。再開する場合は最初から照合してください。</p>}
        <form className={foundFocus?'rr-editor compare-mode':'rr-editor'} noValidate={studioRun} onSubmit={saveReview}>
          {studioRun && !foundFocus && <div className="review-tools">
            <label>記述を検索<input type="search" value={search} placeholder="用例 ID・タイトル・本文" onChange={e=>setSearch(e.target.value)}/></label>
            <label className="rs-select">記述の絞り込み<select value={reviewFilter} onChange={e=>setReviewFilter(e.target.value as typeof reviewFilter)}>
            <option value="all">すべての記述</option><option value="cases">用例のみ</option><option value="attention">要確認の記述</option>
          </select></label>
            <output>{visibleStatements.length} / {statements.length} 件</output>
            <button type="button" className="secondary" onClick={()=>{setSearch('');setReviewFilter('all');}}>絞り込みを解除</button>
          </div>}
          {!visibleStatements.length && <p>表示対象の記述がありません。絞り込みを解除してください。</p>}
          {foundFocus?.profileId==='use_case' && <div className="rr-actions">
            <button type="button" className="secondary" aria-pressed={bookSide==='business'} onClick={()=>setBookSide('business')}>業務仕様書を表示</button>
            <button type="button" className="secondary" aria-pressed={bookSide==='technical'} onClick={()=>setBookSide('technical')}>システム詳細設計書を表示</button>
            {onOpenGraph && <button type="button" className="secondary" onClick={onOpenGraph}>この用例の関係グラフ</button>}
          </div>}
          {foundFocus && <nav className="case-index" aria-label="用例間の移動"><strong>用例一覧</strong>
            {focusCases.map(c=><button type="button" className="secondary" key={c.id} aria-pressed={c.id===foundFocus.id} onClick={()=>onFocusStatement?.(c.id)}>{c.fields?.useCaseId}　{c.fields?.title??c.text}</button>)}
            <button type="button" className="secondary" onClick={()=>onFocusStatement?.('')}>一覧に戻る</button>
          </nav>}
          {visibleStatements.map(({row, i}) => {
            const existing = savedDecisions.get(row.id);
            const local = decisions[row.id];
            const blocking=audits.get(row.id)?.qualityFindings?.find(f=>f.blocking);
            return <article className="rr-card" key={row.id} tabIndex={-1} id={wholeBook && chapterStart.has(i) ? `rr-chapter-${i}` : undefined}>
              <div className="body-copy"><div className="rr-title-line"><strong>{wholeBook ? (templateSection(row)?.sheet ?? profileName(row.profileId)) : `記述 ${i + 1} · ${profileName(row.profileId)} / ${row.sectionId}`}</strong><span className={`rr-pill rr-${row.status}`}>{statusLabels[row.status]}</span></div>
              {row.id === overview?.id ? <p><a href="#rr-overview-title">上段の全体像を読み直す</a></p> : <>
                <p className="rr-statement">{row.profileId === 'use_case' ? `${row.fields?.useCaseId ?? ''} · ${row.fields?.title ?? row.text}` : row.text}</p>
                {displayedFields(row,foundFocus && row.profileId==='use_case'?bookSide:undefined)}
              </>}
              {audits.get(row.id)?.claimIssue&&<p className="rr-claim-issue">要修正：{audits.get(row.id)?.claimIssue}</p>}
              {blocking&&<p className="rr-claim-issue">要修正：{blocking.label}　{blocking.action}</p>}
              {row.reason && <p>{wholeBook ? '判断・未確認の理由：' : '判定理由：'}{row.reason}</p>}
              </div><div className="proof-column">
              {wholeBook ? <details className="rr-book-evidence" open={foundFocus?true:undefined}><summary>根拠と原文位置（{row.sourceRefs.length} 件）</summary>{refs(row)}</details> : refs(row)}
              {existing && <DecisionsView decisions={[existing]}/>}
              {reviewBase !== null && <fieldset disabled={busy || staleReview} className="rr-disposition">
                <legend>記述 {i + 1} の人による処置</legend>
                <label>処置<select aria-label="処置" value={local?.decision ?? ''} required onChange={e => setDecision(row.id, e.target.value ? { decision: e.target.value as Disposition } : null)}>
                  <option value="">処置を選択</option>
                  <option value="confirmed" disabled={row.status !== 'observed'||Boolean(audits.get(row.id)?.claimIssue||blocking)}>確認済み</option>
                  <option value="deferred">留保付きで引継ぎ</option>
                  <option value="rejected">差し戻し</option>
                </select></label>
                {local && local.decision !== 'confirmed' && <label>処置の理由<textarea required rows={2} maxLength={1000} value={local.reason ?? ''} onChange={e => setDecision(row.id, { reason: e.target.value })}/></label>}
                {local?.decision === 'deferred' && <div className="rr-fields">
                  <label>次担当<input required maxLength={120} value={local.nextOwner ?? ''} onChange={e => setDecision(row.id, { nextOwner: e.target.value })}/></label>
                  <label>次の確認<input required maxLength={400} value={local.nextAction ?? ''} onChange={e => setDecision(row.id, { nextAction: e.target.value })}/></label>
                </div>}
              </fieldset>}</div>
            </article>;
          })}
          {reviewBase !== null && <>
            <div className="rr-attest">
              <p>処置 {completeCount} / {statements.length} 件{studioRun && ` · 未保存 ${changedCount} 件`}</p>
              <label>確認者名<input required maxLength={120} disabled={busy || staleReview} value={reviewer} onChange={e => { setReviewer(e.target.value); setAck(false); }}/></label>
              <label className="rr-check"><input type="checkbox" required checked={ack} disabled={busy || staleReview} onChange={e => setAck(e.target.checked)}/>原文と留保の内容を照合しました。</label>
            </div>
            <div className="rr-actions">
              <button type="submit" disabled={busy || staleReview || (studioRun?changedCount===0:completeCount!==statements.length) || !ack}>{studioRun?'入力した判断を保存':'照合結果を保存'}</button>
              <button type="button" className="secondary" disabled={busy} onClick={() => {
                if ((studioRun?changedCount:completeCount) && !window.confirm('保存していない照合入力を破棄しますか？')) return;
                clearReview();
              }}>照合入力を閉じる</button>
            </div>
          </>}
        </form>
        {workflow.review && <p className="muted">保存済みの確認者：{workflow.review.reviewer}</p>}
        {workflow.state !== 'scope_frozen' && !studioRun && <div className="rr-delivery">
          <div><strong>オフライン引継ぎ（旧 Run）</strong><p>{canDeliver ? '確認済みの記述と留保を編集可能な ZIP にまとめます。' : hasReturned ? '差し戻しがあるため交付版は出力できません。' : '照合後、固定版の交付条件を確認します。'}</p></div>
          <div className="rr-actions"><details className="rr-book-evidence"><summary>根拠の付録オプション</summary><label>ZIP に追加する Graph 版（任意）<input inputMode="numeric" value={graphRevision} size={6} onChange={e=>setGraphRevision(e.target.value)} placeholder="なし"/></label></details>
            <button type="button" className="secondary" onClick={() => download('draft')} disabled={busy}>草案 ZIP</button>
            <button type="button" onClick={() => download('handoff')} disabled={busy || !canDeliver}>交付 ZIP</button>
          </div>
        </div>}
        {studioRun && <div className="rr-actions"><a className="pb-review-link" href="#deliver">引継ぎパッケージを開く</a></div>}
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
              {displayedFields(row,undefined,true)}
              {row.reason && <p>判定理由：{row.reason}</p>}
              {refs(row)}
              {outcome && <DecisionsView decisions={[outcome]}/>}
            </article>;
          })}
          {historical.draft ? <div className="rr-actions">
            <button type="button" className="secondary" onClick={() => download('draft', historical)} disabled={busy}>履歴の草案 ZIP</button>
            <button type="button" onClick={() => download('handoff', historical)} disabled={busy || legacyBlocked || studioRun || !deliverable(historical)}>履歴の交付 ZIP</button>
          </div> : <p>この改訂には草案がありません。</p>}
        </div>}
      </details>}

      {(allowReopen || allowCancel) && <details className="rr-admin">
        <summary>{allowReopen ? '改訂操作' : '中断操作'}</summary>
        <div className="rr-actions">
          {allowReopen&&reviewBlock&&<small>{reviewBlock}</small>}
          <label className="rr-check"><input type="checkbox" checked={overwrite} disabled={busy || (allowReopen && !!reviewBlock)} onChange={e => setOverwrite(e.target.checked)}/>{allowReopen ? '現在の照合結果は履歴として残し、新しい草案を作る' : 'この Run の現在の調査を中断する'}</label>
          {allowReopen ? <button type="button" className="secondary" disabled={busy || !overwrite || !!reviewBlock} onClick={() => transition('/reopen')}>改訂を開始</button>
            : <button type="button" className="secondary" disabled={busy || !overwrite} onClick={() => transition('/cancel')}>Run を中断</button>}
        </div>
      </details>}
      </div>
    </div>}
  </section>;
}
