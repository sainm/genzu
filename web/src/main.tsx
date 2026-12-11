import { StrictMode, useEffect, useState, type FormEvent } from 'react';
import { createRoot } from 'react-dom/client';
import './style.css';
import './studio.css';
import RunReview from './RunReview';
import BusinessGraph from './BusinessGraph';
import SourceStructure from './SourceStructure';
import IndexedSearch from './IndexedSearch';
import { ArchiveImport } from './ArchiveImport';
import { RepositoryImport } from './RepositoryImport';
import { blankVcs, readVcs, VcsOrigins, VcsSource, type VcsOrigin } from './VcsSource';
import {AgentSetup} from './LocalAgent';
import ProjectBook, {getGeneration, type Generation, type GenerationPhase} from './ProjectBook';

type Source = { sourceId: string; sourceSetId: string; relativePath: string; bytes: number; lines: number; contentHash: string };
type Snapshot = { snapshotId: string; files: Source[]; excluded?: Excluded[]; vcsOrigins?: VcsOrigin[] };
type Excluded = { sourceSetId: string; relativePath: string; reason: keyof typeof exclusionLabels };
const exclusionLabels = { unsupported: '対象外', non_utf8_or_unreadable: 'UTF-8 ではない、または読取不可', too_large: '1 MiB 超', binary: 'バイナリ' };
type Input = { sourceSetId: string; relativePath: string; text: string };
type DocumentLine = { line:number; locator:{kind:string; sheet?:string; cell?:string; paragraph?:number; page?:number; textLine?:number}; text:string };
type Evidence = { evidenceId: string; snapshotId: string; file: Source; startLine: number; endLine: number; excerptHash: string; excerpt: string; documentLines?:DocumentLine[] };
type Run = { runId: string; state: 'scope_frozen'; input: { snapshotId: string; target: string } };

const ROOT = '/api/v1/projects/workspace';
const extensions = /\.(java|cs|ts|tsx|js|jsx|vue|jsp|jspx|xml|html|json|yaml|yml|properties|sql|md|txt|rs|go|py|rb|php|kt|scala|groovy|sh|bat|ps1|toml|ini|cfg|vb|c|cpp|h|hpp|css|csv|tsv)$/i;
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
const sources = [{id:'repository',title:'リポジトリ URL'},{id:'local',title:'フォルダー・ファイル'},{id:'archive',title:'ZIP'}] as const;
type SourceEntry = typeof sources[number]['id'];
const folderAttributes = { webkitdirectory: '', directory: '' };
const fileKey = (f: Pick<Input, 'sourceSetId' | 'relativePath'>) => `${f.sourceSetId}\0${f.relativePath}`;

function App() {
  const [sourceEntry,setSourceEntry]=useState<SourceEntry>('repository');
  const [queued, setQueued] = useState<Input[]>([]);
  const [sourceSet, setSourceSet] = useState('source-01');
  const [vcs, setVcs] = useState(blankVcs);
  const [queuedOrigins, setQueuedOrigins] = useState<VcsOrigin[]>([]);
  const [skipped, setSkipped] = useState<Excluded[]>([]);
  const [lookupId, setLookupId] = useState(() => new URLSearchParams(location.search).get('run') ?? '');
  const [roots, setRoots] = useState<string[]>([]);
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [selection, setSelection] = useState<Source | null>(null);
  const [extendDocument, setExtendDocument] = useState(false);
  const [evidence, setEvidence] = useState<Evidence | null>(null);
  const [start, setStart] = useState(1), [end, setEnd] = useState(1);
  const [target, setTarget] = useState('');
  const [run, setRun] = useState<Run | null>(null);
  const [bookGroups, setBookGroups] = useState<string[]>([]);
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
  function showSnapshot(s: Snapshot) {
    setSnap(s); setExtendDocument(false); setEvidence(null); setRun(null); setSelection(null); setStart(1); setEnd(1);
    setBookRetryRun(null); setBookInitial(null); setBookPhase(undefined); setBookGroups([]);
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
    for (const file of files) {
      const relativePath = file.webkitRelativePath || file.name;
      // Never inventory repository internals or dependency/build directories.
      if (ignored.test(relativePath)) continue;
      const entry = { sourceSetId: sourceSet, relativePath };
      const k = fileKey(entry);
      if (keys.has(k)) continue;
      const reject = (reason: Excluded['reason']) => rejected.set(k, {...entry, reason});
      if (!extensions.test(relativePath)) { reject('unsupported'); continue; }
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
    if (origin && !next.length) throw Error('選択した版に索引できるファイルがありません。');
    if (origin) setQueuedOrigins([...queuedOrigins,origin]);
    setQueued([...queued, ...next]); setSkipped([...rejected.values()]);
    setMessage(`${next.length} 件追加 · 除外は全選択で ${rejected.size} 件`);
  }
  async function importNow() {
    const s = await api<Snapshot>('/snapshots', { files: queued, excluded: skipped, vcsOrigins: queuedOrigins });
    showSnapshot(s); setQueued([]); setSkipped([]); setQueuedOrigins([]); setVcs(blankVcs);
    setRoots(previous => [...new Set([...previous, s.snapshotId])]);
    setMessage('固定版を保存しました。');
  }
  function imported(s: Snapshot) {
    showSnapshot(s);
    setRoots(previous => [...new Set([...previous, s.snapshotId])]);
    setMessage('ZIP の資料を固定版に保存しました。');
  }
  function openEvidence(sourceId: string, startLine: number, endLine: number) {
    const f = snap?.files.find(x => x.sourceId === sourceId);
    if (!f || !snap) return;
    selectFile(f, startLine); setEnd(endLine);
    void handling(async () => {
      setEvidence(await api<Evidence>(`/snapshots/${snap.snapshotId}/read`, {sourceId,startLine,endLine}));
      document.getElementById('evidence')?.scrollIntoView({behavior: 'smooth'});
    });
  }
  async function importDocument(file: File) {
    if (!/^[a-zA-Z0-9_-]{1,64}$/.test(sourceSet)) throw Error('資料のソース群 ID を指定してください。');
    if (file.size > MAX_FILE) throw Error('資料の上限は 1 MiB です。');
    const query = new URLSearchParams({name:file.name});
    if (extendDocument && snap?.excluded) query.set('baseSnapshotId',snap.snapshotId);
    const res = await fetch(`${ROOT}/document/${encodeURIComponent(sourceSet)}?${query}`, {
      method:'POST', headers:{'X-Genzu-Local':'1','Content-Type':'application/octet-stream'}, body:file,
    });
    const data = await res.json().catch(() => null);
    if (!res.ok) throw Error(data?.message ?? `資料の取込に失敗しました（HTTP ${res.status}）`);
    showSnapshot(data as Snapshot);
    setRoots(previous => [...new Set([...previous, (data as Snapshot).snapshotId])]);
    setMessage('設計資料を固定版に保存しました。抽出位置から根拠を確認できます。');
  }
  async function read(e: FormEvent) {
    e.preventDefault();
    if (!snap || !selection) return;
    setEvidence(null);
    await handling(async () => setEvidence(await api<Evidence>(`/snapshots/${snap.snapshotId}/read`, {
      sourceId: selection.sourceId, startLine: start, endLine: end,
    })));
  }
  async function freeze(e: FormEvent) {
    e.preventDefault();
    if (!snap) return;
    await handling(async () => {
      const next = await api<Run>('/runs', { snapshotId: snap.snapshotId, target, idempotencyKey: crypto.randomUUID() });
      setRun(next); setLookupId(next.runId); setBookRetryRun(null); setBookInitial(null); setBookPhase(undefined);
      setMessage('調査範囲を固定しました。Run ID をローカル Agent に渡せます。');
    });
  }

  async function startBook() {
    if (!snap || busy) return;
    const fixed = snap;
    await handling(async () => {
      const next = bookRetryRun?.input.snapshotId === fixed.snapshotId ? bookRetryRun : await api<Run>('/runs', {
        snapshotId:fixed.snapshotId, target:target.trim() || '固定資料の全範囲', idempotencyKey:crypto.randomUUID(),
      });
      setRun(next); setLookupId(next.runId); setBookRetryRun(next); setBookInitial(null); setBookPhase(undefined);
      history.replaceState(history.state,'',`/?run=${encodeURIComponent(next.runId)}#book`);
      const plan = await getGeneration(next.runId, {start:true,sourceSetIds:bookGroups});
      if (!plan || plan.snapshotId !== fixed.snapshotId) throw Error('固定版の一式作成計画を確認できません。');
      setBookInitial(plan); setBookPhase(plan.phase); setBookRetryRun(null);
      setMessage('一式作成の計画を固定しました。下の連携欄から、同じ Run を Copilot または Codex で開けます。');
    });
  }
  useEffect(() => {
    if (bookInitial) document.getElementById('book')?.scrollIntoView({behavior:'smooth'});
  }, [bookInitial]);

  async function openRun(id: string) {
    if (!/^[a-f0-9]{64}$/.test(id)) throw Error('Run ID を確認してください。');
    const found = await api<Run>(`/runs/${id}`);
    const saved = await api<Snapshot>(`/snapshots/${found.input.snapshotId}`);
    showSnapshot(saved); setRun(found); setLookupId(id);
  }
  useEffect(() => {
    const id = new URLSearchParams(location.search).get('run');
    if (id) void handling(() => openRun(id));
  }, []);
  useEffect(() => {
    if (run && (location.hash === '#book' || location.hash === '#review')) {
      document.getElementById(location.hash.slice(1))?.scrollIntoView();
    }
  }, [run?.runId]);

  const sourceGroups = [...new Set(snap?.files.map(file=>file.sourceSetId) ?? [])].sort();

  const step = bookPhase==='assembled' ? 2 : run && !bookRetryRun ? 1 : 0;
  const progress = [
    { title:'資料準備', status:snap?'資料を固定済み':'資料を未選択', href:'#intake' },
    { title:'AI 調査', status:bookPhase==='assembled'?'草案作成済み':run?'作業を確認':'未開始', href:run?'#book':'#run' },
    { title:'人のレビュー', status:bookPhase==='assembled'?'草案を確認':'草案待ち', href:run?'#review':'#run' },
    { title:'文書交付', status:'レビューから交付', href:run?'#review':'#run' },
  ];
  return <div className="shell studio">
    <aside className="rail">
      <div className="logo"><span>源</span><div><strong>Genzu</strong><small>復元・引継ぎスタジオ</small></div></div>
      <div className="rail-caption">ワークフロー</div>
      <nav aria-label="ワークフロー">
        <a className="rail-home" href="#overview"><span aria-hidden="true">▦</span>復元と引継ぎ</a>
        <a href="#intake"><span aria-hidden="true">□</span>資料・生成範囲</a>
        <a href={run?'#book':'#run'}><span aria-hidden="true">∿</span>AI 調査</a>
        {run && <a href="#graph"><span aria-hidden="true">⬡</span>業務関係図</a>}
        {run && <a href="#source-structure"><span aria-hidden="true">⊞</span>実装構造</a>}
        {run && <a href="#review"><span aria-hidden="true">◇</span>文書レビュー・交付</a>}
        <a href="#evidence"><span aria-hidden="true">⌕</span>原文と根拠</a>
        <a href="#agent-setup"><span aria-hidden="true">⌘</span>Agent 連携</a>
      </nav>
      <footer><strong>ローカルワークスペース</strong><br/>ソース・草案はこの端末で管理</footer>
    </aside>
    <main id="overview">
      <div className="studio-topline"><span>GENZU</span><span aria-hidden="true">/</span><strong>復元と引継ぎ</strong><span className="studio-local">● ローカル</span></div>
      <header className="hero studio-hero"><div className="eyebrow">GENZU / ONE-TIME RECONSTRUCTION</div>
        <h1>一度復元し、引き継ぐ。</h1>
        <p>既存システムから、次の担当者が読める業務仕様書とシステム詳細設計書を作ります。</p>
      </header>
      <ol className="studio-progress" aria-label="復元作業の段階">
        {progress.map((item,i)=><li key={item.title} data-current={i===step}>
          <a href={item.href} aria-current={i===step?'step':undefined}><span className="studio-step">{i<step?'✓':i+1}</span><span><strong>{item.title}</strong><small>{item.status}</small></span></a>
        </li>)}
      </ol>
      {(error || message) && <div className={error ? 'status error' : 'status'} role={error ? 'alert' : 'status'}>{error || message}</div>}
      <div className="grid studio-work">
        <section className="panel studio-intake" id="intake" aria-labelledby="intake-title">
          <div className="tag">01 / 資料準備</div><h2 id="intake-title">ソースを取り込む</h2>
          <p>使う入口をひとつ選びます。版は取込時に固定されます。</p>
          <div className="studio-source-tabs" role="tablist" aria-label="ソースの取り込み方法">
            {sources.map((entry,index)=><button key={entry.id} id={'tab-'+entry.id} role="tab" type="button"
              aria-selected={sourceEntry===entry.id} aria-controls={'source-'+entry.id} tabIndex={sourceEntry===entry.id?0:-1}
              onClick={()=>setSourceEntry(entry.id)} onKeyDown={event=>{
                const key=event.key;
                if(!['ArrowLeft','ArrowRight','Home','End'].includes(key))return;
                event.preventDefault();
                const next=sources[key==='Home'?0:key==='End'?sources.length-1:(index+(key==='ArrowLeft'?-1:1)+sources.length)%sources.length];
                setSourceEntry(next.id); document.getElementById('tab-'+next.id)?.focus();
              }}>{entry.title}</button>)}
          </div>
          <div className="studio-source-content" id="source-repository" role="tabpanel" aria-labelledby="tab-repository" hidden={sourceEntry!=='repository'}>
          <RepositoryImport busy={busy} run={async request=>{
            setBusy(true); setError(''); setMessage('');
            try {return await api<Snapshot>('/vcs-import',request);}
            finally {setBusy(false);}
          }} onImported={s=>{
            showSnapshot(s); setRoots(previous=>[...new Set([...previous,s.snapshotId])]);
            setMessage('リポジトリを取り込み、取得した版を固定しました。');
          }}/>
          </div>
          <div className="studio-source-content" id="source-local" role="tabpanel" aria-labelledby="tab-local" hidden={sourceEntry!=='local'}>
            <p>取得済みのフォルダーやファイルを選択して、ひとつの固定版にまとめます。</p>
          <details><summary>取得済みファイルの版を手入力する（任意）</summary>
            <VcsSource value={vcs} change={setVcs} disabled={busy}/>
            <label>ソース群 ID<input value={sourceSet} disabled={busy} onChange={e => setSourceSet(e.target.value)}/></label>
          </details>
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
          {queued.length > 0 && <div className="actions"><span>{queued.length} 件を準備中</span><button disabled={busy || !queued.length} onClick={() => void handling(importNow)}>固定版として保存</button><button className="secondary" disabled={busy || (!queued.length && !skipped.length)} onClick={() => {setQueued([]); setSkipped([]); setQueuedOrigins([]);}}>選択をクリア</button></div>}
          <VcsOrigins list={queuedOrigins}/>
          {skipped.length > 0 && <Exclusions list={skipped} />}          </div>
          <div className="studio-source-content" id="source-archive" role="tabpanel" aria-labelledby="tab-archive" hidden={sourceEntry!=='archive'}>
            <ArchiveImport busy={busy} onImported={imported} baseSnapshotId={snap?.excluded ? snap.snapshotId : undefined}/>
          </div>
          <details className="studio-extra"><summary>既存の設計資料も使う（任意）</summary>
          <div className="actions">
            <label className="upload">設計資料を直接取り込む<input type="file" accept=".xls,.xlsx,.doc,.docx,.rtf,.pdf" disabled={busy} onChange={e=>{
              const file=e.currentTarget.files?.[0]; e.currentTarget.value='';
              if(file) void handling(()=>importDocument(file));
            }}/></label>
            {snap?.excluded && <label className="inline-check"><input type="checkbox" checked={extendDocument} disabled={busy} onChange={e=>setExtendDocument(e.target.checked)}/>選択中の固定版に設計資料を追加</label>}
          </div>
          </details>
        </section>
        <section className="panel studio-next" id="run" aria-labelledby="next-title">
          <div className="tag">02 / 次に進む</div><h2 id="next-title">{snap?'設計書一式の作成':'資料を取り込むと作成できます'}</h2>
          {snap ? <><div className="studio-ready"><span aria-hidden="true">✓</span><p><strong>資料を固定済み</strong><small>{snap.files.length} 件を索引済み{snap.excluded?.length ? ' · 索引外 '+snap.excluded.length+' 件' : ''}</small></p></div>
            <p>固定した資料から両冊を作成します。ローカル Agent で送信する指示は一度だけです。</p>
          {sourceGroups.length > 1 && (!run || bookRetryRun) && <details className="pb-groups">
            <summary>資料群を絞る（指定なしは全体）</summary>
            <fieldset disabled={busy || Boolean(bookRetryRun)}><legend>対象の資料群</legend>
              {sourceGroups.map(group=><label key={group}><input type="checkbox" checked={bookGroups.includes(group)}
                onChange={e=>{const selected=e.target.checked;setBookGroups(old=>selected?[...old,group]:old.filter(x=>x!==group));}}/>{group}</label>)}
            </fieldset>
          </details>}
          {run && !bookRetryRun ? <a className="pb-review-link" href="#book">現在の作成状況を開く</a> :
            <button type="button" disabled={!snap || busy} onClick={()=>void startBook()}>{bookRetryRun ? '同じ Run で一式作成を再試行' : '設計書一式の作成を始める'}</button>}
            <VcsOrigins list={snap.vcsOrigins}/>
            <details className="studio-extra"><summary>取込記録・固定版 ID</summary>
              <p>固定版 <code>{short(snap.snapshotId)}</code></p>{snap.excluded ? <Exclusions list={snap.excluded}/> : <p>取込記録なし：除外の有無は未確認</p>}
            </details>
          </> : <p>新しく取り込むか、保存済みの固定版を開いて再開します。</p>}
          {roots.length>0 && <details className="studio-extra"><summary>保存済みの固定版を開く</summary>
          <label>保存済みスナップショット<select disabled={busy} value={snap?.snapshotId ?? ''} onChange={e => {
            const id = e.target.value;
            if(id) void handling(async () => showSnapshot(await api<Snapshot>(`/snapshots/${id}`)));
          }}><option value="" disabled>固定版を選択</option>{roots.map(x => <option key={x} value={x}>{short(x)}</option>)}</select></label>
          </details>}
          <details className="studio-extra"><summary>調査範囲の指定・Run の手動操作</summary>
        <form onSubmit={freeze} className="filter"><label>調査対象<input value={target} onChange={e=>setTarget(e.target.value)} maxLength={160} required/></label><button disabled={!snap || busy}>Run を作成</button></form>
        <form className="filter" onSubmit={e => { e.preventDefault(); void handling(() => openRun(lookupId.trim())); }}><label>Run ID で開く<input value={lookupId} onChange={e=>setLookupId(e.target.value)} required/></label><button className="secondary" disabled={busy}>開く</button></form>
          </details>
          {run && <p className="muted"><a href={`/?run=${run.runId}#run`}>この Run のリンク</a></p>}
        </section>
      </div>
      <AgentSetup/>
      {run && <>
        {snap && <ProjectBook key={run.runId + "-book"} runId={run.runId} initial={bookInitial}
          scope={{snapshotId:snap.snapshotId,target:run.input.target,files:snap.files,excludedCount:snap.excluded?.length}}
          onPlan={plan=>setBookPhase(plan?.phase)}/>}
        <RunReview key={run.runId + "-review"} runId={run.runId} evidence={evidence} onEvidence={openEvidence} generationPhase={bookPhase} generationStarting={Boolean(busy && bookRetryRun)}/>
      </>}
      <section className="panel" id="evidence">
        <div className="tag">付録 / EVIDENCE</div><h2>固定版の検索と引用</h2>
        {!snap ? <p>上の画面から固定版を保存または選択してください。</p> : <>
          <details className="studio-extra"><summary>ファイルを指定して開く</summary><label>原文ファイル<select disabled={busy} value={selection?.sourceId ?? ''} onChange={e => {
            const f = snap.files.find(x => x.sourceId === e.target.value); if (f) selectFile(f);
          }}><option value="" disabled>ファイルを選択</option>{snap.files.map(f => <option key={f.sourceId} value={f.sourceId}>{f.sourceSetId} / {f.relativePath}</option>)}</select></label></details>
          <IndexedSearch key={snap.snapshotId} snapshotId={snap.snapshotId} busy={busy}
            onHit={(sourceId,line)=>{const f=snap.files.find(x=>x.sourceId===sourceId);if(f) selectFile(f,line);}}/>
          {selection && <form onSubmit={read} className="filter"><p>{selection.sourceSetId} / {selection.relativePath}（{selection.lines} 行）</p>
            <label>開始行<input type="number" min="1" max={selection.lines} required value={start} onChange={e=>setStart(+e.target.value)}/></label>
            <label>終了行<input type="number" min={start} max={Math.min(selection.lines,start+99)} required value={end} onChange={e=>setEnd(+e.target.value)}/></label>
            <button disabled={busy || !selection.lines}>原文を開く</button>
          </form>}
          {evidence && <div className="quote"><p>固定版 {short(evidence.snapshotId)} · {evidence.startLine}–{evidence.endLine} 行</p>
            {evidence.documentLines?.length ? <ul className="hits">{evidence.documentLines.map(row=><li key={row.line}>
              <strong>{row.locator.kind==='cell' ? `${row.locator.sheet}!${row.locator.cell}` : row.locator.kind==='paragraph' ? `段落 ${row.locator.paragraph}` : `ページ ${row.locator.page}${row.locator.textLine ? ` · 抽出行 ${row.locator.textLine}` : ''}`}</strong>
              <pre>{row.text}</pre>
            </li>)}</ul> : <pre>{evidence.excerpt}</pre>}<details><summary>根拠を識別する値</summary><p>Evidence <code>{evidence.evidenceId}</code></p><p>SHA-256 <code>{evidence.excerptHash}</code></p></details>
          </div>}
        </>}
      </section>
      {run && <>
        <SourceStructure key={run.runId + "-structure"} runId={run.runId} onEvidence={openEvidence}/>
        <BusinessGraph key={run.runId + "-graph"} runId={run.runId} selectedEvidence={evidence} onEvidence={openEvidence}/>
      </>}
    </main>
  </div>;
}

function Exclusions({list}: {list: Excluded[]}) {
  return list.length === 0 ? <p className="muted">選択された取込対象に除外はありません。</p> :
    <details><summary>索引対象外の資料 {list.length} 件</summary><ul>{list.map(x => <li key={fileKey(x)}>{x.sourceSetId} / {x.relativePath}（{exclusionLabels[x.reason]}）</li>)}</ul></details>;
}

createRoot(document.getElementById('root')!).render(<StrictMode><App/></StrictMode>);
