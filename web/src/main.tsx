import {VersionDiff} from './VersionDiff';
import {readIntent,saveIntent,clearIntent,type StartIntent} from './StartIntent';
import { StrictMode, useEffect, useRef, useState, type FormEvent, type MouseEvent } from 'react';
import { createRoot } from 'react-dom/client';
import './style.css';
import './studio.css';
import RunReview from './RunReview';
import BusinessGraph from './BusinessGraph';
import BusinessModel from './BusinessModel';
import SourceStructure from './SourceStructure';
import IndexedSearch from './IndexedSearch';
import { ArchiveImport } from './ArchiveImport';
import { RepositoryImport } from './RepositoryImport';
import { blankVcs, readVcs, VcsOrigins, VcsSource, type VcsOrigin } from './VcsSource';
import {AgentSetup} from './LocalAgent';
import RestorationOverview from './RestorationOverview';
import ProjectBook, {getGeneration, type Generation, type GenerationPhase} from './ProjectBook';
import {Guide, Icon} from './StudioGuide';
import ImportPreview from './ImportPreview';
import './finish.css';
import './first-use.css';

type Source = { sourceId: string; sourceSetId: string; relativePath: string; bytes: number; lines: number; contentHash: string };
type Snapshot = { snapshotId: string; files: Source[]; excluded?: Excluded[]; vcsOrigins?: VcsOrigin[] };
type Excluded = { sourceSetId: string; relativePath: string; reason: keyof typeof exclusionLabels };
const exclusionLabels = { unsupported: '対象外', non_utf8_or_unreadable: 'UTF-8 ではない、または読取不可', too_large: '1 MiB 超', binary: 'バイナリ' };
type Input = { sourceSetId: string; relativePath: string; text: string };
type DocumentLine = { line:number; locator:{kind:string; sheet?:string; cell?:string; paragraph?:number; page?:number; textLine?:number}; text:string };
type Evidence = { evidenceId: string; snapshotId: string; file: Source; startLine: number; endLine: number; excerptHash: string; excerpt: string; documentLines?:DocumentLine[] };
type CaseHeader = {caseId:string;title:string;initialSnapshotId:string};
type CaseView = CaseHeader & {snapshotIds:string[];runIds:string[]};
type FrozenScope = {runId:string; caseId:string; snapshotId:string; planRevision:string; sourceSetIds:string[]; businessDocumentIds?:string[]};
type Run = { runId: string; state: 'scope_frozen'; caseId?:string; bookPlanRevision?:string; input: { snapshotId: string; target: string } };

const ROOT = '/api/v1/projects/workspace';
const extensions = /\.(java|cs|ts|tsx|js|mjs|cjs|jsx|vue|jsp|jspx|xml|html|json|yaml|yml|properties|sql|ddl|md|txt|rs|go|py|rb|php|kt|scala|groovy|sh|ksh|job|bat|ps1|toml|ini|cfg|vb|c|cpp|h|hpp|css|csv|tsv|gradle|kts|mod|sln|csproj|fsproj|vbproj|tf|graphql|proto)$/i;
const namedInputs = /^(?:Dockerfile(?:[._-][a-z0-9][a-z0-9._-]*)?|Makefile|Gemfile|Rakefile|Jenkinsfile|Procfile)$/i;
const ignored = /(^|\/)(\.git|node_modules|\.svn|target|\.genzu)(\/|$)/;
const MAX_FILES = 8000, MAX_FILE = 1024 * 1024, MAX_TOTAL = 64 * 1024 * 1024;
const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

async function api<T>(path: string, body?: object): Promise<T> {
  const res = await fetch(ROOT + path, {
    headers: { 'X-Genzu-Local': '1', ...(body ? { 'Content-Type': 'application/json' } : {}) },
    ...(body ? { method: 'POST', body: JSON.stringify(body) } : {}),
  });
  const data = await res.json().catch(() => null);
  if (!res.ok) throw Error(data?.message ?? `リクエスト失敗（HTTP ${res.status}）`);
  return data as T;
}
const short = (id: string) => id.slice(0, 12);
const sources = [{id:'local',title:'フォルダー・ファイル'},{id:'repository',title:'リポジトリ URL'},{id:'archive',title:'ZIP'}] as const;
type SourceEntry = typeof sources[number]['id'];
const folderAttributes = { webkitdirectory: '', directory: '' };
const fileKey = (f: Pick<Input, 'sourceSetId' | 'relativePath'>) => `${f.sourceSetId}\0${f.relativePath}`;

type Workspace = 'overview'|'intake'|'profile'|'book'|'review'|'deliver'|'model'|'graph'|'structure'|'evidence'|'agent';
const workspaceNames:Record<Workspace,string> = {
  overview:'復元と引継ぎ',intake:'資料・生成範囲',profile:'システム鳥瞰・生成計画',book:'AI 調査',
  review:'証拠・文書レビュー',deliver:'引継ぎパッケージ',model:'業務本体',graph:'業務関係図',structure:'実装構造',evidence:'原文と根拠',agent:'Agent 連携',
};
function workspaceFor(hash:string,query=location.search):Workspace {
  const key=hash.slice(1);
  if(key.startsWith('rr-'))return 'review';
  if(key.startsWith('graph-'))return 'graph';
  if(key==='run')return 'intake';
  if(key==='source-structure')return 'structure';
  if(key==='agent-setup')return 'agent';
  if(Object.prototype.hasOwnProperty.call(workspaceNames,key))return key as Workspace;
  return new URLSearchParams(query).has('run')?'book':'intake';
}
function focusFromURL():string {
  const id=new URLSearchParams(location.search).get('focus');
  return id && /^[a-zA-Z0-9_.:-]{1,128}$/.test(id)?id:'';
}
function ProofExcerpt({evidence}:{evidence:Evidence}) {
  return <div className="quote">
    <p><strong>{evidence.file.relativePath}</strong> · 固定版 {short(evidence.snapshotId)} · {evidence.startLine}–{evidence.endLine} 行</p>
    {evidence.documentLines?.length ? <ul className="hits">{evidence.documentLines.map(row=><li key={row.line}>
      <strong>{row.locator.kind==='cell' ? `${row.locator.sheet}!${row.locator.cell}` : row.locator.kind==='paragraph' ? `段落 ${row.locator.paragraph}` : `ページ ${row.locator.page}${row.locator.textLine ? ` · 抽出行 ${row.locator.textLine}` : ''}`}</strong>
      <pre>{row.text}</pre>
    </li>)}</ul> : <pre>{evidence.excerpt}</pre>}
    <details><summary>根拠を識別する値</summary><p>Evidence <code>{evidence.evidenceId}</code></p><p>SHA-256 <code>{evidence.excerptHash}</code></p></details>
  </div>;
}

// Only a change of resource requires reloading. Keep unsaved edits across tabs.
function resourceKey() {
  const params=new URLSearchParams(location.search);
  return JSON.stringify(['run','snapshot','case'].map(key=>params.get(key)));
}
function App() {
  const resource=useRef(resourceKey());
  const [caseQuery,setCaseQuery]=useState('');
  const [caseError,setCaseError]=useState(false);
  const [caseRefresh,setCaseRefresh]=useState(0);
  const [review,setReview]=useState<{runId:string;draft:boolean;formal:boolean;limited:boolean}>();
  const [workspace,setWorkspace]=useState<Workspace>(()=>workspaceFor(location.hash));
  const [projectTitle,setProjectTitle]=useState('');
  useEffect(()=>{document.title=workspaceNames[workspace]+' ｜ Genzu';},[workspace]);
  const [focusStatement,setFocusStatement]=useState(focusFromURL);
  const [caseId,setCaseId]=useState<string>();
  const [caseList,setCaseList]=useState<CaseHeader[]>([]);
  const [caseHistory,setCaseHistory]=useState<CaseView>();
  useEffect(()=>{
    let active=true;
    setCaseError(false);
    api<CaseHeader[]>('/cases').then(list=>{
      if(!Array.isArray(list))throw Error();
      if(active)setCaseList(list);
    }).catch(()=>{if(active)setCaseError(true);});
    return()=>{active=false;};
  },[caseId,caseRefresh]);
  const [previewRevision,setPreviewRevision]=useState<string>();
  const [peek,setPeek]=useState(false);
  const [peekError,setPeekError]=useState('');
  const [peekLoading,setPeekLoading]=useState(false);
  const proofDialog=useRef<HTMLDialogElement>(null);
  const proofRequest=useRef(0);
  const startingBook=useRef(false);
  const [pendingStart,setPendingStart]=useState<StartIntent|null>(null);
  const [versionCase,setVersionCase]=useState<string>();
  const previousFocus=useRef<HTMLElement|null>(null);
  const navHeading=useRef<HTMLHeadingElement>(null);
  useEffect(()=>{
    function hashChanged() {
      setMessage('');
      if(resource.current!==resourceKey()){location.reload();return;}
      setWorkspace(workspaceFor(location.hash));setFocusStatement(focusFromURL());}
    window.addEventListener('hashchange',hashChanged);
    window.addEventListener('popstate',hashChanged);
    return ()=>{window.removeEventListener('hashchange',hashChanged);window.removeEventListener('popstate',hashChanged);};
  },[]);
  function go(next:Workspace,hash=next as string,replace=false) {
    const url=new URL(location.href);url.hash=hash;
    if(replace)history.replaceState(history.state,'',url);
    else if(url.href!==location.href)history.pushState(history.state,'',url);
    resource.current=resourceKey();
    setMessage('');
    setWorkspace(next);
    window.scrollTo(0,0);
    requestAnimationFrame(()=>navHeading.current?.focus({preventScroll:true}));
  }
  function setReviewFocus(id:string) {
    const url=new URL(location.href);
    if(id)url.searchParams.set('focus',id);else url.searchParams.delete('focus');
    history.replaceState(history.state,'',url);
    setFocusStatement(id);
  }
  useEffect(()=>{
    const element=proofDialog.current;
    if(peek && element && !element.open)element.showModal();
    if(!peek && element?.open)element.close();
  },[peek]);

  const [sourceEntry,setSourceEntry]=useState<SourceEntry>('local');
  const [queued, setQueued] = useState<Input[]>([]);
  const [sourceSet, setSourceSet] = useState('source-01');
  const [vcs, setVcs] = useState(blankVcs);
  const [queuedOrigins, setQueuedOrigins] = useState<VcsOrigin[]>([]);
  const [skipped, setSkipped] = useState<Excluded[]>([]);
  const currentCase=caseId??caseHistory?.caseId;
  const unsaved=useRef({repository:false,archive:false});
  // Keep drafts on tab changes and failed requests, never across cases. Only
  // reset after the new case has actually opened and the user agreed to leave.
  useEffect(()=>{
    setQueued([]);setSkipped([]);setQueuedOrigins([]);setVcs(blankVcs);setSourceSet('source-01');
    unsaved.current={repository:false,archive:false};
  },[currentCase]);
  function allowCaseChange(destination?:string,submitting?:SourceEntry){
    if(currentCase===destination)return true;
    const otherDraft=(submitting!=='local' && (queued.length||skipped.length||vcs.system))
      || (submitting!=='repository' && unsaved.current.repository)
      || (submitting!=='archive' && unsaved.current.archive);
    return !otherDraft || window.confirm('案件を切り替えると、未保存のファイル選択・版の設定・ZIP・URL は破棄されます。切り替えますか？\nキャンセルすると、選択を残したまま現在の案件に戻れます。');
  }
  const [lookupId, setLookupId] = useState(() => new URLSearchParams(location.search).get('run') ?? '');
  const [roots, setRoots] = useState<string[]>([]);
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [selection, setSelection] = useState<Source | null>(null);
  const [extendDocument, setExtendDocument] = useState(false);
  const addingDocument=Boolean(extendDocument && snap?.excluded);
  const documentGroups=new Set(addingDocument?[...(snap?.files??[]),...(snap?.excluded??[])].map(f=>f.sourceSetId):[]);
  let docNumber=1;
  while(documentGroups.has('docs-'+String(docNumber).padStart(2,'0')))docNumber++;
  const docGroup='docs-'+String(docNumber).padStart(2,'0');
  const [evidence, setEvidence] = useState<Evidence | null>(null);
  const [start, setStart] = useState(1), [end, setEnd] = useState(1);
  const [target, setTarget] = useState('');
  const [run, setRun] = useState<Run | null>(null);
  const [bookGroups, setBookGroups] = useState<string[]>([]);
  const [businessDocs,setBusinessDocs] = useState<string[]>([]);
  const [docFilter,setDocFilter] = useState('');
  const selectableDocs=(snap?.files??[]).filter(f=>
    (!bookGroups.length||bookGroups.includes(f.sourceSetId)) &&
    /\.(md|adoc|rst|txt|docx?|xlsx?|pdf|rtf)$/i.test(f.relativePath) &&
    !/(^|\/)(tests?|__tests__|spec|fixtures?|testdata)\/|(?:^|\/)requirements\.txt$|(?:\.test\.|\.spec\.|test_)[^/]*$/i.test(f.relativePath));
  const selectedDocs=selectableDocs.filter(f=>businessDocs.includes(f.sourceId)).map(f=>f.sourceId);
  const matchingDocs=selectableDocs.filter(f=>[f.sourceSetId,f.relativePath].some(v=>v.toLowerCase().includes(docFilter.trim().toLowerCase())));
  const [bookRetryRun, setBookRetryRun] = useState<Run | null>(null);
  const [bookInitial, setBookInitial] = useState<Generation | null>(null);
  const [bookPhase, setBookPhase] = useState<GenerationPhase | undefined>();
  const [message, setMessage] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    api<string[]>('/snapshots').then(list => { if(active) setRoots(list); })
      .catch(e => { if(active) setError(String(e.message)); });
    return () => { active = false; };
  }, []);
  async function handling(f: () => Promise<void>) {
    setBusy(true); setError(''); setMessage('');
    try { await f(); }
    catch (e) { setError(e instanceof Error ? e.message : '操作に失敗しました'); }
    finally { setBusy(false); }
  }
  function showSnapshot(s: Snapshot, navigate=true, retainedCase?:string, restore=true) {
    ++proofRequest.current; setPeek(false);setPeekLoading(false);setPeekError('');
    setCaseId(retainedCase);setVersionCase(undefined);
    setCaseHistory(record=>retainedCase && record?.caseId===retainedCase?record:undefined);
    const pending=restore?readIntent(s.snapshotId,retainedCase):null;
    setPendingStart(pending);
    setProjectTitle(pending?.title??'');setTarget(pending?.target??'');
    if(snap?.snapshotId!==s.snapshotId)setPreviewRevision(undefined);
    setSnap(s); setExtendDocument(Boolean(s.excluded)); setEvidence(null); setRun(null); setSelection(null); setStart(1); setEnd(1);
    setBookRetryRun(null); setBookInitial(null); setBookPhase(undefined); setBookGroups(pending?.groups??[]); setBusinessDocs(pending?.documents??[]); setDocFilter('');
    if(navigate){
      const url=new URL(location.href);
      url.searchParams.delete('run');url.searchParams.delete('focus');
      if(retainedCase)url.searchParams.set('case',retainedCase);
      else url.searchParams.delete('case');
      url.searchParams.set('snapshot',s.snapshotId);url.hash='profile';
      history.pushState(history.state,'',url);
      setFocusStatement('');go('profile', 'profile', true);
    }
  }
  function selectFile(f: Source, line = 1) {
    setSelection(f); setEvidence(null); setStart(line); setEnd(line);
  }
  async function collect(files: File[]) {
    if (!/^[a-zA-Z0-9_-]{1,64}$/.test(sourceSet)) throw Error('ソース群 ID は英数字、_、- の 1～64 文字です。');
    const origin = readVcs(vcs, sourceSet);
    if (queuedOrigins.some(x=>x.sourceSetId===sourceSet) ||
        (origin && [...queued,...skipped].some(x=>x.sourceSetId===sourceSet))) {
      throw Error('版を付けるソース群は一度に選択してください。別のソース群 ID を使うか、選択をクリアしてください。');
    }
    if (files.length > 20_000) throw Error('選んだフォルダーが大きすぎます。対象を絞ってください。');
    const keys = new Set(queued.map(fileKey)), next: Input[] = [];
    const rejected = new Map(skipped.map(x => [fileKey(x), x]));
    let bytes = queued.reduce((n,x) => n + new TextEncoder().encode(x.text).length, 0);
    let duplicates=0,ignoredFiles=0;
    for (const file of files) {
      const relativePath = file.webkitRelativePath || file.name;
      // Never inventory repository internals or dependency/build directories.
      if (ignored.test(relativePath) || /(^|\/)(?:\.env(?:\..+)?|id_rsa|id_ed25519|[^/]+\.(?:pem|p12|key|jks))$/i.test(relativePath)) {ignoredFiles++;continue;}
      const entry = { sourceSetId: sourceSet, relativePath };
      const k = fileKey(entry);
      if (keys.has(k)) {duplicates++;continue;}
      const reject = (reason: Excluded['reason']) => rejected.set(k, {...entry, reason});
      if (!extensions.test(relativePath) && !namedInputs.test(relativePath.split('/').at(-1)??'')) { reject('unsupported'); continue; }
      if (file.size > MAX_FILE) { reject('too_large'); continue; }
      let text: string;
      try { text = decoder.decode(await file.arrayBuffer()); }
      catch { reject('non_utf8_or_unreadable'); continue; }
      if (text.includes('\0')) { reject('binary'); continue; }
      if (queued.length + next.length >= MAX_FILES || bytes + file.size > MAX_TOTAL)
        throw Error('取込上限（8,000 ファイル、合計 64 MiB）を超えます。この選択は追加していません。');
      bytes += file.size; keys.add(k); rejected.delete(k); next.push({ ...entry, text });
    }
    if (rejected.size > MAX_FILES) throw Error('除外ファイル数の上限（8,000 件）を超えます。この選択は追加していません。');
    if(!next.length&&!rejected.size&&!queued.length)throw Error('取込対象がありません。ソースコードを含むフォルダーを選んでください。');
    if (origin && !next.length) throw Error('選択した版に索引できるファイルがありません。');
    if (origin) setQueuedOrigins([...queuedOrigins,origin]);
    setQueued([...queued, ...next]); setSkipped([...rejected.values()]);
    setMessage(`${next.length} 件追加 · 除外は全選択で ${rejected.size} 件${duplicates?" · 同じパスの "+duplicates+" 件は追加せず、先に選んだ内容を保持しました。":""}${ignoredFiles?" · 管理ファイルなど "+ignoredFiles+" 件は対象外です。":""}`);
  }
  async function importNow() {
    if(!allowCaseChange(versionCase,'local'))return;
    const s = await api<Snapshot>('/snapshots', { files: queued, excluded: skipped, vcsOrigins: queuedOrigins });
    showSnapshot(s,true,versionCase); setQueued([]); setSkipped([]); setQueuedOrigins([]); setVcs(blankVcs);
    setRoots(previous => [...new Set([...previous, s.snapshotId])]);
    setMessage('固定版を保存しました。');
  }
  function imported(s: Snapshot, merged: boolean) {
    unsaved.current.archive=false;
    showSnapshot(s,true,merged?caseId:versionCase);
    setRoots(previous => [...new Set([...previous, s.snapshotId])]);
    setMessage('ZIP の資料を固定版に保存しました。');
  }
  const readPath=run?`/runs/${run.runId}/read`:`/snapshots/${snap?.snapshotId}/read`;
  function openEvidence(sourceId: string, startLine: number, endLine: number) {
    const f = evidenceFiles.find(x => x.sourceId === sourceId);
    if (!f || !snap) return;
    selectFile(f, startLine); setEnd(endLine);
    const key=++proofRequest.current;
    previousFocus.current=document.activeElement instanceof HTMLElement?document.activeElement:null;
    setPeek(true);setPeekLoading(true);setPeekError('');
    void api<Evidence>(readPath,{sourceId,startLine,endLine}).then(next=>{
      if(key!==proofRequest.current)return;
      if(next.snapshotId!==snap.snapshotId||next.file.sourceId!==sourceId)throw Error('根拠が選択した固定版と一致しません。');
      setEvidence(next);
    }).catch(e=>{if(key===proofRequest.current)setPeekError(e instanceof Error?e.message:'原文を取得できません。');})
      .finally(()=>{if(key===proofRequest.current)setPeekLoading(false);});
  }
  async function importDocument(file: File) {
    if (queued.length || skipped.length) throw Error('先に選択中のソースを固定版として保存してください。');
    if (file.size > MAX_FILE) throw Error('資料の上限は 1 MiB です。');
    if(!allowCaseChange(addingDocument?caseId:undefined))return;
    const query = new URLSearchParams({name:file.name});
    if (addingDocument && snap) query.set('baseSnapshotId',snap.snapshotId);
    const res = await fetch(`${ROOT}/document/${encodeURIComponent(docGroup)}?${query}`, {
      method:'POST', headers:{'X-Genzu-Local':'1','Content-Type':'application/octet-stream'}, body:file,
    });
    const data = await res.json().catch(() => null);
    if (!res.ok) throw Error(data?.message ?? `資料の取込に失敗しました（HTTP ${res.status}）`);
    showSnapshot(data as Snapshot,true,addingDocument?caseId:undefined);
    setRoots(previous => [...new Set([...previous, (data as Snapshot).snapshotId])]);
    setMessage('設計資料を固定版に保存しました。抽出位置から根拠を確認できます。');
  }
  async function read(e: FormEvent) {
    e.preventDefault();
    if (!snap || !selection || !evidenceFiles.some(f=>f.sourceId===selection.sourceId)) return;
    setEvidence(null);
    await handling(async () => setEvidence(await api<Evidence>(readPath, {
      sourceId: selection.sourceId, startLine: start, endLine: end,
    })));
  }
  async function freeze(e: FormEvent) {
    e.preventDefault();
    if (!snap || !allowCaseChange()) return;
    await handling(async () => {
      const next = await api<Run>('/runs', { snapshotId: snap.snapshotId, target, idempotencyKey: crypto.randomUUID() });
      setRun(next); setLookupId(next.runId); setBookRetryRun(null); setBookInitial(null); setBookPhase(undefined);
      setBookGroups([]);setBusinessDocs([]);setPendingStart(null);setVersionCase(undefined);
      const url=new URL(location.href);url.searchParams.set('run',next.runId);url.searchParams.delete('snapshot');url.searchParams.delete('case');setCaseId(undefined);setCaseHistory(undefined);
      history.replaceState(history.state,'',url);
      resource.current=resourceKey();
      setMessage('調査範囲を固定しました。Run ID をローカル Agent に渡せます。');
    });
  }

  const needsRegistration=Boolean(caseId && snap && !run && !caseHistory?.snapshotIds.includes(snap.snapshotId));
  async function startBook() {
    if (!snap || busy || startingBook.current) return;
    if(!caseId && !bookRetryRun && !allowCaseChange('new-case'))return;
    startingBook.current=true;
    const fixed = snap;
    await handling(async () => {
      const intent:StartIntent=pendingStart??{
        snapshotId:fixed.snapshotId,caseId,title:projectTitle.trim(),target:target.trim(),
        groups:bookGroups,documents:selectedDocs,revision:selectedDocs.length?undefined:previewRevision,key:crypto.randomUUID()
      };
      if(!bookRetryRun){
        saveIntent(intent);
        setPendingStart(intent);
      }
      const body={
        snapshotId:fixed.snapshotId,target:intent.target||'固定資料の全範囲',idempotencyKey:intent.key,
        studio:{sourceSetIds:intent.groups,caseId:intent.caseId,
          ...(intent.documents.length?{businessDocumentIds:intent.documents}:{}),
          ...(intent.revision?{planRevision:intent.revision}:{})},
      };
      if(!intent.caseId && intent.title && !bookRetryRun){
        const record=await api<CaseHeader>('/cases',{title:intent.title,snapshotId:fixed.snapshotId,idempotencyKey:intent.key});
        if(record.initialSnapshotId!==fixed.snapshotId || !record.caseId)throw Error('案件と固定版の対応を確認できません。');
        body.studio.caseId=record.caseId;
      }
      if(caseId && needsRegistration){
        // Re-read before retrying in case the previous response was lost.
        let record=await api<CaseView>(`/cases/${caseId}`);
        if(!record.snapshotIds.includes(fixed.snapshotId)){
          record=await api<CaseView>(`/cases/${caseId}/snapshots`,{snapshotId:fixed.snapshotId});
        }
        if(record.caseId!==caseId || !record.snapshotIds.includes(fixed.snapshotId))
          throw Error('固定版の案件登録を確認できません。もう一度お試しください。');
        setCaseHistory(record);
      }
      const next=bookRetryRun?.input.snapshotId===fixed.snapshotId?bookRetryRun:await api<Run>('/runs',body);
      if(!next?.runId || next.input?.snapshotId!==fixed.snapshotId || (body.studio.caseId && next.caseId!==body.studio.caseId))
        throw Error('回答の案件または固定版を確認できません。同じ依頼で再試行してください。');
      setRun(next); setLookupId(next.runId); setBookRetryRun(next); setBookInitial(null); setBookPhase(undefined);
      // The Run and its immutable selection are durable before generation starts.
      // A reload during a lost/failed response must not start a second Run.
      if(next.caseId && next.bookPlanRevision){
        setCaseId(next.caseId);
        history.replaceState(history.state,'',`/?run=${encodeURIComponent(next.runId)}#profile`);
        resource.current=resourceKey();
      }
      clearIntent(intent);setPendingStart(null);
      const plan = await getGeneration(next.runId, {start:true,sourceSetIds:intent.groups});
      if (!plan || plan.snapshotId !== fixed.snapshotId) throw Error('固定版の一式作成計画を確認できません。');
      setBookInitial(plan); setBookPhase(plan.phase); setBookRetryRun(null);
      if(next.caseId)setCaseId(next.caseId);
      history.replaceState(history.state,'',`/?run=${encodeURIComponent(next.runId)}#book`);go('book','book',true);
      setMessage('一式作成の計画を固定しました。「AI 調査」で今回の作業を Claude Code・Codex・Copilot に渡せます。');
    });
    startingBook.current=false;
  }
  function showCaseOnly(){
    setRun(null);setSnap(null);setCaseId(undefined);setBookPhase(undefined);setVersionCase(undefined);setPendingStart(null);
    setBookInitial(null);setBookRetryRun(null);setPreviewRevision(undefined);
    setSelection(null);setEvidence(null);setPeek(false);++proofRequest.current;
    setLookupId('');setFocusStatement('');setTarget('');
  }
  async function openCase(id:string,navigate=true) {
    if(!/^[a-f0-9]{64}$/.test(id))throw Error('復元案件 ID を確認してください。');
    const record=await api<CaseView>(`/cases/${id}`);
    if(record.caseId!==id || !Array.isArray(record.snapshotIds)||!Array.isArray(record.runIds))throw Error('対象の復元案件を確認できません。');
    if(!allowCaseChange(record.caseId))return;
    setCaseHistory(record);
    if(navigate){
      showCaseOnly();
      const url=new URL('/',location.href);url.searchParams.set('case',id);url.hash='overview';
      history.replaceState(history.state,'',url);go('overview','overview',true);
    }
  }
  async function openRun(id: string, navigate=true) {
    if (!/^[a-f0-9]{64}$/.test(id)) throw Error('Run ID を確認してください。');
    const found = await api<Run>(`/runs/${id}`);
    if(found.runId!==id)throw Error('指定した Run と回答が一致しません。');
    // Resolve the immutable Run scope before mounting review/search. A slow
    // generation poll must not temporarily expose other groups in the Snapshot.
    const [saved,access]=await Promise.all([
      api<Snapshot>(`/snapshots/${found.input.snapshotId}`),api<Snapshot>(`/runs/${id}/sources`)
    ]);
    if(saved.snapshotId!==found.input.snapshotId || access.snapshotId!==saved.snapshotId || !access.files?.length)
      throw Error('この Run の対象資料を確認できません。');
    const groups=[...new Set([...access.files,...(access.excluded??[])].map(f=>f.sourceSetId))].sort();
    if(!allowCaseChange(found.caseId))return;
    showSnapshot(saved,false,found.caseId,false); setRun(found); setCaseId(found.caseId); setLookupId(id);
    setBookGroups(groups);
    if(!navigate && location.hash==='#profile' && found.caseId && found.bookPlanRevision){
      const opened=resource.current;
      const frozen=await api<FrozenScope>(`/runs/${id}/book-plan`);
      if(resource.current!==opened)return;
      if(frozen.runId!==id || frozen.snapshotId!==saved.snapshotId || frozen.caseId!==found.caseId ||
        frozen.planRevision!==found.bookPlanRevision || !frozen.sourceSetIds?.length ||
        JSON.stringify([...frozen.sourceSetIds].sort())!==JSON.stringify(groups))
        throw Error('この Run の保存済み範囲を確認できません。');
      setBookGroups(frozen.sourceSetIds);
      setBusinessDocs(frozen.businessDocumentIds??[]);
      const plan=await getGeneration(id);
      if(resource.current!==opened)return;
      if(!plan)setBookRetryRun(found);
      else if(plan.snapshotId===saved.snapshotId)setBookInitial(plan);
      else throw Error('この Run の固定版が作成計画と一致しません。');
    }
    if(navigate){
      history.replaceState(history.state,'',`/?run=${encodeURIComponent(found.runId)}#book`);setReviewFocus('');go('book','book',true);
    }
  }
  useEffect(() => {
    const params=new URLSearchParams(location.search);
    const id=params.get('run'), snapshot=params.get('snapshot'), existingCase=params.get('case');
    if(id)void handling(()=>openRun(id,false));
    else if(snapshot && /^[a-f0-9]{64}$/.test(snapshot))void handling(async()=>{
      const saved=await api<Snapshot>(`/snapshots/${snapshot}`);
      if(existingCase)await openCase(existingCase,false);
      showSnapshot(saved,false,existingCase??undefined);
    });
    else if(existingCase)void handling(()=>openCase(existingCase,false));
  }, []);
  function closeProof() {setPeek(false);requestAnimationFrame(()=>previousFocus.current?.focus());}
  function chapterNav(event:MouseEvent<HTMLAnchorElement>, next:Workspace,hash?:string){
    if(event.ctrlKey||event.metaKey||event.shiftKey||event.altKey)return;
    event.preventDefault();go(next,hash);
  }
  const sourceGroups = [...new Set(snap?.files.map(file=>file.sourceSetId) ?? [])].sort();

  const selectedGroups=new Set(bookGroups);
  const subset=Boolean(snap && selectedGroups.size && (sourceGroups.some(id=>!selectedGroups.has(id))
    || snap.excluded?.some(file=>!selectedGroups.has(file.sourceSetId))));
  const projected=snap && subset ? {...snap,files:snap.files.filter(f=>selectedGroups.has(f.sourceSetId)),
    excluded:snap.excluded?.filter(f=>selectedGroups.has(f.sourceSetId))} : snap;
  const evidenceFiles=(run?projected:snap)?.files??[];
  const runScope=run && [run.runId,...bookGroups].join(':');
  useEffect(()=>{
    // Manual, unplanned Runs keep the same whole Snapshot. Preserve an
    // already-open quote there, but clear it on a managed or narrowed Run.
    if(!run || (!run.bookPlanRevision && !bookGroups.length))return;
    ++proofRequest.current;
    setSelection(null);setEvidence(null);setPeek(false);setPeekLoading(false);setPeekError('');
  },[runScope]);
  const current=review?.runId===run?.runId ? review : undefined;
  const draft=current?.draft || bookPhase==='assembled';
  const step=current?.formal ? 3 : draft ? 2 : run && !bookRetryRun ? 1 : 0;
  const query=caseQuery.trim().toLocaleLowerCase();
  const matches=caseList.filter(c=>[c.title,c.caseId].some(t=>t.toLocaleLowerCase().includes(query)));
  const progress:{title:string;status:string;to:Workspace}[] = [
    {title:'資料準備',status:snap?'資料を固定済み':'資料を未選択',to:snap?'profile':'intake'},
    {title:'AI 調査',status:draft?'草案作成済み':run?'作業を確認':'未開始',to:run?'book':snap?'profile':'intake'},
    {title:'人のレビュー',status:current?.formal?'照合済み':draft?'草案を確認':'草案待ち',to:run?'review':snap?'profile':'intake'},
    {title:'文書交付',status:current?.formal?'正式交付可能な状態':current?.limited?'限定交付のみ':'交付条件を確認',to:run?'deliver':snap?'profile':'intake'},
  ];
  const workspaceLink=(name:Workspace, hash=name as string)=><a href={'#'+hash}
    aria-current={workspace===name?'page':undefined} onClick={e=>chapterNav(e,name,hash)}>
      <Icon name={name}/>{workspaceNames[name]}
  </a>;
  const preparing = !run || Boolean(bookRetryRun);
  const startLocked=busy||Boolean(pendingStart)||Boolean(bookRetryRun);
  const setupPath = preparing && (workspace==='intake'||workspace==='profile');
  const scopeSize = projected?.files.length;
  const startAction=snap && <>
    {pendingStart && !busy && <div className="rs-banner rs-warn" role="status">
      <strong>前回の作成依頼の結果を確認できません。</strong>
      <p>そのまま開始すると、同じ受付番号で再照会します。すでに作成済みなら、その作業から再開します。</p>
      <details><summary>新しい依頼に変更する場合</summary>
        <p>保存済みの案件を確認してください。前回の依頼が既に受け付けられていると、同じ内容で別の作業が作成される可能性があります。</p>
        <button type="button" className="secondary" onClick={()=>{clearIntent(pendingStart);setPendingStart(null);}}>このタブの再開情報を破棄する</button>
      </details>
    </div>}
    {needsRegistration && caseId && <p>登録先の案件：{caseHistory?.title ?? caseList.find(c=>c.caseId===caseId)?.title ?? short(caseId)}</p>}
    {sourceGroups.length > 1 && (!run || bookRetryRun) && <details className="pb-groups">
      <summary>資料群を絞る（指定なしは全体）</summary>
      <fieldset disabled={startLocked}><legend>対象の資料群</legend>
        {sourceGroups.map(group=><label key={group}><input type="checkbox" checked={bookGroups.includes(group)}
          onChange={e=>{const selected=e.target.checked;setPreviewRevision(undefined);setBookGroups(old=>selected?[...old,group]:old.filter(x=>x!==group));}}/>{group}</label>)}
      </fieldset>
    </details>}
    {selectableDocs.length>0 && (!run || bookRetryRun) && <details className="pb-groups">
      <summary>業務資料の指定（任意）・{selectedDocs.length} 件選択</summary>
      <p>業務の判断基準として使える文書だけを指定します。未指定の文書は参考資料です。ソースだけで復元する場合は選択不要です。作成開始後は変更できません。</p>
      <fieldset disabled={startLocked}><legend>今回の業務資料</legend>
        {selectableDocs.length>20 && <label>資料名で検索<input value={docFilter} onChange={e=>setDocFilter(e.target.value)}/></label>}
        {matchingDocs.slice(0,40).map(f=><div key={f.sourceId} className="rr-document">
          <label><input type="checkbox" checked={businessDocs.includes(f.sourceId)}
            onChange={e=>{const selected=e.target.checked;setBusinessDocs(old=>selected?[...old,f.sourceId]:old.filter(id=>id!==f.sourceId));}}/>
            {f.sourceSetId} / {f.relativePath}</label>
          {!!f.lines && <button type="button" className="secondary" onClick={()=>openEvidence(f.sourceId,1,Math.min(f.lines,20))}>冒頭を確認</button>}
        </div>)}
        {matchingDocs.length>40 && <p>先頭 40 件を表示中。資料名で絞り込んでください。</p>}
        {!matchingDocs.length && <p>該当する資料はありません。</p>}
      </fieldset>
    </details>}
    {run?.caseId&&!bookRetryRun&&<details className="studio-extra">
      <summary>未発見の業務を追加調査する</summary>
      <p>今の範囲で業務が漏れている場合は、<a href="#review" onClick={e=>chapterNav(e,'review')}>照合画面</a>の「見つかった未復元の用例を同じ調査に追加」から補います。</p>
      <p>資料群や調査範囲を変える場合は、現在の Run と交付記録を残し、同じ固定版で別の調査を準備してください。</p>
      <button type="button" className="secondary" disabled={busy} onClick={()=>{showSnapshot(snap,true,run.caseId);if(!readIntent(snap.snapshotId,run.caseId))setTarget(run.input.target)}}>別の調査を準備</button>
    </details>}
    {!run&&!caseId&&<div className="project-fields">
      <label>案件名（任意）<input value={projectTitle} maxLength={100} disabled={startLocked} onChange={e=>setProjectTitle(e.target.value)} placeholder="例　受注管理システム"/></label>
      <label>今回確認する業務（任意）<input value={target} maxLength={160} disabled={startLocked} onChange={e=>setTarget(e.target.value)} placeholder="未入力の場合は資料全体を調査"/></label>
      <small>作成開始時に案件を保存します。案件名を省略すると自動で設定されます。</small>
    </div>}
    {!run&&caseId&&<label>調査対象・追加の確認事項<input value={target} disabled={startLocked} maxLength={160} onChange={e=>setTarget(e.target.value)}/></label>}
    {preparing && <div className="start-scope" aria-live="polite">
      <strong>{bookGroups.length?'選択した資料群：'+bookGroups.join('、'):'すべての資料群'}</strong>
      <span>対象 {scopeSize?.toLocaleString('ja-JP')} 件 · 業務資料の指定 {selectedDocs.length} 件</span>
      {bookRetryRun && <span>対象業務：{bookRetryRun.input.target}</span>}
    </div>}
    {run && !bookRetryRun ? <a className="pb-review-link" href="#book" onClick={e=>chapterNav(e,'book')}>現在の作成状況を開く</a> :
      <button type="button" disabled={busy||(!previewRevision && !bookRetryRun && !pendingStart)} onClick={()=>void startBook()}>{bookRetryRun ? '同じ Run で一式作成を再試行' : needsRegistration ? 'この案件に固定版を登録して一式作成を始める' : '設計書一式の作成を始める'}</button>}
  </>;
  return <div className="shell studio">
    <aside className="rail">
      <div className="logo"><img width="42" height="42" alt="" src={document.querySelector<HTMLLinkElement>('link[rel="icon"]')?.href}/><div><strong>Genzu</strong><small>復元・引継ぎスタジオ</small></div></div>
      <div className="rail-caption">ワークフロー</div>
      <nav aria-label="ワークフロー">
        {workspaceLink('overview')}{workspaceLink('intake')}
        {snap && workspaceLink('profile')}
        {run && <>{workspaceLink('book')}{workspaceLink('model')}{workspaceLink('graph')}{workspaceLink('structure','source-structure')}
          {workspaceLink('review')}{workspaceLink('deliver')}</>}
        {workspaceLink('evidence')}{workspaceLink('agent','agent-setup')}
      </nav>
      <footer><strong>ローカルワークスペース</strong><br/>ソース・草案はこの端末で管理</footer>
    </aside>
    <main>
      <div className="studio-topline"><span>GENZU</span><span aria-hidden="true">/</span><h1 ref={navHeading} tabIndex={-1}>{workspaceNames[workspace]}</h1><span className="studio-local">● ローカル</span></div>
      <header className="hero studio-hero" hidden={workspace!=='overview'}><div><div className="eyebrow">GENZU　/　復元・引継ぎスタジオ</div>
        <h2>既存システムから設計書を復元</h2>
        <p>原文と照合しながら、業務仕様書とシステム詳細設計書を作成します。</p></div>
        <div className="book-art" aria-hidden="true">
          <span>02<small>詳細設計</small></span><span>01<small>業務仕様</small></span>
        </div>
      </header>
      {setupPath ? <ol className="setup-path" aria-label="設計書の作成手順">
        <li aria-current={snap?'false':'step'}><Icon name="intake"/><span>{snap?'取込済み':'ソースを取り込む'}</span></li>
        <li aria-current={snap?'step':'false'}><Icon name="profile"/><span>自動提案を確認</span></li>
        <li><Icon name="book"/><span>一度の依頼で二冊の草案を作成</span></li>
      </ol> : <ol className="studio-progress" aria-label="復元作業の段階">
        {progress.map((item,i)=><li key={item.title} data-current={i===step} data-done={i<step}>
          <a href={'#'+item.to} onClick={e=>chapterNav(e,item.to)} aria-current={i===step?'step':undefined}><span className="studio-step">{i<step?'✓':i+1}</span><span><strong>{item.title}</strong><small>{item.status}</small></span></a>
        </li>)}
      </ol>}
      <Guide page={workspace}/>
      {(error || message) && <div className={error ? 'status error' : 'status'} role={error ? 'alert' : 'status'}>{error || message}</div>}
      <section className="panel rs-case" id="overview" hidden={workspace!=='overview'}>
        <div className="tag">CASE / RESTORATION</div><h2>復元案件</h2>
        <p>{run?.input.target ?? '既存システムの復元・引継ぎ'}</p>
        <p>{snap ? `固定版の資料 ${snap.files.length} 件${run && subset?'（今回の調査対象 '+evidenceFiles.length+' 件）':''}` : '固定資料を取得すると、システムの鳥瞰と必要な成果物を確認できます。'}</p>
        <div className="actions"><a className="pb-review-link" href={'#'+progress[step].to} onClick={e=>chapterNav(e,progress[step].to)}>次に必要な作業を開く</a></div>
        {caseError && <p role="alert">案件一覧を取得できません。<button type="button" className="secondary" onClick={()=>setCaseRefresh(v=>v+1)}>再読込</button></p>}
        {caseList.length>0 && <details className="studio-extra"><summary>保存済みの復元案件（{caseList.length} 件）</summary>
          <label>案件を検索<input type="search" placeholder="案件名・案件 ID" value={caseQuery} onChange={e=>setCaseQuery(e.target.value)}/></label>
          {!matches.length && <p role="status">該当する案件がありません。</p>}
          <ul className="rs-refs">{matches.map(c=><li key={c.caseId}><button type="button" className="secondary" disabled={busy} onClick={()=>void handling(()=>openCase(c.caseId))}>
            <strong>{c.title}</strong><code>{short(c.caseId)}</code>
          </button></li>)}</ul>
        </details>}
        {caseHistory && <section className="rs-inset">
          <h3>{caseHistory.title}</h3><p>開く作業を選択してください。保存された交付物は、その作業の引継ぎパッケージで取得できます。</p>
          {caseHistory.runIds.length ? <ul className="rs-refs">{caseHistory.runIds.map(id=><li key={id}>
            <button type="button" className="secondary" onClick={()=>void handling(()=>openRun(id))}>作成状況を開く <code>{short(id)}</code></button>
          </li>)}</ul> : <p>まだ作成記録はありません。</p>}
          <details className="studio-extra"><summary>案件に属する固定版（{caseHistory.snapshotIds.length} 件）</summary>
            <ul className="rs-refs">{caseHistory.snapshotIds.map(id=><li key={id}>
              <button type="button" className="secondary" onClick={()=>void handling(async()=>{
                showSnapshot(await api<Snapshot>(`/snapshots/${id}`),true,caseHistory.caseId);
              })}>固定資料を開く <code>{short(id)}</code></button>
            </li>)}</ul>
          </details>
        </section>}
      </section>
      <div className="grid studio-work" hidden={workspace!=='intake'}>
        <section className="panel studio-intake" id="intake" aria-labelledby="intake-title">
          <h2 id="intake-title">ソースを取り込む</h2>
          <p>パスワード・秘密鍵・個人情報を除いてから、取込方法を選びます。</p>
          {currentCase && <div className="rs-banner">
            <label className="inline-check"><input type="checkbox" disabled={busy} checked={versionCase===currentCase}
              onChange={e=>setVersionCase(e.target.checked?currentCase:undefined)}/>
              この案件の新版として取り込む：{caseList.find(c=>c.caseId===currentCase)?.title??short(currentCase)}</label>
            {versionCase && <p>新版のソース一式を選び、前回と同じ資料群 ID を使います。旧版には追加せず、一式作成の開始時にこの案件の別の固定版として登録します。前の承認は引き継ぎません。</p>}
          </div>}
          <div className="studio-source-tabs" role="tablist" aria-label="ソースの取り込み方法">
            {sources.map((entry,index)=><button key={entry.id} id={'tab-'+entry.id} role="tab" type="button" aria-label={entry.title}
              aria-selected={sourceEntry===entry.id} aria-controls={'source-'+entry.id} tabIndex={sourceEntry===entry.id?0:-1}
              onClick={()=>setSourceEntry(entry.id)} onKeyDown={event=>{
                const key=event.key;
                if(!['ArrowLeft','ArrowRight','Home','End'].includes(key))return;
                event.preventDefault();
                const next=sources[key==='Home'?0:key==='End'?sources.length-1:(index+(key==='ArrowLeft'?-1:1)+sources.length)%sources.length];
                setSourceEntry(next.id); document.getElementById('tab-'+next.id)?.focus();
              }}><Icon name={entry.id}/><span>{entry.title}<small>{{repository:'Git・SVN の取得先がある',local:'パソコンに保存済み',archive:'圧縮したまま取り込む'}[entry.id]}</small></span></button>)}
          </div>
          <div className="studio-source-content" id="source-repository" onChangeCapture={()=>{unsaved.current.repository=true}} role="tabpanel" aria-labelledby="tab-repository" hidden={sourceEntry!=='repository'}>
          {sourceEntry!=='local' && queued.length>0 && <p>選択中のローカルファイル {queued.length} 件は URL からの取込には含まれません。</p>}
          <RepositoryImport key={currentCase} beforeImport={()=>allowCaseChange(versionCase,'repository')} busy={busy} run={async request=>{
            setBusy(true); setError(''); setMessage('');
            try {return await api<Snapshot>('/vcs-import',request);}
            finally {setBusy(false);}
          }} onImported={s=>{
            unsaved.current.repository=false;
            showSnapshot(s,true,versionCase); setRoots(previous=>[...new Set([...previous,s.snapshotId])]);
            setMessage('リポジトリを取り込み、取得した版を固定しました。');
          }}/>
          </div>
          <div className="studio-source-content" id="source-local" role="tabpanel" aria-labelledby="tab-local" hidden={sourceEntry!=='local'}>
            <p>プロジェクトの最上位フォルダー、または個別のファイルを追加します。</p>
          <div className="actions">
            <label className="upload">フォルダーを追加<input type="file" multiple {...folderAttributes} disabled={busy} onChange={e => {
              const files = Array.from(e.currentTarget.files ?? []); e.currentTarget.value = '';
              if(files.length) void handling(() => collect(files));
            }}/></label>
            <label className="upload">ファイルを追加<input type="file" multiple disabled={busy} onChange={e => {
              const files = Array.from(e.currentTarget.files ?? []); e.currentTarget.value = '';
              if(files.length) void handling(() => collect(files));
            }}/></label>
          </div>
          <small>UTF-8 のテキスト形式。1 件 1 MiB、合計 64 MiB、8,000 件まで。Excel・Word・PDF は下の「既存の設計資料」から追加します。</small>
          <details><summary>取得済みファイルの版を手入力する（任意）</summary>
            <VcsSource value={vcs} change={setVcs} disabled={busy}/>
            <label>ソース群 ID<input value={sourceSet} disabled={busy} onChange={e => setSourceSet(e.target.value)}/></label>
          </details>
          {queued.length>0&&<ImportPreview files={queued} busy={busy} locked={queuedOrigins.map(v=>v.sourceSetId)} remove={file=>setQueued(list=>list.filter(f=>f!==file))}/>}
          {(queued.length > 0 || skipped.length>0) && <div className="actions"><span>{queued.length} 件を準備中</span><button disabled={busy || !queued.length} onClick={() => void handling(importNow)}>固定版として保存</button><button className="secondary" disabled={busy || (!queued.length && !skipped.length)} onClick={() => {setQueued([]); setSkipped([]); setQueuedOrigins([]);}}>選択をクリア</button></div>}
          <VcsOrigins list={queuedOrigins}/>
          {skipped.length > 0 && <Exclusions list={skipped} />}          </div>
          <div className="studio-source-content" id="source-archive" onChangeCapture={()=>{unsaved.current.archive=true}} role="tabpanel" aria-labelledby="tab-archive" hidden={sourceEntry!=='archive'}>
            {queued.length>0 && <p>選択中のローカルファイル {queued.length} 件は ZIP には含まれません。</p>}
          <ArchiveImport key={currentCase} beforeImport={merge=>allowCaseChange(merge?caseId:versionCase,'archive')} busy={busy} onPending={setBusy} onImported={imported} baseSnapshotId={!versionCase && snap?.excluded ? snap.snapshotId : undefined}/>
          </div>
          <details className="studio-extra"><summary>既存の設計資料も使う（任意）</summary>
          {versionCase ? <p>先に新版のソースを固定してください。保存後に設計資料を追加できます。</p> :
            queued.length||skipped.length ? <p>選択中のソースを先に固定版として保存してください。保存後にその固定版へ設計資料を追加できます。</p> :
            <p>{addingDocument?`選択中の ${snap!.files.length} 件と設計資料をまとめて新しい固定版にします。元の固定版は変わりません。`:'設計資料だけで別の固定版を作成します。'} 資料群：{docGroup}</p>}
          <div className="actions">
            <label className="upload">設計資料を直接取り込む<input type="file" accept=".xls,.xlsx,.doc,.docx,.rtf,.pdf" disabled={busy||!!versionCase||!!queued.length||!!skipped.length} onChange={e=>{
              const file=e.currentTarget.files?.[0]; e.currentTarget.value='';
              if(file) void handling(()=>importDocument(file));
            }}/></label>
            {!versionCase && snap?.excluded && <label className="inline-check"><input type="checkbox" checked={extendDocument} disabled={busy} onChange={e=>setExtendDocument(e.target.checked)}/>選択中の固定版に設計資料を追加</label>}
          </div>
          </details>
        </section>
        <section className="panel studio-next" id="run" aria-labelledby="next-title">
          <h2 id="next-title">{snap?'設計書一式の作成':'作成する設計書'}</h2>
          {snap ? <><div className="studio-ready"><span aria-hidden="true">✓</span><p><strong>資料を固定済み</strong><small>{snap.files.length} 件を索引済み{snap.excluded?.length ? ' · 索引外 '+snap.excluded.length+' 件' : ''}</small></p></div>
            <p>次に、資料の件数と設計書の構成を確認します。AI に調査を依頼するのは、その後です。</p>
            <div className="actions">
              <a className="pb-review-link" href="#profile" onClick={e=>chapterNav(e,'profile')}>システム鳥瞰・生成計画を見る</a>
            </div>
            <VcsOrigins list={snap.vcsOrigins}/>
            <details className="studio-extra"><summary>取込記録・固定版 ID</summary>
              <p>固定版 <code>{short(snap.snapshotId)}</code></p>{snap.excluded ? <Exclusions list={snap.excluded}/> : <p>取込記録なし：除外の有無は未確認</p>}
            </details>
          </> : <>
            <dl className="book-list">
              <div><dt>業務仕様書</dt><dd>利用者、業務の流れ、判断条件と例外</dd></div>
              <div><dt>システム詳細設計書</dt><dd>処理の入口、データ更新、障害時の動作</dd></div>
            </dl>
            <p>取込後に Genzu が必要な章を提案します。連携先の AI にまとめて依頼し、草案を原文と照合してから交付します。</p>
            {caseList.length>0 && <a className="resume" href="#overview" onClick={e=>chapterNav(e,'overview')}>保存済みの案件から再開（{caseList.length} 件） →</a>}
          </>}
          {roots.length>0 && <details className="studio-extra"><summary>保存済みの固定版を開く</summary>
          <label>保存済みスナップショット<select disabled={busy} value={snap?.snapshotId ?? ''} onChange={e => {
            const id = e.target.value;
            if(id && allowCaseChange()) void handling(async () => showSnapshot(await api<Snapshot>(`/snapshots/${id}`)));
          }}><option value="" disabled>固定版を選択</option>{roots.map(x => <option key={x} value={x}>{short(x)}</option>)}</select></label>
          </details>}
          <details className="studio-extra"><summary>調査範囲の指定・Run の手動操作</summary>
        <form onSubmit={freeze} className="filter"><label>調査対象<input value={target} onChange={e=>setTarget(e.target.value)} maxLength={160} required/></label><button disabled={!snap || busy}>Run を作成</button></form>
        <form className="filter" onSubmit={e => { e.preventDefault(); void handling(() => openRun(lookupId.trim())); }}><label>Run ID で開く<input value={lookupId} onChange={e=>setLookupId(e.target.value)} required/></label><button className="secondary" disabled={busy}>開く</button></form>
          </details>
          {run && <p className="muted"><a href={`/?run=${run.runId}#run`}>この Run のリンク</a></p>}
        </section>
      </div>
      {snap && <div className="rs-workspace" hidden={workspace!=='profile'}>
        {projected&&caseId&&workspace==='profile'&&<VersionDiff key={caseId+snap.snapshotId+(run?.runId??'')} caseId={caseId} current={projected} runId={run?.runId}/>}
        <RestorationOverview key={snap.snapshotId} snapshotId={snap.snapshotId} selection={run && !subset?[]:bookGroups} subset={subset} fullCount={snap.files.length} showStart={preparing} retryRun={Boolean(bookRetryRun)}
          onEvidence={r=>openEvidence(r.sourceId,r.startLine,r.endLine)} onPlanRevision={setPreviewRevision}>{startAction}</RestorationOverview>
      </div>}
      {!snap && workspace==='profile' && <section className="panel"><p>固定版を読み込むと鳥瞰を表示します。</p><a href="#intake">資料を取り込む</a></section>}
      <div className="rs-workspace" hidden={workspace!=='agent'}><AgentSetup key={run?.runId} runId={run?.runId}/></div>
      {run && <>
        {snap && <div className="rs-workspace" hidden={workspace!=='book'}><ProjectBook active={workspace==='book'} caseId={run.caseId} key={run.runId + "-book"} runId={run.runId} initial={bookInitial}
          scope={{snapshotId:snap.snapshotId,target:run.input.target,files:evidenceFiles,excludedCount:projected?.excluded?.length}}
          onPlan={plan=>{
            setBookPhase(plan?.phase);
            if(plan?.scope?.sourceSetIds.length && !bookRetryRun)setBookGroups(plan.scope.sourceSetIds);
          }} onEvidence={openEvidence}/></div>}
        <div className="rs-workspace" hidden={workspace!=='review' && workspace!=='deliver'}>
          <RunReview key={run.runId + "-review"} runId={run.runId} sources={evidenceFiles} evidence={evidence} onEvidence={openEvidence}
            generationPhase={bookPhase} generationStarting={Boolean(busy && bookRetryRun)} deliveryOnly={workspace==='deliver'}
            studioRun={Boolean(run.caseId)} focusStatement={focusStatement} onFocusStatement={setReviewFocus}
            onProgress={setReview} onOpenGraph={()=>go('graph')} onOpenEvidenceWorkspace={()=>go('evidence')}/>
        </div>
      </>}
      <section className="panel rs-workspace" id="evidence" hidden={workspace!=='evidence'}>
        <div className="tag">付録 / EVIDENCE</div><h2>固定版の検索と引用</h2>
        {!snap ? <p>検索する資料がありません。<a href="#intake">資料を取り込む</a></p> : <>
          {run&&<p>この Run の対象資料 {evidenceFiles.length.toLocaleString('ja-JP')} 件から検索・引用します。</p>}
          <details className="studio-extra"><summary>ファイルを指定して開く</summary><label>原文ファイル<select disabled={busy} value={selection?.sourceId ?? ''} onChange={e => {
            const f = evidenceFiles.find(x => x.sourceId === e.target.value); if (f) selectFile(f);
          }}><option value="" disabled>ファイルを選択</option>{evidenceFiles.map(f => <option key={f.sourceId} value={f.sourceId}>{f.sourceSetId} / {f.relativePath}</option>)}</select></label></details>
          <IndexedSearch key={runScope??snap.snapshotId} runId={run?.runId} snapshotId={snap.snapshotId} busy={busy}
            onHit={(sourceId,line)=>{const f=evidenceFiles.find(x=>x.sourceId===sourceId);if(f) selectFile(f,line);}}/>
          {selection && <form onSubmit={read} className="filter"><p>{selection.sourceSetId} / {selection.relativePath}（{selection.lines} 行）</p>
            <label>開始行<input type="number" min="1" max={selection.lines} required value={start} onChange={e=>setStart(+e.target.value)}/></label>
            <label>終了行<input type="number" min={start} max={Math.min(selection.lines,start+99)} required value={end} onChange={e=>setEnd(+e.target.value)}/></label>
            <button disabled={busy || !selection.lines}>原文を開く</button>
          </form>}
          {workspace==='evidence' && evidence && <ProofExcerpt evidence={evidence}/>}
        </>}
      </section>
      {run && <>
        <div className="rs-workspace" id="source-structure" hidden={workspace!=='structure'}>
          <SourceStructure key={run.runId + "-structure"} runId={run.runId} onEvidence={openEvidence}/>
        </div>
        {workspace==='model'&&<BusinessModel runId={run.runId} onReview={id=>{setReviewFocus(id);go('review');}}
          onGraph={()=>go('graph')} onEvidence={openEvidence}/>}
        <div className="rs-workspace" hidden={workspace!=='graph'}>
          <BusinessGraph key={run.runId + "-graph"} runId={run.runId} selectedEvidence={evidence} onEvidence={openEvidence} statementScope={focusStatement} active={workspace==='graph'}/>
        </div>
      </>}
      {!run && ['book','review','deliver','model','graph','structure'].includes(workspace) && <section className="panel">
        <p>まだ復元作業を開始していません。</p><a href={snap?'#profile':'#intake'}>資料と生成計画へ</a>
      </section>}
      <dialog ref={proofDialog} className="rs-proof" aria-labelledby="rs-proof-heading" onClose={closeProof}>
        <div className="rs-heading"><h2 id="rs-proof-heading">固定版の原文と根拠</h2><button type="button" className="secondary" autoFocus onClick={closeProof}>閉じる</button></div>
        {peekLoading && <p role="status">原文を読み込んでいます。</p>}
        {peekError && <p className="status error" role="alert">{peekError}</p>}
        {peek && !peekLoading && evidence && <ProofExcerpt evidence={evidence}/>}
      </dialog>
    </main>
  </div>;
}

function Exclusions({list}: {list: Excluded[]}) {
  return list.length === 0 ? <p className="muted">選択された取込対象に除外はありません。</p> :
    <details><summary>索引対象外の資料 {list.length} 件</summary><ul>{list.map(x => <li key={fileKey(x)}>{x.sourceSetId} / {x.relativePath}（{exclusionLabels[x.reason]}）</li>)}</ul></details>;
}

createRoot(document.getElementById('root')!).render(<StrictMode><App/></StrictMode>);
