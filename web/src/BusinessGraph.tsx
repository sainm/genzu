import {linkLabels} from './SourceStructure';
import { useEffect, useId, useRef, useState, type FormEvent } from 'react';
import './business-graph.css';

const kinds = { concept: '業務概念', state: '状態', rule: '業務ルール', process: '業務プロセス', requirement: '要件', implementation: '実装' } as const;
const relations = { has_state: '状態を持つ', transitions_to: '状態遷移', governs: '規定する', implements: '実装する', references: '参照する', contradicts: '矛盾する' } as const;
const statuses = { observed: '根拠あり', candidate: '候補', unresolved: '未確認', conflict: '不一致' } as const;
type Kind = keyof typeof kinds;
type Relation = keyof typeof relations;
type Status = keyof typeof statuses;
type Node = { id: string; kind: Kind; label: string; description: string };
type Proof = { evidenceId: string; sourceId: string; startLine: number; endLine: number; side: 'business' | 'implementation' };
type StatementRef = { draftId: string; statementId: string; workflowRevision: number };
type Workflow = { runId:string; snapshotId:string; revision: number; draft: null | { draftId: string; statements: { id: string; text: string; sourceRefs: { evidenceId: string }[] }[] } };
type Anchor = { anchorId: string; sourceId: string; relativePath: string; startLine: number; endLine: number; value?: string };
type Candidate = { candidateId: string; fromAnchorId: string; toAnchorId: string; kind: string; status: string };
type Structure = { contextAnchors?:Anchor[];page:number;matchedLinks:number;anchors: Anchor[]; links: Candidate[]; linkCandidatesPartial: boolean };
type Edge = { id: string; from: string; to: string; relation: Relation; status: Status; reason: string; evidence: Proof[]; statementRefs?: StatementRef[]; structureCandidateId?: string };
type Graph = { runId: string; snapshotId: string; revision: number; nodes: Node[]; edges: Edge[] };
type GraphView = Graph & { gaps?: string[]; truncated?: boolean };
type Props = {
  runId: string;
  statementScope?:string;
  active?:boolean;
  onEvidence?: (sourceId: string, startLine: number, endLine: number) => void;
  selectedEvidence?: { evidenceId: string; file: { sourceId: string }; startLine: number; endLine: number } | null;
};
const newNode = (): Node => ({ id: crypto.randomUUID(), kind: 'concept', label: '', description: '' });
const newEdge = (from = '', to = ''): Edge => ({ id: crypto.randomUUID(), from, to, relation: 'references', status: 'candidate', reason: '', evidence: [] });
const newProof = (): Proof => ({ evidenceId: '', sourceId: '', startLine: 1, endLine: 1, side: 'business' });
const idPattern = '[a-f0-9]{64}';

async function request<T>(runId: string, suffix = '', body?: object): Promise<T> {
  const response = await fetch(`/api/v1/projects/workspace/runs/${encodeURIComponent(runId)}/graph${suffix}`, {
    headers: { 'X-Genzu-Local': '1', ...(body ? { 'Content-Type': 'application/json' } : {}) },
    ...(body ? { method: 'POST', body: JSON.stringify(body) } : {}),
  });
  if (response.status === 409) throw new Error('他の画面でグラフが更新されました。最新のグラフを再読込してからやり直してください。');
  if (!response.ok) {
    const error = await response.json().catch(() => null);
    throw new Error(error?.message || `グラフを処理できませんでした（${response.status}）。`);
  }
  return response.json() as Promise<T>;
}

async function runData<T>(runId: string, suffix: string): Promise<T> {
  const res = await fetch(`/api/v1/projects/workspace/runs/${encodeURIComponent(runId)}${suffix}`, {headers:{'X-Genzu-Local':'1'}});
  if (!res.ok) throw new Error(`Run の資料を取得できませんでした（${res.status}）。`);
  return res.json() as Promise<T>;
}

export default function BusinessGraph(props: Props) {
  return <GraphPanel key={props.runId} {...props}/>;
}

function GraphPanel({runId, onEvidence, selectedEvidence, statementScope,active=true}: Props) {
  const [graph, setGraph] = useState<Graph | null>(null);
  const [view, setView] = useState<GraphView | null>(null);
  const [wholeGraph,setWholeGraph]=useState(false);
  useEffect(()=>{setWholeGraph(false);setFocus(null);setView(null);setInspected(null);},[statementScope]);
  const [reload,setReload]=useState(0);
  const [scopeDraft,setScopeDraft]=useState<{id:string;draftId:string|null;revision:number}|null>();
  useEffect(()=>{
    setScopeDraft(undefined);
    if(!active || !graph || wholeGraph || !statementScope)return;
    let live=true;
    runData<Workflow>(runId,'/workflow').then(w=>{
      if(w.runId!==runId || w.snapshotId!==graph.snapshotId || !Number.isSafeInteger(w.revision))throw Error();
      const present=w.draft?.statements.some(entry=>entry.id===statementScope);
      if(live)setScopeDraft({id:statementScope,draftId:present?w.draft?.draftId??null:null,revision:w.revision});
    }).catch(()=>{if(live)setScopeDraft(null);});
    return ()=>{live=false;};
  },[runId,active,graph,wholeGraph,statementScope,reload]);
  const [focus, setFocus] = useState<{type: 'node' | 'edge'; id: string} | null>(null);
  const [node, setNode] = useState<Node | null>(null);
  const [edge, setEdge] = useState<Edge | null>(null);
  const [proof, setProof] = useState<Proof>(newProof);
  const [query, setQuery] = useState('');
  const [relation, setRelation] = useState<Relation | ''>('');
  const [depth, setDepth] = useState(1);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const [candidateSearch,setCandidateSearch]=useState('');
  const [activeSearch,setActiveSearch]=useState('');
  const [structure, setStructure] = useState<Structure | null>(null);
  const [candidateId, selectCandidate] = useState('');
  const [workflow, setWorkflow] = useState<Workflow | null>(null);
  const [statementId, selectStatement] = useState('');
  const [inspected, setInspected] = useState<{text:string;revision:number;id:string} | null>(null);
  const sending = useRef(false);

  useEffect(() => {
    let live = true;
    request<Graph>(runId).then(g => { if (live) setGraph(g); })
      .catch(e => { if (live) setError(e.message); })
      .finally(() => { if (live) setBusy(false); });
    return () => { live = false; };
  }, [runId]);

  async function action(task: () => Promise<void>) {
    if (sending.current) return;
    sending.current = true;
    setBusy(true); setError('');
    try { await task(); }
    catch (e) { setError(e instanceof Error ? e.message : 'グラフを処理できませんでした。'); }
    finally { sending.current = false; setBusy(false); }
  }
  async function find(nodeId?: string) {
    await action(async () => {
      const result = await request<GraphView>(runId, '/query', {
        ...(nodeId ? { nodeId } : { query }),
        ...(relation ? { relationTypes: [relation] } : {}), depth, limit: 40,
      });
      setView(result);
    });
  }
  async function save(nodes: Node[], edges: Edge[], after?: () => void) {
    if (!graph) return;
    await action(async () => {
      const saved = await request<Graph>(runId, '', { expectedRevision: graph.revision, nodes, edges });
      setGraph(saved); setView(null); after?.();
    });
  }
  function writeNode(event: FormEvent) {
    event.preventDefault();
    if (!node || !graph) return;
    const exists = graph.nodes.some(n => n.id === node.id);
    const nodes = exists ? graph.nodes.map(n => n.id === node.id ? node : n) : [...graph.nodes, node];
    void save(nodes, graph.edges, () => { setFocus({type: 'node', id: node.id}); setNode(null); });
  }
  function writeEdge(event: FormEvent) {
    event.preventDefault();
    if (!edge || !graph) return;
    const exists = graph.edges.some(e => e.id === edge.id);
    const edges = exists ? graph.edges.map(e => e.id === edge.id ? edge : e) : [...graph.edges, edge];
    void save(graph.nodes, edges, () => { setFocus({type: 'edge', id: edge.id}); setEdge(null); });
  }
  function attach(p: Proof) {
    if (!edge) return;
    if (!/^[a-f0-9]{64}$/.test(p.evidenceId) || !/^[a-f0-9]{64}$/.test(p.sourceId)
      || !Number.isInteger(p.startLine) || !Number.isInteger(p.endLine)
      || p.startLine < 1 || p.endLine < p.startLine || p.endLine - p.startLine >= 100) {
      setError('Evidence ID・Source ID（64 桁）と行範囲（1〜100 行）を確認してください。');
      return;
    }
    if (edge.evidence.some(e => e.evidenceId === p.evidenceId)) {
      setError('すでに付けた根拠です。'); return;
    }
    if (edge.evidence.length >= 8) { setError('一つの関係に付けられる根拠は 8 件までです。'); return; }
    setEdge({...edge, evidence: [...edge.evidence, p]}); setProof({...newProof(), side: p.side}); setError('');
  }
  function applyCandidate() {
    if (!graph || !candidateId) return;
    void action(async () => {
      const saved = await request<Graph>(runId, '/import', {expectedRevision:graph.revision,candidateId});
      const imported = saved.edges.find(e => e.structureCandidateId === candidateId);
      setGraph(saved); setView(null); setNode(null); setEdge(null); setInspected(null);
      if (imported) setFocus({type:'edge',id:imported.id});
    });
  }
  async function loadDraft() {
    await action(async () => {setWorkflow(await runData<Workflow>(runId, '/workflow')); selectStatement('');});
  }
  function attachStatement() {
    if (!edge || edge.status !== 'observed' || !workflow?.draft) return;
    const entry = workflow.draft.statements.find(s => s.id === statementId);
    if (!entry?.sourceRefs.some(r => edge.evidence.some(p => p.evidenceId === r.evidenceId))) return;
    const reference = {draftId:workflow.draft.draftId, statementId:entry.id, workflowRevision:workflow.revision};
    const current = edge.statementRefs ?? [];
    if (!current.some(r => r.draftId === reference.draftId && r.statementId === reference.statementId)) {
      setEdge({...edge, statementRefs:[...current,reference]});
    }
  }
  function inspectStatement(ref: StatementRef) {
    void action(async () => {
      const prior = await runData<Workflow>(runId, `/workflow?revision=${ref.workflowRevision}`);
      const entry = prior.draft?.draftId === ref.draftId ? prior.draft.statements.find(s => s.id === ref.statementId) : null;
      if (!entry) throw new Error('固定改訂に設計記述がありません。');
      setInspected({text:entry.text,revision:prior.revision,id:entry.id});
    });
  }
  const loadCandidates=(page:number,search:string)=>void action(async()=>{
    const q=new URLSearchParams({page:String(page),search});
    const next=await runData<Structure>(runId, page || search ? '/structure?'+q : '/structure');
    setStructure(next);setActiveSearch(search);selectCandidate('');
  });
  const anchorMap = new Map([...(structure?.anchors??[]),...(structure?.contextAnchors??[])].map(a => [a.anchorId,a]));
  const selectedCandidate = structure?.links.find(c => c.candidateId === candidateId);
  const candidates = structure?.links.filter(c => c.status === 'candidate') ?? [];
  const selectableStatements = workflow?.draft?.statements.filter(s => s.sourceRefs.some(r => edge?.evidence.some(p => p.evidenceId === r.evidenceId))) ?? [];
  // Review decisions advance workflow revisions without replacing the draft.
  // A reused statement ID alone must never make a previous draft's edges current.
  const scoped=Boolean(statementScope && !wholeGraph);
  const checked=scopeDraft?.id===statementScope?scopeDraft:undefined;
  const currentRef=(r:StatementRef)=>Boolean(checked?.draftId && r.statementId===statementScope &&
    r.draftId===checked.draftId && r.workflowRevision<=checked.revision);
  const historical=scoped && checked && graph ? graph.edges.flatMap(e=>
    (e.statementRefs??[]).filter(r=>r.statementId===statementScope && r.workflowRevision<=checked.revision && !currentRef(r)).map(ref=>({e,ref}))) : [];
  const scopeGraph=graph && scoped ? (()=>{
    const edges=graph.edges.filter(e=>e.statementRefs?.some(currentRef));
    const connected=new Set(edges.flatMap(e=>[e.from,e.to]));
    return {...graph,edges,nodes:graph.nodes.filter(n=>connected.has(n.id))};
  })() : null;
  const shown = scoped ? (checked?.draftId ? scopeGraph:null) : view ?? graph;
  const selectedNode = focus?.type === 'node' ? shown?.nodes.find(n => n.id === focus.id) : undefined;
  const selectedEdge = focus?.type === 'edge' ? shown?.edges.find(e => e.id === focus.id) : undefined;
  const label = (id: string) => graph?.nodes.find(n => n.id === id)?.label ?? id;

  return <section className="panel bz-graph" id="graph">
    <header className="bz-head">
      <div><div className="tag">GRAPH / ONTOLOGY</div><h2>業務関係グラフ</h2><p>業務やルールを表す項目（ノード）を矢印で結び、関係ごとに原文を確認します。</p></div>
      <div className="bz-actions">
        <button type="button" disabled={!graph || busy} onClick={() => {setNode(newNode()); setEdge(null);}}>ノードを追加</button>
        <button type="button" className="secondary" disabled={!graph || busy || graph.nodes.length < 2} onClick={() => {if (graph) setEdge(newEdge(graph.nodes[0].id, graph.nodes[1].id)); setProof(newProof()); setNode(null);}}>関係を追加</button>
        <button type="button" className="secondary" disabled={busy} onClick={() => void action(async () => {setReload(x=>x+1);setGraph(await request<Graph>(runId)); setView(null); setFocus(null); setNode(null); setEdge(null);})}>再読込</button>
      </div>
    </header>
    {error && <p className="status error" role="alert">{error}</p>}
    {graph && <p className="bz-meta">固定版 <code>{graph.snapshotId.slice(0, 12)}</code> · グラフ改訂 {graph.revision} · 全 {graph.nodes.length} ノード／{graph.edges.length} 関係</p>}
    {graph && statementScope && <div className="rs-banner">
      <p role="status">{wholeGraph?'全体の関係を表示しています。'
        :scopeDraft===null?'現在の草案を確認できません。「再読込」で確認してください。'
        :!checked?'現在の草案と照合しています。'
        :!checked.draftId?'現在の草案では、この用例の記述を確認できません。'
        :`現在の草案（作業改訂 ${checked.revision}）で、選択した用例の記述に紐づいた関係だけを表示しています。`}</p>
      {historical.length>0 && <details><summary>旧稿の関連（{historical.length} 件・現在の用例には含めません）</summary>
        <ul>{historical.map(({e,ref})=><li key={`${e.id}:${ref.workflowRevision}:${ref.statementId}`}>
          {label(e.from)} → {label(e.to)} · 改訂 {ref.workflowRevision}
          <button type="button" className="secondary" disabled={busy} onClick={()=>inspectStatement(ref)}>旧稿の記述を確認</button>
          {inspected?.revision===ref.workflowRevision && inspected.id===ref.statementId && <p>{inspected.text}</p>}
        </li>)}</ul></details>}
      <div className="bz-actions"><button type="button" className="secondary" onClick={()=>{setWholeGraph(x=>!x);setFocus(null);setView(null);}}>{wholeGraph?'用例に絞る':'全体の関係を見る'}</button><a href="#review">同じ用例の照合に戻る</a></div>
    </div>}
    {graph && <details className="bz-selector" id="graph-candidates"><summary>構造索引から候補を取り込む</summary>
      <p>固定版から検出した関係だけを候補として取り込みます。根拠ありへの変更は原文を照合した後に行います。</p>
      <label>関係の検索（宣言値・ファイル名）<input maxLength={128} value={candidateSearch} onChange={e=>setCandidateSearch(e.target.value)}/></label>
      <button type="button" className="secondary" disabled={busy} onClick={()=>loadCandidates(0,candidateSearch.trim())}>構造候補を読み出す</button>
      {structure && <div>
        <p>検索対象　{activeSearch||'すべて'} · 関係 {structure.matchedLinks??structure.links.length} 件</p>
        {structure.matchedLinks>350 && <div className="actions">
          <button type="button" disabled={busy||!structure.page} onClick={()=>loadCandidates(structure.page-1,activeSearch)}>前の候補</button>
          <span>{structure.page+1} / {Math.ceil(structure.matchedLinks/350)}</span>
          <button type="button" disabled={busy||(structure.page+1)*350>=structure.matchedLinks} onClick={()=>loadCandidates(structure.page+1,activeSearch)}>次の候補</button>
        </div>}
        {structure.linkCandidatesPartial && <p className="bz-meta">調査範囲は一部のみです。</p>}
        {!candidates.length ? <p>取り込める構造候補はありません。</p> : <>
          <label>取込候補<select value={candidateId} onChange={e => selectCandidate(e.target.value)}>
            <option value="">選択してください</option>
            {candidates.map(c => <option key={c.candidateId} value={c.candidateId}>{anchorMap.get(c.fromAnchorId)?.relativePath} → {anchorMap.get(c.toAnchorId)?.relativePath} ({linkLabels[c.kind]??c.kind})</option>)}
          </select></label>
          {selectedCandidate && <ul>{[selectedCandidate.fromAnchorId,selectedCandidate.toAnchorId].map(id => {
            const a = anchorMap.get(id);
            return a && <li key={id}>{a.relativePath}:{a.startLine}–{a.endLine} {a.value}
              {onEvidence && <button type="button" className="secondary" onClick={() => onEvidence(a.sourceId,a.startLine,a.endLine)}>候補の原文を表示</button>}
            </li>;
          })}</ul>}
          <button type="button" disabled={busy || !candidateId} onClick={applyCandidate}>候補として取り込む</button>
        </>}
      </div>}
    </details>}
    {graph && !scopeGraph && <form className="bz-filter" onSubmit={e => {e.preventDefault(); void find();}}>
      <label>名称・説明・ID<input value={query} onChange={e => setQuery(e.target.value)} maxLength={100}/></label>
      <label>関係種別<select value={relation} onChange={e => setRelation(e.target.value as Relation | '')}><option value="">すべて</option>{Object.entries(relations).map(([k,v]) => <option key={k} value={k}>{v}</option>)}</select></label>
      <label>展開の深さ<select value={depth} onChange={e => setDepth(Number(e.target.value))}>{[0,1,2,3,4].map(i => <option key={i}>{i}</option>)}</select></label>
      <button disabled={busy}>グラフを検索</button>
      {view && <button type="button" className="secondary" onClick={() => setView(null)}>全体表示</button>}
    </form>}
    {shown && <><div className="bz-legend">{Object.entries(statuses).map(([k,v]) => <span key={k} className={`bz-${k}`}>{v}</span>)}</div>
      {view?.truncated && <p className="bz-meta">表示上限に達しました。検索語や展開範囲を絞ってください。</p>}
      {!shown.nodes.length ? <p className="bz-empty">{scopeGraph ? 'この用例と固定版の根拠で結ばれた関係は、まだ登録されていません。' : view ? '該当するノードがありません。' : 'まだノードはありません。業務概念またはルールを追加してください。'}</p> :
        <Diagram data={shown} focus={focus} onFocus={setFocus}/>}
    </>}
    {selectedNode && <div className="bz-detail">
      <h3>{selectedNode.label} <small>{kinds[selectedNode.kind]}</small></h3><p>{selectedNode.description || '説明なし'} · <code>{selectedNode.id}</code></p>
      <div className="bz-actions">
        {!scoped && <button className="secondary" type="button" disabled={busy} onClick={() => void find(selectedNode.id)}>このノードの周辺を展開</button>}
        <button className="secondary" type="button" disabled={busy} onClick={() => {setNode(selectedNode); setEdge(null);}}>ノードを編集</button>
        <button className="secondary" type="button" disabled={busy || Boolean(graph!.edges.find(e => e.from === selectedNode.id || e.to === selectedNode.id))} onClick={() => void save(graph!.nodes.filter(n => n.id !== selectedNode.id), graph!.edges, () => setFocus(null))}>ノードを削除</button>
      </div>
      <ul>{shown!.edges.filter(e => e.from === selectedNode.id || e.to === selectedNode.id).map(e => <li key={e.id}><button type="button" className="secondary" onClick={() => setFocus({type: 'edge', id: e.id})}>{label(e.from)} → {label(e.to)} ／ {statuses[e.status]}</button></li>)}</ul>
    </div>}
    {selectedEdge && <div className="bz-detail">
      <h3>{label(selectedEdge.from)} → {label(selectedEdge.to)}</h3>
      <p>{relations[selectedEdge.relation]} · <span className={`bz-${selectedEdge.status}`}>{statuses[selectedEdge.status]}</span> {selectedEdge.reason}</p>
      <ul>{selectedEdge.evidence.map(p => <li key={p.evidenceId}>{p.side === 'business' ? '業務側' : '実装側'} · {p.startLine}–{p.endLine} 行 · <code>{p.evidenceId}</code>{onEvidence && <button type="button" className="secondary" onClick={() => onEvidence(p.sourceId, p.startLine, p.endLine)}>原文を表示</button>}</li>)}</ul>
      {selectedEdge.structureCandidateId && <p className="bz-meta">構造索引由来 · <code>{selectedEdge.structureCandidateId}</code></p>}
      {(selectedEdge.statementRefs ?? []).filter(r=>!scoped||currentRef(r)).map(r => <p key={`${r.workflowRevision}:${r.statementId}`}>設計記述: {r.statementId}（改訂 {r.workflowRevision}） <button type="button" className="secondary" disabled={busy} onClick={() => inspectStatement(r)}>固定改訂の記述を表示</button></p>)}
      {inspected && selectedEdge.statementRefs?.some(r => (!scoped||currentRef(r)) && r.workflowRevision === inspected.revision && r.statementId === inspected.id) &&
        <div className="bz-statement"><strong>固定改訂 {inspected.revision} · {inspected.id}</strong><p>{inspected.text}</p><a href="#review">草案・レビューへ</a></div>}
      <div className="bz-actions">
        <button className="secondary" type="button" disabled={busy} onClick={() => {setEdge(selectedEdge); setProof(newProof()); setNode(null);}}>関係を編集</button>
        <button className="secondary" type="button" disabled={busy} onClick={() => void save(graph!.nodes, graph!.edges.filter(e => e.id !== selectedEdge.id), () => setFocus(null))}>関係を削除</button>
      </div>
    </div>}
    {node && <form className="bz-editor" onSubmit={writeNode}><h3>ノードを編集</h3>
      <label>業務名称<input required maxLength={100} value={node.label} onChange={e => setNode({...node, label: e.target.value})}/></label>
      <label>分類<select value={node.kind} onChange={e => setNode({...node, kind: e.target.value as Kind})}>{Object.entries(kinds).map(([k,v]) => <option key={k} value={k}>{v}</option>)}</select></label>
      <label>説明<textarea maxLength={500} value={node.description} onChange={e => setNode({...node, description: e.target.value})}/></label>
      <div className="bz-actions"><button disabled={busy}>ノードを保存</button><button type="button" className="secondary" disabled={busy} onClick={() => setNode(null)}>取り消す</button></div>
    </form>}
    {edge && <form className="bz-editor" onSubmit={writeEdge}><h3>関係を編集</h3>
      <div className="bz-columns">
        <label>起点<select disabled={Boolean(edge.structureCandidateId)} value={edge.from} onChange={e => setEdge({...edge, from: e.target.value})}>{graph?.nodes.map(n => <option key={n.id} value={n.id}>{n.label}（{kinds[n.kind]}）</option>)}</select></label>
        <label>終点<select disabled={Boolean(edge.structureCandidateId)} value={edge.to} onChange={e => setEdge({...edge, to: e.target.value})}>{graph?.nodes.map(n => <option key={n.id} value={n.id}>{n.label}（{kinds[n.kind]}）</option>)}</select></label>
        <label>関係<select disabled={Boolean(edge.structureCandidateId)} aria-label="関係" value={edge.relation} onChange={e => setEdge({...edge, relation: e.target.value as Relation})}>{Object.entries(relations).map(([k,v]) => <option key={k} value={k}>{v}</option>)}</select></label>
        <label>確認区分<select value={edge.status} onChange={e => setEdge({...edge, status: e.target.value as Status, statementRefs: e.target.value === 'observed' ? edge.statementRefs : []})}>{Object.entries(statuses).map(([k,v]) => <option key={k} value={k}>{v}</option>)}</select></label>
      </div>
      <label>理由・確認事項<textarea required={edge.status !== 'observed' || Boolean(edge.structureCandidateId)} value={edge.reason} maxLength={500} onChange={e => setEdge({...edge, reason: e.target.value})}/></label>
      <fieldset className="bz-proof"><legend>固定版の根拠</legend>
        <div className="bz-columns">
          <label>根拠の側<select value={proof.side} onChange={e => setProof({...proof, side: e.target.value as Proof['side']})}><option value="business">業務資料</option><option value="implementation">実装資料</option></select></label>
          {selectedEvidence && <button type="button" className="secondary" onClick={() => attach({evidenceId: selectedEvidence.evidenceId, sourceId: selectedEvidence.file.sourceId, startLine: selectedEvidence.startLine, endLine: selectedEvidence.endLine, side: proof.side})}>表示中の根拠を追加</button>}
          <label>Evidence ID<input pattern={idPattern} value={proof.evidenceId} onChange={e => setProof({...proof, evidenceId: e.target.value})}/></label>
          <label>Source ID<input pattern={idPattern} value={proof.sourceId} onChange={e => setProof({...proof, sourceId: e.target.value})}/></label>
          <label>根拠の開始行<input type="number" min="1" value={proof.startLine} onChange={e => setProof({...proof, startLine: Number(e.target.value)})}/></label>
          <label>根拠の終了行<input type="number" min="1" value={proof.endLine} onChange={e => setProof({...proof, endLine: Number(e.target.value)})}/></label>
        </div>
        <button type="button" className="secondary" onClick={() => attach(proof)}>指定した根拠を追加</button>
        <ul>{edge.evidence.map(p => <li key={p.evidenceId}>{p.side === 'business' ? '業務側' : '実装側'} · {p.startLine}–{p.endLine} 行 · <code>{p.evidenceId}</code> <button type="button" className="secondary" disabled={Boolean(edge.structureCandidateId)} onClick={() => setEdge({...edge, evidence: edge.evidence.filter(e => e.evidenceId !== p.evidenceId), statementRefs: []})}>取り外す</button></li>)}</ul>
      </fieldset>
      {edge.status === 'observed' && <fieldset className="bz-proof"><legend>設計記述との関連</legend>
        <p>関係と共通する固定版の根拠を持つ記述だけを関連付けます。</p>
        <button type="button" className="secondary" disabled={busy} onClick={() => void loadDraft()}>現在の草案を確認</button>
        {workflow && <><p>参照する作業改訂：{workflow.revision}</p>
          <label>関連する設計記述<select value={statementId} onChange={e => selectStatement(e.target.value)}>
            <option value="">選択してください</option>
            {selectableStatements.map(s => <option key={s.id} value={s.id}>{s.id} · {s.text.slice(0,60)}</option>)}
          </select></label>
          {!selectableStatements.length && <p>共通する根拠付き記述はありません。</p>}
          <button type="button" className="secondary" disabled={!statementId || (edge.statementRefs?.length ?? 0) >= 8} onClick={attachStatement}>設計記述を関連付ける</button>
        </>}
        <ul>{(edge.statementRefs ?? []).map(r=><li key={`${r.workflowRevision}:${r.statementId}`}>{r.statementId}（改訂 {r.workflowRevision}） <button type="button" className="secondary" onClick={() => setEdge({...edge,statementRefs:edge.statementRefs?.filter(x => x !== r)})}>記述の関連を外す</button></li>)}</ul>
      </fieldset>}
      <div className="bz-actions"><button disabled={busy}>関係を保存</button><button type="button" className="secondary" disabled={busy} onClick={() => setEdge(null)}>取り消す</button></div>
    </form>}
  </section>;
}

function Diagram({data, focus, onFocus}: {data: GraphView; focus: {type: 'node' | 'edge'; id: string} | null; onFocus: (value: NonNullable<typeof focus>) => void}) {
  const marker = useId().replace(/[^a-zA-Z0-9_-]/g, '');
  const perRow = 3, cellWidth = 262, cellHeight = 105, width = 800, nodeWidth = 178;
  const columns = Math.min(perRow, data.nodes.length);
  const left = (width - columns * cellWidth) / 2 + cellWidth / 2;
  const height = Math.max(150, Math.ceil(data.nodes.length / perRow) * cellHeight + 30);
  const positions = new Map(data.nodes.map((n,i) => [
    n.id, {x: left + (i % perRow) * cellWidth, y: 62 + Math.floor(i/perRow) * cellHeight},
  ]));
  const keyPress = (event: React.KeyboardEvent<SVGGElement>, type: 'node' | 'edge', id: string) => {
    if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); onFocus({type, id}); }
  };
  return <div className="bz-canvas"><svg viewBox={`0 0 ${width} ${height}`} role="group" aria-label="業務グラフ：ノードと関係">
    <defs>{Object.keys(statuses).map(status => <marker key={status} id={`${marker}-${status}`} markerWidth="8" markerHeight="8" refX="7" refY="4" orient="auto"><path className={`bz-arrow bz-${status}`} d="M 0 0 L 8 4 L 0 8 z"/></marker>)}</defs>
    {data.edges.map(e => {
      const a = positions.get(e.from), b = positions.get(e.to);
      if (!a || !b) return null;
      const lateral = a.y === b.y;
      const dx = Math.sign(b.x-a.x), dy = Math.sign(b.y-a.y);
      const x1 = a.x + (lateral ? dx * (nodeWidth/2+2) : 0), y1 = a.y + (lateral ? 0 : dy*26);
      const x2 = b.x - (lateral ? dx * (nodeWidth/2+3) : 0), y2 = b.y - (lateral ? 0 : dy*27);
      const bend = lateral ? Math.max(30, Math.abs(x2 - x1) / 3) : 35;
      const cx = (x1+x2)/2 + (lateral ? 0 : bend), cy = (y1+y2)/2 - (lateral ? bend : 0);
      const d = `M ${x1} ${y1} Q ${cx} ${cy} ${x2} ${y2}`;
      return <g key={e.id} className={`bz-link bz-${e.status} ${focus?.id === e.id ? 'is-current' : ''}`} role="button" tabIndex={0} aria-label={`${data.nodes.find(n=>n.id===e.from)?.label}から${data.nodes.find(n=>n.id===e.to)?.label}：${relations[e.relation]}（${statuses[e.status]}）`} onClick={() => onFocus({type:'edge', id:e.id})} onKeyDown={ev => keyPress(ev,'edge',e.id)}>
        <path className="bz-target" d={d}/><path className="bz-route" d={d} markerEnd={`url(#${marker}-${e.status})`}/><circle cx={(x1+x2)/4+cx/2} cy={(y1+y2)/4+cy/2} r={5}/><title>{relations[e.relation]}（{statuses[e.status]}）</title>
      </g>;
    })}
    {data.nodes.map(n => {
      const p = positions.get(n.id)!;
      const shortLabel = Array.from(n.label).slice(0, 11).join('') + (Array.from(n.label).length > 11 ? '…' : '');
      return <g key={n.id} className={`bz-node bz-kind-${n.kind} ${focus?.id === n.id ? 'is-current' : ''}`} role="button" tabIndex={0} aria-label={`${n.label}：${kinds[n.kind]}`} transform={`translate(${p.x},${p.y})`} onClick={() => onFocus({type:'node', id:n.id})} onKeyDown={ev => keyPress(ev,'node',n.id)}>
        <rect x={-nodeWidth/2} y={-25} width={nodeWidth} height="50" rx="9"/><text textAnchor="middle" y="-4" className="bz-node-kind">{kinds[n.kind]}</text><text textAnchor="middle" y="14">{shortLabel}</text><title>{n.label}</title>
      </g>;
    })}
  </svg></div>;
}
