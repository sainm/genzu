import { StrictMode, useEffect, useState, type FormEvent } from 'react';
import { createRoot } from 'react-dom/client';
import './style.css';

type Source = { sourceId: string; sourceSetId: string; relativePath: string; bytes: number; lines: number; contentHash: string };
type Snapshot = { snapshotId: string; files: Source[] };
type Input = { sourceSetId: string; relativePath: string; text: string };
type Hit = { file: Source; line: number; excerpt: string };
type Search = { snapshotId: string; status: 'matched' | 'no_match'; hits: Hit[]; truncated: boolean };
type Evidence = { evidenceId: string; snapshotId: string; file: Source; startLine: number; endLine: number; excerptHash: string; excerpt: string };
type Run = { runId: string; state: 'scope_frozen'; input: { snapshotId: string; target: string } };

const ROOT = '/api/v1/projects/workspace';
const extensions = /\.(java|cs|ts|tsx|js|jsx|vue|jsp|jspx|xml|html|json|yaml|yml|properties|sql|md|txt|rs|go|py|rb|php|kt|scala|groovy|sh|bat|ps1|toml|ini|cfg|vb|c|cpp|h|hpp|css)$/i;
const ignored = /(^|\/)(\.git|node_modules|\.svn|target|\.genzu)(\/|$)/;
const MAX_FILES = 2500, MAX_FILE = 1024 * 1024, MAX_TOTAL = 16 * 1024 * 1024;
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
const folderAttributes = { webkitdirectory: '', directory: '' };
const fileKey = (f: Input) => `${f.sourceSetId}\0${f.relativePath}`;

function App() {
  const [queued, setQueued] = useState<Input[]>([]);
  const [sourceSet, setSourceSet] = useState('source-01');
  const [skipped, setSkipped] = useState<string[]>([]);
  const [roots, setRoots] = useState<string[]>([]);
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [selection, setSelection] = useState<Source | null>(null);
  const [query, setQuery] = useState('');
  const [result, setResult] = useState<Search | null>(null);
  const [evidence, setEvidence] = useState<Evidence | null>(null);
  const [start, setStart] = useState(1), [end, setEnd] = useState(1);
  const [target, setTarget] = useState('');
  const [run, setRun] = useState<Run | null>(null);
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
    setSnap(s); setResult(null); setEvidence(null); setRun(null); setSelection(null); setStart(1); setEnd(1);
  }
  function selectFile(f: Source, line = 1) {
    setSelection(f); setEvidence(null); setStart(line); setEnd(line);
  }
  async function collect(files: File[]) {
    if (!/^[a-zA-Z0-9_-]{1,64}$/.test(sourceSet)) throw Error('ソース群 ID は英数字、_、- の 1～64 文字です。');
    if (files.length > 20_000) throw Error('選んだフォルダーが大きすぎます。対象を絞ってください。');
    const keys = new Set(queued.map(fileKey)), next: Input[] = [], rejected: string[] = [];
    let bytes = queued.reduce((n,x) => n + new TextEncoder().encode(x.text).length, 0);
    for (const file of files) {
      const relativePath = file.webkitRelativePath || file.name;
      if (!extensions.test(relativePath) || ignored.test(relativePath)) { rejected.push(relativePath + '（対象外）'); continue; }
      if (file.size > MAX_FILE) { rejected.push(relativePath + '（1 MiB 超）'); continue; }
      const k = fileKey({ sourceSetId: sourceSet, relativePath, text: '' });
      if (keys.has(k)) { rejected.push(relativePath + '（重複）'); continue; }
      let text: string;
      try { text = decoder.decode(await file.arrayBuffer()); }
      catch { rejected.push(relativePath + '（UTF-8 ではない、または読取不可）'); continue; }
      if (text.includes('\0')) { rejected.push(relativePath + '（バイナリ）'); continue; }
      if (queued.length + next.length >= MAX_FILES || bytes + file.size > MAX_TOTAL)
        throw Error('取込上限（2,500 ファイル、合計 16 MiB）を超えます。この選択は追加していません。');
      bytes += file.size; keys.add(k); next.push({ sourceSetId: sourceSet, relativePath, text });
    }
    setQueued([...queued, ...next]); setSkipped(rejected);
    setMessage(`${next.length} 件を準備、${rejected.length} 件を除外しました。`);
  }
  async function importNow() {
    const s = await api<Snapshot>('/snapshots', { files: queued });
    showSnapshot(s); setQueued([]); setSkipped([]);
    setRoots(previous => [...new Set([...previous, s.snapshotId])]);
    setMessage('固定版を保存しました。');
  }
  async function search(e: FormEvent) {
    e.preventDefault();
    if (!snap) return;
    setResult(null); setSelection(null); setEvidence(null);
    await handling(async () => setResult(await api<Search>(`/snapshots/${snap.snapshotId}/search`, { query, limit: 20 })));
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
      setRun(await api<Run>('/runs', { snapshotId: snap.snapshotId, target, idempotencyKey: crypto.randomUUID() }));
      setMessage('調査対象を固定しました。AI 実行はまだ接続していません。');
    });
  }

  return <div className="shell">
    <aside className="rail">
      <div className="logo"><span>源</span><div><strong>Genzu</strong><small>復元・引継ぎ</small></div></div>
      <nav aria-label="ワークフロー"><a href="#intake">01　ソース取込</a><a href="#evidence">02　原文と根拠</a><a href="#run">03　調査範囲</a></nav>
      <footer>ローカル開発版<br/>AI・MCP・Graph は未接続</footer>
    </aside>
    <main>
      <header className="hero"><div className="eyebrow">GENZU / SOURCE WORKSPACE</div><h1>復元の根拠を固定する</h1><p>Git なしのソースから、異なる版を混ぜずに資料と引用を準備します。</p></header>
      {(error || message) && <div className={error ? 'status error' : 'status'} role={error ? 'alert' : 'status'}>{error || message}</div>}
      <div className="grid">
        <section className="panel" id="intake" aria-labelledby="intake-title">
          <div className="tag">01 / INTAKE</div><h2 id="intake-title">ソースを取り込む</h2>
          <p>フォルダーや解凍済みのエクスポートを選択します。複数のソース群を一つの固定版にまとめられます。</p>
          <label>ソース群 ID<input value={sourceSet} disabled={busy} onChange={e => setSourceSet(e.target.value)}/></label>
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
          <div className="actions"><span>{queued.length} 件を準備中</span><button disabled={busy || !queued.length} onClick={() => void handling(importNow)}>固定版として保存</button><button className="secondary" disabled={busy || !queued.length} onClick={() => {setQueued([]); setSkipped([]);}}>選択をクリア</button></div>
          {skipped.length > 0 && <details><summary>直近の選択で除外した {skipped.length} 件</summary><ul>{skipped.slice(0, 30).map((x, i) => <li key={i}>{x}</li>)}</ul>{skipped.length > 30 && <p>他 {skipped.length - 30} 件</p>}</details>}
        </section>
        <section className="panel">
          <div className="tag">SNAPSHOT</div><h2>固定済みの資料</h2>
          <label>保存済みスナップショット<select disabled={busy} value={snap?.snapshotId ?? ''} onChange={e => {
            const id = e.target.value;
            if(id) void handling(async () => showSnapshot(await api<Snapshot>(`/snapshots/${id}`)));
          }}><option value="" disabled>固定版を選択</option>{roots.map(x => <option key={x} value={x}>{short(x)}</option>)}</select></label>
          {snap && <><p>{snap.files.length} ファイル · Snapshot <code>{short(snap.snapshotId)}</code></p><label>原文ファイル<select disabled={busy} value={selection?.sourceId ?? ''} onChange={e => {
            const f = snap.files.find(x => x.sourceId === e.target.value); if (f) selectFile(f);
          }}><option value="" disabled>ファイルを選択</option>{snap.files.map(f => <option key={f.sourceId} value={f.sourceId}>{f.sourceSetId} / {f.relativePath}</option>)}</select></label></>}
        </section>
      </div>

      <section className="panel" id="evidence">
        <div className="tag">02 / EVIDENCE</div><h2>固定版の検索と引用</h2>
        {!snap ? <p>上の画面から固定版を保存または選択してください。</p> : <>
          <form onSubmit={search} className="filter">
            <label>検索語<input value={query} onChange={e => setQuery(e.target.value)} required placeholder="例：受注"/></label><button disabled={busy}>検索</button>
          </form>
          {result && <div><p className="muted">{result.status === 'no_match' ? '正常終了 · 該当 0 件' : `${result.hits.length} 件`}{result.truncated && ' · 上限で打ち切り'}</p>
          <ul className="hits">{result.hits.map(h => <li key={h.file.sourceId + ':' + h.line}><button className="hit" disabled={busy} onClick={() => selectFile(h.file,h.line)}><strong>{h.file.sourceSetId} / {h.file.relativePath}:{h.line}</strong><span>{h.excerpt}</span></button></li>)}</ul></div>}
          {selection && <form onSubmit={read} className="filter"><p>{selection.sourceSetId} / {selection.relativePath}（{selection.lines} 行）</p>
            <label>開始行<input type="number" min="1" max={selection.lines} required value={start} onChange={e=>setStart(+e.target.value)}/></label>
            <label>終了行<input type="number" min={start} max={Math.min(selection.lines,start+99)} required value={end} onChange={e=>setEnd(+e.target.value)}/></label>
            <button disabled={busy || !selection.lines}>原文を開く</button>
          </form>}
          {evidence && <div className="quote"><p>固定版 {short(evidence.snapshotId)} · {evidence.startLine}–{evidence.endLine} 行</p>
            <pre>{evidence.excerpt}</pre><details><summary>根拠を識別する値</summary><p>Evidence <code>{evidence.evidenceId}</code></p><p>SHA-256 <code>{evidence.excerptHash}</code></p></details>
          </div>}
        </>}
      </section>
      <section className="panel" id="run">
        <div className="tag">03 / RUN</div><h2>調査範囲を固定する</h2><p>選んだ固定版で調査記録を作ります。現在は調査開始前までの実装です。</p>
        <form onSubmit={freeze} className="filter"><label>調査対象<input value={target} onChange={e=>setTarget(e.target.value)} maxLength={160} required/></label><button disabled={!snap || busy}>Run を作成</button></form>
        {run && <p className="muted">Run <code>{run.runId}</code> · {run.state}</p>}
      </section>
    </main>
  </div>;
}

createRoot(document.getElementById('root')!).render(<StrictMode><App/></StrictMode>);
